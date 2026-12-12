//! Timeline operations (decisions 0463 and 0464): check a `*.timeline.json`, and review a
//! cutscene as a contact sheet of frames at listed times without watching it.
//!
//! Ownership: each operation loads its own world (or reads its own file) and drops it at the
//! end; `timeline_shots` keeps one offscreen renderer for all its frames and owns the sheet's
//! pixel buffer until it is written.

use crate::observe::{parse_size, render_kept};
use crate::{Agent, Op, codes, op};
use bevy_ecs::entity::Entity;
use engine_core::error::Severity;
use engine_core::scene::SceneId;
use engine_core::ui::UiText;
use engine_core::{Diagnostic, Errors, Sim};
use engine_render::assets::encode_png;
use engine_timeline::file::{self, What};
use engine_timeline::{Timeline, TimelineWorld, bind};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::path::Path;

pub(crate) fn ops() -> Vec<Op> {
    vec![
        op(
            "timeline_check",
            "Check a timeline (`*.timeline.json`): `file` (from the project root) alone, or the \
             Timeline of entity `id` in `scene` (names bound, clips and fields checked). Lists \
             tracks (kind, target, keys, seconds) and `problems` (at most 20).",
            false,
            check,
        ),
        op(
            "timeline_shots",
            "Play the Timeline of `id` (or the only one) in `scene` from 0 and draw its camera \
             at `times` (seconds, at most 16; default `count` even steps, 8) into one contact \
             sheet PNG, `columns` wide, each frame `size` (320x180). Same input, same sheet.",
            false,
            shots,
        ),
    ]
}

/// Most problems one check returns.
const MAX_PROBLEMS: usize = 20;
/// Most tracks one check lists.
const MAX_TRACKS: usize = 32;
/// Most frames on one sheet.
const MAX_SHOTS: usize = 16;

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CheckInput {
    /// Timeline file from the project root (alone).
    pub file: Option<String>,
    /// Scene file with the timeline entity (with `id`, or its only Timeline).
    pub scene: Option<String>,
    pub id: Option<u64>,
}

#[derive(Serialize, JsonSchema)]
pub struct TrackInfo {
    pub kind: &'static str,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub target: String,
    pub keys: usize,
    /// Seconds the track writes from and to (state tracks).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub span: Option<[f32; 2]>,
}

#[derive(Serialize, JsonSchema)]
pub struct Problem {
    pub severity: &'static str,
    pub code: &'static str,
    pub message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pointer: Option<String>,
}

#[derive(Serialize, JsonSchema)]
pub struct CheckOutput {
    pub file: String,
    /// No errors (warnings allowed).
    pub ok: bool,
    pub length: f32,
    pub tracks: Vec<TrackInfo>,
    /// Tracks not listed.
    #[serde(skip_serializing_if = "is_zero")]
    pub more_tracks: usize,
    pub problems: Vec<Problem>,
    /// Problems not listed.
    #[serde(skip_serializing_if = "is_zero")]
    pub more: usize,
}

fn is_zero(n: &usize) -> bool {
    *n == 0
}

fn bad(message: impl Into<String>, fix: impl Into<String>) -> Errors {
    Diagnostic::error(codes::BAD_INPUT, message).fix(fix).into()
}

fn problem(d: &Diagnostic) -> Problem {
    Problem {
        severity: if d.severity == Severity::Error {
            "error"
        } else {
            "warning"
        },
        code: d.code,
        message: d.message.clone(), // the report owns its text
        pointer: d.pointer.clone(),
    }
}

fn tracks_of(seq: &file::Sequence) -> (Vec<TrackInfo>, usize) {
    let list = seq
        .tracks
        .iter()
        .take(MAX_TRACKS)
        .map(|t| TrackInfo {
            kind: t.what.kind(),
            target: t.target.clone(), // the report owns its text
            keys: t.what.keys(),
            span: t.what.span(seq.length).map(|(a, b)| [a, b]),
        })
        .collect();
    (list, seq.tracks.len().saturating_sub(MAX_TRACKS))
}

/// The timeline entity of a loaded scene: `id`, or the only entity with a `Timeline`.
fn timeline_entity(sim: &mut Sim, scene: &str, id: Option<u64>) -> Result<(Entity, u64), Errors> {
    let mut q = sim.world.query::<(Entity, &SceneId, &Timeline)>();
    let found: Vec<(Entity, u64)> = q.iter(&sim.world).map(|(e, s, _)| (e, s.0)).collect();
    match id {
        Some(id) => found.into_iter().find(|f| f.1 == id).ok_or_else(|| {
            Errors::from(
                Diagnostic::error(
                    codes::NO_ENTITY,
                    format!("{scene} has no entity {id} with a Timeline"),
                )
                .entity(id)
                .fix("`observe_query` with `with: [\"Timeline\"]` lists them"),
            )
        }),
        None => match found.as_slice() {
            [one] => Ok(*one),
            [] => Err(bad(
                format!("{scene} has no entity with a Timeline"),
                "add one with `component_set`",
            )),
            many => Err(bad(
                format!("{scene} has {} timelines", many.len()),
                format!(
                    "pass `id`, one of {:?}",
                    many.iter().map(|f| f.1).collect::<Vec<_>>()
                ),
            )),
        },
    }
}

fn check(agent: &mut Agent, input: CheckInput) -> Result<CheckOutput, Errors> {
    let mut problems: Vec<Diagnostic> = Vec::new();
    let (shown, seq) = match (&input.file, &input.scene) {
        (Some(f), None) => {
            if input.id.is_some() {
                return Err(bad(
                    "`id` goes with `scene`",
                    "give `file` alone, or `scene` and `id`",
                ));
            }
            match file::load(f, agent.root()) {
                Ok(s) => (f.clone(), Some(s)),
                Err(e) => {
                    problems.extend(e);
                    (f.clone(), None)
                }
            }
        }
        (None, Some(scene)) => match crate::project::load_sim(agent, scene, 0) {
            // The scene refused to load: its diagnostics are the timeline's problems.
            Err(e) => {
                problems.extend(e.0);
                (scene.clone(), None)
            }
            Ok(mut sim) => {
                let (e, _) = timeline_entity(&mut sim, scene, input.id)?;
                let tw = sim.world.get_resource::<TimelineWorld>();
                match tw.and_then(|tw| tw.bound.get(&e)) {
                    Some(b) => {
                        problems.extend(bind::lint(&sim.world, b));
                        (b.file.clone(), Some((*b.seq).clone()))
                    }
                    None => (scene.clone(), None),
                }
            }
        },
        _ => {
            return Err(bad(
                "give `file`, or `scene` (and `id`)",
                "see the operation's description",
            ));
        }
    };
    let (tracks, more_tracks) = seq.as_ref().map(tracks_of).unwrap_or_default();
    Ok(CheckOutput {
        file: shown,
        ok: seq.is_some() && !problems.iter().any(|d| d.severity == Severity::Error),
        length: seq.as_ref().map_or(0.0, |s| s.length),
        tracks,
        more_tracks,
        more: problems.len().saturating_sub(MAX_PROBLEMS),
        problems: problems.iter().take(MAX_PROBLEMS).map(problem).collect(),
    })
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ShotsInput {
    pub scene: String,
    /// Timeline entity (default: the scene's only Timeline).
    pub id: Option<u64>,
    /// Seconds to draw at, in order (at most 16).
    #[serde(default)]
    pub times: Vec<f32>,
    /// Even steps from the start to the end when `times` is empty (default 8).
    pub count: Option<usize>,
    /// Each frame `WIDTHxHEIGHT` (default 320x180).
    pub size: Option<String>,
    /// Frames per row (default 4).
    pub columns: Option<usize>,
    /// MSAA samples, 1 or 4 (default 4).
    pub msaa: Option<u32>,
    #[serde(default)]
    pub seed: u64,
    /// Output PNG (default `.sproutyard/timeline/<scene>-shots.png`).
    pub out: Option<String>,
}

#[derive(Serialize, JsonSchema)]
pub struct ShotInfo {
    /// Timeline seconds when drawn.
    pub time: f32,
    pub tick: u64,
    /// Caption text on screen, when a caption track shows one.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub caption: String,
}

#[derive(Serialize, JsonSchema)]
pub struct ShotsOutput {
    pub path: String,
    pub width: u32,
    pub height: u32,
    pub sha256: String,
    /// Camera entity drawn (the first camera track's target), or the scene's first camera.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub camera: Option<u64>,
    pub shots: Vec<ShotInfo>,
    /// State hash after the last frame.
    pub state_hash: String,
}

/// Times to draw at: the given ones (sorted), or `count` even steps over the timeline.
fn shot_times(input: &ShotsInput, length: f32) -> Result<Vec<f32>, Errors> {
    let mut times = if input.times.is_empty() {
        let n = input.count.unwrap_or(8);
        if !(1..=MAX_SHOTS).contains(&n) {
            return Err(bad(
                format!("`count` {n} is not 1 to {MAX_SHOTS}"),
                "draw fewer frames",
            ));
        }
        if n == 1 {
            vec![length]
        } else {
            (0..n).map(|i| length * i as f32 / (n - 1) as f32).collect()
        }
    } else {
        if input.times.len() > MAX_SHOTS {
            return Err(bad(
                format!("{} times, more than {MAX_SHOTS}", input.times.len()),
                "draw fewer frames",
            ));
        }
        input.times.clone() // sorted below; the input stays as given
    };
    if let Some(t) = times
        .iter()
        .find(|t| !(t.is_finite() && **t >= 0.0 && **t <= length))
    {
        return Err(bad(
            format!("time {t} is outside the timeline (0 to {length} s)"),
            "list times within it",
        ));
    }
    times.sort_by(f32::total_cmp);
    Ok(times)
}

fn shots(agent: &mut Agent, input: ShotsInput) -> Result<ShotsOutput, Errors> {
    let size = parse_size(input.size.as_deref().unwrap_or("320x180"))?;
    let columns = input.columns.unwrap_or(4).clamp(1, MAX_SHOTS);
    let msaa = input.msaa.unwrap_or(4);
    let scene = input.scene.as_str();
    let stem = Path::new(scene)
        .file_name()
        .map_or("scene".into(), |n| n.to_string_lossy().replace(".scene.json", ""));
    let out = input
        .out
        .clone()
        .unwrap_or_else(|| format!(".sproutyard/timeline/{stem}-shots.png"));
    if agent.read_only()
        && (Path::new(&out).is_absolute() || !out.replace('\\', "/").starts_with(".sproutyard/"))
    {
        return Err(Diagnostic::error(
            codes::READ_ONLY,
            "in read-only mode the sheet may only be written under .sproutyard/",
        )
        .fix("omit `out` to use the default location")
        .into());
    }
    let mut sim = crate::project::load_sim(agent, scene, input.seed)?;
    let (e, _) = timeline_entity(&mut sim, scene, input.id)?;
    let Some(bound) = sim
        .world
        .get_resource::<TimelineWorld>()
        .and_then(|tw| tw.bound.get(&e))
    else {
        return Err(bad(
            "the timeline's file did not load",
            "run `timeline_check` on the scene",
        ));
    };
    let length = bound.seq.length;
    // The first camera track's camera, and the caption boxes, by entity.
    let mut camera = None;
    let mut captions = Vec::new();
    for (track, b) in bound.seq.tracks.iter().zip(&bound.tracks) {
        match (&track.what, b.target) {
            (What::Camera(_), Some((_, id))) if camera.is_none() => camera = Some(id),
            (What::Caption(_), Some((ce, _))) => captions.push(ce),
            _ => {}
        }
    }
    let times = shot_times(&input, length)?;
    if let Some(mut t) = sim.world.get_mut::<Timeline>(e) {
        t.playing = true;
        t.time = 0.0;
        t.skip = false;
    }
    let dt = sim
        .world
        .get_resource::<engine_core::builtin::FixedStep>()
        .map_or(engine_core::builtin::DEFAULT_DT, |s| s.dt);
    // Every tick of the timeline, and two to spare: play always ends within this.
    let most = (f64::from(length) / f64::from(dt.max(1e-4))).ceil() as u64 + 2;
    let (w, h) = size;
    let rows = times.len().div_ceil(columns);
    let (sheet_w, sheet_h) = (w * columns as u32, h * rows as u32);
    let mut sheet = vec![0u8; sheet_w as usize * sheet_h as usize * 4];
    let mut kept = None;
    let mut infos = Vec::with_capacity(times.len());
    let mut ran = 0u64;
    for (n, want) in times.iter().enumerate() {
        // At least one tick, so the frame at 0 shows the timeline's first state.
        loop {
            let (now, playing) = sim
                .world
                .get::<Timeline>(e)
                .map_or((length, false), |t| (t.time, t.playing));
            if (ran > 0 && now >= *want) || !playing || ran >= most {
                break;
            }
            sim.step();
            ran += 1;
        }
        let (pixels, _, _) = render_kept(agent, &sim, scene, camera, size, msaa, &mut kept)?;
        let (cx, cy) = ((n % columns) as u32 * w, (n / columns) as u32 * h);
        for row in 0..h {
            let src = (row * w * 4) as usize;
            let dst = (((cy + row) * sheet_w + cx) * 4) as usize;
            if let (Some(s), Some(d)) = (
                pixels.get(src..src + w as usize * 4),
                sheet.get_mut(dst..dst + w as usize * 4),
            ) {
                d.copy_from_slice(s);
            }
        }
        let caption = captions
            .iter()
            .filter_map(|c| sim.world.get::<UiText>(*c))
            .map(|t| t.text.as_str())
            .find(|t| !t.is_empty())
            .unwrap_or_default()
            .to_string();
        infos.push(ShotInfo {
            time: sim.world.get::<Timeline>(e).map_or(length, |t| t.time),
            tick: sim.tick(),
            caption,
        });
    }
    let png = encode_png(sheet_w, sheet_h, &sheet);
    let path = agent.resolve(&out)?;
    crate::write_atomic(&path, &out, &png)?;
    Ok(ShotsOutput {
        path: out,
        width: sheet_w,
        height: sheet_h,
        sha256: crate::sha256_hex(&png),
        camera,
        shots: infos,
        state_hash: sim.state_hash(),
    })
}
