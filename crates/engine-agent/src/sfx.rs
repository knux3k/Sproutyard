//! `sfx_make` (decision 0501): writes sound effects from the synth's recipes as WAV files into
//! the project, with a licence record the packager reads, and reports each one as numbers.
//! `game_make` uses `write_one` for the sounds of a starter game.

use crate::{Agent, Op, op};
use engine_core::{Diagnostic, Errors};
use engine_synth::sfx::{self, RATE, RECIPES, SfxParams};
use engine_synth::{analyze, wav_stereo_bytes};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

/// Folder the effects go to unless the caller names another.
pub const DEFAULT_DIR: &str = "assets/sfx";

pub(crate) fn ops() -> Vec<Op> {
    vec![op(
        "sfx_make",
        "Make game sound effects from recipes (coin, jump, land, hit, hurt, explosion, laser, click, hover, power-up, door, footstep, error, win, lose) as WAV files with a licence record; reports length, peak and rms.",
        true,
        make,
    )]
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct MakeInput {
    /// One recipe name, or `all`.
    pub recipe: String,
    /// Changes pitch, timing and noise a few percent; the same seed gives the same sound (default 1).
    pub seed: Option<u32>,
    /// Pitch multiplier, 0.25 to 4 (default 1).
    pub pitch: Option<f32>,
    /// Length multiplier, 0.5 to 2 (default 1).
    pub length: Option<f32>,
    /// Peak level, 0.05 to 0.99 (default 0.8).
    pub level: Option<f32>,
    /// Folder relative to the project (default `assets/sfx`).
    pub dir: Option<String>,
    /// File name without extension; one recipe only (default: the recipe name).
    pub name: Option<String>,
}

#[derive(Serialize, JsonSchema)]
pub struct Made {
    /// Written file, relative to the project.
    pub file: String,
    pub recipe: String,
    pub seconds: f64,
    pub peak: f32,
    pub rms: f32,
    pub clipped: usize,
}

#[derive(Serialize, JsonSchema)]
pub struct MakeOutput {
    pub made: Vec<Made>,
    /// Licence record listing the files (credits read it when packaging).
    pub record: String,
}

fn bad(code: &'static str, msg: String) -> Errors {
    Diagnostic::error(code, msg).into()
}

/// Renders one recipe and writes `<dir>/<name>.wav`; `record` gets its entry in `<dir>/asset.json`.
/// The caller owns the returned numbers; the samples are dropped here.
pub(crate) fn write_one(
    agent: &Agent,
    dir: &str,
    name: &str,
    recipe: &str,
    params: &SfxParams,
) -> Result<Made, Errors> {
    let Some(samples) = sfx::render(recipe, params) else {
        return Err(bad(
            "sfx.unknown_recipe",
            format!("no sound recipe `{recipe}`; recipes: {}", RECIPES.join(", ")),
        ));
    };
    if name.is_empty() || name.contains(['/', '\\', '.']) {
        return Err(bad("sfx.bad_name", format!("`{name}` is not a plain file name")));
    }
    let old = own_record(agent, dir)?;
    let frames: Vec<[f32; 2]> = samples.iter().map(|&s| [s, s]).collect();
    let report = analyze(&frames, RATE);
    let file = format!("{dir}/{name}.wav");
    agent.write_file(&file, &wav_stereo_bytes(&frames, RATE))?;
    record(agent, dir, old, (name, recipe, params))?;
    Ok(Made {
        file,
        recipe: recipe.into(),
        seconds: (report.seconds * 1000.0).round() / 1000.0,
        peak: report.peak,
        rms: report.rms,
        clipped: report.clipped,
    })
}

/// The folder's licence record, if it has one, when it is this tool's own: a record of other
/// files (bought, found, made elsewhere) is refused, as writing ours over it would make their
/// credits false.
fn own_record(agent: &Agent, dir: &str) -> Result<Option<Value>, Errors> {
    let path = format!("{dir}/asset.json");
    let Some(bytes) = agent.resolve(&path).ok().and_then(|p| std::fs::read(p).ok()) else {
        return Ok(None);
    };
    let old: Option<Value> = serde_json::from_slice(&bytes).ok();
    let ours = old.as_ref().is_some_and(|v| {
        v["format"] == "marionette.pool_asset/1"
            && v["source"]["origin"] == "made"
            && v["source"]["tool"] == "sfx_make"
    });
    if !ours {
        return Err(Diagnostic::error(
            "sfx.other_record",
            format!("{path} is the licence record of other files; sound effects made here would replace their source and licence"),
        )
        .fix("give `dir` a folder of its own")
        .into());
    }
    Ok(old)
}

/// Adds (or replaces) the file's entry in the folder's pool-format record (`origin: made`,
/// CC0-1.0), keeping the entries of other files. `old` is the record [`own_record`] read.
fn record(
    agent: &Agent,
    dir: &str,
    old: Option<Value>,
    (name, recipe, p): (&str, &str, &SfxParams),
) -> Result<(), Errors> {
    let path = format!("{dir}/asset.json");
    let mut files: Vec<Value> = old
        .as_ref()
        .and_then(|v| v["files"].as_array().cloned())
        .unwrap_or_default();
    let entry = json!({
        "path": format!("{name}.wav"), "recipe": recipe, "seed": p.seed,
        "pitch": p.pitch, "length": p.length, "level": p.level,
    });
    match files.iter_mut().find(|f| f["path"] == entry["path"]) {
        Some(slot) => *slot = entry,
        None => files.push(entry),
    }
    files.sort_by(|a, b| a["path"].as_str().cmp(&b["path"].as_str()));
    let doc = json!({
        "format": "marionette.pool_asset/1",
        "name": "Sproutyard synthesized sound effects",
        "source": {"origin": "made", "author": "Marionette Contributors", "tool": "sfx_make"},
        "license": "CC0-1.0",
        "files": files,
    });
    let text = serde_json::to_string_pretty(&doc)
        .map_err(|e| bad("sfx.record", format!("cannot write {path}: {e}")))?;
    agent.write_file(&path, text.as_bytes())
}

fn make(agent: &mut Agent, input: MakeInput) -> Result<MakeOutput, Errors> {
    let dir = input
        .dir
        .as_deref()
        .unwrap_or(DEFAULT_DIR)
        .trim_end_matches('/')
        .to_string();
    let params = SfxParams {
        seed: input.seed.unwrap_or(1),
        pitch: input.pitch.unwrap_or(1.0),
        length: input.length.unwrap_or(1.0),
        level: input.level.unwrap_or(0.8),
    };
    for (what, v) in [
        ("pitch", params.pitch),
        ("length", params.length),
        ("level", params.level),
    ] {
        if !v.is_finite() {
            return Err(bad("sfx.bad_knob", format!("`{what}` must be a number")));
        }
    }
    let names: Vec<&str> = if input.recipe == "all" {
        RECIPES.to_vec()
    } else {
        vec![input.recipe.as_str()]
    };
    if input.name.is_some() && names.len() > 1 {
        return Err(bad("sfx.bad_name", "`name` needs one recipe, not `all`".into()));
    }
    let mut made = Vec::new();
    for recipe in names {
        let name = input.name.as_deref().unwrap_or(recipe);
        made.push(write_one(agent, &dir, name, recipe, &params)?);
    }
    Ok(MakeOutput {
        made,
        record: format!("{dir}/asset.json"),
    })
}
