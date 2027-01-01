//! `light_bake` (REN-11, decisions 0398 and 0399): bakes a scene's light probe grid
//! (`LightProbes`) into the file the component names, or with `check` says whether that file
//! is there and still matches the scene.
//!
//! Off the tick: the operation steps nothing and changes no simulation state. It draws the
//! still scene (no `NotBaked` entities, particles, crowds, sprites or UI) from every probe
//! with the renderer, so the bake is the same bytes on the same GPU and driver. The answer
//! is a few numbers and a hash, well under 2 KB.

use crate::observe::{WorldTarget, with_kept, with_world};
use crate::{Agent, Op, op, sha256_hex};
use engine_core::{Diagnostic, Errors};
use engine_render::light_grid::{Bake, LightGridData, source_key, still_frame};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::path::{Component, Path, PathBuf};

/// Error codes of `light_bake`. Promised names (docs/ai/COMPATIBILITY.md).
pub mod codes {
    /// The scene has no `LightProbes` entity that is on.
    pub const NO_GRID: &str = "light.no_grid";
    /// `LightProbes.file` leaves the scene's folder.
    pub const BAD_FILE: &str = "light.bad_file";
    /// The renderer could not bake (a model or shader failed to load, the GPU failed).
    pub const BAKE_FAILED: &str = "light.bake_failed";
}

pub(crate) fn ops() -> Vec<Op> {
    vec![op(
        "light_bake",
        "Bake the scene's LightProbes grid into its file (deterministic, off the tick); `check` only \
         says if the file is missing, stale or current (0398).",
        true,
        bake_op,
    )]
}

#[derive(Deserialize, JsonSchema)]
pub struct BakeInput {
    #[serde(flatten)]
    pub target: WorldTarget,
    /// Only compare the bake file with the scene: no drawing, no GPU, nothing written.
    #[serde(default)]
    pub check: bool,
}

#[derive(Serialize, JsonSchema)]
pub struct BakeOutput {
    /// `LightProbes.file`, relative to the scene file.
    pub file: String,
    /// Probes along x, y and z.
    pub probes: [u32; 3],
    pub bounces: u32,
    /// `baked` (written now), `current` (the file matches the scene), `stale` (made for other
    /// probes or before the scene changed), `missing` or `damaged`.
    pub state: String,
    /// Why the file is stale, missing or damaged.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    /// Size of the file in bytes (0 when there is none).
    pub bytes: usize,
    /// First 16 hex digits of the file's SHA-256: equal for equal bakes.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub sha256: String,
    /// Milliseconds the bake took (0 for `check`).
    pub ms: f64,
    /// The GPU that drew the bake.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub gpu: Option<String>,
}

fn bake_op(agent: &mut Agent, input: BakeInput) -> Result<BakeOutput, Errors> {
    let mut kept = match (&input.target.session, input.check) {
        (Some(id), false) => crate::session::get_mut(agent, id)?.view.take(),
        _ => None,
    };
    let check = input.check;
    let out = with_world(agent, &input.target, |agent, sim, scene| {
        let frame = engine_render::extract(&sim.world);
        let grid = frame.light_grid.clone().ok_or_else(|| {
            Errors::from(
                Diagnostic::error(codes::NO_GRID, "the scene has no `LightProbes` entity that is on")
                    .component("LightProbes")
                    .fix("add `LightProbes {extent, spacing, file, bounces}` to an entity at the room's centre"),
            )
        })?;
        let path = bake_path(&agent.resolve(scene)?, &grid)?;
        if check {
            return Ok(compare(&grid, &path, source_key(&still_frame(&frame))));
        }
        let (bake, ms, gpu) = with_kept(
            agent,
            sim,
            scene,
            None,
            ((64, 64), 4),
            &mut kept,
            |_, off, frame| {
                off.renderer.bake_light_grid(&frame).map_err(|e| {
                    Errors::from(
                        Diagnostic::error(codes::BAKE_FAILED, e)
                            .component("LightProbes")
                            .fix("draw the scene once with `observe_screenshot` to see what fails to load"),
                    )
                })
            },
        )?;
        let bytes = bake.encode();
        engine_host::write_replacing(&path, &bytes, None).map_err(|e| {
            Errors::from(Diagnostic::error(
                crate::codes::BAD_INPUT,
                format!("could not write {}: {e}", grid.file),
            ))
        })?;
        Ok(BakeOutput {
            file: grid.file.clone(),
            probes: grid.counts,
            bounces: grid.bounces,
            state: "baked".to_string(),
            note: None,
            bytes: bytes.len(),
            sha256: short_hash(&bytes),
            ms: (ms * 10.0).round() / 10.0,
            gpu: Some(gpu),
        })
    });
    if let Some(id) = &input.target.session
        && let Ok(s) = crate::session::get_mut(agent, id)
        && kept.is_some()
    {
        s.view = kept.take();
    }
    out
}

/// Where the bake of `grid` goes: `LightProbes.file` beside the scene file, never outside
/// its folder.
fn bake_path(scene: &Path, grid: &LightGridData) -> Result<PathBuf, Errors> {
    let file = Path::new(&grid.file);
    let leaves = file.components().any(|c| {
        matches!(
            c,
            Component::ParentDir | Component::Prefix(_) | Component::RootDir
        )
    });
    if grid.file.trim().is_empty() || leaves {
        return Err(Diagnostic::error(
            codes::BAD_FILE,
            format!(
                "`LightProbes.file` `{}` must name a file in the scene's folder",
                grid.file
            ),
        )
        .entity(grid.entity)
        .component("LightProbes")
        .fix("use a plain relative name such as `room.light`")
        .into());
    }
    Ok(scene.parent().unwrap_or(Path::new("")).join(file))
}

/// The state of the bake file at `path` for `grid` and the still scene's key.
fn compare(grid: &LightGridData, path: &Path, source: u64) -> BakeOutput {
    let mut out = BakeOutput {
        file: grid.file.clone(),
        probes: grid.counts,
        bounces: grid.bounces,
        state: "missing".to_string(),
        note: Some("no bake yet: run `light_bake`".to_string()),
        bytes: 0,
        sha256: String::new(),
        ms: 0.0,
        gpu: None,
    };
    let Ok(bytes) = std::fs::read(path) else {
        return out;
    };
    out.bytes = bytes.len();
    out.sha256 = short_hash(&bytes);
    let (state, note) = match Bake::decode(&bytes) {
        Err(e) => ("damaged", Some(e)),
        Ok(b) if !b.grid.same_probes(grid) || b.grid.bounces != grid.bounces => (
            "stale",
            Some(format!(
                "made for {:?} probes {} m apart from {:?} with {} bounces",
                b.grid.counts,
                b.grid.spacing,
                b.grid.min.to_array(),
                b.grid.bounces
            )),
        ),
        Ok(b) if b.source != source => (
            "stale",
            Some("models, lights or sky changed since the bake".to_string()),
        ),
        Ok(_) => ("current", None),
    };
    out.state = state.to_string();
    out.note = note;
    out
}

fn short_hash(bytes: &[u8]) -> String {
    let mut h = sha256_hex(bytes);
    h.truncate(16);
    h
}

#[cfg(test)]
mod tests {
    use super::*;

    fn grid(file: &str) -> LightGridData {
        LightGridData {
            entity: 5,
            min: Default::default(),
            spacing: 1.0,
            counts: [2, 2, 2],
            file: file.to_string(),
            bounces: 2,
        }
    }

    #[test]
    fn bake_files_stay_in_the_scene_folder() {
        let scene = Path::new("game/scenes/room.scene.json");
        assert_eq!(
            bake_path(scene, &grid("room.light")).unwrap(),
            Path::new("game/scenes/room.light")
        );
        for bad in ["", "../x.light", "/tmp/x.light"] {
            let err = bake_path(scene, &grid(bad)).unwrap_err();
            assert!(format!("{err:?}").contains(codes::BAD_FILE), "{bad}");
        }
    }

    #[test]
    fn check_tells_missing_stale_and_current_apart() {
        let dir = std::env::temp_dir().join(format!("sproutyard-light-check-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("room.light");
        let _ = std::fs::remove_file(&path);
        let g = grid("room.light");
        assert_eq!(compare(&g, &path, 7).state, "missing");
        std::fs::write(&path, b"nonsense").unwrap();
        assert_eq!(compare(&g, &path, 7).state, "damaged");
        let bake = Bake {
            grid: g.clone(),
            source: 7,
            values: vec![0; g.len() * engine_render::light_grid::VALUES],
        };
        std::fs::write(&path, bake.encode()).unwrap();
        assert_eq!(compare(&g, &path, 7).state, "current");
        let changed = compare(&g, &path, 8);
        assert_eq!(changed.state, "stale");
        assert!(changed.note.unwrap_or_default().contains("changed"));
        let mut moved = g.clone();
        moved.spacing = 0.5;
        assert_eq!(compare(&moved, &path, 7).state, "stale");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
