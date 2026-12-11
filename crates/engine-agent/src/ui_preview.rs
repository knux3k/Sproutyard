//! `ui_preview` (decision 0529): a UI prefab (a menu or a HUD, CORE-4) drawn alone at window
//! sizes into PNG files, with the rectangles `ui_layout` gives. The prefab is put in a scratch
//! scene with one camera and, when given, a `GameState`; the project's files are not touched
//! except for the images.

use crate::observe::{parse_size, render_pixels, with_player_scale};
use crate::ui_layout::{UiLayoutOutput, lay_out, parse_sizes};
use crate::{Agent, Op, codes, op, sha256_hex};
use engine_core::prefab as pf;
use engine_core::scene::{Scene, SceneEntity};
use engine_core::{Diagnostic, Errors};
use engine_render::assets::encode_png;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::path::Path;

/// Window sizes drawn when none are given. Each costs one render, so two.
const DEFAULT_SIZES: [&str; 2] = ["1280x720", "1920x1080"];
/// Most images in one call.
const MAX_SIZES: usize = 4;

pub(crate) fn ops() -> Vec<Op> {
    vec![op(
        "ui_preview",
        "Draw a UI prefab (`*.prefab.json`) alone at window sizes to PNG files (default folder \
         `.sproutyard/ui-preview`) and return each file's hash and the `ui_layout` rectangles and \
         warnings. `state` seeds `GameState` for `{state:..}` text and bound widgets.",
        false,
        ui_preview,
    )]
}

#[derive(Deserialize, JsonSchema)]
pub struct UiPreviewInput {
    /// The prefab file, relative to the project root.
    pub prefab: String,
    /// Window sizes `WIDTHxHEIGHT`, at most 4 (default 1280x720, 1920x1080).
    #[serde(default)]
    pub sizes: Vec<String>,
    /// A JSON object put in `GameState` before the first tick.
    pub state: Option<Value>,
    /// Ticks to run before drawing (default 2: bound widgets sync and layouts settle).
    pub ticks: Option<u64>,
    /// A player's own UI scale (0.75 to 2); default 1.
    pub player_scale: Option<f32>,
    /// Folder for the PNG files (default `.sproutyard/ui-preview`).
    pub out_dir: Option<String>,
    /// Layout rows to skip, for paging.
    #[serde(default)]
    pub offset: usize,
    /// Layout rows per page (default 12).
    pub limit: Option<usize>,
}

#[derive(Serialize, JsonSchema)]
pub struct PreviewImage {
    pub size: String,
    /// PNG path as written (relative to the project root unless absolute).
    pub path: String,
    pub sha256: String,
}

#[derive(Serialize, JsonSchema)]
pub struct UiPreviewOutput {
    pub tick: u64,
    /// Entities of the prefab, with nested copies filled in.
    pub entities: usize,
    pub state_hash: String,
    pub gpu: String,
    pub images: Vec<PreviewImage>,
    pub layout: UiLayoutOutput,
}

fn ui_preview(agent: &mut Agent, input: UiPreviewInput) -> Result<UiPreviewOutput, Errors> {
    let given: Vec<String> = if input.sizes.is_empty() {
        DEFAULT_SIZES.iter().map(|s| (*s).to_string()).collect()
    } else {
        input.sizes.clone()
    };
    if given.len() > MAX_SIZES {
        return Err(Diagnostic::error(
            "ui.too_many_sizes",
            format!(
                "{} window sizes given; at most {MAX_SIZES} images per call",
                given.len()
            ),
        )
        .fix("split the sizes over several calls")
        .into());
    }
    let sizes = parse_sizes(&given)?;
    let dir = input
        .out_dir
        .clone()
        .unwrap_or_else(|| ".sproutyard/ui-preview".into());
    if agent.read_only()
        && (Path::new(&dir).is_absolute() || !dir.replace('\\', "/").starts_with(".sproutyard/"))
    {
        return Err(Diagnostic::error(
            codes::READ_ONLY,
            "in read-only mode previews may only be written under .sproutyard/",
        )
        .fix("omit `out_dir` to use the default location")
        .into());
    }
    let file = agent.resolve(&input.prefab)?;
    let resolved = pf::resolve(&file, &input.prefab, agent.registry())?;
    let base = file.parent().map(Path::to_path_buf).unwrap_or_default();

    // The prefab alone, plus the one camera a render needs (screen UI draws without looking
    // through it).
    let mut scene = Scene {
        entities: resolved.entities.clone(),
        ..Scene::default()
    };
    if let Some(state) = &input.state {
        let Value::Object(_) = state else {
            return Err(Diagnostic::error(
                "ui.bad_state",
                "`state` must be a JSON object, e.g. {\"score\": 0}",
            )
            .into());
        };
        scene
            .resources
            .insert("GameState".into(), json!({ "data": state.to_string() }));
    }
    let camera = scene.entities.iter().map(|e| e.id).max().unwrap_or(0) + 1;
    scene.entities.push(SceneEntity {
        id: camera,
        name: Some("preview camera".into()),
        components: [
            (
                "Camera".to_string(),
                json!({"clear_color": {"r": 0.05, "g": 0.06, "b": 0.09, "a": 1.0},
                       "projection": {"Orthographic": {"near": 0.1, "far": 100.0, "height": 10.0}}}),
            ),
            (
                "Transform".to_string(),
                json!({"translation": {"x": 0.0, "y": 0.0, "z": 10.0},
                       "rotation": {"x": 0.0, "y": 0.0, "z": 0.0, "w": 1.0},
                       "scale": {"x": 1.0, "y": 1.0, "z": 1.0}}),
            ),
        ]
        .into(),
    });
    let mut sim = agent
        .engine()
        .load_text(&scene.to_text(), Some(&input.prefab), 1, &base)?;
    sim.run(input.ticks.unwrap_or(2));

    let stem = Path::new(&input.prefab).file_name().map_or("prefab".into(), |n| {
        n.to_string_lossy().replace(".prefab.json", "")
    });
    let mut images = Vec::with_capacity(sizes.len());
    let mut gpu = String::new();
    for (name, _, _) in &sizes {
        let (w, h) = parse_size(name)?;
        let (pixels, _, g) = with_player_scale(&mut sim, input.player_scale, |sim| {
            render_pixels(agent, sim, &input.prefab, Some(camera), (w, h), 1)
        })?;
        gpu = g;
        let png = encode_png(w, h, &pixels);
        let path = format!("{}/{stem}-{name}.png", dir.trim_end_matches('/'));
        crate::write_atomic(&agent.resolve(&path)?, &path, &png)?;
        images.push(PreviewImage {
            size: name.clone(),
            path,
            sha256: sha256_hex(&png),
        });
    }
    let layout = lay_out(
        &mut sim,
        &base,
        &sizes,
        input.player_scale,
        None,
        input.offset,
        input.limit,
    );
    Ok(UiPreviewOutput {
        tick: sim.tick(),
        entities: resolved.entities.len(),
        state_hash: sim.state_hash(),
        gpu,
        images,
        layout,
    })
}
