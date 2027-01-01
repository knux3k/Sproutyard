//! `observe_frame` (decision 0420): what drawing one frame of a world cost, as numbers an
//! agent can compare: draw calls, triangles, instances drawn and culled, textures and their
//! memory, and GPU time per pass where the device can time passes.
//!
//! The frame is drawn the way `observe_screenshot` draws it (a live session keeps its
//! renderer between calls), and nothing is written to disk.

use crate::observe::{WorldTarget, parse_size, with_kept, with_world};
use crate::{Agent, Op, op};
use engine_core::Errors;
use engine_render::TextureUse;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// Textures listed per page when `limit` is not given: the answer stays under 2 KB.
const DEFAULT_TEXTURES: usize = 8;

pub(crate) fn op_frame() -> Op {
    op(
        "observe_frame",
        "Draw one frame with no window: draw calls, triangles, instances drawn and culled, \
         textures and GPU bytes (largest first, paged), GPU ms per pass.",
        false,
        frame,
    )
}

#[derive(Deserialize, JsonSchema)]
pub struct FrameInput {
    #[serde(flatten)]
    pub target: WorldTarget,
    /// Camera entity id (default: the lowest-id camera, or every camera view).
    pub camera: Option<u64>,
    /// Image size `WIDTHxHEIGHT` (default 640x360).
    pub size: Option<String>,
    /// MSAA samples, 1 or 4 (default 4).
    pub msaa: Option<u32>,
    /// First entry of `texture_list` (default 0).
    #[serde(default)]
    pub offset: usize,
    /// Entries of `texture_list` (default 8).
    pub limit: Option<usize>,
}

#[derive(Serialize, JsonSchema, Clone)]
pub struct TextureEntry {
    pub name: String,
    pub textures: u32,
    pub bytes: u64,
}

#[derive(Serialize, JsonSchema, Clone, PartialEq, Debug)]
pub struct PassTime {
    pub name: String,
    pub ms: f64,
}

// Counts as `RenderStats` defines them (shadow maps' draws are in `draw_calls`); `passes` is
// empty where the device has no timestamps (`pass_timing` false).
#[derive(Serialize, JsonSchema)]
pub struct FrameOutput {
    pub tick: u64,
    pub views: u32,
    pub draw_calls: u32,
    pub triangles: u64,
    pub instances_drawn: u32,
    pub instances_culled: u32,
    // Of `instances_culled`, hidden behind occluders (`OcclusionCulling`); left out when 0.
    // A plain comment: a doc comment would grow the tool listing.
    #[serde(skip_serializing_if = "is_zero")]
    pub instances_occluded: u32,
    pub shadow_instances: u32,
    pub local_lights: u32,
    pub textures: u32,
    pub texture_bytes: u64,
    pub texture_list: Vec<TextureEntry>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub next_offset: Option<usize>,
    pub pass_timing: bool,
    pub passes: Vec<PassTime>,
    pub record_ms: f64,
    pub gpu_wait_ms: f64,
}

/// The renderer's numbers for one drawn frame, before paging.
struct Drawn {
    stats: engine_render::RenderStats,
    textures: Vec<TextureUse>,
    timing: bool,
    passes: Vec<(&'static str, f64)>,
    record_ms: f64,
    gpu_wait_ms: f64,
}

fn frame(agent: &mut Agent, input: FrameInput) -> Result<FrameOutput, Errors> {
    let size = parse_size(input.size.as_deref().unwrap_or("640x360"))?;
    let msaa = input.msaa.unwrap_or(4);
    let mut kept = match &input.target.session {
        Some(id) => crate::session::get_mut(agent, id)?.view.take(),
        None => None,
    };
    // A renderer made for this call loads every asset in its first frame: that frame is
    // drawn once untimed, so the numbers are those of a frame in play.
    let fresh = kept.as_ref().is_none_or(|o| o.sample_count() != msaa);
    let camera = input.camera;
    let out = with_world(agent, &input.target, |agent, sim, scene| {
        let tick = sim.tick();
        let (drawn, _, _) = with_kept(
            agent,
            sim,
            scene,
            camera,
            (size, msaa),
            &mut kept,
            |gpu, off, f| {
                if fresh {
                    off.render(gpu, &f, camera)?;
                }
                let timing = off.renderer.set_pass_timing(true);
                let stats = off.render(gpu, &f, camera);
                off.renderer.set_pass_timing(false);
                let stats = stats?;
                Ok(Drawn {
                    stats,
                    textures: off.renderer.textures(),
                    timing,
                    passes: std::mem::take(&mut off.last_passes),
                    record_ms: off.last_timing.record_ms,
                    gpu_wait_ms: off.last_timing.gpu_wait_ms,
                })
            },
        )
        .map_err(|e| e.with_file(scene))?;
        Ok((tick, drawn))
    });
    if let Some(id) = &input.target.session
        && let Ok(s) = crate::session::get_mut(agent, id)
    {
        s.view = kept.take();
    }
    let (tick, d) = out?;
    let limit = input.limit.unwrap_or(DEFAULT_TEXTURES);
    let start = input.offset.min(d.textures.len());
    let end = (start + limit.max(1)).min(d.textures.len());
    let round = |ms: f64| (ms * 1000.0).round() / 1000.0;
    Ok(FrameOutput {
        tick,
        views: d.stats.views,
        draw_calls: d.stats.draw_calls,
        triangles: d.stats.triangles,
        instances_drawn: d.stats.instances,
        instances_culled: d.stats.culled,
        instances_occluded: d.stats.occluded,
        shadow_instances: d.stats.shadow_instances,
        local_lights: d.stats.local_lights,
        textures: d.textures.iter().map(|t| t.textures).sum(),
        texture_bytes: d.textures.iter().map(|t| t.bytes).sum(),
        texture_list: d.textures[start..end]
            .iter()
            .map(|t| TextureEntry {
                name: t.name.clone(),
                textures: t.textures,
                bytes: t.bytes,
            })
            .collect(),
        next_offset: (end < d.textures.len()).then_some(end),
        pass_timing: d.timing,
        passes: merge_passes(&d.passes)
            .into_iter()
            .map(|p| PassTime { ms: round(p.ms), ..p })
            .collect(),
        record_ms: round(d.record_ms),
        gpu_wait_ms: round(d.gpu_wait_ms),
    })
}

/// One entry per pass label, in the order first drawn, summing the label's passes (several
/// shadow maps or views share one), so the list stays short however many maps a frame has.
fn merge_passes(passes: &[(&'static str, f64)]) -> Vec<PassTime> {
    let mut out: Vec<PassTime> = Vec::new();
    for &(name, ms) in passes {
        match out.iter_mut().find(|p| p.name == name) {
            Some(p) => p.ms += ms,
            None => out.push(PassTime {
                name: name.to_string(),
                ms,
            }),
        }
    }
    out
}

fn is_zero(n: &u32) -> bool {
    *n == 0
}

#[cfg(test)]
mod tests {
    #[test]
    fn passes_merge_by_label_in_first_drawn_order() {
        let merged = super::merge_passes(&[("sun shadow", 0.5), ("main", 2.0), ("sun shadow", 0.25)]);
        let names: Vec<&str> = merged.iter().map(|p| p.name.as_str()).collect();
        assert_eq!(names, vec!["sun shadow", "main"]);
        assert_eq!(merged[0].ms, 0.75);
    }
}
