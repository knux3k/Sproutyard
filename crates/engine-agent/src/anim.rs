//! Animation operations: list a model's clips, play, blend and stop clips on an entity's
//! `Animator` (scene file or live session, through the same validated edit path as every
//! other edit), and read where a bone is.

use crate::edit::{EditOutput, EditTarget, apply};
use crate::observe::{WorldTarget, with_world};
use crate::{Agent, Op, codes, op};
use engine_anim::{AnimOverlays, Animator, BlendPoint, BlendSpaces};
use engine_assets::glam::{Mat4, Quat, Vec3};
use engine_assets::parts::append;
use engine_assets::rig::{Property, Rig, load_rig};
use engine_core::Registry;
use engine_core::scene::{Scene, SceneEntity};
use engine_core::{Diagnostic, Errors};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

pub(crate) fn ops() -> Vec<Op> {
    vec![
        op(
            "anim_clips",
            "List the animation clips (name, seconds, animated nodes, clip events), nodes, skins \
             and morph targets of a model: `asset` (a glTF path relative to the project root) or the \
             `Model` of entity `id` in `scene`.",
            false,
            clips,
        ),
        op(
            "anim_play",
            "Play a clip on an entity's Animator (added if missing), cross-fading every other \
             clip out over `fade` seconds. Target: `scene` (file) or `session` (live world).",
            true,
            play,
        ),
        op(
            "anim_blend",
            "Set one clip's blend weight (fading over `fade` seconds) without touching other \
             clips, e.g. walk 0.7 + run 0.3. Adds the clip if it is not playing.",
            true,
            blend,
        ),
        op(
            "anim_stop",
            "Fade out one clip, or every clip when `clip` is omitted, over `fade` seconds.",
            true,
            stop,
        ),
        op(
            "anim_space",
            "Define or steer a blend space: clips mixed by parameter `x` (and `y`), e.g. idle at \
             0, walk at 1.5, run at 4 by speed. `points` (re)defines it; `x`/`y` set where it \
             goes (gliding at `rate` units/s). Play it with anim_play using its `name` as clip.",
            true,
            space,
        ),
        op(
            "anim_overlay",
            "Play a clip on a named overlay over the base pose: limited to `mask` bones (with \
             their children), replacing them or `additive`, at strength `weight` (fading over \
             `fade`). E.g. a wave on the upper body while walking. `stop: true` fades it out.",
            true,
            overlay,
        ),
        op(
            "anim_bake_crowd",
            "Bake a skinned model's clips into a crowd pose image for CrowdDraw: `asset` (glTF \
             from the project root), `out` (default: the asset with `.crowd`), `clips` (order = \
             copy clip numbers; default all), `fps` (30), mesh shares `mid` (0.3) and `far` \
             (0.12). Lists clips by number, joints, frames, bytes and the card atlas. With \
             `channels` (ANI-13) copies with a body are shaped: each {name, kind length|girth|\
             size|swell|turn, bones, min, max, axis?, depth?}.",
            true,
            bake_crowd,
        ),
        op(
            "anim_bake_parts",
            "Weld a part library to a body surface (ANI-14): `bake` (a crowd bake), `surface` \
             (glTF, one skinned mesh node per place, named by place), `parts` (folder of \
             `place/variant.glb`, variant `none` a cap), `out` (default: the folder with \
             `.parts`), `tolerance` (0.002), `band` (0.03). Lists places, variants and gaps.",
            true,
            bake_parts,
        ),
        op(
            "body_set",
            "Set body `index` (1-65,535) of the body table, for copies naming it: `values` by \
             channel name of bake `bake`, or raw `bytes` (-1 unset), `stance` 0-1, `parts` \
             (a variant per place). Never hashed.",
            true,
            body_set,
        ),
        op(
            "body_pick",
            "The part of BodyCharacter `id` a ray (`from`, `way`) meets, or nearest `from` without \
             `way`, within `most` metres (10).",
            false,
            body_pick,
        ),
        op(
            "body_ease",
            "Hold `parts` of BodyCharacter `id` off its body (at most 16; none: all back). Looks only.",
            true,
            body_ease,
        ),
        op(
            "anim_graph_check",
            "Check an animation graph (`*.animgraph.json`): `file` (from the project root; \
             `asset`: a model whose clips it must name) or the AnimGraph of entity `id` in \
             `scene`. Lists params and states; `problems`: missing clips, unreachable states, \
             transitions that never fire (at most 20, `more` counts the rest).",
            false,
            graph_check,
        ),
        op(
            "anim_graph_state",
            "An entity's animation graph after `ticks` (scene) or now (session): per layer the \
             state, `from` (while fading), seconds in it, fade progress; parameter values.",
            false,
            graph_state,
        ),
        op(
            "anim_pose",
            "World position and rotation of an animated entity's nodes (bones) after `ticks` \
             (scene) or now (session). `nodes` limits the list.",
            false,
            pose,
        ),
    ]
}

pub mod anim_codes {
    pub const NO_MODEL: &str = "anim.no_model";
    pub const UNKNOWN_CLIP: &str = "anim.unknown_clip";
    pub const ASSET: &str = "anim.asset";
    pub const UNKNOWN_NODE: &str = "anim.unknown_node";
    /// A crowd bake cannot be made: no skin, no clips, a missing clip or a setting out of range.
    pub const BAKE: &str = "anim.bake";
    /// A part library cannot be made: a part off its place's edge, a missing place or joint.
    pub const PARTS: &str = "anim.parts";
}

#[derive(Deserialize, JsonSchema)]
pub struct ClipsInput {
    /// glTF file relative to the project root.
    pub asset: Option<String>,
    /// Scene file whose entity `id` has the `Model` to inspect (instead of `asset`).
    pub scene: Option<String>,
    pub id: Option<u64>,
}

#[derive(Serialize, JsonSchema)]
pub struct ClipInfo {
    pub name: String,
    pub seconds: f32,
    /// Names of the nodes this clip moves.
    pub nodes: Vec<String>,
    /// True when the clip animates morph target (blend shape) weights.
    pub morph: bool,
    /// Clip events from the model's `*.animevents.json`: (mark name, seconds), by time.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub events: Vec<(String, f32)>,
}

#[derive(Serialize, JsonSchema)]
pub struct SkinInfo {
    pub name: String,
    pub joints: Vec<String>,
}

#[derive(Serialize, JsonSchema)]
pub struct ClipsOutput {
    pub asset: String,
    pub clips: Vec<ClipInfo>,
    pub nodes: Vec<String>,
    pub skins: Vec<SkinInfo>,
    /// Nodes with morph targets and how many each has.
    pub morph_targets: Vec<(String, usize)>,
}

pub(crate) fn rig_error(asset: &str, msg: String) -> Errors {
    Diagnostic::error(anim_codes::ASSET, msg)
        .fix(format!(
            "check that `{asset}` is a glTF/GLB file (relative to the scene file)"
        ))
        .into()
}

fn clips(agent: &mut Agent, input: ClipsInput) -> Result<ClipsOutput, Errors> {
    let (asset, dir) = match (&input.asset, &input.scene, input.id) {
        (Some(a), None, None) => (a.clone(), agent.resolve(".")?),
        (None, Some(scene), Some(id)) => {
            let path = agent.resolve(scene)?;
            let parsed = engine_core::scene::parse(&crate::read_text(&path, scene)?)
                .map_err(|e| e.with_file(scene))?;
            (model_of(&parsed, id, scene)?, parent(&path))
        }
        _ => {
            return Err(
                Diagnostic::error(codes::TARGET, "anim_clips needs `asset`, or `scene` and `id`")
                    .fix("pass a glTF path as `asset`, or a scene file and entity id")
                    .into(),
            );
        }
    };
    let rig = load_rig(&asset, &dir).map_err(|m| rig_error(&asset, m))?;
    // The events file beside the model, when there is one (decision 0454).
    let marks = engine_anim::events::load_for_model(&asset, &dir, &rig)
        .map_err(Errors)?
        .unwrap_or_default();
    Ok(ClipsOutput {
        clips: rig
            .clips
            .iter()
            .map(|c| {
                let mut nodes: Vec<String> = c
                    .channels
                    .iter()
                    .map(|ch| rig.nodes[ch.node].name.clone())
                    .collect();
                nodes.dedup();
                ClipInfo {
                    name: c.name.clone(),
                    seconds: c.duration,
                    nodes,
                    morph: c.channels.iter().any(|ch| ch.property == Property::Weights),
                    events: marks
                        .clips
                        .get(&c.name)
                        .map(|l| l.iter().map(|m| (m.name.clone(), m.time)).collect())
                        .unwrap_or_default(),
                }
            })
            .collect(),
        nodes: rig.nodes.iter().map(|n| n.name.clone()).collect(),
        skins: rig
            .skins
            .iter()
            .map(|s| SkinInfo {
                name: s.name.clone(),
                joints: s
                    .joints
                    .iter()
                    .map(|&j| {
                        rig.nodes
                            .get(j)
                            .map_or_else(|| format!("#{j}"), |n| n.name.clone())
                    })
                    .collect(),
            })
            .collect(),
        morph_targets: rig
            .morph_weights
            .iter()
            .enumerate()
            .filter(|(_, w)| !w.is_empty())
            .map(|(i, w)| (rig.nodes[i].name.clone(), w.len()))
            .collect(),
        asset,
    })
}

fn parent(path: &Path) -> PathBuf {
    path.parent().map(Path::to_path_buf).unwrap_or_default()
}

/// The `Model` asset of entity `id` in `scene`.
/// Entity `id` of `scene`, or `NO_ENTITY`.
pub(crate) fn entity_mut<'a>(
    scene: &'a mut Scene,
    id: u64,
    shown: &str,
) -> Result<&'a mut SceneEntity, Errors> {
    scene.entities.iter_mut().find(|e| e.id == id).ok_or_else(|| {
        Errors::from(Diagnostic::error(codes::NO_ENTITY, format!("{shown} has no entity {id}")).entity(id))
    })
}

pub(crate) fn model_of(scene: &Scene, id: u64, shown: &str) -> Result<String, Errors> {
    let e = scene.entities.iter().find(|e| e.id == id).ok_or_else(|| {
        Errors::from(Diagnostic::error(codes::NO_ENTITY, format!("{shown} has no entity {id}")).entity(id))
    })?;
    e.components
        .get("Model")
        .and_then(|m| m.get("asset"))
        .and_then(|a| a.as_str())
        .map(str::to_string)
        .ok_or_else(|| {
            Diagnostic::error(anim_codes::NO_MODEL, format!("entity {id} has no Model"))
                .entity(id)
                .fix("add a Model whose asset is a glTF file with animations")
                .into()
        })
}

/// The directory relative model paths of an edit target resolve against.
pub(crate) fn target_dir(agent: &mut Agent, target: &EditTarget) -> Result<PathBuf, Errors> {
    let scene = match (&target.scene, &target.session) {
        (Some(file), None) => file.clone(),
        (None, Some(id)) => crate::session::get_mut(agent, id)?.scene.clone(),
        _ => {
            return Err(Diagnostic::error(
                codes::TARGET,
                "an edit needs exactly one of `scene` and `session`",
            )
            .into());
        }
    };
    Ok(parent(&agent.resolve(&scene)?))
}

#[derive(Deserialize, JsonSchema)]
pub struct PlayInput {
    #[serde(flatten)]
    pub target: EditTarget,
    pub id: u64,
    /// Clip name (see anim_clips); `#0` is the first clip.
    pub clip: String,
    /// Cross-fade seconds. Default 0.2.
    pub fade: Option<f32>,
    /// Playback rate. Default 1.
    pub speed: Option<f32>,
    /// Default true.
    pub looping: Option<bool>,
}

#[derive(Deserialize, JsonSchema)]
pub struct BlendInput {
    #[serde(flatten)]
    pub target: EditTarget,
    pub id: u64,
    pub clip: String,
    /// Target weight (0 fades it out).
    pub weight: f32,
    /// Seconds for a full 0 to 1 change. Default 0.2.
    pub fade: Option<f32>,
    /// Default 1.
    pub speed: Option<f32>,
    /// Default true.
    pub looping: Option<bool>,
}

#[derive(Deserialize, JsonSchema)]
pub struct StopInput {
    #[serde(flatten)]
    pub target: EditTarget,
    pub id: u64,
    /// Clip to stop; all clips when omitted.
    pub clip: Option<String>,
    /// Fade-out seconds. Default 0.2.
    pub fade: Option<f32>,
}

/// Entity `id`'s component `name` as `T` (default when absent).
pub(crate) fn read_component<T: bevy_reflect::Reflect + bevy_reflect::TypePath + Default>(
    registry: &Registry,
    e: &SceneEntity,
    name: &str,
) -> Result<T, Errors> {
    let id = e.id;
    let Some(v) = e.components.get(name) else {
        return Ok(T::default());
    };
    registry.value_from_json::<T>(name, v).map_err(|m| {
        Errors::from(
            Diagnostic::error(
                codes::BAD_INPUT,
                format!("entity {id} has an invalid {name}: {m}"),
            )
            .entity(id),
        )
    })
}

/// Fails with `anim.unknown_clip` unless the model (or a blend space) provides `clip`.
fn check_clip(rig: &Rig, spaces: &BlendSpaces, asset: &str, id: u64, clip: &str) -> Result<(), Errors> {
    match engine_anim::blend::missing_clip(rig, Some(spaces), clip) {
        None => Ok(()),
        Some(missing) => Err(Diagnostic::error(
            anim_codes::UNKNOWN_CLIP,
            format!("`{asset}` has no clip `{missing}`"),
        )
        .entity(id)
        .fix(engine_anim::clip_names_fix(rig))
        .into()),
    }
}

/// Edits entity `id`'s Animator with `change`, after checking `clip` exists in its model.
fn edit_animator(
    agent: &mut Agent,
    target: &EditTarget,
    id: u64,
    clip: Option<&str>,
    change: impl Fn(&mut Animator),
) -> Result<EditOutput, Errors> {
    let dir = target_dir(agent, target)?;
    let engine = agent.engine().clone();
    let registry = engine.registry();
    let (target_name, diff) = apply(agent, target, |scene, shown| {
        let asset = model_of(scene, id, shown)?;
        if let Some(clip) = clip {
            let rig: Rig = load_rig(&asset, &dir).map_err(|m| rig_error(&asset, m))?;
            let e = entity_mut(scene, id, shown)?;
            let spaces: BlendSpaces = read_component(registry, e, "BlendSpaces")?;
            check_clip(&rig, &spaces, &asset, id, clip)?;
        }
        let e = entity_mut(scene, id, shown)?;
        let mut animator: Animator = read_component(registry, e, "Animator")?;
        change(&mut animator);
        e.components
            .insert("Animator".into(), registry.to_json(&animator));
        Ok(())
    })?;
    Ok(EditOutput {
        target: target_name,
        id,
        diff,
    })
}

fn play(agent: &mut Agent, input: PlayInput) -> Result<EditOutput, Errors> {
    edit_animator(agent, &input.target, input.id, Some(&input.clip), |a| {
        a.play(
            &input.clip,
            input.fade.unwrap_or(0.2),
            input.speed.unwrap_or(1.0),
            input.looping.unwrap_or(true),
        )
    })
}

fn blend(agent: &mut Agent, input: BlendInput) -> Result<EditOutput, Errors> {
    edit_animator(agent, &input.target, input.id, Some(&input.clip), |a| {
        a.blend(
            &input.clip,
            input.weight,
            input.fade.unwrap_or(0.2),
            input.speed.unwrap_or(1.0),
            input.looping.unwrap_or(true),
        )
    })
}

fn stop(agent: &mut Agent, input: StopInput) -> Result<EditOutput, Errors> {
    edit_animator(agent, &input.target, input.id, None, |a| {
        a.stop(input.clip.as_deref(), input.fade.unwrap_or(0.2))
    })
}

#[derive(Deserialize, JsonSchema)]
pub struct SpacePoint {
    pub clip: String,
    pub x: f32,
    /// Default 0 (1D spaces).
    pub y: Option<f32>,
}

#[derive(Deserialize, JsonSchema)]
pub struct SpaceInput {
    #[serde(flatten)]
    pub target: EditTarget,
    pub id: u64,
    /// Space name; play it with anim_play `clip: <name>`.
    pub name: String,
    /// Clips and where they sit; replaces the space's points. Required to create a space.
    pub points: Option<Vec<SpacePoint>>,
    /// Keep every clip at the same phase (walk/run cycles). Default true when creating.
    pub sync: Option<bool>,
    /// Parameter target. Omitted keeps the current one.
    pub x: Option<f32>,
    pub y: Option<f32>,
    /// Units per second toward the target (0 = jump). Omitted keeps the current rate.
    pub rate: Option<f32>,
}

#[derive(Deserialize, JsonSchema)]
pub struct OverlayInput {
    #[serde(flatten)]
    pub target: EditTarget,
    pub id: u64,
    /// Overlay name (created if missing).
    pub name: String,
    /// Clip or blend space to play on the overlay (cross-fades its other clips out).
    pub clip: Option<String>,
    /// Bone names (each with its children); replaces the mask. Empty = whole model.
    pub mask: Option<Vec<String>>,
    /// Add the clip's motion instead of replacing bones.
    pub additive: Option<bool>,
    /// Strength target 0..1. Default 1 (0 with `stop`).
    pub weight: Option<f32>,
    /// Seconds for a full strength change and the clip cross-fade. Default 0.2.
    pub fade: Option<f32>,
    pub speed: Option<f32>,
    /// Default true.
    pub looping: Option<bool>,
    /// Fade the overlay out (its clips stop once silent).
    pub stop: Option<bool>,
}

/// Edits entity `id`'s components `name` (as `T`) and Animator (added if missing).
fn edit_with<T: bevy_reflect::Reflect + bevy_reflect::PartialReflect + bevy_reflect::TypePath + Default>(
    agent: &mut Agent,
    target: &EditTarget,
    id: u64,
    name: &'static str,
    clips: Vec<String>,
    change: impl FnOnce(&mut T, &BlendSpaces) -> Result<(), Errors>,
) -> Result<EditOutput, Errors> {
    let dir = target_dir(agent, target)?;
    let engine = agent.engine().clone();
    let registry = engine.registry();
    let (target_name, diff) = apply(agent, target, |scene, shown| {
        let asset = model_of(scene, id, shown)?;
        let e = entity_mut(scene, id, shown)?;
        let mut value: T = read_component(registry, e, name)?;
        let spaces: BlendSpaces = read_component(registry, e, "BlendSpaces")?;
        change(&mut value, &spaces)?;
        // Check clips against the spaces as they are after the change.
        let spaces_after: BlendSpaces = match (&value as &dyn bevy_reflect::Reflect)
            .as_any()
            .downcast_ref::<BlendSpaces>()
        {
            Some(s) => s.clone(),
            None => spaces,
        };
        if !clips.is_empty() {
            let rig: Rig = load_rig(&asset, &dir).map_err(|m| rig_error(&asset, m))?;
            for c in &clips {
                check_clip(&rig, &spaces_after, &asset, id, c)?;
            }
        }
        e.components.insert(name.into(), registry.to_json(&value));
        if !e.components.contains_key("Animator") {
            e.components
                .insert("Animator".into(), registry.to_json(&Animator::default()));
        }
        Ok(())
    })?;
    Ok(EditOutput {
        target: target_name,
        id,
        diff,
    })
}

fn space(agent: &mut Agent, input: SpaceInput) -> Result<EditOutput, Errors> {
    let clips: Vec<String> = input.points.iter().flatten().map(|p| p.clip.clone()).collect();
    let name = input.name.clone();
    edit_with::<BlendSpaces>(agent, &input.target, input.id, "BlendSpaces", clips, |s, _| {
        let exists = s.get(&name).is_some();
        match (&input.points, exists) {
            (Some(points), _) => {
                let points = points
                    .iter()
                    .map(|p| BlendPoint {
                        clip: p.clip.clone(),
                        x: p.x,
                        y: p.y.unwrap_or(0.0),
                    })
                    .collect();
                let sync = input
                    .sync
                    .unwrap_or_else(|| s.get(&name).is_none_or(|sp| sp.sync));
                s.define(&name, points, sync);
            }
            (None, false) => {
                return Err(Diagnostic::error(
                    codes::BAD_INPUT,
                    format!("entity {} has no blend space `{name}`", input.id),
                )
                .entity(input.id)
                .fix("pass `points` to create it")
                .into());
            }
            (None, true) => {
                if let Some(sync) = input.sync {
                    s.spaces
                        .iter_mut()
                        .filter(|sp| sp.name == name)
                        .for_each(|sp| sp.sync = sync);
                }
            }
        }
        // Present: found or created by the match above.
        let (x, y) = s.get(&name).map_or((0.0, 0.0), |sp| {
            (input.x.unwrap_or(sp.target_x), input.y.unwrap_or(sp.target_y))
        });
        s.set_param(&name, x, y, input.rate);
        Ok(())
    })
}

fn overlay(agent: &mut Agent, input: OverlayInput) -> Result<EditOutput, Errors> {
    let clips: Vec<String> = input.clip.iter().cloned().collect();
    edit_with::<AnimOverlays>(agent, &input.target, input.id, "AnimOverlays", clips, |o, _| {
        let fade = input.fade.unwrap_or(0.2);
        let ov = o.entry(&input.name);
        if let Some(mask) = &input.mask {
            ov.mask = mask.clone();
        }
        if let Some(a) = input.additive {
            ov.additive = a;
        }
        if input.stop == Some(true) {
            ov.set_weight(input.weight.unwrap_or(0.0), fade);
            if ov.target_weight == 0.0 {
                ov.stop(None, fade);
            }
        } else {
            ov.set_weight(input.weight.unwrap_or(1.0), fade);
        }
        if let Some(clip) = &input.clip {
            ov.play(
                clip,
                fade,
                input.speed.unwrap_or(1.0),
                input.looping.unwrap_or(true),
            );
        }
        Ok(())
    })
}

#[derive(Deserialize, JsonSchema)]
pub struct PoseInput {
    #[serde(flatten)]
    pub target: WorldTarget,
    pub id: u64,
    /// Node names to report; all nodes when omitted.
    pub nodes: Option<Vec<String>>,
}

#[derive(Serialize, JsonSchema)]
pub struct NodePose {
    pub name: String,
    /// World position.
    pub position: [f32; 3],
    /// World rotation (x, y, z, w).
    pub rotation: [f32; 4],
}

#[derive(Serialize, JsonSchema)]
pub struct PoseOutput {
    pub tick: u64,
    pub nodes: Vec<NodePose>,
}

fn pose(agent: &mut Agent, input: PoseInput) -> Result<PoseOutput, Errors> {
    with_world(agent, &input.target, |_, sim, _| {
        let id = input.id;
        let world = &mut sim.world;
        let mut q = world.query::<(bevy_ecs::entity::Entity, &engine_core::scene::SceneId)>();
        let entity = q
            .iter(world)
            .find(|(_, s)| s.0 == id)
            .map(|(e, _)| e)
            .ok_or_else(|| {
                Errors::from(Diagnostic::error(codes::NO_ENTITY, format!("no entity {id}")).entity(id))
            })?;
        let model = world.get::<engine_core::spatial::Model>(entity).ok_or_else(|| {
            Errors::from(
                Diagnostic::error(anim_codes::NO_MODEL, format!("entity {id} has no Model")).entity(id),
            )
        })?;
        let rig = match world
            .get_resource::<engine_anim::Rigs>()
            .and_then(|r| r.0.get(&model.asset))
        {
            Some(r) => Arc::clone(r),
            None => {
                let dir = world
                    .get_resource::<engine_core::module::SceneDir>()
                    .map(|d| d.0.clone())
                    .unwrap_or_default();
                std::sync::Arc::new(load_rig(&model.asset, &dir).map_err(|m| rig_error(&model.asset, m))?)
            }
        };
        let names: Vec<String> = match &input.nodes {
            Some(n) => n.clone(),
            None => rig.nodes.iter().map(|n| n.name.clone()).collect(),
        };
        let t = world
            .get::<engine_core::spatial::Transform>(entity)
            .copied()
            .unwrap_or_default();
        let translation = world.get::<engine_core::builtin::Position>(entity).map_or(
            Vec3::new(t.translation.x, t.translation.y, t.translation.z),
            |p| Vec3::new(p.x, p.y, p.z),
        );
        let root = Mat4::from_scale_rotation_translation(
            Vec3::new(t.scale.x, t.scale.y, t.scale.z),
            Quat::from_xyzw(t.rotation.x, t.rotation.y, t.rotation.z, t.rotation.w).normalize(),
            translation,
        );
        let mut out = Vec::new();
        for name in names {
            let m = engine_anim::node_matrix(world, entity, &name)
                .or_else(|| rig.node(&name).map(|i| rig.rest_pose()[i]))
                .ok_or_else(|| {
                    Errors::from(
                        Diagnostic::error(
                            anim_codes::UNKNOWN_NODE,
                            format!("`{}` has no node `{name}`", model.asset),
                        )
                        .entity(id)
                        .fix("anim_clips lists the node names"),
                    )
                })?;
            let (_, rot, pos) = (root * Mat4::from_cols_array(&m)).to_scale_rotation_translation();
            out.push(NodePose {
                name,
                position: pos.to_array(),
                rotation: rot.to_array(),
            });
        }
        Ok(PoseOutput {
            tick: sim.tick(),
            nodes: out,
        })
    })
}

// ---- Crowd bakes (decision 0465) ----

#[derive(Deserialize, JsonSchema)]
pub struct BakeCrowdInput {
    /// glTF file relative to the project root.
    pub asset: String,
    /// Bake file to write, relative to the project root (default: `asset` with `.crowd`).
    pub out: Option<String>,
    /// Clip names in the order copies number them (default: every clip in file order).
    #[serde(default)]
    pub clips: Vec<String>,
    /// Samples per second of each clip (1 to 120, default 30).
    pub fps: Option<f32>,
    /// Share of triangles in the mid mesh (default 0.3).
    pub mid: Option<f32>,
    /// Share of triangles in the far mesh (default 0.12).
    pub far: Option<f32>,
    /// Shape channels (package ANI-13): with any, the bake gets a body section.
    #[serde(default)]
    pub channels: Vec<ChannelInput>,
    /// Legs that step by themselves, for `CrowdGait`.
    pub gait: Option<GaitInput>,
}

/// The legs, as `AnimGait` names them.
#[derive(Deserialize, JsonSchema)]
pub struct GaitInput {
    pub legs: Vec<GaitLegInput>,
    pub hips: String,
    #[serde(default)]
    pub spine: String,
    // +Z when left out. Plain comments here and below: the listing has a byte budget, and the
    // skill page says the same.
    pub forward: Option<[f32; 3]>,
    /// 0 (all legs carry) to 1 (only the back pair).
    #[serde(default)]
    pub stance: f32,
    pub weight: Option<f32>,
    /// Those baked for far cards (default: `stance`).
    #[serde(default)]
    pub stances: Vec<f32>,
}

#[derive(Deserialize, JsonSchema)]
pub struct GaitLegInput {
    /// Upper, lower, end.
    pub bones: Vec<String>,
    /// 0 the front.
    pub pair: u32,
    // Negative for one side.
    pub side: f32,
    /// Where the knee points (default: as at rest).
    pub bend: Option<[f32; 3]>,
}

impl GaitInput {
    fn spec(&self) -> engine_anim::crowd::GaitSpec {
        let base = engine_anim::AnimGait::default();
        engine_anim::crowd::GaitSpec {
            gait: engine_anim::AnimGait {
                legs: self
                    .legs
                    .iter()
                    .map(|l| engine_anim::GaitLeg {
                        bones: l.bones.clone(),
                        pair: l.pair,
                        side: l.side,
                    })
                    .collect(),
                hips: self.hips.clone(),
                spine: self.spine.clone(),
                forward: self
                    .forward
                    .map_or(base.forward, |[x, y, z]| engine_core::spatial::Vec3::new(x, y, z)),
                stance: self.stance,
                weight: self.weight.unwrap_or(base.weight),
                probe: base.probe,
            },
            bends: self.legs.iter().map(|l| l.bend).collect(),
            stances: self.stances.clone(),
        }
    }
}

/// One shape channel of a body bake (decision 0831).
#[derive(Deserialize, JsonSchema)]
pub struct ChannelInput {
    pub name: String,
    pub kind: String,
    pub bones: Vec<String>,
    pub min: f32,
    pub max: f32,
    /// A one-axis girth or a turn's axis, in the bone's own space.
    pub axis: Option<[f32; 3]>,
    /// A swell's depth in model units (default 0.01).
    pub depth: Option<f32>,
}

/// A bake's body section: nodes shaped, and per channel its byte for the neutral value.
#[derive(Serialize, JsonSchema)]
pub struct BodyInfo {
    pub nodes: usize,
    pub channels: Vec<ChannelInfo>,
}

#[derive(Serialize, JsonSchema)]
pub struct ChannelInfo {
    /// Its byte in a body record.
    pub index: usize,
    pub name: String,
    pub kind: &'static str,
    pub min: f32,
    pub max: f32,
    /// The byte that gives the neutral value.
    pub neutral: u8,
}

#[derive(Serialize, JsonSchema)]
pub struct BakedClipInfo {
    /// The number a `CrowdCopy` names it by.
    pub index: usize,
    pub name: String,
    pub seconds: f32,
    pub frames: u32,
}

#[derive(Serialize, JsonSchema)]
pub struct BakeCrowdOutput {
    /// The bake file written (set it as `CrowdDraw.bake`, relative to the scene file).
    pub file: String,
    /// The model as the bake names it, relative to the bake file.
    pub model: String,
    pub joints: u32,
    pub frames: u32,
    pub fps: f32,
    pub bytes: usize,
    /// At most 32 clips; `more` counts the rest.
    pub clips: Vec<BakedClipInfo>,
    #[serde(skip_serializing_if = "is_zero")]
    pub more: usize,
    /// Far-copy card atlas (absent: far mesh kept, see `no_cards`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cards: Option<CardAtlasInfo>,
    /// Why there is no card atlas, and what to change.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub no_cards: Option<String>,
    /// The body section, when `channels` were given.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub body: Option<BodyInfo>,
}

/// A bake's card atlas (0469, 0763): level-sheet cells, cell and sheet pixels (the high sheet
/// doubles the cells), GPU bytes.
#[derive(Serialize, JsonSchema)]
pub struct CardAtlasInfo {
    pub cells: u32,
    /// Frames per looping clip (8; fewer with many clips).
    pub frames_per_clip: u32,
    pub cell: [u32; 2],
    pub size: [u32; 2],
    pub bytes: u64,
}

/// Most clips listed by `anim_bake_crowd` (output stays bounded).
const MAX_BAKED_CLIPS: usize = 32;

fn bake_crowd(agent: &mut Agent, input: BakeCrowdInput) -> Result<BakeCrowdOutput, Errors> {
    let root = agent.resolve(".")?;
    let out = input.out.clone().unwrap_or_else(|| {
        let p = Path::new(&input.asset).with_extension("crowd");
        p.to_string_lossy().replace('\\', "/")
    });
    let out_path = agent.resolve(&out)?;
    agent.resolve(&input.asset)?;
    // The whole model, not only its rig: the bake also follows nodes that carry rigid meshes.
    let data = engine_assets::load_model(&input.asset, &root).map_err(|m| rig_error(&input.asset, m))?;
    let mut rigid_nodes: Vec<u32> = data
        .parts
        .iter()
        .filter(|p| p.skin.is_none())
        .filter_map(|p| p.node.map(|n| n as u32))
        .collect();
    rigid_nodes.sort_unstable();
    rigid_nodes.dedup();
    let rig = data.rig;
    let model = relative_to(parent_of(&out), &input.asset);
    let settings = engine_anim::crowd::BakeSettings {
        clips: input.clips,
        rigid_nodes,
        fps: input.fps.unwrap_or(engine_anim::crowd::DEFAULT_FPS),
        mid_share: input.mid.unwrap_or(engine_anim::crowd::DEFAULT_MID_SHARE),
        far_share: input.far.unwrap_or(engine_anim::crowd::DEFAULT_FAR_SHARE),
    };
    let specs: Vec<engine_anim::crowd::ChannelSpec> = input
        .channels
        .iter()
        .map(|c| engine_anim::crowd::ChannelSpec {
            name: c.name.clone(),
            kind: c.kind.clone(),
            bones: c.bones.clone(),
            min: c.min,
            max: c.max,
            axis: c.axis,
            depth: c.depth,
        })
        .collect();
    let gait = input.gait.as_ref().map(GaitInput::spec);
    let made = if specs.is_empty() && gait.is_none() {
        engine_anim::crowd::bake(&rig, &model, &settings)
    } else {
        engine_anim::crowd::bake_body(&rig, &model, &settings, &specs, gait.as_ref())
    };
    let bake = made.map_err(|m| {
        Errors::from(
            Diagnostic::error(anim_codes::BAKE, m)
                .file(&input.asset)
                .fix("anim_clips lists the model's skins and clips"),
        )
    })?;
    let bytes = bake.to_bytes();
    crate::write_atomic(&out_path, &out, &bytes)?;
    let (cards, no_cards) = match engine_assets::crowd::card_atlas(&bake, &data.parts) {
        Ok(a) => (
            Some(CardAtlasInfo {
                cells: a.cells(),
                frames_per_clip: a.clip_frames.iter().copied().max().unwrap_or(1),
                cell: a.cell,
                size: a.size,
                bytes: a.bytes(),
            }),
            None,
        ),
        Err(miss) => (None, Some(miss.to_string())),
    };
    let more = bake.clips.len().saturating_sub(MAX_BAKED_CLIPS);
    Ok(BakeCrowdOutput {
        clips: bake
            .clips
            .iter()
            .enumerate()
            .take(MAX_BAKED_CLIPS)
            .map(|(index, c)| BakedClipInfo {
                index,
                name: c.name.clone(),
                seconds: c.seconds,
                frames: c.frames,
            })
            .collect(),
        more,
        file: out,
        joints: bake.joints,
        frames: bake.frames(),
        fps: bake.fps,
        bytes: bytes.len(),
        model: bake.model,
        cards,
        no_cards,
        body: bake.body.as_ref().map(|b| BodyInfo {
            nodes: b.nodes.len(),
            channels: b
                .channels
                .iter()
                .enumerate()
                .map(|(index, c)| ChannelInfo {
                    index,
                    name: c.name.clone(),
                    kind: c.kind.name(),
                    min: c.min,
                    max: c.max,
                    neutral: c.neutral_byte(),
                })
                .collect(),
        }),
    })
}

/// The folder part of a project path written with `/` (empty for a file at the top).
fn parent_of(path: &str) -> &str {
    path.rsplit_once('/').map_or("", |(dir, _)| dir)
}

/// `target` (a project path) as seen from folder `from` (a project path), with `..` steps
/// where it lies outside it: what the renderer joins back onto the bake file's folder.
fn relative_to(from: &str, target: &str) -> String {
    let from: Vec<&str> = from.split('/').filter(|s| !s.is_empty() && *s != ".").collect();
    let to: Vec<&str> = target.split('/').filter(|s| !s.is_empty() && *s != ".").collect();
    let same = from.iter().zip(&to).take_while(|(a, b)| a == b).count();
    let mut parts: Vec<&str> = vec![".."; from.len() - same];
    parts.extend_from_slice(&to[same..]);
    parts.join("/")
}

// ---- Animation graphs (decisions 0451, 0452) ----

#[derive(Deserialize, JsonSchema)]
pub struct GraphCheckInput {
    pub file: Option<String>,
    pub asset: Option<String>,
    pub scene: Option<String>,
    pub id: Option<u64>,
}

#[derive(Serialize, JsonSchema)]
pub struct GraphLayerInfo {
    pub name: String,
    pub states: Vec<String>,
    pub transitions: usize,
}

#[derive(Serialize, JsonSchema)]
pub struct GraphCheckOutput {
    pub file: String,
    pub ok: bool,
    pub params: Vec<String>,
    pub layers: Vec<GraphLayerInfo>,
    #[schemars(with = "Vec<serde_json::Value>")]
    pub problems: Vec<Diagnostic>,
    #[serde(skip_serializing_if = "is_zero")]
    pub more: usize,
}

fn is_zero(n: &usize) -> bool {
    *n == 0
}

/// Most problems listed by `anim_graph_check` (output stays bounded).
const MAX_PROBLEMS: usize = 20;

fn graph_check(agent: &mut Agent, input: GraphCheckInput) -> Result<GraphCheckOutput, Errors> {
    use engine_anim::graph;
    // (graph path as shown, its directory base, the path inside it, model asset, its base)
    let (shown, dir, file, asset, asset_dir) = match (&input.file, &input.scene, input.id) {
        (Some(file), None, None) => (
            file.clone(),
            agent.root().to_path_buf(),
            file.clone(),
            input.asset.clone(),
            agent.root().to_path_buf(),
        ),
        (None, Some(scene), Some(id)) => {
            let path = agent.resolve(scene)?;
            let text = std::fs::read_to_string(&path).map_err(|e| {
                Errors::from(Diagnostic::error(
                    codes::BAD_INPUT,
                    format!("cannot read {scene}: {e}"),
                ))
            })?;
            let parsed = engine_core::scene::parse(&text).map_err(|e| e.with_file(scene))?;
            let e = parsed.entities.iter().find(|e| e.id == id).ok_or_else(|| {
                Errors::from(
                    Diagnostic::error(codes::NO_ENTITY, format!("{scene} has no entity {id}")).entity(id),
                )
            })?;
            let file = e
                .components
                .get("AnimGraph")
                .and_then(|g| g.get("file"))
                .and_then(|f| f.as_str())
                .ok_or_else(|| {
                    Errors::from(
                        Diagnostic::error(codes::BAD_INPUT, format!("entity {id} has no AnimGraph"))
                            .entity(id),
                    )
                })?
                .to_string();
            let asset = model_of(&parsed, id, scene).ok();
            let dir = parent(&path);
            (file.clone(), dir.clone(), file, asset, dir)
        }
        _ => {
            return Err(Diagnostic::error(
                codes::BAD_INPUT,
                "give `file` (and optionally `asset`), or `scene` and `id`",
            )
            .into());
        }
    };
    let mut problems = Vec::new();
    let mut out = GraphCheckOutput {
        file: shown.clone(),
        ok: true,
        params: Vec::new(),
        layers: Vec::new(),
        problems: Vec::new(),
        more: 0,
    };
    match graph::load(&file, &dir) {
        Err(e) => {
            out.ok = false;
            problems.extend(e.into_iter().map(|d| d.file(shown.as_str())));
        }
        Ok(g) => {
            out.params = g.params.iter().map(|p| p.name.clone()).collect();
            out.layers = g
                .layers
                .iter()
                .map(|l| GraphLayerInfo {
                    name: l.name.clone(),
                    states: l.states.iter().map(|s| s.name.clone()).collect(),
                    transitions: l.transitions.len(),
                })
                .collect();
            if let Some(asset) = &asset {
                let rig = load_rig(asset, &asset_dir).map_err(|m| rig_error(asset, m))?;
                for (pointer, layer, state, clip) in g.missing_clips(&rig) {
                    out.ok = false;
                    let whose = if layer.is_empty() {
                        format!("space `{state}`")
                    } else {
                        format!("layer `{layer}` state `{state}`")
                    };
                    problems.push(
                        Diagnostic::error(
                            graph::codes::CLIP,
                            format!("{whose} names clip `{clip}`, which `{asset}` does not have"),
                        )
                        .file(shown.as_str())
                        .pointer(pointer)
                        .fix(engine_anim::clip_names_fix(&rig)),
                    );
                }
            }
            problems.extend(g.lint().into_iter().map(|d| d.file(shown.as_str())));
        }
    }
    out.more = problems.len().saturating_sub(MAX_PROBLEMS);
    problems.truncate(MAX_PROBLEMS);
    out.problems = problems;
    Ok(out)
}

#[derive(Deserialize, JsonSchema)]
pub struct GraphStateInput {
    #[serde(flatten)]
    pub target: WorldTarget,
    pub id: u64,
}

#[derive(Serialize, JsonSchema)]
pub struct GraphLayerNow {
    pub name: String,
    pub state: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub from: String,
    pub time: f32,
    pub progress: f32,
}

#[derive(Serialize, JsonSchema)]
pub struct GraphStateOutput {
    pub tick: u64,
    pub layers: Vec<GraphLayerNow>,
    pub params: std::collections::BTreeMap<String, f32>,
}

fn graph_state(agent: &mut Agent, input: GraphStateInput) -> Result<GraphStateOutput, Errors> {
    with_world(agent, &input.target, |_, sim, _| {
        let id = input.id;
        let world = &mut sim.world;
        let mut q = world.query::<(bevy_ecs::entity::Entity, &engine_core::scene::SceneId)>();
        let entity = q
            .iter(world)
            .find(|(_, s)| s.0 == id)
            .map(|(e, _)| e)
            .ok_or_else(|| {
                Errors::from(Diagnostic::error(codes::NO_ENTITY, format!("no entity {id}")).entity(id))
            })?;
        if world.get::<engine_anim::AnimGraph>(entity).is_none() {
            return Err(
                Diagnostic::error(codes::BAD_INPUT, format!("entity {id} has no AnimGraph"))
                    .entity(id)
                    .into(),
            );
        }
        let layers = world
            .get::<engine_anim::AnimGraphState>(entity)
            .map(|s| {
                s.layers
                    .iter()
                    .map(|l| GraphLayerNow {
                        name: l.name.clone(),
                        state: l.state.clone(),
                        from: l.from.clone(),
                        time: l.time,
                        progress: l.progress(),
                    })
                    .collect()
            })
            .unwrap_or_default();
        let params = world
            .get::<engine_anim::AnimParams>(entity)
            .map(|p| p.values.iter().map(|v| (v.name.clone(), v.value)).collect())
            .unwrap_or_default();
        Ok(GraphStateOutput {
            tick: sim.tick(),
            layers,
            params,
        })
    })
}

#[derive(Deserialize, JsonSchema)]
pub struct BodySetInput {
    pub session: String,
    pub index: u32,
    /// The body bake whose channels `values` names (relative to the project root).
    pub bake: Option<String>,
    /// Channel name to value (in the channel's range).
    #[serde(default)]
    pub values: std::collections::BTreeMap<String, f32>,
    /// Raw bytes in channel order; -1 leaves a channel at the bake's own value.
    #[serde(default)]
    pub bytes: Vec<i32>,
    /// 0 (all legs carry) to 1 (only the back pair).
    pub stance: Option<f32>,
    /// Length of each `gait` leg of the bake, in order: 1 whole, 0 gone, between a peg.
    #[serde(default)]
    pub legs: Vec<f32>,
    /// Variant byte per place of a part library (decision 0834): 0 the surface, `k` the
    /// place's `k`-th variant as `anim_bake_parts` lists them, 255 nothing (decision 0847).
    /// Then one byte per place for the under layer and one for the over layer (0 none).
    pub parts: Option<Vec<u8>>,
    /// The part library (relative to the project root) to check `parts` against: a byte past
    /// a place's list, or a hole where a limb ends with no cap, is refused.
    pub library: Option<String>,
    /// The same bytes over the places of the crowd's `CrowdMidParts` library (decision 0993).
    pub mid_parts: Option<Vec<u8>>,
    /// The library to check `mid_parts` against.
    pub mid_library: Option<String>,
}

#[derive(Serialize, JsonSchema)]
pub struct BodySetOutput {
    pub index: u32,
    /// The bytes stored, in channel order (-1 unset).
    pub bytes: Vec<i32>,
}

fn body_set(agent: &mut Agent, input: BodySetInput) -> Result<BodySetOutput, Errors> {
    let bad = |m: String| {
        Errors::from(
            Diagnostic::error(codes::BAD_INPUT, m)
                .fix("anim_bake_crowd with `channels` lists a body bake's channels"),
        )
    };
    let mut body = engine_core::spatial::Body::default();
    if input.bytes.len() > body.channels.len() {
        return Err(bad(format!("at most {} bytes", body.channels.len())));
    }
    for (i, &b) in input.bytes.iter().enumerate() {
        if b < 0 {
            continue;
        }
        body.channels[i] = u8::try_from(b).map_err(|_| bad(format!("byte {i} is {b}, not 0 to 255")))?;
        body.set |= 1 << i;
    }
    if !input.values.is_empty() {
        let Some(file) = &input.bake else {
            return Err(bad("`values` needs the `bake` whose channels they name".into()));
        };
        let root = agent.resolve(".")?;
        let bake = engine_assets::crowd::load_crowd_bake(file, &root).map_err(bad)?;
        let Some(b) = bake.body else {
            return Err(bad(format!(
                "`{file}` has no body section: bake it with `channels`"
            )));
        };
        for (name, &v) in &input.values {
            let Some(i) = b.channels.iter().position(|c| &c.name == name) else {
                let names: Vec<&str> = b.channels.iter().map(|c| c.name.as_str()).collect();
                return Err(bad(format!(
                    "`{file}` has no channel `{name}`; it has {}",
                    names.join(", ")
                )));
            };
            if !v.is_finite() {
                return Err(bad(format!("channel `{name}` is not a number")));
            }
            body.channels[i] = b.channels[i].byte(v);
            body.set |= 1 << i;
        }
    }
    let stance = input.stance.unwrap_or(0.0);
    if !(0.0..=1.0).contains(&stance) {
        return Err(bad(format!("stance {stance} is outside 0 to 1")));
    }
    body.stance = (stance * 65535.0).round() as u16;
    body.set_legs(&input.legs).map_err(bad)?;
    let rows = [
        (&input.parts, &input.library),
        (&input.mid_parts, &input.mid_library),
    ];
    for (parts, file) in rows {
        let (Some(parts), Some(file)) = (parts, file) else {
            continue;
        };
        let path = agent.resolve(file)?;
        let bytes = std::fs::read(&path).map_err(|e| bad(format!("`{file}`: {e}")))?;
        let lib = engine_assets::parts::PartLibrary::from_bytes(&bytes)
            .map_err(|e| bad(format!("`{file}`: {e}")))?;
        lib.check_body(parts).map_err(bad)?;
    }
    crate::edit::load_pending(agent, &input.session)?;
    let s = crate::session::get_mut(agent, &input.session)?;
    let mut table = s
        .sim
        .world
        .get_resource_or_insert_with(engine_core::spatial::BodyTable::default);
    table.set(input.index, body).map_err(bad)?;
    if let Some(parts) = &input.parts {
        table.set_parts(input.index, parts).map_err(bad)?;
    }
    if let Some(parts) = &input.mid_parts {
        table.set_mid_parts(input.index, parts).map_err(bad)?;
    }
    s.log("edit", format!("body {}", input.index));
    let bytes = (0..body.channels.len())
        .map(|i| {
            if body.set & (1 << i) != 0 {
                i32::from(body.channels[i])
            } else {
                -1
            }
        })
        .collect::<Vec<i32>>();
    let last = bytes.iter().rposition(|&b| b >= 0).map_or(0, |i| i + 1);
    Ok(BodySetOutput {
        index: input.index,
        bytes: bytes[..last].to_vec(),
    })
}

#[derive(Deserialize, JsonSchema)]
pub struct BodyPickInput {
    pub session: String,
    pub id: u64,
    pub from: [f32; 3],
    pub way: Option<[f32; 3]>,
    pub most: Option<f32>,
}

#[derive(Serialize, JsonSchema)]
pub struct BodyPickOutput {
    pub part: Option<PickedPart>,
}

#[derive(Serialize, JsonSchema)]
pub struct PickedPart {
    pub place: String,
    /// 0 the body's own, 1 worn under, 2 worn over.
    pub layer: u32,
    /// The byte the body has there (`body_set` `parts`) and its variant's name (0: surface).
    pub byte: u8,
    pub variant: String,
    pub distance: f32,
    pub point: [f32; 3],
    pub normal: [f32; 3],
}

fn body_pick(agent: &mut Agent, input: BodyPickInput) -> Result<BodyPickOutput, Errors> {
    // Held parts and the body table live in a session.
    let target = WorldTarget {
        session: Some(input.session),
        ..WorldTarget::default()
    };
    with_world(agent, &target, |_, sim, _| {
        let world = &mut sim.world;
        let e = entity_of(world, input.id)?;
        let v = |p: [f32; 3]| engine_core::spatial::Vec3::new(p[0], p[1], p[2]);
        let (from, most) = (v(input.from), input.most.unwrap_or(10.0));
        let found = match input.way {
            Some(way) => engine_anim::body_pick::body_part_at(world, e, from, v(way), most),
            None => engine_anim::body_pick::body_part_near(world, e, from, most),
        };
        let found =
            found.map_err(|m| Errors::from(Diagnostic::error(codes::BAD_INPUT, m).entity(input.id)))?;
        let a = |v: engine_core::spatial::Vec3| [v.x, v.y, v.z];
        Ok(BodyPickOutput {
            part: found.map(|p| PickedPart {
                point: a(p.point),
                normal: a(p.normal),
                place: p.place,
                layer: p.layer,
                byte: p.byte,
                variant: p.variant,
                distance: p.distance,
            }),
        })
    })
}

/// The entity with scene id `id`.
fn entity_of(world: &mut bevy_ecs::world::World, id: u64) -> Result<bevy_ecs::entity::Entity, Errors> {
    let mut q = world.query::<(bevy_ecs::entity::Entity, &engine_core::scene::SceneId)>();
    let found = q.iter(world).find(|(_, s)| s.0 == id).map(|(e, _)| e);
    found.ok_or_else(|| {
        Errors::from(Diagnostic::error(codes::NO_ENTITY, format!("no entity {id}")).entity(id))
    })
}

#[derive(Deserialize, JsonSchema)]
pub struct BodyEaseInput {
    pub session: String,
    pub id: u64,
    #[serde(default)]
    pub parts: Vec<HeldPart>,
}

#[derive(Deserialize, JsonSchema)]
pub struct HeldPart {
    pub place: String,
    /// 1 worn under, 2 worn over.
    #[serde(default)]
    pub layer: u32,
    /// Metres out of the body.
    #[serde(default)]
    pub lift: f32,
    /// Metres from there in the world.
    #[serde(default)]
    pub shift: [f32; 3],
    /// Its edges shine, 0 to 1.
    #[serde(default)]
    pub mark: f32,
}

#[derive(Serialize, JsonSchema)]
pub struct BodyEaseOutput {
    pub held: usize,
}

fn body_ease(agent: &mut Agent, input: BodyEaseInput) -> Result<BodyEaseOutput, Errors> {
    crate::edit::load_pending(agent, &input.session)?;
    let s = crate::session::get_mut(agent, &input.session)?;
    let e = entity_of(&mut s.sim.world, input.id)?;
    let bad = |m: String| Errors::from(Diagnostic::error(codes::BAD_INPUT, m).entity(input.id));
    if s.sim
        .world
        .get::<engine_core::spatial::BodyCharacter>(e)
        .is_none()
    {
        return Err(bad("it has no BodyCharacter".into()));
    }
    let held = input.parts.len();
    let parts = input.parts.into_iter().map(|p| engine_core::spatial::EasedPart {
        place: p.place,
        layer: p.layer,
        lift: p.lift,
        shift: engine_core::spatial::Vec3::new(p.shift[0], p.shift[1], p.shift[2]),
        mark: p.mark,
    });
    s.sim
        .world
        .get_resource_or_insert_with(engine_core::spatial::EasedParts::default)
        .set(input.id, parts.collect())
        .map_err(bad)?;
    s.log("edit", format!("body parts held off {}", input.id));
    Ok(BodyEaseOutput { held })
}

#[derive(Deserialize, JsonSchema)]
pub struct BakePartsInput {
    /// The crowd bake whose skeleton every mesh is skinned to (relative to the project root).
    pub bake: String,
    /// The body surface: one skinned mesh node per place, named by the place.
    pub surface: String,
    /// The part folder: one folder per place, one glTF file per variant.
    pub parts: String,
    pub out: Option<String>,
    /// Farthest a part's open edge may be from its place's edge, in metres.
    pub tolerance: Option<f32>,
    /// Distance from the join over which a part's skin weights blend into its own.
    pub band: Option<f32>,
    /// Place groups: a group's name and its two or four smaller places. Parts for the whole
    /// group go in a folder named as the group.
    #[serde(default)]
    pub groups: BTreeMap<String, Vec<String>>,
    /// Worn parts named `under/place/thing` or `over/place/thing` (files in the part folder's
    /// `@under` and `@over` folders) that hide the surface of their place under them.
    #[serde(default)]
    pub covers: Vec<String>,
    /// Least distance a worn part sits outside the surface, in metres (default 0.0005).
    pub clearance: Option<f32>,
    /// A part at least this long (metres, default 0.1) draws at mid; a smaller one leaves its
    /// place's surface to stand for it there.
    pub large: Option<f32>,
    /// Atlas side in texels holding every part's material (power of two to 4096, default
    /// 1024; 0: none).
    pub atlas: Option<u32>,
}

#[derive(Serialize, JsonSchema)]
pub struct BakedPlace {
    pub place: String,
    /// Variants in name order: a body's variant byte 1 is the first.
    pub variants: Vec<String>,
    /// The largest gap the weld closed on this place, in metres.
    pub gap: f32,
    /// A group's smaller places.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub group_of: Vec<String>,
    /// Places further out on the chain: a body cut here writes 255 at each.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub past: Vec<String>,
    /// Worn things on the under and over layers, in name order (byte 1 is the first).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub under: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub over: Vec<String>,
}

#[derive(Serialize, JsonSchema)]
pub struct BakePartsOutput {
    pub file: String,
    pub bytes: usize,
    pub places: Vec<BakedPlace>,
    /// The atlas side (0: none) and how each material slot draws, in draw order.
    pub atlas: u32,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub slots: Vec<String>,
}

/// Where a mesh's vertices came from: per run of vertices, its material's atlas cell.
type Pieces = Vec<(usize, std::ops::Range<usize>)>;

/// Adds `m`'s pieces to `into`, whose mesh `m` was just appended to at vertex `at`.
fn shift_pieces(into: &mut Pieces, m: &Pieces, at: usize) {
    into.extend(m.iter().map(|(c, r)| (*c, r.start + at..r.end + at)));
}

/// How a slot draws, in words, for the bake's answer.
fn slot_words(s: &engine_assets::part_look::Slot) -> String {
    let mut w = vec![match s.alpha {
        engine_assets::AlphaMode::Opaque => "opaque".to_string(),
        engine_assets::AlphaMode::Mask { cutoff } => format!("cut out below {cutoff}"),
        engine_assets::AlphaMode::Blend => "see-through".to_string(),
    }];
    if s.double_sided {
        w.push("both faces".into());
    }
    if s.unlit {
        w.push("unlit".into());
    }
    if s.glow > 0.0 {
        w.push("glowing".into());
    }
    w.join(", ")
}

/// Most parts one library folder may hold (bounded reads).
const MAX_PART_FILES: usize = 4096;

fn bake_parts(agent: &mut Agent, input: BakePartsInput) -> Result<BakePartsOutput, Errors> {
    let err = |m: String| {
        Errors::from(Diagnostic::error(anim_codes::PARTS, m).fix("a part is skinned to the bake's skeleton and its open edge lies on its place's edge on the surface"))
    };
    let root = agent.resolve(".")?;
    agent.resolve(&input.bake)?;
    let bake = engine_assets::crowd::load_crowd_bake(&input.bake, &root).map_err(err)?;
    let model_path = Path::new(parent_of(&input.bake)).join(&bake.model);
    let model_path = model_path.to_string_lossy().replace('\\', "/");
    let model = engine_assets::load_model(&model_path, &root).map_err(|m| rig_error(&model_path, m))?;
    // The bake's slot of each joint, by node name: parts and surface are separate files, so
    // their joints meet the bake's by name.
    let mut slots: std::collections::BTreeMap<String, u16> = std::collections::BTreeMap::new();
    for (k, skin) in model.rig.skins.iter().enumerate() {
        let first = bake.skin_first.get(k).copied().unwrap_or(0);
        for (j, &n) in skin.joints.iter().enumerate() {
            if let Some(node) = model.rig.nodes.get(n) {
                slots
                    .entry(node.name.clone())
                    .or_insert((first + j as u32) as u16);
            }
        }
    }
    // Every part's material, one atlas cell each (decision 0849); a RefCell because the
    // reading closures below share it.
    let look = std::cell::RefCell::new(engine_assets::part_look::LookBuilder::default());
    let atlas_side = input.atlas.unwrap_or(engine_assets::part_look::DEFAULT_ATLAS);
    // One file's skinned meshes, joints moved to the bake's slots; per node name, with the
    // atlas cell of each run of vertices.
    type Read = Vec<(String, engine_assets::MeshData, Pieces)>;
    let skinned = |file: &str| -> Result<Read, Errors> {
        agent.resolve(file)?;
        let data = engine_assets::load_model(file, &root).map_err(|m| rig_error(file, m))?;
        let mut out: Read = Vec::new();
        for part in &data.parts {
            let Some(skin) = part.skin.and_then(|k| data.rig.skins.get(k)) else {
                continue;
            };
            let name = part
                .node
                .and_then(|n| data.rig.nodes.get(n))
                .map(|n| n.name.clone())
                .unwrap_or_default();
            let mut mesh = part.mesh.clone(); // joints are rewritten to the bake's slots
            for js in &mut mesh.joints {
                for j in js.iter_mut() {
                    let joint = skin
                        .joints
                        .get(*j as usize)
                        .and_then(|&n| data.rig.nodes.get(n))
                        .map(|n| n.name.as_str())
                        .unwrap_or("");
                    *j = *slots.get(joint).ok_or_else(|| {
                        err(format!("`{file}`: joint `{joint}` is not in the bake's skeleton"))
                    })?;
                }
            }
            let cell = if atlas_side > 0 {
                look.borrow_mut().add(file, &data, part.material)
            } else {
                0
            };
            let piece = vec![(cell, 0..mesh.positions.len())];
            match out.iter_mut().find(|(n, _, _)| *n == name) {
                Some((_, m, pieces)) => {
                    let at = m.positions.len();
                    append(m, &mesh);
                    shift_pieces(pieces, &piece, at);
                }
                None => out.push((name, mesh, piece)),
            }
        }
        if out.is_empty() {
            return Err(err(format!("`{file}` has no skinned mesh")));
        }
        Ok(out)
    };
    // Each slot's parent slot, for the places' chains.
    let mut parents: Vec<Option<u16>> = vec![None; bake.joints as usize];
    for (k, skin) in model.rig.skins.iter().enumerate() {
        let first = bake.skin_first.get(k).copied().unwrap_or(0);
        for (j, &n) in skin.joints.iter().enumerate() {
            let parent = model
                .rig
                .nodes
                .get(n)
                .and_then(|node| node.parent)
                .and_then(|p| model.rig.nodes.get(p))
                .and_then(|p| slots.get(&p.name).copied());
            if let Some(e) = parents.get_mut((first + j as u32) as usize) {
                *e = parent;
            }
        }
    }
    let surface = skinned(&input.surface)?;
    let mut parts: Read = Vec::new();
    let folder = agent.resolve(&input.parts)?;
    let dirs = |at: &Path, shown: &str| -> Result<Vec<String>, Errors> {
        let mut v: Vec<String> = std::fs::read_dir(at)
            .map_err(|e| err(format!("`{shown}`: {e}")))?
            .filter_map(|e| e.ok())
            .filter(|e| e.path().is_dir())
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .collect();
        v.sort();
        Ok(v)
    };
    let root_shown = input.parts.trim_end_matches('/');
    // Every glTF file of one place folder, as (`place/name`, mesh, pieces), in name order.
    let read_place = |at: &Path, shown: &str, place: &str, count: &mut usize| {
        let mut files: Vec<String> = std::fs::read_dir(at)
            .map_err(|e| err(format!("`{shown}`: {e}")))?
            .filter_map(|e| e.ok())
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .filter(|n| n.ends_with(".glb") || n.ends_with(".gltf"))
            .collect();
        files.sort();
        let mut out = Vec::with_capacity(files.len());
        for f in files {
            *count += 1;
            if *count > MAX_PART_FILES {
                return Err(err(format!("more than {MAX_PART_FILES} parts")));
            }
            let mut mesh = engine_assets::MeshData::default();
            let mut pieces = Pieces::new();
            for (_, m, p) in skinned(&format!("{shown}/{f}"))? {
                let at = mesh.positions.len();
                append(&mut mesh, &m);
                shift_pieces(&mut pieces, &p, at);
            }
            let name = f.rsplit_once('.').map_or(f.as_str(), |(a, _)| a);
            out.push((format!("{place}/{name}"), mesh, pieces));
        }
        Ok::<_, Errors>(out)
    };
    let mut count = 0;
    let mut worn = Vec::new();
    for place in dirs(&folder, root_shown)? {
        let layer = engine_assets::parts::LAYERS
            .iter()
            .position(|l| place.strip_prefix('@') == Some(l));
        if let Some(layer) = layer {
            let shown = format!("{root_shown}/{place}");
            for p in dirs(&folder.join(&place), &shown)? {
                let at = folder.join(&place).join(&p);
                for (name, mesh, pieces) in read_place(&at, &format!("{shown}/{p}"), &p, &mut count)? {
                    let key = format!("{}/{name}", engine_assets::parts::LAYERS[layer]);
                    worn.push((layer, name, mesh, input.covers.contains(&key), pieces));
                }
            }
        } else if place.starts_with('@') {
            return Err(err(format!(
                "`{root_shown}/{place}`: a worn folder is `@under` or `@over`"
            )));
        } else {
            let shown = format!("{root_shown}/{place}");
            parts.extend(read_place(&folder.join(&place), &shown, &place, &mut count)?);
        }
    }
    for c in &input.covers {
        let found = worn
            .iter()
            .any(|(l, n, _, _, _)| format!("{}/{n}", engine_assets::parts::LAYERS[*l]) == *c);
        if !found {
            return Err(err(format!("`covers` names `{c}`, which is no worn part")));
        }
    }
    let d = engine_assets::parts::WeldSettings::default();
    let settings = engine_assets::parts::WeldSettings {
        tolerance: input.tolerance.unwrap_or(d.tolerance),
        band: input.band.unwrap_or(d.band),
        clearance: input.clearance.unwrap_or(d.clearance),
        large: input.large.unwrap_or(d.large),
    };
    let out = input
        .out
        .clone()
        .unwrap_or_else(|| format!("{}.parts", input.parts.trim_end_matches('/')));
    let out_path = agent.resolve(&out)?;
    // The atlas, then every mesh's coordinates moved into its cells; the slot of each mesh by
    // its name (a surface piece by its place, a part `place/variant`, a worn part
    // `layer/place/thing`).
    let mut slot_of: BTreeMap<String, u8> = BTreeMap::new();
    let mut atlas = None;
    let (mut surface, mut parts, mut worn) = (surface, parts, worn);
    if atlas_side > 0 {
        let builder = look.into_inner();
        let (finished, cells) = builder.finish(atlas_side).map_err(err)?;
        let mut place = |key: String, mesh: &mut engine_assets::MeshData, pieces: &Pieces| {
            let mut slot = None;
            for (c, r) in pieces {
                let Some(cell) = cells.get(*c) else {
                    continue;
                };
                if let Some(uvs) = mesh.uvs.get_mut(r.clone()) {
                    cell.map(uvs, builder.transform(*c), builder.textured(*c))
                        .map_err(|m| err(format!("`{key}`: {m}")))?;
                }
                match slot {
                    Some(s) if s != cell.slot => {
                        return Err(err(format!(
                            "`{key}` mixes materials that draw different ways; one part draws one way"
                        )));
                    }
                    _ => slot = Some(cell.slot),
                }
            }
            slot_of.insert(key, slot.unwrap_or(0));
            Ok::<_, Errors>(())
        };
        for (name, mesh, pieces) in surface.iter_mut().chain(parts.iter_mut()) {
            place(name.clone(), mesh, pieces)?;
        }
        for (layer, name, mesh, _, pieces) in &mut worn {
            place(
                format!("{}/{name}", engine_assets::parts::LAYERS[*layer]),
                mesh,
                pieces,
            )?;
        }
        atlas = Some(finished);
    }
    // The meshes alone go to the library; the pieces were only for the atlas.
    let surface = surface.into_iter().map(|(n, m, _)| (n, m)).collect();
    let parts = parts.into_iter().map(|(n, m, _)| (n, m)).collect();
    let worn = worn.into_iter().map(|(l, n, m, c, _)| (l, n, m, c)).collect();
    let lib = engine_assets::parts::PartLibrary::build(
        &relative_to(parent_of(&out), &input.bake),
        engine_assets::parts::Sources {
            surface,
            parts,
            worn,
            groups: input.groups.into_iter().collect(),
            parents,
        },
        settings,
    )
    .map_err(err)?;
    let mut lib = lib;
    if let Some(mut look) = atlas {
        // Per mesh in the library's order, its slot by name (a cap or group has none: 0).
        for p in &lib.places {
            look.mesh_slots.push(slot_of.get(&p.name).copied().unwrap_or(0));
            for v in &p.variants {
                look.mesh_slots.push(
                    slot_of
                        .get(&format!("{}/{}", p.name, v.name))
                        .copied()
                        .unwrap_or(0),
                );
            }
            for (l, list) in p.worn.iter().enumerate() {
                for v in list {
                    let key = format!("{}/{}/{}", engine_assets::parts::LAYERS[l], p.name, v.name);
                    look.mesh_slots.push(slot_of.get(&key).copied().unwrap_or(0));
                }
            }
        }
        lib.look = Some(look);
    }
    let bytes = lib.to_bytes();
    crate::write_atomic(&out_path, &out, &bytes)?;
    Ok(BakePartsOutput {
        file: out,
        bytes: bytes.len(),
        places: lib
            .places
            .iter()
            .map(|p| {
                let names = |ids: &[u32]| {
                    ids.iter()
                        .filter_map(|&i| lib.places.get(i as usize))
                        .map(|q| q.name.clone())
                        .collect()
                };
                let list =
                    |l: &[engine_assets::parts::PartVariant]| l.iter().map(|v| v.name.clone()).collect();
                BakedPlace {
                    place: p.name.clone(),
                    variants: list(&p.variants),
                    gap: p.variants.iter().map(|v| v.gap).fold(0.0, f32::max),
                    group_of: names(&p.children),
                    past: names(&p.past),
                    under: list(&p.worn[0]),
                    over: list(&p.worn[1]),
                }
            })
            .collect(),
        atlas: lib.look.as_ref().map_or(0, |l| l.color.width),
        slots: lib
            .look
            .as_ref()
            .map(|l| l.slots.iter().map(slot_words).collect())
            .unwrap_or_default(),
    })
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_bake_names_its_model_from_its_own_folder() {
        assert_eq!(super::relative_to("assets", "assets/knight.glb"), "knight.glb");
        assert_eq!(super::relative_to("", "assets/knight.glb"), "assets/knight.glb");
        assert_eq!(
            super::relative_to("bakes/crowd", "assets/knight.glb"),
            "../../assets/knight.glb"
        );
        assert_eq!(super::parent_of("assets/knight.crowd"), "assets");
        assert_eq!(super::parent_of("knight.crowd"), "");
    }
}
