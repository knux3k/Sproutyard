//! World recipe operations (package WLD-18, decision 0582): `world_recipe_preview` answers
//! what a `<name>.world.json` makes without making a tile, and `world_recipe_check` names the
//! stage that cannot be met.
//!
//! Both read the file, make its coarse grid once (the terrain module's own
//! [`Prepared::new`], so an operation and a running scene agree to the bit) and answer from
//! that grid. Answers stay under 2 KB; stage pictures go to files.
//!
//! Ownership: the prepared recipe is owned by the call and dropped at its end; pictures are
//! written from owned byte rows.

use crate::{Agent, Op, codes, op};
use engine_core::{Diagnostic, Errors};
use engine_terrain::recipe::{Prepared, Preview, Problem, hash_text};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// Stages a picture can show.
const STAGES: [&str; 4] = ["land", "relief", "climate", "layers"];
/// Largest picture side.
const MAX_PICTURE: usize = 256;

pub(crate) fn ops() -> Vec<Op> {
    vec![
        op(
            "world_recipe_preview",
            "Preview a world recipe (`path` to <name>.world.json) without making a tile: land \
             share, heights, warmth, climate and layer shares, store cover, scatter cover, coarse \
             cost. `pictures` [land, relief, climate, layers] writes small PNGs.",
            false,
            world_recipe_preview,
        ),
        op(
            "world_recipe_check",
            "Check a world recipe (`path`): reads it, names each stage that cannot be met (no land \
             above the sea, a rule that covers nothing) and every `expect` range it leaves.",
            false,
            world_recipe_check,
        ),
    ]
}

#[derive(Deserialize, JsonSchema)]
pub struct PreviewInput {
    /// The recipe file, relative to the project.
    pub path: String,
    /// Stages to draw: land, relief, climate, layers.
    #[serde(default)]
    pub pictures: Vec<String>,
    /// Picture side in pixels, at most 256 (default 128).
    pub size: Option<usize>,
}

#[derive(Serialize, JsonSchema)]
pub struct PreviewOutput {
    /// The file's hash, as `WorldRecipe.hash` keeps it.
    pub hash: String,
    #[schemars(with = "serde_json::Value")]
    pub preview: Preview,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub pictures: Vec<String>,
}

#[derive(Deserialize, JsonSchema)]
pub struct CheckInput {
    pub path: String,
}

#[derive(Serialize, JsonSchema)]
pub struct CheckOutput {
    pub ok: bool,
    pub hash: String,
    #[schemars(with = "serde_json::Value")]
    pub problems: Vec<Problem>,
}

fn prepare(agent: &Agent, path: &str) -> Result<Prepared, Errors> {
    let file = agent.resolve(path)?;
    let text = std::fs::read_to_string(&file).map_err(|e| {
        Errors::from(
            Diagnostic::error(codes::PATH, format!("{path}: {e}"))
                .fix("give the path of a <name>.world.json inside the project"),
        )
    })?;
    Prepared::new(&text, &engine_jobs::Jobs::shared()).map_err(|m| {
        Diagnostic::error(engine_terrain::codes::RECIPE, format!("{path}: {m}"))
            .fix("skill `sproutyard-build-scene`, page `world-recipes.md`, shows a whole recipe")
            .into()
    })
}

fn world_recipe_preview(agent: &mut Agent, input: PreviewInput) -> Result<PreviewOutput, Errors> {
    if let Some(s) = input.pictures.iter().find(|s| !STAGES.contains(&s.as_str())) {
        return Err(
            Diagnostic::error(codes::BAD_INPUT, format!("no stage `{s}` to draw"))
                .fix("pictures are land, relief, climate, layers")
                .into(),
        );
    }
    let p = prepare(agent, &input.path)?;
    let side = input.size.unwrap_or(128).clamp(8, MAX_PICTURE);
    let mut pictures = Vec::new();
    if !input.pictures.is_empty() {
        let stem = std::path::Path::new(&input.path)
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("world")
            .trim_end_matches(".json")
            .trim_end_matches(".world")
            .to_string();
        let rel = format!(".sproutyard/recipe/{stem}");
        let dir = agent.root().join(&rel);
        std::fs::create_dir_all(&dir)
            .map_err(|e| Errors::from(Diagnostic::error(codes::PATH, format!("{rel}: {e}"))))?;
        for stage in &input.pictures {
            let Some((w, h, rgb)) = p.picture(stage, side) else {
                continue;
            };
            let mut rgba = Vec::with_capacity(w * h * 4);
            for px in rgb.as_chunks::<3>().0 {
                rgba.extend_from_slice(&[px[0], px[1], px[2], 255]);
            }
            let name = format!("{rel}/{stage}.png");
            std::fs::write(
                agent.root().join(&name),
                engine_render::assets::encode_png(w as u32, h as u32, &rgba),
            )
            .map_err(|e| Errors::from(Diagnostic::error(codes::PATH, format!("{name}: {e}"))))?;
            pictures.push(name);
        }
    }
    Ok(PreviewOutput {
        hash: hash_text(p.hash),
        preview: p.preview(),
        pictures,
    })
}

fn world_recipe_check(agent: &mut Agent, input: CheckInput) -> Result<CheckOutput, Errors> {
    let p = prepare(agent, &input.path)?;
    let problems = p.check(&p.preview());
    Ok(CheckOutput {
        ok: problems.is_empty(),
        hash: hash_text(p.hash),
        problems,
    })
}
