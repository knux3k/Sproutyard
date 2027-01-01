//! Sproutyard physics: Rapier 3D and 2D behind scene components, stepped once per fixed
//! tick in [`Stage::Physics`]. Built with Rapier's `enhanced-determinism` feature.
//!
//! Turn physics on with the `PhysicsSettings` resource. Bodies are built from `RigidBody` +
//! `Collider` + `Transform` when the scene loads; afterwards physics writes `Transform`,
//! `Velocity`, `AngularVelocity` and `CharacterState` back every tick, so the state hash
//! covers every body. Rapier's internal caches are saved in snapshots so a restored session
//! continues exactly.
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
#![deny(clippy::clone_on_ref_ptr)]

mod backend;
pub mod components;
mod debug;
mod dims;
pub mod game;
pub mod groups;
pub mod observe;
pub mod planet;
mod shapes;
mod steady_mass;
pub mod structure;
pub mod structure_plan;
pub mod vehicle;
pub mod wind;

use bevy_ecs::prelude::*;
use components::*;
use engine_core::actions::ActionState;
use engine_core::active::Off;
use engine_core::builtin::{DEFAULT_DT, FixedStep, SimClock, Velocity};
use engine_core::module::{EventLog, Module, PhysicsPlane, RayCaster, SceneDir};
pub use engine_core::module::{RayFilter, RayHit};
use engine_core::scene::SceneId;
use engine_core::{Diagnostic, Errors, Registry, Result, SavedState};
pub use game::{
    BodyState, Contact, GameBody, Hit, QueryOptions, Target, add_bodies, add_body, body_contacts, body_keys,
    body_state, overlap, push_body, raycast_all, raycast_first, remove_body, set_body_gravity_scale,
    set_body_one_way, set_body_pose, set_body_velocity, shape_cast,
};
pub use planet::{GravityWell, GravityZone, PlanetCharacter, PlanetState, SphereFluid};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::sync::Arc;
pub use structure::{
    Structure, StructureLimits, StructurePiece, StructureRequest, StructureRequests, StructureState,
};
pub use vehicle::{Vehicle, VehicleInput, VehicleState, VehicleWheel, VehicleWheelPose, WheelState};
pub use wind::WindZone;

pub mod codes {
    pub const MISSING: &str = "physics.missing_collider";
    pub const POSITION: &str = "physics.position_conflict";
    pub const CHILD: &str = "physics.child_body";
    pub const SHAPE: &str = "physics.shape";
    pub const SNAPSHOT: &str = "physics.snapshot";
    pub const NOT_FINITE: &str = "physics.not_finite";
}

/// The physics world of the scene (3D or 2D). Not a scene component: rebuilt from
/// components on load and carried in snapshots.
///
/// The state is behind a counted pointer so that a save can hold on to it while the game goes
/// on (decision 1006): a clone is one more reference, and its bytes are made on the save's
/// thread. Whatever changes the state goes through [`Arc::make_mut`], which changes it in
/// place while this is the only reference and copies it first while a save still reads it.
#[derive(Resource, Serialize, Deserialize, Clone)]
pub enum Physics {
    D3(Arc<dims::d3::State>),
    D2(Arc<dims::d2::State>),
}

pub struct PhysicsModule;

/// The physics step as a system set, inside `Stage::Physics`. Game systems that set body
/// velocities or poses this tick (a carried object) run `.before(PhysicsStep)`; ones that
/// read the results (copying game bodies back into game data) run `.after(PhysicsStep)`.
#[derive(bevy_ecs::schedule::SystemSet, Debug, Clone, PartialEq, Eq, Hash)]
pub struct PhysicsStep;

/// What physics remembers about bodies beside the simulation state. Not saved: rebuilt on
/// load, and on restore (with `adopt` set).
#[derive(Resource, Default)]
pub(crate) struct BodyTracking {
    /// Spawned entities whose body could not be built (reported once as a `physics_error`
    /// event).
    pub failed: std::collections::BTreeSet<u64>,
    /// Bodies whose collider is built from a game mesh: the mesh version it was built at.
    pub meshes: BTreeMap<u64, u64>,
    /// Restored from a snapshot: take the game meshes' current versions as built.
    pub adopt: bool,
    /// The `Joint` each built joint was built from (a changed component rebuilds it).
    pub joints: BTreeMap<u64, Joint>,
    /// Restored from a snapshot: take the saved joints as built.
    pub adopt_joints: bool,
    /// Characters: the `Collider` shape their body was built with or last changed to
    /// (decision 0358). A character missing here takes its component as built: after every
    /// step the component holds the body's shape, so that is true after a restore too.
    pub shapes: BTreeMap<u64, ColliderShape>,
}

/// The event of a character whose `Collider` asked for a shape that would overlap the
/// world (decision 0358): the body keeps its shape and the component is set back to it.
/// `entity` is the character, `other` the lowest scene id in the way (none for a game body).
pub const SHAPE_REFUSED: &str = "character_shape_refused";

/// Forces and impulses to apply this step, read from components in scene id order.
#[derive(Default, Clone)]
pub struct Pushes {
    pub forces: Vec<(u64, [f32; 3], [f32; 3])>,
    /// See `BodyForces::steady`.
    pub steady: Vec<(u64, [f32; 3], [f32; 3])>,
    pub impulses: Vec<(u64, [f32; 3], [f32; 3])>,
}

fn v3(v: engine_core::spatial::Vec3) -> [f32; 3] {
    [v.x, v.y, v.z]
}

/// The queries a physics tick reads every tick, kept between ticks in the system's `Local`:
/// building a query walks every archetype of the world, which cost more than the reads
/// themselves in a scene of few bodies. The schedule is rebuilt whenever the sim swaps its
/// world (load, restore, rewind), so these always belong to the world they read.
pub(crate) struct TickQueries {
    ids: QueryState<(Entity, &'static SceneId), Without<Off>>,
    joints: QueryState<(&'static SceneId, &'static Joint)>,
    forces: QueryState<(&'static SceneId, &'static ExternalForce)>,
    impulses: QueryState<(&'static SceneId, &'static mut ExternalImpulse)>,
}

impl FromWorld for TickQueries {
    fn from_world(world: &mut World) -> Self {
        Self {
            ids: world.query_filtered(),
            joints: world.query(),
            forces: world.query(),
            impulses: world.query(),
        }
    }
}

impl TickQueries {
    /// Scene id to entity of every entity that is not switched off.
    pub(crate) fn scene_ids(&mut self, world: &World) -> BTreeMap<u64, Entity> {
        self.ids.iter(world).map(|(e, id)| (id.0, e)).collect()
    }
}

/// Joints, forces and impulses of the scene, each in scene id order. Impulses are set back
/// to zero here: they apply once.
pub(crate) fn gather(world: &mut World, q: &mut TickQueries) -> (Vec<(u64, Joint)>, Pushes) {
    let mut joints: Vec<(u64, Joint)> = q.joints.iter(world).map(|(id, j)| (id.0, *j)).collect();
    joints.sort_by_key(|(id, _)| *id);
    let mut p = Pushes {
        forces: q
            .forces
            .iter(world)
            .map(|(id, f)| (id.0, v3(f.force), v3(f.torque)))
            .collect(),
        steady: Vec::new(),
        impulses: Vec::new(),
    };
    // Forces other modules worked out this tick (fluids; decision 0483), after the
    // components' and in the order the modules wrote them: the sort below is stable.
    if let Some(mut extra) = world.get_resource_mut::<engine_core::bodies::BodyForces>() {
        p.forces.append(&mut extra.forces);
        p.steady.append(&mut extra.steady);
        p.impulses.append(&mut extra.impulses);
    }
    p.forces.sort_by_key(|(id, ..)| *id);
    p.steady.sort_by_key(|(id, ..)| *id);
    for (id, mut i) in q.impulses.iter_mut(world) {
        if *i != ExternalImpulse::default() {
            p.impulses.push((id.0, v3(i.linear), v3(i.angular)));
            *i = ExternalImpulse::default();
        }
    }
    p.impulses.sort_by_key(|(id, ..)| *id);
    (joints, p)
}

/// What the scene's physics world holds and steps with now, with the `top` costliest bodies
/// (decision 0478). `None` without physics or in a world of cell groups (each group has its
/// own world; this reads the single one).
pub fn observe(world: &World, top: usize) -> Option<(observe::PhysicsStats, observe::Applied)> {
    match world.get_resource::<Physics>()? {
        Physics::D3(s) => Some((dims::d3::stats(s, top), dims::d3::applied(s))),
        Physics::D2(s) => Some((dims::d2::stats(s, top), dims::d2::applied(s))),
    }
}

/// The dynamic bodies of a 3D scene for `engine_core::bodies` readers (2D has no up for a
/// fluid's surface to be along, so it lists none).
fn probe_bodies(world: &World, out: &mut Vec<engine_core::bodies::BodyProbe>) {
    if let Some(Physics::D3(s)) = world.get_resource::<Physics>() {
        let g = world
            .get_resource::<PhysicsSettings>()
            .map_or([0.0, -9.81, 0.0], |s| [s.gravity.x, s.gravity.y, s.gravity.z]);
        dims::d3::probe(s, g, out);
    }
}

/// The entities physics sees: every scene entity that is not off (decision 0342). An entity
/// that goes off leaves this map, so `sync` removes its body like a despawned one's, and puts
/// it back when the entity comes on again.
pub(crate) fn scene_ids(world: &mut World) -> BTreeMap<u64, Entity> {
    let mut q = world.query_filtered::<(Entity, &SceneId), Without<Off>>();
    q.iter(world).map(|(e, id)| (id.0, e)).collect()
}

/// Entities whose body is about to be removed because they went off: their `Velocity` and
/// `AngularVelocity` are set to zero first, so the body comes back at rest (decision 0342).
fn rest_switched_off(world: &mut World, built: impl Iterator<Item = u64>, ids: &BTreeMap<u64, Entity>) {
    let off: Vec<u64> = built.filter(|id| !ids.contains_key(id)).collect();
    if off.is_empty() {
        return;
    }
    let mut q = world.query_filtered::<(Entity, &SceneId), With<Off>>();
    let gone: Vec<Entity> = q
        .iter(world)
        .filter(|(_, id)| off.binary_search(&id.0).is_ok())
        .map(|(e, _)| e)
        .collect();
    for e in gone {
        if let Some(mut v) = world.get_mut::<Velocity>(e) {
            *v = Velocity::default();
        }
        if let Some(mut w) = world.get_mut::<AngularVelocity>(e) {
            *w = AngularVelocity::default();
        }
    }
}

impl Module for PhysicsModule {
    fn name(&self) -> &'static str {
        "physics"
    }

    fn register(&self, r: &mut Registry) {
        r.register_resource::<PhysicsSettings>();
        r.register_resource::<PhysicsTuning>();
        r.set_check("PhysicsTuning", components::check_tuning);
        r.register_component::<RigidBody>();
        r.register_component::<Collider>();
        r.set_check("Collider", components::check_collider);
        r.register_component::<ColliderOffset>();
        r.register_component::<AngularVelocity>();
        r.register_component::<CharacterController>();
        r.register_component::<CharacterOptions>();
        r.register_component::<CharacterGround>();
        r.register_component::<CharacterState>();
        r.register_component::<CharacterInput>();
        r.register_component::<CharacterPlaced>();
        r.register_component::<CollisionLayers>();
        r.register_component::<ContinuousCollision>();
        r.register_component::<OneWay>();
        r.register_component::<OneWayDrop>();
        r.register_component::<ExternalForce>();
        r.register_component::<ExternalImpulse>();
        r.register_component::<Joint>();
        r.register_component::<engine_core::spatial::KinematicHold>();
        r.register_component::<planet::GravityWell>();
        r.register_component::<planet::SphereFluid>();
        r.register_component::<planet::GravityZone>();
        r.register_component::<planet::PlanetCharacter>();
        r.register_component::<planet::PlanetState>();
        r.register_component::<vehicle::Vehicle>();
        r.set_check("Vehicle", vehicle::check_vehicle);
        r.register_component::<vehicle::VehicleInput>();
        r.register_component::<vehicle::VehicleState>();
        r.register_component::<vehicle::VehicleWheelPose>();
        r.set_check("VehicleWheelPose", vehicle::check_wheel_pose);
        r.register_component::<wind::WindZone>();
        r.set_check("WindZone", wind::check_wind_zone);
        r.register_component::<structure::Structure>();
        r.set_check("Structure", structure::check_structure);
        r.register_component::<structure::StructureState>();
        r.register_component::<structure::StructurePiece>();
        r.register_resource::<structure::StructureLimits>();
        r.register_resource::<structure::StructureRequests>();
        r.set_check("StructureRequests", structure::check_requests);
        // Numbers the solver takes as they are: one that is not finite stops the body.
        for name in [
            "PhysicsSettings",
            "Velocity",
            "AngularVelocity",
            "ExternalForce",
            "ExternalImpulse",
            "Joint",
            "GravityWell",
        ] {
            r.set_check(name, components::check_finite);
        }
    }

    fn add_systems(&self, schedule: &mut Schedule) {
        schedule.add_systems(
            physics_tick
                .in_set(engine_core::sets::PhysicsSet::Step)
                .in_set(PhysicsStep),
        );
        // A paused tick: bodies that live hands moved are put where they are (decision 0357).
        schedule.add_systems(place_moved.in_set(engine_core::time::LivePass::Bodies));
        // Wind and blasts become forces and impulses for this tick's step (decision 0479).
        schedule.add_systems(wind::wind_tick.in_set(engine_core::sets::LogicSet::Physics));
        // Stages, breaks and freed pieces, before the step that moves them (decision 0626).
        schedule.add_systems(
            structure::structure_tick
                .in_set(engine_core::sets::LogicSet::Physics)
                .before(wind::wind_tick),
        );
    }

    fn init(&self, world: &mut World) -> Result<()> {
        debug::install(world);
        world.remove_resource::<BodyTracking>();
        // Groups of a world with cell positions start again from the components.
        world.remove_resource::<groups::PhysicsGroups>();
        world.insert_resource(RayCaster(raycast));
        world.insert_resource(engine_core::frame::CellRayCaster(groups::raycast));
        world.insert_resource(engine_core::module::OverlapQuery(game::script_overlap));
        world.insert_resource(engine_core::module::ShapeCastQuery(game::script_shape_cast));
        world.insert_resource(engine_core::module::RayAllQuery(game::script_ray_all));
        world.insert_resource(engine_core::module::RayFirstQuery(game::script_ray_first));
        world.insert_resource(engine_core::bodies::BodyAccess { probe: probe_bodies });
        // There from the start, so a game's system can take it as a plain `ResMut`.
        world.init_resource::<engine_core::bodies::BodyForces>();
        let Some(settings) = world.get_resource::<PhysicsSettings>().copied() else {
            world.remove_resource::<Physics>();
            world.remove_resource::<PhysicsPlane>();
            // Structures still stand and draw without physics; nothing breaks loose.
            structure::load(world);
            structure::stand(world);
            return Ok(());
        };
        world.insert_resource(PhysicsPlane {
            two_d: settings.mode == PhysicsMode::Dim2,
        });
        let dir = world
            .get_resource::<SceneDir>()
            .map(|d| d.0.clone())
            .unwrap_or_default();
        // Structure files first: freed pieces' colliders read the game meshes they store.
        structure::load(world);
        let ids = scene_ids(world);
        let mut track = BodyTracking::default();
        let physics = match settings.mode {
            PhysicsMode::Dim3 => Physics::D3(Arc::new(dims::d3::build(world, &ids, &dir, &mut track)?)),
            PhysicsMode::Dim2 => Physics::D2(Arc::new(dims::d2::build(world, &ids, &dir, &mut track)?)),
        };
        world.insert_resource(physics);
        world.insert_resource(track);
        // Structures' standing bodies join the world just built (decision 0626).
        structure::stand(world);
        Ok(())
    }

    /// Colliders built from changed model files take the new shape (decision 0540).
    fn reload_assets(&self, world: &mut World, changed: &engine_core::reload::AssetChanges) -> Result<()> {
        let Some(mut physics) = world.remove_resource::<Physics>() else {
            return Ok(());
        };
        let dir = world
            .get_resource::<SceneDir>()
            .map(|d| d.0.clone())
            .unwrap_or_default();
        let ids = scene_ids(world);
        let errors = match &mut physics {
            Physics::D3(s) => dims::d3::reshape(Arc::make_mut(s), world, &ids, &dir, changed),
            Physics::D2(s) => dims::d2::reshape(Arc::make_mut(s), world, &ids, &dir, changed),
        };
        world.insert_resource(physics);
        if errors.is_empty() {
            Ok(())
        } else {
            Err(Errors(errors))
        }
    }

    /// The world is built from the settings: a change rebuilds it (decision 0350).
    fn reload_on_edit(&self) -> &'static [&'static str] {
        &["PhysicsSettings"]
    }

    /// Entities a live edit touched get their bodies built again from their components now,
    /// as a reload would build them, so a combination a load refuses (a body with `Position`,
    /// a dynamic child) is refused at once and the edit undone. Every other body is kept.
    fn edited(&self, world: &mut World, ids: &[u64]) -> Result<()> {
        if ids.is_empty() || !world.contains_resource::<Physics>() {
            return Ok(());
        }
        let dir = world
            .get_resource::<SceneDir>()
            .map(|d| d.0.clone())
            .unwrap_or_default();
        let all = scene_ids(world);
        let found: BTreeMap<u64, Entity> = all
            .iter()
            .filter(|(id, _)| ids.contains(id))
            .map(|(id, e)| (*id, *e))
            .collect();
        let Some(mut physics) = world.remove_resource::<Physics>() else {
            return Ok(());
        };
        let mut track = world.remove_resource::<BodyTracking>().unwrap_or_default();
        let result = match &mut physics {
            Physics::D3(s) => dims::d3::rebuild(Arc::make_mut(s), world, &all, &found, ids, &dir, &mut track),
            Physics::D2(s) => dims::d2::rebuild(Arc::make_mut(s), world, &all, &found, ids, &dir, &mut track),
        };
        world.insert_resource(physics);
        world.insert_resource(track);
        // A world with cell positions builds its groups again from the components at the
        // next step (decision 0379); the rebuild above has refused what a load refuses.
        if let Some(mut g) = world.get_resource_mut::<groups::PhysicsGroups>() {
            g.ready = false;
        }
        result
    }

    fn save(&self, world: &World) -> Option<Vec<u8>> {
        let p = world.get_resource::<Physics>()?;
        let mut bytes = physics_bytes(p)?;
        // The groups of a world with cell positions (decision 0379) come last, so a snapshot
        // without them is the part before and still loads.
        if let Some(g) = world.get_resource::<groups::PhysicsGroups>() {
            bytes.extend(groups::Saved::of(g).bytes()?);
        }
        Some(bytes)
    }

    fn save_later(&self, world: &World) -> Option<SavedState> {
        // References to the worlds, not copies (see [`Physics`]).
        let p = world.get_resource::<Physics>()?.clone();
        let groups = world
            .get_resource::<groups::PhysicsGroups>()
            .map(groups::Saved::of);
        Some(SavedState::Later(Box::new(move || {
            let mut bytes = physics_bytes(&p)?;
            if let Some(g) = groups {
                bytes.extend(g.bytes()?);
            }
            Some(bytes)
        })))
    }

    fn load(&self, world: &mut World, bytes: &[u8]) -> Result<()> {
        let bad = |e: postcard::Error| {
            Errors::from(Diagnostic::error(
                codes::SNAPSHOT,
                format!("cannot restore physics state: {e}"),
            ))
        };
        let (p, rest) = physics_take(bytes).map_err(bad)?;
        world.remove_resource::<groups::PhysicsGroups>();
        if !rest.is_empty() {
            world.insert_resource(groups::load(rest).map_err(bad)?);
        }
        world.insert_resource(p);
        world.insert_resource(BodyTracking {
            adopt: true,
            adopt_joints: true,
            ..Default::default()
        });
        Ok(())
    }
}

/// The physics step, as one exclusive system so the order of every write is fixed. A world
/// with cell positions (decision 0379) steps one physics world per group of cells instead
/// ([`groups`]).
fn physics_tick(world: &mut World, mut q: Local<TickQueries>) {
    if let Some(frame) = world.get_resource::<engine_core::frame::CellFrame>()
        && frame.cell_m.is_finite()
        && frame.cell_m > 0.0
    {
        let frame = frame.clone(); // a few words per anchor: the world is borrowed mutably below
        groups::tick(world, &frame, &mut q);
        return;
    }
    let Some(mut physics) = world.remove_resource::<Physics>() else {
        return;
    };
    let mut track = world.remove_resource::<BodyTracking>().unwrap_or_default();
    let ids = q.scene_ids(world);
    let (joints, pushes) = gather(world, &mut q);
    let step = StepInput::read(world);
    run_step(world, &mut physics, &mut track, &ids, (&joints, pushes), &step);
    world.insert_resource(track);
    world.insert_resource(physics);
}

/// What every physics world's step this tick shares.
pub(crate) struct StepInput {
    dt: f32,
    gravity: [f32; 3],
    tick: u64,
    dir: std::path::PathBuf,
}

impl StepInput {
    pub(crate) fn read(world: &World) -> Self {
        Self {
            dt: world.get_resource::<FixedStep>().map_or(DEFAULT_DT, |s| s.dt),
            gravity: world
                .get_resource::<PhysicsSettings>()
                .map_or([0.0, -9.81, 0.0], |s| [s.gravity.x, s.gravity.y, s.gravity.z]),
            tick: world.resource::<SimClock>().tick,
            dir: world
                .get_resource::<SceneDir>()
                .map(|d| d.0.clone())
                .unwrap_or_default(),
        }
    }
}

/// One physics world's step over the entities `ids`: bodies follow spawns and despawns,
/// joints and pushes are applied, Rapier steps, results are written back.
pub(crate) fn run_step(
    world: &mut World,
    physics: &mut Physics,
    track: &mut BodyTracking,
    ids: &BTreeMap<u64, Entity>,
    (joints, pushes): (&[(u64, Joint)], Pushes),
    step: &StepInput,
) {
    match &*physics {
        Physics::D3(s) => rest_switched_off(world, s.entities.keys().copied(), ids),
        Physics::D2(s) => rest_switched_off(world, s.entities.keys().copied(), ids),
    }
    let errors = match physics {
        Physics::D3(s) => dims::d3::sync(Arc::make_mut(s), world, ids, &step.dir, track),
        Physics::D2(s) => dims::d2::sync(Arc::make_mut(s), world, ids, &step.dir, track),
    };
    match physics {
        Physics::D3(s) => {
            let s = Arc::make_mut(s);
            dims::d3::sync_joints(s, joints, track);
            s.extra.pushes = pushes;
        }
        Physics::D2(s) => {
            let s = Arc::make_mut(s);
            dims::d2::sync_joints(s, joints, track);
            s.extra.pushes = pushes;
        }
    }
    if !errors.is_empty()
        && let Some(mut log) = world.get_resource_mut::<EventLog>()
    {
        for errs in errors {
            for d in errs.0 {
                log.push(
                    step.tick,
                    "physics_error",
                    d.entity,
                    None,
                    serde_json::json!({ "code": d.code, "message": d.message }),
                );
            }
        }
    }
    let (dt, g, tick) = (step.dt, step.gravity, step.tick);
    // Characters whose `Collider` changed take the new shape in place (decision 0358).
    match physics {
        Physics::D3(s) => dims::d3::follow_shapes(Arc::make_mut(s), world, ids, &step.dir, track, tick),
        Physics::D2(s) => dims::d2::follow_shapes(Arc::make_mut(s), world, ids, &step.dir, track, tick),
    }
    // The actions are lent out of the world for the step, which borrows the world mutably
    // and reads no `ActionState` of its own; copying them cost an allocation per action name.
    let mut run = |world: &mut World, actions: &ActionState| match physics {
        Physics::D3(s) => dims::d3::tick(Arc::make_mut(s), world, ids, actions, dt, g, tick),
        Physics::D2(s) => dims::d2::tick(Arc::make_mut(s), world, ids, actions, dt, g, tick),
    };
    if world.contains_resource::<ActionState>() {
        world.resource_scope(|world, actions: Mut<ActionState>| run(world, &actions));
    } else {
        run(world, &ActionState::default());
    }
}

/// A physics world's snapshot bytes: the world first, then joints and game bodies (a
/// snapshot from before they existed is the first part alone and still loads).
pub(crate) fn physics_bytes(p: &Physics) -> Option<Vec<u8>> {
    let mut bytes = postcard::to_allocvec(p).ok()?;
    let extra = match p {
        Physics::D3(s) => postcard::to_allocvec(&s.extra),
        Physics::D2(s) => postcard::to_allocvec(&s.extra),
    };
    bytes.extend(extra.ok()?);
    Some(bytes)
}

/// Reads [`physics_bytes`] from the front of `bytes`; returns the world and what follows it.
pub(crate) fn physics_take(bytes: &[u8]) -> std::result::Result<(Physics, &[u8]), postcard::Error> {
    let (mut p, rest): (Physics, &[u8]) = postcard::take_from_bytes(bytes)?;
    if rest.is_empty() {
        return Ok((p, rest));
    }
    // The only reference, so this changes the worlds in place.
    let rest = match &mut p {
        Physics::D3(s) => {
            let (extra, rest) = postcard::take_from_bytes(rest)?;
            Arc::make_mut(s).extra = extra;
            rest
        }
        Physics::D2(s) => {
            let (extra, rest) = postcard::take_from_bytes(rest)?;
            Arc::make_mut(s).extra = extra;
            rest
        }
    };
    Ok((p, rest))
}

/// Reads a whole [`physics_bytes`].
pub(crate) fn physics_from(bytes: &[u8]) -> std::result::Result<Physics, postcard::Error> {
    physics_take(bytes).map(|(p, _)| p)
}

/// The physics part of a paused tick (decision 0357): no step, but bodies whose `Transform`
/// a live entity moved are placed there, so queries see them and the world goes on from
/// there when it runs again.
fn place_moved(world: &mut World) {
    let Some(mut physics) = world.remove_resource::<Physics>() else {
        return;
    };
    let ids = scene_ids(world);
    match &mut physics {
        Physics::D3(s) => dims::d3::place_moved(Arc::make_mut(s), world, &ids),
        Physics::D2(s) => dims::d2::place_moved(Arc::make_mut(s), world, &ids),
    }
    world.insert_resource(physics);
}

/// Bodies in the physics world (scene entities, game bodies and the fixed anchor of world
/// joints); 0 without physics. For tests and diagnostics: an entity switched off and on
/// (decision 0342) must not leave a body behind.
pub fn body_count(world: &World) -> usize {
    match world.get_resource::<Physics>() {
        Some(Physics::D3(s)) => s.world.bodies.len(),
        Some(Physics::D2(s)) => s.world.bodies.len(),
        None => 0,
    }
}

/// Casts a ray in the world's physics scene (2D ignores z). `None` if nothing is hit or the
/// scene has no physics.
pub fn raycast(
    world: &World,
    origin: [f32; 3],
    direction: [f32; 3],
    max_distance: f32,
    filter: RayFilter,
) -> Option<RayHit> {
    raycast_in(
        world.get_resource::<Physics>()?,
        origin,
        direction,
        max_distance,
        filter,
    )
}

/// [`raycast`] in one physics world.
pub(crate) fn raycast_in(
    physics: &Physics,
    origin: [f32; 3],
    direction: [f32; 3],
    max_distance: f32,
    filter: RayFilter,
) -> Option<RayHit> {
    let hit = match physics {
        Physics::D3(s) => dims::d3::raycast(s, origin, direction, max_distance, filter),
        Physics::D2(s) => dims::d2::raycast(s, origin, direction, max_distance, filter),
    }?;
    let len =
        (direction[0] * direction[0] + direction[1] * direction[1] + direction[2] * direction[2]).sqrt();
    let d = if len > 0.0 {
        direction.map(|c| c / len)
    } else {
        direction
    };
    Some(RayHit {
        tile: None,
        entity: hit.0,
        distance: hit.1,
        point: [
            origin[0] + d[0] * hit.1,
            origin[1] + d[1] * hit.1,
            origin[2] + d[2] * hit.1,
        ],
        normal: hit.2,
    })
}
