//! Timelines: cutscenes and scripted sequences (package ANI-7, decisions 0463 and 0464).
//!
//! A timeline file (`*.timeline.json`, [`file`]) lists tracks over time: clips on characters,
//! moves along paths, eased fields, entities switched on and off, camera cuts and blends
//! between shot entities, one-shot sounds, events for scripts, and captions. An entity with
//! [`Timeline`] plays one file.
//!
//! The rule that keeps it deterministic (decision 0463): the time in the `Timeline` component
//! is the whole state. Each tick, in `Stage::Logic`, play moves from `time` to `time + dt`
//! and every state track writes what it holds at the new time ([`eval`], pure functions of
//! the keys and the time), while one-shot keys (sounds, events) fire when the step passes
//! them. So a save restores a timeline by its component alone, and a skip (`skip: true` on a
//! `skippable` timeline) is one step to the end: state tracks write their end values and
//! events not yet fired fire (game logic hears them), sounds do not. Skipping and playing
//! through end in the same state.
//!
//! Ownership: the module's [`TimelineWorld`] resource owns the bindings ([`bind::Bound`]),
//! which share one parsed file per name through an `Arc`. Nothing in it is simulation state:
//! it is rebuilt from the components and files at load, restore, live edit and file reload.
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
#![deny(clippy::clone_on_ref_ptr)]

pub mod bind;
pub mod eval;
pub mod file;

use bevy_ecs::prelude::*;
use bevy_reflect::Reflect;
use bind::{Bound, BoundTrack, Names};
use engine_anim::Animator;
use engine_core::active::{Inactive, Off};
use engine_core::builtin::{DEFAULT_DT, FixedStep, Position, SimClock};
use engine_core::module::{EventLog, PathAccess, SceneDir};
use engine_core::scene::SceneId;
use engine_core::spatial::{Camera, LookAt, Projection, Quat, Transform, Vec3};
use engine_core::tween::ComponentAccess;
use engine_core::ui::UiText;
use engine_core::{Diagnostic, Errors, Module, Registry, Result, vmath};
use eval::Pose;
use file::{Sequence, What};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::sync::Arc;

/// Stable error codes.
pub mod codes {
    /// The timeline file cannot be read, is not JSON, or is not a version 1 timeline.
    pub const FILE: &str = "timeline.file";
    /// A track or key is malformed: unknown kind or field, a time outside the timeline,
    /// keys out of order, an unknown easing, an empty name.
    pub const TRACK: &str = "timeline.track";
    /// A name in the file matches no entity or several, or the entity lacks what its track
    /// needs (a `Model`, `Camera`, `UiText`, `Path`, or the tweened field).
    pub const TARGET: &str = "timeline.target";
    /// A clip track names a clip the target's model does not have.
    pub const CLIP: &str = "timeline.clip";
    /// A warning of `timeline_check`: something else overrides what a track sets.
    pub const OVERRIDE: &str = "timeline.override";
    /// At run time: the `Timeline` names a file that was not read at load.
    pub const NOT_LOADED: &str = "timeline.not_loaded";
}

/// Event kinds this module logs.
pub mod events {
    /// An event key passed: detail `{name, data}`, entity the timeline.
    pub const EVENT: &str = "timeline_event";
    /// The timeline reached its end: detail `{skipped}`.
    pub const END: &str = "timeline_end";
    /// A skip was asked for on a timeline that is not skippable.
    pub const SKIP_REFUSED: &str = "timeline_skip_refused";
    /// A track could not write (detail `{code, track}`), or the file was not loaded.
    pub const ERROR: &str = "timeline_error";
    /// The audio module's request to play a one-shot sound.
    pub const SOUND: &str = "sound_request";
}

/// Plays a timeline file on this entity (decision 0463). `time` is seconds into it and the
/// whole state of play: the engine moves it on each tick while `playing`, and stops play at
/// the end. Set `skip` (a script, an operation, a button) to jump to the end of a `skippable`
/// timeline: tracks take their end state and events not yet fired fire, in one tick.
/// To play again, set `time` to 0 and `playing` to true.
#[derive(Component, Reflect, Debug, Clone, Default, PartialEq)]
pub struct Timeline {
    /// `*.timeline.json` file, relative to the scene file.
    pub file: String,
    pub playing: bool,
    /// Seconds from the start.
    pub time: f32,
    /// A skip is honoured; otherwise it is refused with a `timeline_skip_refused` event.
    pub skippable: bool,
    /// A request to skip to the end, cleared by the engine on the next tick.
    pub skip: bool,
}

pub struct TimelineModule;

/// The timelines of the world bound to its entities. Not simulation state.
#[derive(Resource, Default)]
pub struct TimelineWorld {
    /// Parsed files by name.
    pub files: BTreeMap<String, Arc<Sequence>>,
    /// Per entity with a `Timeline` whose file loaded.
    pub bound: BTreeMap<Entity, Bound>,
}

impl Module for TimelineModule {
    fn name(&self) -> &'static str {
        "timeline"
    }

    fn register(&self, r: &mut Registry) {
        r.register_component::<Timeline>();
    }

    fn add_systems(&self, schedule: &mut Schedule) {
        // Logic: after scripts (which may set `playing` or `skip`), before physics and before
        // the animation step in Effects samples the clips set here.
        schedule.add_systems(timeline_tick.in_set(engine_core::sets::LogicSet::Timeline));
    }

    fn init(&self, world: &mut World) -> Result<()> {
        world.remove_resource::<TimelineWorld>();
        let (tw, errors) = build(world, &BTreeMap::new());
        if let Some(tw) = tw {
            world.insert_resource(tw);
        }
        if errors.is_empty() {
            Ok(())
        } else {
            Err(Errors(errors))
        }
    }

    fn edited(&self, world: &mut World, _ids: &[u64]) -> Result<()> {
        // Files already read are kept; a timeline naming a new file reads it now.
        let files = world
            .remove_resource::<TimelineWorld>()
            .map(|t| t.files)
            .unwrap_or_default();
        let (tw, errors) = build(world, &files);
        if let Some(tw) = tw {
            world.insert_resource(tw);
        }
        if errors.is_empty() {
            Ok(())
        } else {
            Err(Errors(errors))
        }
    }

    fn reload_assets(&self, world: &mut World, changed: &engine_core::reload::AssetChanges) -> Result<()> {
        let Some(old) = world.get_resource::<TimelineWorld>() else {
            return Ok(());
        };
        // Keep every file that did not change; read the changed ones again.
        let kept: BTreeMap<String, Arc<Sequence>> = old
            .files
            .iter()
            .filter(|(f, _)| !changed.touches(f))
            .map(|(f, s)| (f.clone(), Arc::clone(s))) // the name is the new map's key
            .collect();
        if kept.len() == old.files.len() {
            return Ok(());
        }
        let (tw, errors) = build(world, &kept);
        if !errors.is_empty() {
            return Err(Errors(errors)); // the old binding stays
        }
        if let Some(tw) = tw {
            world.insert_resource(tw);
        }
        Ok(())
    }
}

/// Reads (or takes from `files`) and binds the file of every `Timeline`, in scene-id order.
/// `None` when the world has no timeline.
fn build(
    world: &mut World,
    files: &BTreeMap<String, Arc<Sequence>>,
) -> (Option<TimelineWorld>, Vec<Diagnostic>) {
    let mut q = world.query::<(Entity, &SceneId, &Timeline)>();
    let mut found: Vec<(u64, Entity, String)> = q
        .iter(world)
        .map(|(e, id, t)| (id.0, e, t.file.clone())) // owned: the world is borrowed mutably below
        .collect();
    if found.is_empty() {
        return (None, Vec::new());
    }
    found.sort_by_key(|f| f.0);
    let dir = world
        .get_resource::<SceneDir>()
        .map(|d| d.0.clone())
        .unwrap_or_default();
    let names = Names::of(world);
    let mut tw = TimelineWorld::default();
    let mut errors = Vec::new();
    let mut failed: Vec<String> = Vec::new();
    for (id, e, name) in found {
        let tag = |d: Diagnostic| d.entity(id).component("Timeline");
        let seq = match tw.files.get(&name).or_else(|| files.get(&name)) {
            Some(s) => Arc::clone(s),
            None if failed.contains(&name) => continue,
            None => match file::load(&name, &dir) {
                Ok(s) => Arc::new(s),
                Err(e) => {
                    errors.extend(e.into_iter().map(tag));
                    failed.push(name);
                    continue;
                }
            },
        };
        tw.files.insert(name.clone(), Arc::clone(&seq));
        let (bound, problems) = bind::bind(world, &names, &name, &seq);
        errors.extend(problems.into_iter().map(tag));
        tw.bound.insert(e, bound);
    }
    (Some(tw), errors)
}

/// One timeline's step, as the tick runs it.
struct Step {
    from: f32,
    to: f32,
    /// A skip: sounds stay quiet, every event up to the end fires.
    skipping: bool,
    /// The step reaches the end (keys at the end fire, play stops).
    ending: bool,
    /// Scene id of the timeline entity.
    id: u64,
}

/// An event to log after the step: kind, entity, detail.
type Logged = (&'static str, Option<u64>, Value);

/// Entities with a timeline, kept by the system between ticks.
type TimelineQuery = QueryState<(Entity, &'static SceneId), (With<Timeline>, Without<Off>)>;

/// `order` is kept between ticks so a playing timeline allocates nothing per tick for it.
fn timeline_tick(world: &mut World, present: &mut TimelineQuery, mut order: Local<Vec<(u64, Entity)>>) {
    let Some(tw) = world.remove_resource::<TimelineWorld>() else {
        return; // no timeline at load: nothing to do (opt-in)
    };
    order.clear();
    order.extend(present.iter(world).map(|(e, id)| (id.0, e)));
    order.sort_unstable_by_key(|o| o.0);
    let dt = world.get_resource::<FixedStep>().map_or(DEFAULT_DT, |s| s.dt);
    let mut logged: Vec<Logged> = Vec::new();
    for &(id, e) in order.iter() {
        let Some(t) = world.get::<Timeline>(e) else {
            continue;
        };
        let (playing, time, skip, skippable) = (t.playing, t.time, t.skip, t.skippable);
        let bound = tw.bound.get(&e).filter(|b| b.file == t.file);
        if !playing {
            if skip && let Some(mut t) = world.get_mut::<Timeline>(e) {
                t.skip = false;
            }
            continue;
        }
        let Some(bound) = bound else {
            logged.push((
                events::ERROR,
                Some(id),
                json!({ "code": codes::NOT_LOADED, "message": "the Timeline's file was not read at load; files are read when the scene loads or is edited" }),
            ));
            if let Some(mut t) = world.get_mut::<Timeline>(e) {
                t.playing = false;
            }
            continue;
        };
        let length = bound.seq.length;
        let from = if time.is_finite() {
            time.clamp(0.0, length)
        } else {
            0.0
        };
        if skip && !skippable {
            logged.push((events::SKIP_REFUSED, Some(id), json!({})));
        }
        let skipping = skip && skippable;
        let to = if skipping { length } else { (from + dt).min(length) };
        let step = Step {
            from,
            to,
            skipping,
            ending: to >= length,
            id,
        };
        apply(world, bound, &step, &mut logged);
        if let Some(mut t) = world.get_mut::<Timeline>(e) {
            t.time = to;
            t.skip = false;
            if step.ending {
                t.playing = false;
            }
        }
        if step.ending {
            logged.push((events::END, Some(id), json!({ "skipped": skipping })));
        }
    }
    world.insert_resource(tw);
    if logged.is_empty() {
        return;
    }
    let tick = world.get_resource::<SimClock>().map_or(0, |c| c.tick);
    if let Some(mut log) = world.get_resource_mut::<EventLog>() {
        for (kind, entity, detail) in logged {
            log.push(tick, kind, entity, None, detail);
        }
    }
}

/// Runs every track of one timeline for one step: state tracks in file order, then camera
/// tracks (so a shot moved by a track this tick is seen where it now is), one-shot keys as the
/// step passes them. A skip writes the state tracks by end time, then file order (decision
/// 0886): what ends later wrote last in play too.
fn apply(world: &mut World, bound: &Bound, step: &Step, logged: &mut Vec<Logged>) {
    let seq = &bound.seq;
    let mut switched = false;
    let mut order: Vec<usize> = (0..seq.tracks.len().min(bound.tracks.len())).collect();
    if step.skipping {
        let end = |i: &usize| {
            seq.tracks[*i]
                .what
                .span(seq.length)
                .map_or(f32::NEG_INFINITY, |(_, e)| e)
        };
        // Stable: tracks that end together keep their file order.
        order.sort_by(|a, b| end(a).total_cmp(&end(b)));
    }
    for cameras in [false, true] {
        for &i in &order {
            let (track, b) = (&seq.tracks[i], &bound.tracks[i]);
            if matches!(track.what, What::Camera(_)) != cameras {
                continue;
            }
            match &track.what {
                What::Sound(keys) => {
                    if step.skipping {
                        continue; // a skipped cutscene is silent
                    }
                    for (k, src) in keys.iter().zip(&b.others) {
                        if !eval::fires(k.at, step.from, step.to, step.ending) {
                            continue;
                        }
                        let mut req =
                            json!({ "sound": k.sound, "volume": k.volume, "follow": src.is_some() });
                        if let Some((_, sid)) = src {
                            req["entity"] = json!(sid);
                        }
                        logged.push((events::SOUND, None, req));
                    }
                }
                What::Event(keys) => {
                    for k in eval::events_fired(keys, step.from, step.to, step.ending) {
                        logged.push((
                            events::EVENT,
                            Some(step.id),
                            json!({ "name": k.name, "data": k.data }),
                        ));
                    }
                }
                what => {
                    let Some((start, end)) = what.span(seq.length) else {
                        continue;
                    };
                    if start > step.to || end < step.from {
                        continue;
                    }
                    if let Err(code) = write_state(world, what, b, step.to, &mut switched) {
                        logged.push((events::ERROR, Some(step.id), json!({ "code": code, "track": i })));
                    }
                }
            }
        }
    }
    if switched {
        engine_core::active::refresh(world);
    }
}

/// Writes what a state track holds at `t` to its entities. A missing entity (destroyed since
/// load) is skipped; a field that cannot be written returns its code.
fn write_state(
    world: &mut World,
    what: &What,
    b: &BoundTrack,
    t: f32,
    switched: &mut bool,
) -> std::result::Result<(), &'static str> {
    let Some((e, _)) = b.target else { return Ok(()) };
    match what {
        What::Clip(keys) => {
            if let Some(mut a) = world.get_mut::<Animator>(e) {
                a.layers = eval::clip_layers(keys, t);
            }
        }
        What::Path(p) => {
            let Some(Some((pe, _))) = b.others.first() else {
                return Ok(());
            };
            let Some(at) = world.get_resource::<PathAccess>().map(|a| a.at) else {
                return Ok(());
            };
            let d = eval::lerp(p.from, p.to, eval::progress(p.start, p.end, t, p.ease));
            let Some(point) = at(world, *pe, f64::from(d)) else {
                return Ok(());
            };
            let rotation = if p.face {
                vmath::basis([0.0, 1.0, 0.0], point.tangent)
            } else {
                None
            };
            place(world, e, point.position, rotation);
        }
        What::Tween(tw) => {
            let v = eval::lerp(tw.from, tw.to, eval::progress(tw.start, tw.end, t, tw.ease));
            let field = tw.field.as_str();
            let done = world.resource_scope::<ComponentAccess, _>(|world, access| {
                engine_core::tween::write(world, &access, e, field, v)
            });
            done?;
        }
        What::Active(keys) => {
            if let Some(i) = eval::last_at(keys.iter().map(|k| k.at), t) {
                let on = keys[i].on;
                let off_now = world.get::<Inactive>(e).is_some();
                if on && off_now {
                    world.entity_mut(e).remove::<Inactive>();
                    *switched = true;
                } else if !on && !off_now {
                    world.entity_mut(e).insert(Inactive);
                    *switched = true;
                }
            }
        }
        What::Caption(keys) => {
            if let Some(text) = eval::caption_at(keys, t)
                && let Some(mut ui) = world.get_mut::<UiText>(e)
                && ui.text != text
            {
                ui.text = text.to_string();
            }
        }
        What::Camera(keys) => {
            let Some(i) = eval::last_at(keys.iter().map(|k| k.at), t) else {
                return Ok(());
            };
            // A shot without a lens keeps the lens of the nearest shot before it that has
            // one, so the lens too is a function of the time alone (decision 0464).
            let shot = |j: usize| {
                let mut pose = b
                    .others
                    .get(j)
                    .copied()
                    .flatten()
                    .map(|(s, _)| shot_pose(world, s))?;
                if pose.fov.is_none() {
                    pose.fov = (0..j)
                        .rev()
                        .filter_map(|k| b.others.get(k).copied().flatten())
                        .find_map(|(s, _)| shot_pose(world, s).fov);
                }
                Some(pose)
            };
            let Some(now) = shot(i) else { return Ok(()) };
            let k = &keys[i];
            let blending = i > 0 && k.blend > 0.0 && t < k.at + k.blend;
            let pose = match blending.then(|| shot(i - 1)).flatten() {
                Some(before) => eval::mix(&before, &now, eval::progress(k.at, k.at + k.blend, t, k.ease)),
                None => now,
            };
            place(world, e, pose.position, Some(pose.rotation));
            if let Some(fov) = pose.fov
                && let Some(mut cam) = world.get_mut::<Camera>(e)
                && let Projection::Perspective { fov_y_degrees, .. } = &mut cam.projection
            {
                *fov_y_degrees = fov;
            }
        }
        What::Sound(_) | What::Event(_) => {}
    }
    Ok(())
}

/// Puts `e` at `position` (its `Transform`, and its `Position` when it has one), turned to
/// `rotation` when given.
fn place(world: &mut World, e: Entity, position: [f32; 3], rotation: Option<[f32; 4]>) {
    if let Some(mut tr) = world.get_mut::<Transform>(e) {
        tr.translation = Vec3::new(position[0], position[1], position[2]);
        if let Some(q) = rotation {
            tr.rotation = Quat {
                x: q[0],
                y: q[1],
                z: q[2],
                w: q[3],
            };
        }
    }
    if let Some(mut p) = world.get_mut::<Position>(e) {
        p.x = position[0];
        p.y = position[1];
        p.z = position[2];
    }
}

/// Where a shot entity puts the camera: its place, its rotation (turned toward its `LookAt`
/// target when it has one) and its lens when it has a perspective `Camera`.
pub fn shot_pose(world: &World, e: Entity) -> Pose {
    let t = world.get::<Transform>(e).copied().unwrap_or_default();
    let position = match world.get::<Position>(e) {
        Some(p) => [p.x, p.y, p.z],
        None => [t.translation.x, t.translation.y, t.translation.z],
    };
    let mut rotation = [t.rotation.x, t.rotation.y, t.rotation.z, t.rotation.w];
    if let Some(look) = world.get::<LookAt>(e) {
        let up = vmath::norm([look.up.x, look.up.y, look.up.z]).unwrap_or([0.0, 1.0, 0.0]);
        let ahead = vmath::sub([look.target.x, look.target.y, look.target.z], position);
        if let Some(q) = vmath::basis(up, ahead) {
            rotation = q;
        }
    }
    let fov = world.get::<Camera>(e).and_then(|c| match c.projection {
        Projection::Perspective { fov_y_degrees, .. } => Some(fov_y_degrees),
        Projection::Orthographic { .. } => None,
    });
    Pose {
        position,
        rotation,
        fov,
    }
}
