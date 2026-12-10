//! Clip events (decision 0454, package ANI-3).
//!
//! Named marks at clip times live in a sidecar file beside the model: `knight.glb` reads
//! `knight.animevents.json` when that file exists. Each tick, after a layer's time moves,
//! every mark the time passed fires once: the engine logs an `anim_event` and writes the
//! entity's [`AnimEvents`], which the script module hands to `onAnimEvent` at the start of
//! the next tick.
//!
//! Which marks fire (one rule for every case, so a mark fires exactly once per pass):
//! - Forward, the step covers clip times `[from, to)`: a mark at the start fires on the first
//!   step of a fresh clip, and a mark a tick lands on exactly fires on the next tick, the one
//!   that leaves it.
//! - Backward, the step covers `(to, from]`, the mirror image.
//! - A looping layer that wraps covers the rest of the clip, any whole passes (at most
//!   [`MAX_PASSES`]), then the part of the new pass; a mark at the clip's end counts as its
//!   start. A clip that does not loop fires a mark at its end on the step that reaches it,
//!   and nothing while it holds there.
//! - Every layer and overlay layer with weight above 0 fires, each clip of a blend space with
//!   point weight above 0 too; the event carries the weight so a script can skip faint ones.
//!
//! Ownership: a parsed [`Marks`] is immutable and shared (`Arc`) through the [`ClipMarks`]
//! resource, keyed by model asset, rebuilt from files at load like `Rigs`. The fired list is
//! a component, so it is hashed and saved: a save taken between the tick that fired and the
//! script turn that reads it still delivers it after a load.

use crate::AnimLayer;
use crate::blend::{self, BlendSpaces, Source};
use bevy_ecs::prelude::*;
use bevy_reflect::Reflect;
use engine_assets::rig::{Clip, Rig};
use engine_core::Diagnostic;
use serde::Deserialize;
use std::collections::BTreeMap;
use std::path::Path;
use std::sync::Arc;

/// The `format` value of an events file.
pub const FORMAT: &str = "sproutyard.animevents";
/// The file name ending `project_validate` looks for.
pub const EXT: &str = ".animevents.json";
/// Largest events file read, in bytes.
const MAX_BYTES: u64 = 256 * 1024;
/// Whole passes of a clip counted in one step (a step longer than the clip, a fast forward).
pub const MAX_PASSES: i32 = 4;
/// Events kept per entity per tick (bounded, decision 0032).
pub const MAX_PER_TICK: usize = 64;

pub mod codes {
    /// The events file cannot be read, is not JSON, or is not a version 1 events file.
    pub const FILE: &str = "anim.events_file";
    /// A mark is malformed or names a clip the model does not have.
    pub const EVENTS: &str = "anim.events";
}

/// One mark: `name` fires when playback passes `time` (seconds into the clip).
#[derive(Debug, Clone, PartialEq)]
pub struct Mark {
    pub name: String,
    pub time: f32,
}

/// Marks of one model, per clip name, each list sorted by time (file order for equal times).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Marks {
    pub clips: BTreeMap<String, Vec<Mark>>,
}

/// Marks loaded at load time, keyed by model asset string. Runtime state, not scene data.
#[derive(Resource, Default)]
pub struct ClipMarks(pub BTreeMap<String, Arc<Marks>>);

/// One event fired by the last animation step.
#[derive(Reflect, Debug, Clone, Default, PartialEq)]
pub struct AnimEvent {
    /// The mark's name.
    pub name: String,
    pub clip: String,
    /// The mark's time in the clip, seconds.
    pub time: f32,
    /// Weight the clip had in the pose (layer weight times blend point weight).
    pub weight: f32,
}

/// Events the entity's clips fired on tick `tick`, in the order playback passed them.
/// Written by the engine on models with an events file; scripts get each one in
/// `onAnimEvent` on the next tick.
#[derive(Component, Reflect, Debug, Clone, Default, PartialEq)]
pub struct AnimEvents {
    pub tick: u64,
    pub events: Vec<AnimEvent>,
}

/// The events file of a model asset: the same path with `.animevents.json` in place of the
/// model's extension.
pub fn sidecar(asset: &str) -> String {
    let name_at = asset.rfind(['/', '\\']).map_or(0, |i| i + 1);
    let stem = match asset[name_at..].rfind('.') {
        Some(dot) if dot > 0 => &asset[..name_at + dot],
        _ => asset,
    };
    format!("{stem}{EXT}")
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct FileEvents {
    format: String,
    version: u32,
    clips: BTreeMap<String, Vec<FileMark>>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct FileMark {
    name: String,
    time: f32,
}

/// Reads the events file of `asset` if there is one: `Ok(None)` when there is none.
/// Clip names and times are checked against `rig`.
pub fn load_for_model(asset: &str, dir: &Path, rig: &Rig) -> Result<Option<Marks>, Vec<Diagnostic>> {
    let file = sidecar(asset);
    let path = dir.join(&file);
    if !engine_host::files::exists(&path) {
        return Ok(None);
    }
    let marks = load(&file, dir)?;
    let errs: Vec<Diagnostic> = clip_problems(&marks, rig)
        .into_iter()
        .map(|d| d.file(file.as_str()))
        .collect();
    if errs.is_empty() {
        Ok(Some(marks))
    } else {
        Err(errs)
    }
}

/// Reads and parses events file `file` (relative to `dir`) without a model.
pub fn load(file: &str, dir: &Path) -> Result<Marks, Vec<Diagnostic>> {
    let path = dir.join(file);
    let file_err = |msg: String| {
        vec![Diagnostic::error(codes::FILE, msg).file(file).fix(
            "an events file is JSON with \"format\": \"sproutyard.animevents\", \"version\": 1, \"clips\"",
        )]
    };
    let size = engine_host::files::size(&path)
        .map_err(|e| file_err(format!("cannot read animation events `{file}`: {e}")))?;
    if size > MAX_BYTES {
        return Err(file_err(format!(
            "animation events `{file}` is {size} bytes, over the {MAX_BYTES} byte limit"
        )));
    }
    let text = engine_host::files::read_to_string(&path)
        .map_err(|e| file_err(format!("cannot read animation events `{file}`: {e}")))?;
    parse(&text).map_err(|errs| errs.into_iter().map(|d| d.file(file)).collect())
}

/// Parses and checks events text. Diagnostics carry a JSON pointer to the bad value.
pub fn parse(text: &str) -> Result<Marks, Vec<Diagnostic>> {
    let raw: FileEvents = serde_json::from_str(text).map_err(|e| {
        vec![
            Diagnostic::error(codes::FILE, format!("not a valid animation events file: {e}"))
                .at(Some(e.line()), Some(e.column())),
        ]
    })?;
    if raw.format != FORMAT || raw.version != 1 {
        return Err(vec![
            Diagnostic::error(
                codes::FILE,
                format!(
                    "format `{}` version {} is not `{FORMAT}` version 1",
                    raw.format, raw.version
                ),
            )
            .pointer("/format"),
        ]);
    }
    let mut errs = Vec::new();
    let mut clips = BTreeMap::new();
    for (clip, list) in raw.clips {
        let mut marks = Vec::with_capacity(list.len());
        for (i, m) in list.into_iter().enumerate() {
            let at = format!("/clips/{}/{i}", pointer_escape(&clip));
            if m.name.is_empty() {
                errs.push(bad(
                    format!("{at}/name"),
                    format!("mark {i} of clip `{clip}` has no name"),
                ));
            }
            if !m.time.is_finite() || m.time < 0.0 {
                errs.push(bad(
                    format!("{at}/time"),
                    format!(
                        "mark `{}` of clip `{clip}` has time {}; use seconds from 0",
                        m.name, m.time
                    ),
                ));
            }
            marks.push(Mark {
                name: m.name,
                time: m.time,
            });
        }
        // Stable: equal times keep file order.
        marks.sort_by(|a, b| a.time.total_cmp(&b.time));
        clips.insert(clip, marks);
    }
    if errs.is_empty() {
        Ok(Marks { clips })
    } else {
        Err(errs)
    }
}

/// Clips the model lacks and marks past a clip's end.
pub fn clip_problems(marks: &Marks, rig: &Rig) -> Vec<Diagnostic> {
    let mut errs = Vec::new();
    for (name, list) in &marks.clips {
        let at = format!("/clips/{}", pointer_escape(name));
        let Some(clip) = rig.clip(name) else {
            errs.push(bad(at, format!("the model has no clip `{name}`")).fix(crate::clip_names_fix(rig)));
            continue;
        };
        for m in list {
            if m.time > clip.duration {
                errs.push(bad(
                    at.clone(),
                    format!(
                        "mark `{}` at {} s is past the end of `{name}` ({} s)",
                        m.name, m.time, clip.duration
                    ),
                ));
            }
        }
    }
    errs
}

/// Checks events file `name` in `dir` on its own, for `project_validate`: the file, and its
/// clips against the model beside it (`<stem>.glb` or `<stem>.gltf`). A file with no model
/// beside it is a warning: nothing would read it.
pub fn check_file(name: &str, dir: &Path) -> Vec<Diagnostic> {
    let marks = match load(name, dir) {
        Ok(m) => m,
        Err(e) => return e,
    };
    let stem = name.strip_suffix(EXT).unwrap_or(name);
    let model = [".glb", ".gltf"]
        .iter()
        .map(|ext| format!("{stem}{ext}"))
        .find(|m| engine_host::files::exists(&dir.join(m)));
    let Some(model) = model else {
        return vec![
            Diagnostic::warning(
                codes::FILE,
                format!("no model `{stem}.glb` or `{stem}.gltf` beside `{name}`: nothing reads it"),
            )
            .file(name)
            .fix("an events file sits beside its model and shares its name"),
        ];
    };
    match engine_assets::rig::load_rig(&model, dir) {
        Ok(rig) => clip_problems(&marks, &rig)
            .into_iter()
            .map(|d| d.file(name))
            .collect(),
        // The model's own problems are reported where the model is used.
        Err(_) => Vec::new(),
    }
}

fn bad(pointer: String, msg: String) -> Diagnostic {
    Diagnostic::error(codes::EVENTS, msg).pointer(pointer)
}

fn pointer_escape(s: &str) -> String {
    s.replace('~', "~0").replace('/', "~1")
}

// ---- Steps: what one tick of one layer covered, per clip ----

/// How a layer's time moved in one step: its time before, and the signed distance moved in
/// the layer's own units (seconds, or phase for a synced blend space).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Moved {
    pub before: f32,
    pub delta: f32,
}

/// What one step covered of one clip: from clip time `from` to `to`, wrapping `wraps` times
/// (negative when playing backwards), with the clip's weight in the pose.
#[derive(Debug, Clone, Copy)]
pub struct ClipStep<'a> {
    pub clip: &'a Clip,
    pub from: f32,
    pub to: f32,
    pub wraps: i32,
    /// Forward (true) or backward. A step that did not move is never made.
    pub forward: bool,
    pub looping: bool,
    pub weight: f32,
}

/// Wraps of a looping time that went from `before` by `delta` and ended (wrapped) at `after`.
fn wraps_of(before: f32, delta: f32, after: f32, duration: f32, looping: bool) -> i32 {
    if !looping || duration <= 0.0 {
        return 0;
    }
    // `after` is `before + delta` folded into [0, duration): the difference is a whole number
    // of durations, give or take rounding.
    let n = ((before + delta - after) / duration).round();
    n.clamp(-1.0e6, 1.0e6) as i32
}

/// The clip steps of one layer that moved from `m` to its current time. Clips with no
/// weight are left out.
pub fn clip_steps<'a>(
    rig: &'a Rig,
    spaces: Option<&'a BlendSpaces>,
    layer: &AnimLayer,
    m: Moved,
    out: &mut Vec<ClipStep<'a>>,
) {
    if m.delta == 0.0 || layer.weight <= 0.0 {
        return;
    }
    let forward = m.delta > 0.0;
    match blend::resolve(rig, spaces, &layer.clip) {
        Some(Source::Clip(c)) => out.push(ClipStep {
            clip: c,
            from: m.before,
            to: layer.time,
            wraps: wraps_of(m.before, m.delta, layer.time, c.duration, layer.looping),
            forward,
            looping: layer.looping,
            weight: layer.weight,
        }),
        Some(Source::Space(space, clips)) => {
            // The layer's own period, as `blend::timing` gives it: phase 0..1 when synced,
            // else the longest clip.
            let period = if space.sync {
                1.0
            } else {
                clips.iter().map(|(c, _)| c.duration).fold(0.0, f32::max)
            };
            let layer_wraps = wraps_of(m.before, m.delta, layer.time, period, layer.looping);
            for (c, w) in clips {
                if w <= 0.0 {
                    continue;
                }
                let d = c.duration;
                let (from, to, wraps) = if space.sync {
                    // Phase times clip length is clip time; wraps are the layer's.
                    (m.before * d, layer.time * d, layer_wraps)
                } else if layer.looping && d > 0.0 {
                    let from = m.before.rem_euclid(d);
                    let to = layer.time.rem_euclid(d);
                    (from, to, wraps_of(from, m.delta, to, d, true))
                } else {
                    (m.before.min(d), layer.time.min(d), 0)
                };
                out.push(ClipStep {
                    clip: c,
                    from,
                    to,
                    wraps,
                    forward,
                    looping: layer.looping,
                    weight: layer.weight * w,
                });
            }
        }
        None => {}
    }
}

/// Pushes the marks of `step` that it passed, in the order it passed them, as (mark, time).
pub fn passed<'m>(marks: &'m [Mark], step: &ClipStep, out: &mut Vec<&'m Mark>) {
    let d = step.clip.duration;
    if marks.is_empty() || d <= 0.0 {
        return;
    }
    // On a looping clip the end is the start of the next pass.
    let at = |m: &Mark| if step.looping && m.time >= d { 0.0 } else { m.time };
    let (from, to) = (step.from, step.to);
    if !step.looping {
        if step.forward {
            if from >= d {
                return;
            }
            let reached_end = to >= d;
            for m in marks {
                if m.time >= from && (m.time < to || (reached_end && m.time <= d)) {
                    out.push(m);
                }
            }
        } else {
            if from <= 0.0 {
                return;
            }
            let reached_start = to <= 0.0;
            for m in marks.iter().rev() {
                if m.time <= from && (m.time > to || (reached_start && m.time >= 0.0)) {
                    out.push(m);
                }
            }
        }
        return;
    }
    // Marks sorted by their looping time (only a mark at the very end moves, to the front).
    let mut order: Vec<&Mark> = marks.iter().collect();
    order.sort_by(|a, b| at(a).total_cmp(&at(b)));
    let wraps = step.wraps.unsigned_abs() as i32;
    if step.forward {
        if wraps == 0 {
            out.extend(order.iter().filter(|m| at(m) >= from && at(m) < to));
            return;
        }
        out.extend(order.iter().filter(|m| at(m) >= from));
        for _ in 1..wraps.min(MAX_PASSES + 1) {
            out.extend(order.iter());
        }
        out.extend(order.iter().filter(|m| at(m) < to));
    } else {
        if wraps == 0 {
            out.extend(order.iter().rev().filter(|m| at(m) <= from && at(m) > to));
            return;
        }
        out.extend(order.iter().rev().filter(|m| at(m) <= from));
        for _ in 1..wraps.min(MAX_PASSES + 1) {
            out.extend(order.iter().rev());
        }
        out.extend(order.iter().rev().filter(|m| at(m) > to));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn clip(duration: f32) -> Clip {
        Clip {
            name: "walk".into(),
            duration,
            channels: Vec::new(),
        }
    }

    fn marks() -> Vec<Mark> {
        [("start", 0.0), ("left", 0.25), ("right", 0.75)]
            .iter()
            .map(|(n, t)| Mark {
                name: n.to_string(),
                time: *t,
            })
            .collect()
    }

    /// Plays a one-second clip at `speed` for `ticks` steps of 1/60 s through the same
    /// time update the engine uses, and returns (tick, mark) for every mark fired.
    fn run(speed: f32, looping: bool, start: f32, ticks: u32) -> Vec<(u32, String)> {
        let c = clip(1.0);
        let ms = marks();
        let mut layer = AnimLayer {
            clip: "walk".into(),
            time: start,
            speed,
            looping,
            weight: 1.0,
            target_weight: 1.0,
            fade: 0.0,
        };
        let mut fired = Vec::new();
        for tick in 1..=ticks {
            let before = layer.time;
            let delta = (1.0 / 60.0) * speed;
            crate::advance_time(&mut layer, 1.0, 1.0 / 60.0);
            if delta == 0.0 {
                continue;
            }
            let step = ClipStep {
                clip: &c,
                from: before,
                to: layer.time,
                wraps: wraps_of(before, delta, layer.time, 1.0, looping),
                forward: delta > 0.0,
                looping,
                weight: 1.0,
            };
            let mut out = Vec::new();
            passed(&ms, &step, &mut out);
            fired.extend(out.into_iter().map(|m| (tick, m.name.clone())));
        }
        fired
    }

    #[test]
    fn every_mark_fires_once_per_pass_at_any_speed() {
        for speed in [0.5f32, 1.0, 1.7, 2.0, 7.0] {
            let fired = run(speed, true, 0.0, 600);
            // 600 ticks of 1/60 s at `speed` is 10 * speed passes of a 1 s clip.
            let passes = 10.0 * speed;
            for (name, t) in [("start", 0.0f32), ("left", 0.25), ("right", 0.75)] {
                let n = fired.iter().filter(|(_, m)| m == name).count();
                let want = libm::floorf(passes - t) as usize + 1;
                assert!(
                    n == want || n + 1 == want,
                    "speed {speed}: {name} fired {n} times, about {want} expected"
                );
            }
            // Never twice on the same tick for the same mark at these speeds.
            let mut seen = std::collections::BTreeSet::new();
            for (tick, m) in &fired {
                assert!(
                    seen.insert((tick, m.clone())),
                    "speed {speed}: {m} twice at {tick}"
                );
            }
        }
    }

    #[test]
    fn marks_fire_backwards_in_reverse_order() {
        let fired = run(-1.0, true, 0.0, 60);
        let names: Vec<&str> = fired.iter().map(|(_, m)| m.as_str()).collect();
        // From 0 backwards: the start mark at once, then right (0.75), then left (0.25).
        assert_eq!(names, ["start", "right", "left"]);
        // 0.75 is reached at tick 15 and left at tick 16; 0.25 likewise at 45 and 46.
        assert_eq!(fired[1].0, 16);
        assert_eq!(fired[2].0, 46);
    }

    #[test]
    fn a_step_over_a_whole_clip_fires_every_mark_of_every_pass() {
        let c = clip(1.0);
        let ms = marks();
        let step = ClipStep {
            clip: &c,
            from: 0.5,
            to: 0.6,
            wraps: 2,
            forward: true,
            looping: true,
            weight: 1.0,
        };
        let mut out = Vec::new();
        passed(&ms, &step, &mut out);
        let names: Vec<&str> = out.iter().map(|m| m.name.as_str()).collect();
        assert_eq!(names, ["right", "start", "left", "right", "start", "left"]);
    }

    #[test]
    fn a_clip_that_does_not_loop_fires_its_end_once_and_holds_quietly() {
        let c = clip(1.0);
        let mut ms = marks();
        ms.push(Mark {
            name: "end".into(),
            time: 1.0,
        });
        let fired = {
            let mut layer = AnimLayer {
                clip: "walk".into(),
                time: 0.0,
                speed: 1.0,
                looping: false,
                weight: 1.0,
                target_weight: 1.0,
                fade: 0.0,
            };
            let mut fired = Vec::new();
            for _ in 0..120 {
                let before = layer.time;
                crate::advance_time(&mut layer, 1.0, 1.0 / 60.0);
                let step = ClipStep {
                    clip: &c,
                    from: before,
                    to: layer.time,
                    wraps: 0,
                    forward: true,
                    looping: false,
                    weight: 1.0,
                };
                let mut out = Vec::new();
                passed(&ms, &step, &mut out);
                fired.extend(out.into_iter().map(|m| m.name.clone()));
            }
            fired
        };
        assert_eq!(fired, ["start", "left", "right", "end"]);
    }

    #[test]
    fn the_sidecar_sits_beside_the_model() {
        assert_eq!(sidecar("assets/knight.glb"), "assets/knight.animevents.json");
        assert_eq!(sidecar("a.b/knight"), "a.b/knight.animevents.json");
        assert_eq!(sidecar("knight.gltf"), "knight.animevents.json");
    }

    #[test]
    fn a_bad_file_names_the_mark() {
        let e = parse(
            r#"{"format":"sproutyard.animevents","version":1,"clips":{"walk":[{"name":"","time":-1}]}}"#,
        )
        .unwrap_err();
        assert_eq!(e.len(), 2);
        assert!(e.iter().all(|d| d.code == codes::EVENTS));
        assert_eq!(e[0].pointer.as_deref(), Some("/clips/walk/0/name"));
        let e = parse(r#"{"format":"x","version":1,"clips":{}}"#).unwrap_err();
        assert_eq!(e[0].code, codes::FILE);
    }
}
