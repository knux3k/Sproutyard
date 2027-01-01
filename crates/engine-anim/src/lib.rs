//! Sproutyard skeletal animation.
//!
//! An `Animator` component plays clips from the entity's glTF `Model`. Each tick (in
//! [`Stage::Effects`], after logic and physics) the module advances every layer by the fixed
//! step, moves layer weights toward their targets (cross-fades), samples and blends the clips,
//! and writes a [`Pose`] (one model-space matrix per glTF node). The renderer skins meshes
//! with that pose on the GPU.
//!
//! Determinism: layer times and weights live in the `Animator` component, so they are saved,
//! hashed and restored with the scene. The pose is recomputed from them with plain
//! arithmetic (no `sin`/`cos`/`slerp`), on one thread, in scene-id order. Model files are
//! read only in [`Module::init`], never during a tick.
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
#![deny(clippy::clone_on_ref_ptr)]

pub mod blend;
pub mod body;
pub mod body_pick;
pub mod crowd;
mod crowd_legs;
pub mod events;
pub mod gait;
pub mod graph;
pub mod hand_pose;
pub mod humanoid;
pub mod ik;
pub mod ragdoll;
pub mod ragdoll_plan;
pub mod react;
pub mod retarget;
pub mod root_motion;
pub mod sample;
pub mod spring;

pub use blend::{AnimOverlay, AnimOverlays, BlendPoint, BlendSpace, BlendSpaces};
pub use crowd_legs::measure as body_legs;
pub use events::{AnimEvent, AnimEvents, ClipMarks};
pub use gait::{
    AnimGait, AnimGaitLegs, AnimGaitRelease, AnimGaitState, GaitFoot, GaitKind, GaitLeg, GaitLegLength,
    GaitPairRelease,
};
pub use graph::{AnimGraph, AnimGraphLayer, AnimGraphState, AnimParam, AnimParams, Graphs};
pub use hand_pose::{HandFinger, HandGrip, HandPose, HandPoseState};
pub use ik::{AnimIk, IkChain, IkKind};
pub use ragdoll::{Ragdoll, RagdollHeld, RagdollPart, RagdollState};
pub use react::{AnimReact, AnimReactState, ReactFlinch, ReactKind, ReactLayer};
pub use root_motion::{RootMotion, RootMotionMode};
pub use spring::{SpringBones, SpringBonesState, SpringChain};

use bevy_ecs::prelude::*;
use bevy_reflect::Reflect;
use engine_assets::rig::{Rig, load_rig};
use engine_core::builtin::{DEFAULT_DT, FixedStep, SimClock};
use engine_core::module::{EventLog, Module, SceneDir};
use engine_core::scene::SceneId;
use engine_core::spatial::{Model, Pose};
use engine_core::{Diagnostic, Errors, Registry, Result};
use serde_json::json;
use std::collections::BTreeMap;
use std::sync::Arc;

pub mod codes {
    /// The model file of an animated entity cannot be read.
    pub const ASSET: &str = "anim.asset";
    /// A layer names a clip the model does not have.
    pub const UNKNOWN_CLIP: &str = "anim.unknown_clip";
    /// The entity has an `Animator` but no `Model`.
    pub const NO_MODEL: &str = "anim.no_model";
    /// An `AnimIk` chain names a bone the model lacks, has the wrong number of bones for
    /// its kind, bones that are not parent and child, or a value out of range.
    pub const IK_CHAIN: &str = "anim.ik_chain";
    /// `RootMotion` names a bone the model lacks.
    pub const ROOT_BONE: &str = "anim.root_bone";
    /// A `HandPose` names a clip the model lacks, a finger whose bones are missing or not
    /// parent and child, or a value out of range.
    pub const HAND_POSE: &str = "anim.hand_pose";
    /// An `AnimReact` layer names a bone the model lacks, lacks its parameter, time or axis.
    pub const REACT: &str = "anim.react";
    /// A `Ragdoll` names a bone the model lacks, twice, or not below an earlier part, or has
    /// a blend out of range.
    pub const RAGDOLL: &str = "anim.ragdoll";
    /// A `SpringBones` chain names a bone the model lacks, bones that are not parent and
    /// child, a last bone without a tip, or a value out of range.
    pub const SPRING_BONES: &str = "anim.spring_bones";
    /// An `AnimGait` names a bone the model lacks, a leg without upper, lower and end bones
    /// below one another, no legs or too many, or a value out of range.
    pub const GAIT: &str = "anim.gait";
    /// A `BodyCharacter` names no crowd with a body bake of its model, a channel the bake lacks or
    /// a stance out of range.
    pub const BODY: &str = "anim.body";
}

/// One clip playing on an `Animator`.
#[derive(Reflect, Debug, Clone, PartialEq)]
pub struct AnimLayer {
    /// Clip name in the model file; `#0`, `#1`, ... pick unnamed clips by position.
    pub clip: String,
    /// Seconds into the clip.
    pub time: f32,
    /// Playback rate: 1 is normal speed, 0 holds, negative plays backwards.
    pub speed: f32,
    /// Wraps around at the end; otherwise holds the last frame (and logs `anim_finished`).
    pub looping: bool,
    /// Blend weight now (0..1). Layer poses are averaged by weight.
    pub weight: f32,
    /// Weight this layer moves toward. A layer whose weight and target are both 0 is removed.
    pub target_weight: f32,
    /// Seconds a full 0 to 1 weight change takes (0 = immediate).
    pub fade: f32,
}

/// Plays skeletal animation clips of the entity's `Model` (a glTF file with animations),
/// blended by layer weight. Change it through the `anim_play`, `anim_blend` and `anim_stop`
/// operations or by editing the layers directly. An empty list shows the rest pose.
#[derive(Component, Reflect, Debug, Clone, Default, PartialEq)]
pub struct Animator {
    pub layers: Vec<AnimLayer>,
}

impl Animator {
    /// Plays `clip` from the start, fading every other layer out over `fade` seconds. If
    /// `clip` is already playing it keeps its time and fades back to full weight. `clip` may
    /// name a blend space of the entity's `BlendSpaces`.
    pub fn play(&mut self, clip: &str, fade: f32, speed: f32, looping: bool) {
        play_layers(&mut self.layers, clip, fade, speed, looping);
    }

    /// Sets the target weight of `clip` (adding it, from time 0, if missing) without
    /// touching other layers: for mixing, e.g. 70 % walk and 30 % run.
    pub fn blend(&mut self, clip: &str, weight: f32, fade: f32, speed: f32, looping: bool) {
        blend_layers(&mut self.layers, clip, weight, fade, speed, looping);
    }

    /// Fades out `clip` (or every layer when `None`) over `fade` seconds.
    pub fn stop(&mut self, clip: Option<&str>, fade: f32) {
        stop_layers(&mut self.layers, clip, fade);
    }
}

impl AnimOverlay {
    /// [`Animator::play`] on this overlay's own layers.
    pub fn play(&mut self, clip: &str, fade: f32, speed: f32, looping: bool) {
        play_layers(&mut self.layers, clip, fade, speed, looping);
    }

    /// [`Animator::stop`] on this overlay's own layers.
    pub fn stop(&mut self, clip: Option<&str>, fade: f32) {
        stop_layers(&mut self.layers, clip, fade);
    }
}

/// See [`Animator::play`].
pub fn play_layers(layers: &mut Vec<AnimLayer>, clip: &str, fade: f32, speed: f32, looping: bool) {
    let fade = fade.max(0.0);
    for l in layers.iter_mut() {
        l.target_weight = 0.0;
        l.fade = fade;
    }
    match layers.iter_mut().find(|l| l.clip == clip) {
        Some(l) => {
            l.target_weight = 1.0;
            l.speed = speed;
            l.looping = looping;
        }
        None => {
            let weight = if fade > 0.0 && !layers.is_empty() {
                0.0
            } else {
                1.0
            };
            layers.push(AnimLayer {
                clip: clip.to_string(),
                time: 0.0,
                speed,
                looping,
                weight,
                target_weight: 1.0,
                fade,
            })
        }
    }
    if fade == 0.0 {
        for l in layers.iter_mut() {
            l.weight = l.target_weight;
        }
        layers.retain(|l| l.weight > 0.0);
    }
}

/// See [`Animator::blend`].
pub fn blend_layers(
    layers: &mut Vec<AnimLayer>,
    clip: &str,
    weight: f32,
    fade: f32,
    speed: f32,
    looping: bool,
) {
    let weight = weight.max(0.0);
    match layers.iter_mut().find(|l| l.clip == clip) {
        Some(l) => {
            l.target_weight = weight;
            l.fade = fade.max(0.0);
            l.speed = speed;
            l.looping = looping;
            if fade <= 0.0 {
                l.weight = weight;
            }
        }
        None => layers.push(AnimLayer {
            clip: clip.to_string(),
            time: 0.0,
            speed,
            looping,
            weight: if fade > 0.0 { 0.0 } else { weight },
            target_weight: weight,
            fade: fade.max(0.0),
        }),
    }
    layers.retain(|l| l.weight > 0.0 || l.target_weight > 0.0);
}

/// See [`Animator::stop`].
pub fn stop_layers(layers: &mut Vec<AnimLayer>, clip: Option<&str>, fade: f32) {
    for l in layers.iter_mut() {
        if clip.is_none_or(|c| c == l.clip) {
            l.target_weight = 0.0;
            l.fade = fade.max(0.0);
            if fade <= 0.0 {
                l.weight = 0.0;
            }
        }
    }
    layers.retain(|l| l.weight > 0.0 || l.target_weight > 0.0);
}

/// Rigs loaded in [`Module::init`], keyed by model asset string. Runtime state, not scene
/// data: rebuilt from files whenever a scene is loaded, reloaded or restored.
#[derive(Resource, Default)]
pub struct Rigs(pub BTreeMap<String, Arc<Rig>>);

pub struct AnimModule;

impl Module for AnimModule {
    fn name(&self) -> &'static str {
        "anim"
    }

    fn register(&self, r: &mut Registry) {
        r.register_component::<Animator>();
        r.register_component::<BlendSpaces>();
        r.register_component::<AnimOverlays>();
        r.register_component::<AnimGraph>();
        r.register_component::<AnimParams>();
        r.register_component::<AnimGraphState>();
        r.register_component::<AnimIk>();
        r.register_component::<AnimGait>();
        r.register_component::<AnimGaitState>();
        r.register_component::<HandPose>();
        r.register_component::<HandPoseState>();
        r.register_component::<HandGrip>();
        r.register_component::<AnimReact>();
        r.register_component::<AnimReactState>();
        r.register_component::<Ragdoll>();
        r.register_component::<RagdollState>();
        r.register_component::<SpringBones>();
        r.register_component::<SpringBonesState>();
        r.register_component::<RootMotion>();
        r.register_component::<AnimEvents>();
        r.register_component::<engine_core::spatial::CrowdDraw>();
        r.register_component::<engine_core::spatial::CrowdFarMesh>();
        r.register_component::<engine_core::spatial::CrowdGait>();
        r.register_component::<engine_core::spatial::CrowdLooks>();
        r.register_component::<engine_core::spatial::CrowdParts>();
        r.register_component::<engine_core::spatial::CrowdMidParts>();
        r.register_component::<engine_core::spatial::BodyCharacter>();
        r.register_component::<AnimGaitRelease>();
        r.register_component::<AnimGaitLegs>();
    }

    fn add_systems(&self, schedule: &mut Schedule) {
        // The graph sets the Animator's layers, then the same tick samples them.
        schedule.add_systems(
            (graph::step, animate, crowd_legs::update)
                .chain()
                .in_set(engine_core::sets::EffectsSet::Anim),
        );
        // A paused tick poses `WhilePaused` entities only (decision 0357).
        schedule.add_systems(
            (graph::step, animate)
                .chain()
                .in_set(engine_core::sets::LiveEffectsSet::Anim),
        );
    }

    fn init(&self, world: &mut World) -> Result<()> {
        let dir = world
            .get_resource::<SceneDir>()
            .map(|d| d.0.clone())
            .unwrap_or_default();
        let mut errors = Vec::new();
        let mut rigs: BTreeMap<String, Arc<Rig>> = BTreeMap::new();
        // Every glTF model of the scene, animated now or not: scripts and operations may add
        // an `Animator` later, and files are never read during a tick. Files that fail to
        // load are reported here only for animated entities (the renderer reports the rest).
        let mut q = world.query::<&Model>();
        let assets: std::collections::BTreeSet<String> = q
            .iter(world)
            .filter(|m| !m.asset.starts_with("primitive:"))
            .map(|m| m.asset.clone())
            .collect();
        for asset in assets {
            if let Ok(rig) = load_rig(&asset, &dir) {
                rigs.insert(asset, Arc::new(rig));
            }
        }
        let mut graphs = BTreeMap::new();
        graph::load_for(world, None, &mut graphs, &rigs, &dir, &mut errors);
        body::load(world, &dir, None, &mut rigs);
        for (id, entity) in animated(world) {
            check(world, id, entity, &mut rigs, &dir, &mut errors);
        }
        let mut marks = BTreeMap::new();
        load_marks(&rigs, &mut marks, &dir, None, &mut errors);
        if !errors.is_empty() {
            return Err(Errors(errors));
        }
        world.insert_resource(Rigs(rigs));
        world.insert_resource(Graphs(graphs));
        world.insert_resource(ClipMarks(marks));
        crowd_legs::load(world, &dir, None);
        // Pose straight away, so a loaded or restored scene renders posed before its first tick.
        write_poses(world, None);
        Ok(())
    }

    /// A live edit (decision 0351): a new glTF `Model` gets its rig read now, as at load, and
    /// a touched animated entity gets the checks of load. Poses are written again, as after
    /// a reload.
    fn edited(&self, world: &mut World, ids: &[u64]) -> Result<()> {
        let mut q = world.query::<(Entity, &SceneId, Option<&Model>, Has<Animator>)>();
        let touched: Vec<(u64, Entity, Option<String>, bool)> = q
            .iter(world)
            .filter(|(_, id, _, _)| ids.contains(&id.0))
            .map(|(e, id, m, a)| (id.0, e, m.map(|m| m.asset.clone()), a))
            .collect();
        let Some(mut rigs) = world.remove_resource::<Rigs>().map(|r| r.0) else {
            return Ok(());
        };
        let dir = world
            .get_resource::<SceneDir>()
            .map(|d| d.0.clone())
            .unwrap_or_default();
        crowd_legs::load(world, &dir, None);
        let mut errors = Vec::new();
        let mut any_animated = false;
        body::load(world, &dir, None, &mut rigs);
        for (id, entity, asset, animated) in touched {
            if let Some(asset) = asset.filter(|a| !a.starts_with("primitive:") && !rigs.contains_key(a))
                && let Ok(rig) = load_rig(&asset, &dir)
            {
                rigs.insert(asset, Arc::new(rig));
            }
            if animated {
                any_animated = true;
                check(world, id, entity, &mut rigs, &dir, &mut errors);
            }
        }
        // A graph file is read once per run of the world: a touched entity naming a new file
        // gets it read now, as at load (decision 0451).
        let mut graphs = world.remove_resource::<Graphs>().map(|g| g.0).unwrap_or_default();
        graph::load_for(world, Some(ids), &mut graphs, &rigs, &dir, &mut errors);
        world.insert_resource(Graphs(graphs));
        // Events files of models read just now (decision 0454).
        let mut marks = world
            .remove_resource::<ClipMarks>()
            .map(|m| m.0)
            .unwrap_or_default();
        load_marks(&rigs, &mut marks, &dir, None, &mut errors);
        world.insert_resource(ClipMarks(marks));
        world.insert_resource(Rigs(rigs));
        if !errors.is_empty() {
            return Err(Errors(errors));
        }
        if any_animated {
            write_poses(world, None);
        }
        Ok(())
    }

    /// Rigs (skeleton and clips) of changed model files are read again (decision 0540). A
    /// file that fails keeps its old rig. Poses follow at the next tick.
    fn reload_assets(&self, world: &mut World, changed: &engine_core::reload::AssetChanges) -> Result<()> {
        let dir = world
            .get_resource::<SceneDir>()
            .map(|d| d.0.clone())
            .unwrap_or_default();
        crowd_legs::load(world, &dir, Some(changed));
        let Some(mut rigs) = world.remove_resource::<Rigs>() else {
            return Ok(());
        };
        let mut errors = Vec::new();
        for (asset, rig) in rigs.0.iter_mut() {
            if !changed.reloads_model(asset) {
                continue;
            }
            match load_rig(asset, &dir) {
                Ok(new) => *rig = Arc::new(new),
                Err(msg) => errors.push(
                    Diagnostic::error(codes::ASSET, msg)
                        .file(asset)
                        .fix("fix the file; the old skeleton and clips stay in use"),
                ),
            }
        }
        body::load(world, &dir, Some(changed), &mut rigs.0);
        // Events files that changed, or whose model changed, are read again; one that fails
        // keeps its old marks.
        let mut marks = world
            .remove_resource::<ClipMarks>()
            .map(|m| m.0)
            .unwrap_or_default();
        load_marks(&rigs.0, &mut marks, &dir, Some(changed), &mut errors);
        world.insert_resource(ClipMarks(marks));
        world.insert_resource(rigs);
        // Changed graph files are read again; one that fails keeps its old graph.
        if let Some(mut graphs) = world.remove_resource::<Graphs>() {
            for (file, g) in graphs.0.iter_mut() {
                if !changed.touches(file) {
                    continue;
                }
                match graph::load(file, &dir) {
                    Ok(new) => *g = Arc::new(new),
                    Err(e) => errors.extend(e),
                }
            }
            world.insert_resource(graphs);
        }
        if errors.is_empty() {
            Ok(())
        } else {
            Err(Errors(errors))
        }
    }
}

/// The fix text listing a model's clips.
pub fn clip_names_fix(rig: &Rig) -> String {
    let names: Vec<&str> = rig.clips.iter().map(|c| c.name.as_str()).collect();
    if names.is_empty() {
        "this model has no animation clips".to_string()
    } else {
        format!("clips in this model: {}", names.join(", "))
    }
}

/// Reads the events file beside each model of `rigs` (decision 0454). With `changed`, only
/// files that changed (or whose model did) are read again, and one that fails keeps its old
/// marks; without, models not yet in `marks` are looked at.
fn load_marks(
    rigs: &BTreeMap<String, Arc<Rig>>,
    marks: &mut BTreeMap<String, Arc<events::Marks>>,
    dir: &std::path::Path,
    changed: Option<&engine_core::reload::AssetChanges>,
    errors: &mut Vec<Diagnostic>,
) {
    for (asset, rig) in rigs {
        let again = match changed {
            Some(c) => c.touches(&events::sidecar(asset)) || c.reloads_model(asset),
            None => !marks.contains_key(asset),
        };
        if !again {
            continue;
        }
        match events::load_for_model(asset, dir, rig) {
            Ok(Some(m)) => {
                marks.insert(asset.clone(), Arc::new(m));
            }
            // A file that was removed takes its marks with it.
            Ok(None) => {
                marks.remove(asset);
            }
            Err(e) => errors.extend(e),
        }
    }
}

/// The checks load makes on an animated entity: it has a glTF `Model` whose rig loads (read
/// now when `rigs` lacks it), and every clip its layers name is in that rig.
fn check(
    world: &World,
    id: u64,
    entity: Entity,
    rigs: &mut BTreeMap<String, Arc<Rig>>,
    dir: &std::path::Path,
    errors: &mut Vec<Diagnostic>,
) {
    let Some(model) = world.get::<Model>(entity) else {
        errors.push(
            Diagnostic::error(
                codes::NO_MODEL,
                format!("entity {id} has an Animator but no Model"),
            )
            .entity(id)
            .component("Animator")
            .fix("add a Model whose asset is a glTF file with animations"),
        );
        return;
    };
    let asset = model.asset.clone();
    if !rigs.contains_key(&asset) {
        match load_rig(&asset, dir) {
            Ok(rig) => {
                rigs.insert(asset.clone(), Arc::new(rig));
            }
            Err(msg) => {
                errors.push(
                    Diagnostic::error(codes::ASSET, msg)
                        .entity(id)
                        .component("Model")
                        .fix("check the path (relative to the scene file)"),
                );
                return;
            }
        }
    }
    let rig = &rigs[&asset];
    let spaces = world.get::<BlendSpaces>(entity);
    let mut layers: Vec<(&'static str, String, &AnimLayer)> = Vec::new();
    if let Some(animator) = world.get::<Animator>(entity) {
        for (i, l) in animator.layers.iter().enumerate() {
            layers.push(("Animator", format!("layers/{i}/clip"), l));
        }
    }
    if let Some(o) = world.get::<AnimOverlays>(entity) {
        for (k, ov) in o.overlays.iter().enumerate() {
            for (i, l) in ov.layers.iter().enumerate() {
                layers.push(("AnimOverlays", format!("overlays/{k}/layers/{i}/clip"), l));
            }
        }
    }
    if let Some(ik) = world.get::<AnimIk>(entity) {
        for (k, chain) in ik.chains.iter().enumerate() {
            if let Some((msg, field)) = ik::chain_problem(rig, chain) {
                errors.push(
                    Diagnostic::error(codes::IK_CHAIN, format!("`{asset}`: {msg}"))
                        .entity(id)
                        .component("AnimIk")
                        .field(format!("chains/{k}/{field}"))
                        .fix("anim_clips lists the model's bones; Reach and Foot take upper, lower and end"),
                );
            }
        }
        if !ik.hips.is_empty() && rig.node(&ik.hips).is_none() {
            errors.push(
                Diagnostic::error(codes::IK_CHAIN, format!("`{asset}` has no bone `{}`", ik.hips))
                    .entity(id)
                    .component("AnimIk")
                    .field("hips")
                    .fix("name a bone from anim_clips, or leave it empty"),
            );
        }
    }
    if let Some(gait) = world.get::<AnimGait>(entity)
        && let Some((msg, field)) = gait::problem(rig, gait)
    {
        errors.push(
            Diagnostic::error(codes::GAIT, format!("`{asset}`: {msg}"))
                .entity(id)
                .component("AnimGait")
                .field(field)
                .fix("anim_clips lists the model's bones; a leg lists upper, lower and end, the back pair has the highest number"),
        );
    }
    if let Some(b) = world.get::<engine_core::spatial::BodyCharacter>(entity)
        && let Some((msg, field)) = body::problem(world, b, &asset)
    {
        errors.push(
            Diagnostic::error(codes::BODY, msg)
                .entity(id)
                .component("BodyCharacter")
                .field(field)
                .fix("`crowd` names the entity with the CrowdDraw, whose bake is of this Model and was made with `channels`"),
        );
    }
    if let Some(hp) = world.get::<HandPose>(entity)
        && let Some((msg, field)) = hand_pose::problem(rig, hp)
    {
        errors.push(
            Diagnostic::error(codes::HAND_POSE, format!("`{asset}`: {msg}"))
                .entity(id)
                .component("HandPose")
                .field(field)
                .fix("anim_clips lists the model's clips and bones; a finger lists its bones knuckle first, tip last"),
        );
    }
    if let Some(react) = world.get::<AnimReact>(entity) {
        for (k, layer) in react.layers.iter().enumerate() {
            if let Some((msg, field)) = react::layer_problem(rig, layer) {
                errors.push(
                    Diagnostic::error(codes::REACT, format!("`{asset}`: layer {k}: {msg}"))
                        .entity(id)
                        .component("AnimReact")
                        .field(format!("layers/{k}/{field}"))
                        .fix("anim_clips lists the model's bones; Flinch and Breathe need time above 0, Look and Breathe an axis"),
                );
            }
        }
    }
    if let Some(rd) = world.get::<Ragdoll>(entity)
        && let Some((msg, field)) = ragdoll::problem(rig, rd)
    {
        errors.push(
            Diagnostic::error(codes::RAGDOLL, format!("`{asset}`: {msg}"))
                .entity(id)
                .component("Ragdoll")
                .field(field)
                .fix("ragdoll_build makes a ragdoll's parts; anim_clips lists the model's bones"),
        );
    }
    if let Some(sb) = world.get::<SpringBones>(entity)
        && let Some((msg, field)) = spring::problem(rig, sb)
    {
        errors.push(
            Diagnostic::error(codes::SPRING_BONES, format!("`{asset}`: {msg}"))
                .entity(id)
                .component("SpringBones")
                .field(field)
                .fix("anim_clips lists the model's bones; a chain lists them root first, each the child of the one before"),
        );
    }
    if let Some(rm) = world.get::<RootMotion>(entity)
        && rig.node(&rm.bone).is_none()
    {
        errors.push(
            Diagnostic::error(codes::ROOT_BONE, format!("`{asset}` has no bone `{}`", rm.bone))
                .entity(id)
                .component("RootMotion")
                .field("bone")
                .fix("anim_clips lists the model's bones; root motion usually takes the hips"),
        );
    }
    for (component, field, layer) in layers {
        if let Some(missing) = blend::missing_clip(rig, spaces, &layer.clip) {
            errors.push(
                Diagnostic::error(codes::UNKNOWN_CLIP, format!("`{asset}` has no clip `{missing}`"))
                    .entity(id)
                    .component(component)
                    .field(field)
                    .fix(clip_names_fix(rig)),
            );
        }
    }
}

/// Entities with an `Animator`, sorted by scene id.
fn animated(world: &mut World) -> Vec<(u64, Entity)> {
    // Skip building the query (it allocates) in the many scenes without one.
    if !engine_core::present::any::<Animator>(world) {
        return Vec::new();
    }
    let mut q = world.query_filtered::<(Entity, &SceneId), With<Animator>>();
    let mut v: Vec<(u64, Entity)> = q.iter(world).map(|(e, id)| (id.0, e)).collect();
    v.sort_by_key(|(id, _)| *id);
    v
}

/// Advances one layer by `dt`. Returns true when a non-looping clip reaches its end now.
#[cfg(test)]
fn advance(layer: &mut AnimLayer, duration: f32, dt: f32) -> bool {
    let finished = advance_time(layer, duration, dt);
    step_weight(&mut layer.weight, layer.target_weight, layer.fade, dt);
    finished
}

/// Moves a layer's time by `dt * speed`, wrapping or holding at `duration`. Returns true when
/// a non-looping layer reaches its end now.
fn advance_time(layer: &mut AnimLayer, duration: f32, dt: f32) -> bool {
    let before = layer.time;
    layer.time += dt * layer.speed;
    let mut finished = false;
    if duration > 0.0 {
        if layer.looping {
            if layer.time >= duration || layer.time < 0.0 {
                layer.time = layer.time.rem_euclid(duration);
            }
        } else if layer.time >= duration {
            layer.time = duration;
            finished = before < duration;
        } else if layer.time <= 0.0 {
            layer.time = 0.0;
            finished = before > 0.0 && layer.speed < 0.0;
        }
    } else {
        layer.time = 0.0;
    }
    finished
}

/// Moves `weight` toward `target` at `1 / fade` per second (immediately when `fade` is 0).
fn step_weight(weight: &mut f32, target: f32, fade: f32, dt: f32) {
    if *weight == target {
        return;
    }
    if fade <= 0.0 {
        *weight = target;
        return;
    }
    let step = dt / fade;
    *weight = if *weight < target {
        (*weight + step).min(target)
    } else {
        (*weight - step).max(target)
    };
    // Land exactly on the target instead of one rounding error short of it.
    if (*weight - target).abs() < 1e-5 {
        *weight = target;
    }
}

/// Advances `layers` (clips or blend spaces) by `dt`; finished clip names go to `finished`.
/// `moved` gets how each remaining layer's time moved, in layer order (for clip events and
/// root motion).
fn advance_layers(
    rig: &Rig,
    spaces: Option<&BlendSpaces>,
    layers: &mut Vec<AnimLayer>,
    dt: f32,
    finished: &mut Vec<String>,
    moved: &mut Vec<events::Moved>,
) {
    moved.clear();
    for layer in layers.iter_mut() {
        let (duration, rate) =
            blend::resolve(rig, spaces, &layer.clip).map_or((0.0, 1.0), |s| blend::timing(&s));
        // A timeline writes how long the clip has played, which may be many lengths: left
        // unfolded, every step would count them all as wraps of this one. The layer's own time
        // stays as written: folding it first would round it differently.
        let before = if layer.looping && duration > 0.0 {
            layer.time.rem_euclid(duration)
        } else {
            layer.time
        };
        if advance_time(layer, duration, dt * rate) {
            finished.push(layer.clip.clone());
        }
        moved.push(events::Moved {
            before,
            delta: if duration > 0.0 {
                dt * rate * layer.speed
            } else {
                0.0
            },
        });
        step_weight(&mut layer.weight, layer.target_weight, layer.fade, dt);
    }
    // Drop faded-out layers and their entries together.
    let mut keep = layers.iter().map(|l| l.weight > 0.0 || l.target_weight > 0.0);
    moved.retain(|_| keep.next().unwrap_or(false));
    layers.retain(|l| l.weight > 0.0 || l.target_weight > 0.0);
}

/// The animation step: advance layers, then pose every animated entity.
fn animate(world: &mut World) {
    let dt = world.get_resource::<FixedStep>().map_or(DEFAULT_DT, |s| s.dt);
    write_poses(world, Some(dt));
}

/// Poses every animated entity; with `dt`, advances its layers first.
fn write_poses(world: &mut World, dt: Option<f32>) {
    // The rigs are lent out of the world for the step (nothing in it reads `Rigs`), instead of
    // copying the map, which cost one allocation per loaded model every tick.
    world.try_resource_scope(|world, rigs: Mut<Rigs>| write_poses_with(world, &rigs.0, dt));
}

/// [`write_poses`] with the rigs taken out of the world.
fn write_poses_with(world: &mut World, rigs: &BTreeMap<String, Arc<Rig>>, dt: Option<f32>) {
    let tick = world.get_resource::<SimClock>().map_or(0, |c| c.tick);
    let mut finished: Vec<(u64, String)> = Vec::new();
    let mut fired_log: Vec<(u64, serde_json::Value)> = Vec::new();
    let mut targets = ik::Targets::default();
    // Scratch reused across entities: how each layer moved this step.
    let mut moved: Vec<events::Moved> = Vec::new();
    let mut overlay_moved: Vec<Vec<events::Moved>> = Vec::new();
    let live = engine_core::time::LiveOnly::of(world);
    let crowds = body::Crowds::of(world);
    // Scene id to entity, made once when the first ragdoll needs it.
    let mut scene_ids: Option<BTreeMap<u64, Entity>> = None;
    for (id, entity) in animated(world) {
        // An off entity's clips hold where they are (decision 0342); load still poses it.
        if dt.is_some() && engine_core::active::is_off(world, entity) {
            continue;
        }
        // In a paused tick only `WhilePaused` entities move on (decision 0357).
        if dt.is_some() && live.skips(world, entity) {
            continue;
        }
        let Some((asset, rig)) = world
            .get::<Model>(entity)
            .and_then(|m| rigs.get_key_value(&m.asset))
            .map(|(k, r)| (k.as_str(), Arc::clone(r)))
        else {
            continue;
        };
        let Some(mut animator) = world.get::<Animator>(entity).cloned() else {
            continue;
        };
        let mut spaces = world.get::<BlendSpaces>(entity).cloned();
        let mut overlays = world.get::<AnimOverlays>(entity).cloned();
        moved.clear();
        overlay_moved.clear();
        if let Some(dt) = dt {
            if let Some(s) = spaces.as_mut() {
                s.advance(dt);
            }
            let mut done = Vec::new();
            advance_layers(
                &rig,
                spaces.as_ref(),
                &mut animator.layers,
                dt,
                &mut done,
                &mut moved,
            );
            if let Some(o) = overlays.as_mut() {
                for ov in &mut o.overlays {
                    step_weight(&mut ov.weight, ov.target_weight, ov.fade, dt);
                    let mut m = Vec::new();
                    advance_layers(&rig, spaces.as_ref(), &mut ov.layers, dt, &mut done, &mut m);
                    overlay_moved.push(m);
                }
            }
            finished.extend(done.into_iter().map(|c| (id, c)));
            if world.get::<Animator>(entity) != Some(&animator) {
                world.entity_mut(entity).insert(animator.clone());
            }
            if let Some(s) = &spaces
                && world.get::<BlendSpaces>(entity) != Some(s)
            {
                world.entity_mut(entity).insert(s.clone());
            }
            if let Some(o) = &overlays
                && world.get::<AnimOverlays>(entity) != Some(o)
            {
                world.entity_mut(entity).insert(o.clone());
            }
        }
        // What this step covered of each base clip (clip events and root motion read it).
        let mut steps: Vec<events::ClipStep> = Vec::new();
        for (layer, m) in animator.layers.iter().zip(&moved) {
            events::clip_steps(&rig, spaces.as_ref(), layer, *m, &mut steps);
        }
        // A body of a crowd up close (decision 0839).
        let shaped = world
            .get::<engine_core::spatial::BodyCharacter>(entity)
            .and_then(|b| crowds.shape(b, asset));
        let mut base = blend::expand(&rig, spaces.as_ref(), &animator.layers, false);
        if let Some(s) = &shaped {
            s.by_stance(&rig, &mut base);
        }
        let mut local = sample::blend(&rig, &base);
        // Root motion on the base pose, before overlays and IK (decision 0455).
        let root = world.get::<RootMotion>(entity).and_then(|rm| {
            let node = rig.node(&rm.bone)?;
            let total: f32 = base.iter().map(|b| b.2.max(0.0)).sum();
            Some((rm.mode, root_motion::take(&rig, node, &steps, total, &mut local)))
        });
        // Clip events of base and overlay layers, in layer order (decision 0454).
        // A reference count of this model's marks, so the world stays free to change.
        let model_marks = world
            .get_resource::<ClipMarks>()
            .and_then(|m| m.0.get(asset))
            .map(Arc::clone);
        if let Some(model_marks) = model_marks {
            if let Some(o) = &overlays {
                for (ov, m) in o.overlays.iter().zip(&overlay_moved) {
                    if ov.weight <= 0.0 {
                        continue;
                    }
                    for (layer, mv) in ov.layers.iter().zip(m) {
                        let mut s = Vec::new();
                        events::clip_steps(&rig, spaces.as_ref(), layer, *mv, &mut s);
                        // Overlay strength scales the clip's weight in the pose.
                        steps.extend(s.into_iter().map(|mut c| {
                            c.weight *= ov.weight;
                            c
                        }));
                    }
                }
            }
            let mut fired: Vec<AnimEvent> = Vec::new();
            let mut hit = Vec::new();
            for step in &steps {
                let Some(list) = model_marks.clips.get(&step.clip.name) else {
                    continue;
                };
                hit.clear();
                events::passed(list, step, &mut hit);
                for mark in &hit {
                    if fired.len() >= events::MAX_PER_TICK {
                        break;
                    }
                    fired.push(AnimEvent {
                        name: mark.name.clone(),
                        clip: step.clip.name.clone(),
                        time: mark.time,
                        weight: step.weight,
                    });
                }
            }
            let had = world
                .get::<AnimEvents>(entity)
                .is_some_and(|e| !e.events.is_empty());
            if dt.is_some() && (had || !fired.is_empty()) {
                fired_log.extend(fired.iter().map(|e| {
                    (
                        id,
                        json!({ "name": e.name, "clip": e.clip, "time": e.time, "weight": e.weight }),
                    )
                }));
                world
                    .entity_mut(entity)
                    .insert(AnimEvents { tick, events: fired });
            }
        }
        if let Some(o) = &overlays {
            for ov in &o.overlays {
                if ov.weight <= 0.0 {
                    continue;
                }
                let clips = blend::expand(&rig, spaces.as_ref(), &ov.layers, false);
                let reference = ov
                    .additive
                    .then(|| blend::expand(&rig, spaces.as_ref(), &ov.layers, true));
                blend::apply_overlay(
                    &rig,
                    &mut local,
                    &clips,
                    reference.as_deref(),
                    &ov.mask,
                    ov.weight,
                );
            }
        }
        if let Some(s) = &shaped {
            s.apply(&rig, &mut local);
        }
        // Reacting layers on the blended pose, before IK so a reach still lands (decision 0467).
        if let Some(react) = world.get::<AnimReact>(entity).cloned() {
            react_step(world, entity, &rig, &react, &mut local, tick, dt);
        }
        // Stepping on the blended pose, before IK so a look or a reach still lands (decision 0836).
        // Borrowed, not copied: the step reads the world and writes only `local`.
        let stepped = world.get::<AnimGait>(entity).map(|gait| {
            let before = world.get::<AnimGaitState>(entity);
            let manner = gait::Manner {
                stance: shaped.as_ref().map(|s| s.stance),
                release: world.get::<AnimGaitRelease>(entity),
                legs: world.get::<AnimGaitLegs>(entity),
            };
            let state = gait::apply(
                world,
                entity,
                &rig,
                gait,
                before,
                &mut local,
                dt.unwrap_or(0.0),
                manner,
            );
            // Posing at load keeps a restored stride as it was.
            let write = (dt.is_some() || before.is_none()) && before != Some(&state);
            (state, write)
        });
        if let Some((state, true)) = stepped {
            world.entity_mut(entity).insert(state);
        }
        // Inverse kinematics on the blended pose (decision 0456).
        let mut nodes = match world.get::<AnimIk>(entity) {
            Some(chains) if !chains.chains.is_empty() => {
                ik::solve(world, entity, &rig, chains, &mut local, &mut targets)
            }
            _ => Vec::new(),
        };
        // Fingers last, on the arm IK placed, so they close round what the hand holds.
        if let Some(hp) = world.get::<HandPose>(entity) {
            let state = hand_pose::apply(world, entity, &rig, hp, &mut local, &mut targets, dt);
            if world.get::<HandPoseState>(entity) != Some(&state) {
                world.entity_mut(entity).insert(state);
            }
            nodes.clear();
        }
        // Ragdoll and springy bones last, on the finished pose (decisions 0461, 0462). The
        // components are copied out because the steps write to the world while reading them.
        let ragdoll = world.get::<Ragdoll>(entity).cloned();
        let springs = world.get::<SpringBones>(entity).cloned();
        if ragdoll.is_some() || springs.is_some() {
            let mut g = ik::Globals::new(&rig, &local);
            if let Some(rd) = &ragdoll {
                let ids = scene_ids.get_or_insert_with(|| ragdoll::scene_entities(world));
                ragdoll::apply(world, entity, &rig, rd, &mut g, &mut local, dt, ids);
            }
            if let Some(sb) = &springs {
                spring::apply(world, entity, &rig, sb, &mut g, &mut local, dt);
            }
            nodes = g.into_nodes();
        }
        if nodes.is_empty() {
            nodes = local.model_space(&rig);
        }
        let pose = Pose {
            nodes,
            morph_weights: local.morph_weights,
        };
        world.entity_mut(entity).insert(pose);
        if let (Some(dt), Some((mode, travel))) = (dt, root) {
            root_motion::apply(world, entity, mode, travel, dt);
        }
    }
    if let Some(mut log) = world.get_resource_mut::<EventLog>() {
        for (id, clip) in finished {
            log.push(tick, "anim_finished", Some(id), None, json!({ "clip": clip }));
        }
        for (id, detail) in fired_log {
            log.push(tick, "anim_event", Some(id), None, detail);
        }
    }
}

/// One tick of an entity's reacting layers: flinches whose parameter is set start (and the
/// parameter goes back to 0), the layers bend `local`, ended flinches are dropped. Without
/// `dt` (posing at load) nothing starts or ends.
fn react_step(
    world: &mut World,
    entity: Entity,
    rig: &Rig,
    react: &AnimReact,
    local: &mut sample::LocalPose,
    tick: u64,
    dt: Option<f32>,
) {
    let step = world.get_resource::<FixedStep>().map_or(DEFAULT_DT, |s| s.dt);
    if dt.is_some() {
        let (started, reset) = react::start_flinches(world, entity, rig, react, local, tick);
        if let Some(s) = started {
            world.entity_mut(entity).insert(s);
        }
        if !reset.is_empty()
            && let Some(mut p) = world.get_mut::<AnimParams>(entity)
        {
            for v in p.values.iter_mut().filter(|v| reset.contains(&v.name)) {
                v.value = 0.0;
            }
        }
    }
    react::apply(world, entity, rig, react, local, tick, step);
    if dt.is_some()
        && let Some(s) = world.get::<AnimReactState>(entity)
        && let Some(next) = react::ended(react, s, tick, step)
    {
        world.entity_mut(entity).insert(next);
    }
}

/// Model-space matrix (column-major) of the node called `node` in `entity`'s current pose,
/// or of the rest pose if the entity is not animated.
pub fn node_matrix(world: &World, entity: Entity, node: &str) -> Option<[f32; 16]> {
    let model = world.get::<Model>(entity)?;
    let rig = Arc::clone(world.get_resource::<Rigs>()?.0.get(&model.asset)?);
    let i = rig.node(node)?;
    match world.get::<Pose>(entity) {
        Some(p) => p.nodes.get(i).copied(),
        None => rig.rest_pose().get(i).copied(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn layer(clip: &str, weight: f32) -> AnimLayer {
        AnimLayer {
            clip: clip.into(),
            time: 0.0,
            speed: 1.0,
            looping: true,
            weight,
            target_weight: weight,
            fade: 0.0,
        }
    }

    #[test]
    fn play_cross_fades_and_removes_faded_layers() {
        let mut a = Animator {
            layers: vec![layer("walk", 1.0)],
        };
        a.play("wave", 0.5, 1.0, true);
        assert_eq!(a.layers.len(), 2);
        assert_eq!((a.layers[0].target_weight, a.layers[1].weight), (0.0, 0.0));
        for _ in 0..30 {
            for l in &mut a.layers {
                advance(l, 1.0, 1.0 / 60.0);
            }
        }
        assert_eq!(a.layers[0].weight, 0.0);
        assert_eq!(a.layers[1].weight, 1.0);
        a.stop(Some("walk"), 0.0);
        assert_eq!(a.layers.len(), 1);
        a.play("idle", 0.0, 1.0, false);
        assert_eq!(
            a.layers,
            vec![layer("idle", 1.0)]
                .into_iter()
                .map(|mut l| {
                    l.looping = false;
                    l
                })
                .collect::<Vec<_>>()
        );
    }

    #[test]
    fn looping_wraps_and_one_shot_finishes_once() {
        let mut l = layer("x", 1.0);
        l.time = 0.99;
        assert!(!advance(&mut l, 1.0, 0.02));
        assert!((l.time - 0.01).abs() < 1e-6);
        l.looping = false;
        l.time = 0.99;
        assert!(advance(&mut l, 1.0, 0.02));
        assert_eq!(l.time, 1.0);
        assert!(!advance(&mut l, 1.0, 0.02));
    }

    /// A timeline sets a clip's time to how long it has played (decision 0463).
    #[test]
    fn a_looping_clip_far_into_its_play_wraps_once_per_length() {
        let rig = Rig {
            clips: vec![engine_assets::rig::Clip {
                name: "walk".into(),
                duration: 1.0,
                channels: Vec::new(),
            }],
            ..Default::default()
        };
        let (dt, mut wraps) = (1.0 / 60.0, 0);
        for tick in 0..600 {
            let mut layers = vec![layer("walk", 1.0)];
            layers[0].time = tick as f32 * dt;
            let (mut finished, mut moved, mut steps) = (Vec::new(), Vec::new(), Vec::new());
            advance_layers(&rig, None, &mut layers, dt, &mut finished, &mut moved);
            events::clip_steps(&rig, None, &layers[0], moved[0], &mut steps);
            wraps += steps[0].wraps;
        }
        assert!((9..=10).contains(&wraps), "{wraps} wraps in 10 s of a 1 s clip");
    }
}
