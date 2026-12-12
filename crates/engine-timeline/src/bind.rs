//! Binding a [`Sequence`] to one world (decision 0463): every entity name in the file becomes
//! an entity, checked for what its track needs. Done when the scene loads, on a live edit
//! and when the file changes on disk, never during a tick.
//!
//! Ownership: a [`Bound`] shares the file's `Arc<Sequence>` and owns only the entity handles
//! of its tracks; the module's resource owns every `Bound`.

use crate::codes;
use crate::file::{Sequence, What};
use bevy_ecs::prelude::*;
use engine_anim::{AnimGraph, Animator, Rigs};
use engine_core::Diagnostic;
use engine_core::builtin::Position;
use engine_core::module::PathAccess;
use engine_core::scene::{SceneId, SceneName};
use engine_core::spatial::{Camera, LookAt, Model, Transform};
use engine_core::tween::ComponentAccess;
use engine_core::ui::UiText;
use std::collections::BTreeMap;
use std::sync::Arc;

/// An entity a track names: the world's handle and its scene id (for events).
pub type Target = (Entity, u64);

/// One track's entities.
#[derive(Debug, Clone, Default)]
pub struct BoundTrack {
    /// The entity it works on; `None` for kinds without one.
    pub target: Option<Target>,
    /// Per kind: the path entity of a path track, each key's shot of a camera track, each
    /// key's sound source of a sound track (`None`: at the listener).
    pub others: Vec<Option<Target>>,
}

/// A timeline bound to the entities of one world.
#[derive(Debug, Clone)]
pub struct Bound {
    /// The file it was read from (as the `Timeline` names it).
    pub file: String,
    pub seq: Arc<Sequence>,
    /// One per track of `seq`, in the same order.
    pub tracks: Vec<BoundTrack>,
}

/// Scene names to entities.
pub struct Names(BTreeMap<String, Vec<Target>>);

impl Names {
    pub fn of(world: &mut World) -> Self {
        let mut q = world.query::<(Entity, &SceneId, &SceneName)>();
        let mut map: BTreeMap<String, Vec<Target>> = BTreeMap::new();
        for (e, id, name) in q.iter(world) {
            map.entry(name.0.clone()).or_default().push((e, id.0)); // the map owns its keys
        }
        for v in map.values_mut() {
            v.sort_by_key(|t| t.1);
        }
        Self(map)
    }

    /// The one entity called `name`, or why not.
    fn find(&self, name: &str) -> Result<Target, String> {
        match self.0.get(name).map(Vec::as_slice) {
            Some([one]) => Ok(*one),
            Some(many) if !many.is_empty() => Err(format!(
                "{} entities are named `{name}` (ids {}); names in a timeline must be unique",
                many.len(),
                many.iter()
                    .map(|t| t.1.to_string())
                    .collect::<Vec<_>>()
                    .join(", ")
            )),
            _ => Err(format!("no entity is named `{name}`")),
        }
    }
}

/// Binds `seq` (read from `file`) to the world: resolves names and checks that each target has
/// what its track needs, adding an `Animator` to clip targets that lack one. Returns the
/// binding and the errors found (a track with an error is bound without its entities).
pub fn bind(world: &mut World, names: &Names, file: &str, seq: &Arc<Sequence>) -> (Bound, Vec<Diagnostic>) {
    let mut errors = Vec::new();
    let mut tracks = Vec::with_capacity(seq.tracks.len());
    for (i, track) in seq.tracks.iter().enumerate() {
        let mut problem = |rel: &str, msg: String, fix: &str| {
            let mut d = Diagnostic::error(codes::TARGET, msg)
                .file(file)
                .pointer(format!("/tracks/{i}{rel}"));
            if !fix.is_empty() {
                d = d.fix(fix);
            }
            errors.push(d);
        };
        let mut b = BoundTrack::default();
        if !track.target.is_empty() {
            match names.find(&track.target) {
                Ok(t) => b.target = Some(t),
                Err(m) => problem(
                    "/target",
                    m,
                    "`observe_tree` lists entity names; give the entity a unique `name`",
                ),
            }
        }
        match &track.what {
            What::Clip(keys) => {
                if let Some((e, id)) = b.target {
                    let asset = world.get::<Model>(e).map(|m| m.asset.clone()); // owned: the world is borrowed again below
                    match asset {
                        None => problem("/target", format!("entity {id} has no Model to animate"), ""),
                        Some(asset) => {
                            let rig = world
                                .get_resource::<Rigs>()
                                .and_then(|r| r.0.get(&asset))
                                .map(Arc::clone);
                            if let Some(rig) = rig {
                                for (j, k) in keys.iter().enumerate() {
                                    if rig.clip(&k.clip).is_none() {
                                        errors.push(
                                            Diagnostic::error(
                                                codes::CLIP,
                                                format!("clip `{}` is not in `{asset}`", k.clip),
                                            )
                                            .file(file)
                                            .pointer(format!("/tracks/{i}/keys/{j}/clip"))
                                            .fix(engine_anim::clip_names_fix(&rig)),
                                        );
                                    }
                                }
                            }
                            if world.get::<Animator>(e).is_none() {
                                world.entity_mut(e).insert(Animator::default());
                            }
                        }
                    }
                }
            }
            What::Path(p) => match names.find(&p.path) {
                Ok((pe, pid)) => {
                    let at = world.get_resource::<PathAccess>().map(|a| a.at);
                    match at {
                        None => problem(
                            "/path",
                            "this build has no path module".into(),
                            "build with the `path` feature",
                        ),
                        Some(at) if at(world, pe, 0.0).is_none() => problem(
                            "/path",
                            format!("entity {pid} (`{}`) has no usable Path", p.path),
                            "",
                        ),
                        Some(_) => b.others.push(Some((pe, pid))),
                    }
                }
                Err(m) => problem("/path", m, ""),
            },
            What::Tween(t) => {
                if let Some((e, id)) = b.target
                    && let Err(m) = check_field(world, e, &t.field)
                {
                    problem("/field", format!("entity {id}: {m}"), "")
                }
            }
            What::Active(_) => {}
            What::Camera(keys) => {
                if let Some((e, id)) = b.target
                    && world.get::<Camera>(e).is_none()
                {
                    problem("/target", format!("entity {id} has no Camera"), "")
                }
                for (j, k) in keys.iter().enumerate() {
                    match names.find(&k.shot) {
                        Ok(t) => b.others.push(Some(t)),
                        Err(m) => {
                            problem(
                                &format!("/keys/{j}/shot"),
                                m,
                                "a shot is any entity with a Transform",
                            );
                            b.others.push(None);
                        }
                    }
                }
            }
            What::Sound(keys) => {
                for (j, k) in keys.iter().enumerate() {
                    if k.target.is_empty() {
                        b.others.push(None);
                        continue;
                    }
                    match names.find(&k.target) {
                        Ok(t) => b.others.push(Some(t)),
                        Err(m) => {
                            problem(&format!("/keys/{j}/target"), m, "");
                            b.others.push(None);
                        }
                    }
                }
            }
            What::Event(_) => {}
            What::Caption(_) => {
                if let Some((e, id)) = b.target
                    && world.get::<UiText>(e).is_none()
                {
                    problem(
                        "/target",
                        format!("entity {id} has no UiText to show captions in"),
                        "",
                    )
                }
            }
        }
        tracks.push(b);
    }
    (
        Bound {
            file: file.to_string(),
            seq: Arc::clone(seq),
            tracks,
        },
        errors,
    )
}

/// Whether `field` (`Component.path`) names an `f32` on `e`.
fn check_field(world: &mut World, e: Entity, field: &str) -> Result<(), String> {
    use bevy_reflect::GetPath;
    let (component, path) = field
        .split_once('.')
        .ok_or_else(|| format!("bad field `{field}`"))?;
    let get_mut = world
        .get_resource::<ComponentAccess>()
        .and_then(|a| a.0.get(component).copied())
        .ok_or_else(|| format!("no component type `{component}`"))?;
    let c = get_mut(world, e).ok_or_else(|| format!("has no `{component}`"))?;
    let f = c
        .reflect_path_mut(path)
        .map_err(|_| format!("`{component}` has no field `{path}`"))?;
    if f.try_downcast_mut::<f32>().is_none() {
        return Err(format!("`{field}` is not a number (f32)"));
    }
    Ok(())
}

/// Things that are allowed but probably wrong (warnings of `timeline_check`): a camera with
/// `LookAt` (it overrides the rotation the timeline sets), a clip target driven by an
/// animation graph (the graph overrides the clips), two tracks of one kind on one target.
pub fn lint(world: &World, bound: &Bound) -> Vec<Diagnostic> {
    let mut out = Vec::new();
    let mut seen: BTreeMap<(u64, &str, &str), usize> = BTreeMap::new();
    for (i, (track, b)) in bound.seq.tracks.iter().zip(&bound.tracks).enumerate() {
        let Some((e, id)) = b.target else { continue };
        let warn = |msg: String| {
            Diagnostic::warning(codes::OVERRIDE, msg)
                .file(bound.file.as_str())
                .pointer(format!("/tracks/{i}/target"))
        };
        match &track.what {
            What::Camera(_) if world.get::<LookAt>(e).is_some() => out.push(
                warn(format!(
                    "camera {id} has LookAt, which overrides the rotation the timeline sets"
                ))
                .fix("remove LookAt from the camera; put it on the shot entities instead"),
            ),
            What::Clip(_) if world.get::<AnimGraph>(e).is_some() => out.push(warn(format!(
                "entity {id} has an AnimGraph, which overrides the clips the timeline plays"
            ))),
            _ => {}
        }
        let field = match &track.what {
            What::Tween(t) => t.field.as_str(),
            _ => "",
        };
        if let Some(first) = seen.insert((id, track.what.kind(), field), i) {
            out.push(warn(format!(
                "tracks {first} and {i} are both {} tracks on entity {id}; the later one wins",
                track.what.kind()
            )));
        }
        if matches!(track.what, What::Path(_))
            && world.get::<Position>(e).is_none()
            && world.get::<Transform>(e).is_none()
        {
            out.push(warn(format!(
                "entity {id} has no Transform for the path track to move"
            )));
        }
    }
    out
}
