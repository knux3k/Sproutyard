//! Structures built in stages that break into pieces (PHY-16, decisions 0626 and 0627).
//!
//! A [`Structure`] names a structure file ([`crate::structure_plan`]): the named parts of a
//! model, split when the model was made, are its pieces. While it stands, a structure is one
//! fixed body whose collider is a compound of the standing pieces' convex hulls, so a village
//! of them adds no awake bodies. Its standing pieces are drawn from the module's own lists
//! (one bulk draw per piece kind), not one entity per piece.
//!
//! - Stages: the pieces of the `stage` set on the component and of every stage before stand.
//!   Changing `stage` puts exactly those up again (a rebuild); [`StructureRequests`] add or
//!   remove single pieces.
//! - Breaking: a request frees named pieces, or every piece a blow reaches hard enough (a
//!   point, a radius and a strength that falls to 0 at the radius). With `support` on, a
//!   piece none of whose supports still stands on the ground falls too. A freed piece becomes
//!   a scene entity with a dynamic body (its own convex hull, density from its mass) and the
//!   piece's model, so it falls, floats in fluids (decision 0483) and is saved like any body.
//! - Caps: at most `freed_per_tick` pieces become bodies in one tick and `freed_max` freed
//!   bodies live at once ([`StructureLimits`]). Past the first, pieces are removed instead;
//!   past the second, the oldest freed bodies (lowest scene id) go. Each removal is an event.
//!
//! Everything a result depends on is a component, a scene entity or a resource, so it is
//! hashed, saved and sent to late joiners; the hulls and loaded files are rebuilt on load.
//!
//! Ownership: [`structure_tick`] takes the plans and the physics world out of the `World` for
//! the length of the pass (both are resources it puts back), so it can read entities and
//! change bodies without holding two borrows of the world. Requests are moved out of their
//! resource, not copied.

use crate::Physics;
use crate::components::{AngularVelocity, BodyKind, Collider, ColliderShape, RigidBody};
use crate::dims::d3;
use crate::structure_plan::{Plan, StructurePlans, codes};
use bevy_ecs::prelude::*;
use bevy_reflect::Reflect;
use engine_core::active::Off;
use engine_core::builtin::{SimClock, Velocity};
use engine_core::copy::{max_scene_id, take_ids};
use engine_core::module::{EventLog, SceneDir};
use engine_core::scene::{SceneId, SceneName};
use engine_core::spatial::{BulkDraw, BulkDrawContext, BulkDrawHooks, Model, Quat, Transform, Vec3};
use engine_core::vmath::{add, qmul, qrot};
use rapier3d::prelude::{ColliderBuilder, Pose, RigidBodyBuilder, SharedShape};
use serde_json::json;
use std::collections::{BTreeMap, BTreeSet};

/// Event: a piece went up (a stage or a request). `entity` is the structure.
pub const PIECE_ADDED: &str = "structure_piece_added";
/// Event: a piece broke loose and became a body. `other` is the new body's entity.
pub const PIECE_FREED: &str = "structure_piece_freed";
/// Event: a piece or a freed body was taken away (a stage, a request, or a cap).
pub const PIECE_REMOVED: &str = "structure_piece_removed";
/// Event: a break or the support rule took a structure's last standing piece.
pub const FALLEN: &str = "structure_fallen";
/// Event: a structure file or a request could not be used.
pub const ERROR: &str = "structure_error";

/// Pieces that become bodies in one tick when the scene has no [`StructureLimits`].
pub const DEFAULT_FREED_PER_TICK: u32 = 64;
/// Freed bodies that live at once when the scene has no [`StructureLimits`].
pub const DEFAULT_FREED_MAX: u32 = 512;

/// Friction of a standing structure and of its freed pieces.
const FRICTION: f32 = 0.6;

/// A structure built in stages that breaks into pieces (PHY-16, decision 0626). The
/// structure file lists the pieces: named parts of a model, each with a stage, a material,
/// a mass, a strength and the pieces it rests on. While standing it is one fixed body and
/// draws its standing pieces; it stands where its `Transform` puts it (scale is read when its
/// body is built). 3D physics only. The engine writes [`StructureState`].
#[derive(Component, Reflect, Debug, Clone, PartialEq)]
pub struct Structure {
    /// The structure file (`.structure.json`), relative to the scene file.
    pub pieces: String,
    /// The stage that stands: its pieces and those of every stage before it. Changing it puts
    /// exactly those pieces up (broken ones too) and takes the rest away.
    pub stage: u32,
    /// The support rule: after a piece goes, every piece that no longer rests, through the
    /// pieces it rests on, on one that rests on the ground falls too.
    pub support: bool,
}

/// What stands of a [`Structure`], written by the engine (decision 0626).
#[derive(Component, Reflect, Debug, Clone, PartialEq, Default)]
pub struct StructureState {
    /// The stage the standing list was last set from.
    pub stage: u32,
    /// Indices (in the structure file) of the pieces standing, ascending.
    pub standing: Vec<u32>,
    /// Pieces freed so far.
    pub freed: u32,
}

/// On a body that was a piece of a structure: which structure (scene id) and which piece
/// (index in its file). Written by the engine.
#[derive(Component, Reflect, Debug, Clone, Copy, PartialEq, Default)]
pub struct StructurePiece {
    pub structure: u64,
    pub piece: u32,
}

/// How many freed pieces become bodies (decision 0627). Without it: 64 a tick, 512 at once.
#[derive(Resource, Reflect, Debug, Clone, Copy, PartialEq)]
pub struct StructureLimits {
    /// Pieces freed in one tick past this are removed, in piece order, with an event.
    pub freed_per_tick: u32,
    /// Freed bodies alive at once; past it the oldest (lowest scene id) are removed with an
    /// event.
    pub freed_max: u32,
}

impl Default for StructureLimits {
    fn default() -> Self {
        Self {
            freed_per_tick: DEFAULT_FREED_PER_TICK,
            freed_max: DEFAULT_FREED_MAX,
        }
    }
}

/// One change to one structure, applied at the next tick in this order: `add`, `remove`,
/// `free`, then the blow (when `radius` is above 0).
#[derive(Reflect, Debug, Clone, PartialEq, Default)]
pub struct StructureRequest {
    /// The structure's scene id.
    pub structure: u64,
    /// Pieces to put up, by name.
    pub add: Vec<String>,
    /// Pieces to take away (they do not fall), by name.
    pub remove: Vec<String>,
    /// Pieces to break loose, by name.
    pub free: Vec<String>,
    /// A blow: every standing piece whose box is within `radius` m of `at` feels `strength`
    /// falling to 0 at the radius, and breaks loose where that reaches its own strength.
    pub at: Vec3,
    pub radius: f32,
    pub strength: f32,
}

/// Structure changes waiting for the next tick, in the order asked (`engine.structure*`, the
/// `structure_*` operations). Applied in that order, then emptied.
#[derive(Resource, Reflect, Debug, Clone, PartialEq, Default)]
pub struct StructureRequests {
    pub list: Vec<StructureRequest>,
}

/// Refuses a `StructureRequests` with numbers that are not finite or a negative blow.
pub fn check_requests(value: &mut dyn Reflect) -> Result<(), String> {
    let Some(r) = value.downcast_ref::<StructureRequests>() else {
        return Err("a value of another type was given for `StructureRequests`".to_string());
    };
    for q in &r.list {
        let n = [q.at.x, q.at.y, q.at.z, q.radius, q.strength];
        if !n.iter().all(|v| v.is_finite()) || q.radius < 0.0 || q.strength < 0.0 {
            return Err(
                "a request needs a finite `at`, and a `radius` and `strength` of 0 or more".to_string(),
            );
        }
    }
    Ok(())
}

/// Refuses a `Structure` without a file.
pub fn check_structure(value: &mut dyn Reflect) -> Result<(), String> {
    let Some(s) = value.downcast_ref::<Structure>() else {
        return Err("a value of another type was given for `Structure`".to_string());
    };
    if s.pieces.trim().is_empty() {
        return Err("`pieces` must name a structure file".to_string());
    }
    Ok(())
}

/// Loads every structure file the scene names (and those its freed pieces came from),
/// stores each piece's shape as a game mesh for freed pieces' colliders, and installs the
/// draw hook. From `PhysicsModule::init`, before the physics world is built, so freed pieces
/// in a loaded scene get their bodies at once. A file that fails is reported as a
/// `structure_error` event and its structure stands as nothing.
pub(crate) fn load(world: &mut World) {
    let mut found: Vec<(u64, String)> = {
        let mut q = world.query_filtered::<(&SceneId, &Structure), Without<Off>>();
        // The names are copied out once at load so the files can be read with the world free.
        q.iter(world).map(|(id, s)| (id.0, s.pieces.clone())).collect()
    };
    {
        let mut q = world.query::<(&SceneId, &StructurePiece, &Collider)>();
        for (id, _, c) in q.iter(world) {
            if let ColliderShape::ConvexHull { model } = &c.shape
                && let Some(file) = file_of_mesh(model)
            {
                found.push((id.0, file.to_string()));
            }
        }
    }
    world.remove_resource::<StructurePlans>();
    if found.is_empty() {
        return;
    }
    found.sort();
    let dir = world
        .get_resource::<SceneDir>()
        .map(|d| d.0.clone()) // the folder is held while the world changes
        .unwrap_or_default();
    let mut plans = StructurePlans::default();
    let tick = world.get_resource::<SimClock>().map_or(0, |c| c.tick);
    for (id, file) in &found {
        let fresh = !plans.plans.contains_key(file) && !plans.failed.contains_key(file);
        match plans.load(file, &dir) {
            Ok(()) if fresh => store_meshes(world, &plans, file),
            Ok(()) => {}
            // A broken file does not stop the scene (a live edit could not refuse it either):
            // its structure stands as nothing and the event says why, once per file.
            Err(m) if fresh => {
                if let Some(mut log) = world.get_resource_mut::<EventLog>() {
                    log.push(
                        tick,
                        ERROR,
                        Some(*id),
                        None,
                        json!({ "code": codes::FILE, "message": m }),
                    );
                }
            }
            Err(_) => {}
        }
    }
    world.insert_resource(plans);
    BulkDrawHooks::add(world, draw);
}

/// Builds the standing structures' bodies in the physics world just built.
pub(crate) fn stand(world: &mut World) {
    if world.contains_resource::<StructurePlans>() {
        let tick = world.get_resource::<SimClock>().map_or(0, |c| c.tick);
        follow(world, Vec::new(), tick, None);
    }
}

/// Prefix of the game meshes that hold freed pieces' shapes: `structure:<file>#<piece>`.
const MESH_PREFIX: &str = "structure:";

/// The game mesh of piece `name` of structure file `file`.
fn mesh_of(file: &str, name: &str) -> String {
    format!("{MESH_PREFIX}{file}#{name}")
}

/// The structure file a freed piece's collider model (`mesh:structure:<file>#<piece>`) names.
fn file_of_mesh(model: &str) -> Option<&str> {
    let name = engine_core::mesh::mesh_name(model)?.strip_prefix(MESH_PREFIX)?;
    name.rsplit_once('#').map(|(file, _)| file)
}

/// Stores every piece of `file` as a game mesh in its node's own space, so a freed piece's
/// hull is built from memory, not by reading its model file again.
fn store_meshes(world: &mut World, plans: &StructurePlans, file: &str) {
    let Some(plan) = plans.plans.get(file) else { return };
    for p in &plan.pieces {
        // The mesh owns its arrays; the plan keeps its own for the standing hulls.
        let mesh = engine_core::mesh::GameMesh::new(p.local.clone(), p.indices.clone());
        if let Err(m) = engine_core::mesh::GameMeshes::set_in(world, &mesh_of(file, &p.name), mesh) {
            let tick = world.get_resource::<SimClock>().map_or(0, |c| c.tick);
            if let Some(mut log) = world.get_resource_mut::<EventLog>() {
                log.push(
                    tick,
                    ERROR,
                    None,
                    None,
                    json!({ "code": codes::PIECE, "message": m }),
                );
            }
        }
    }
}

/// Structures whose component or place changed since the pass last ran.
pub(crate) type ChangedStructures = QueryState<
    Entity,
    (
        With<Structure>,
        Or<(Changed<Structure>, Changed<Transform>)>,
        Without<Off>,
    ),
>;

/// The structure pass of a tick: in `Stage::Logic`, after scripts and before physics, so
/// freed pieces get their bodies and standing ones their collider in this tick's step.
/// A tick with no request looks only at structures whose component or `Transform` changed,
/// unless the physics world lost or gained bodies since the last pass (a live edit) or an
/// entity came on this tick (a structure switched off and on): then it checks every structure, so standing ones cost nothing
/// while nothing changes.
pub(crate) fn structure_tick(world: &mut World, changed: &mut ChangedStructures) {
    let requests = world
        .get_resource_mut::<StructureRequests>()
        .map(|mut r| std::mem::take(&mut r.list))
        .unwrap_or_default();
    let tick = world.get_resource::<SimClock>().map_or(0, |c| c.tick);
    let bodies = match world.get_resource::<Physics>() {
        Some(Physics::D3(s)) => Some(s.entities.len()),
        _ => None,
    };
    let seen = world.get_resource::<StructurePlans>().map(|p| p.bodies_seen);
    // Something came on this tick (it may be a structure whose body went while it was off).
    let came_on = world
        .get_resource::<engine_core::active::OffChanges>()
        .is_some_and(|c| c.switched.iter().any(|&(_, on)| on));
    let only: Option<Vec<Entity>> = match seen {
        _ if !requests.is_empty() || came_on => None,
        // No structure loaded yet: only a new one can need the pass.
        None => Some(changed.iter(world).collect()),
        Some(n) if n == bodies => Some(changed.iter(world).collect()),
        Some(_) => None,
    };
    if only.as_ref().is_some_and(Vec::is_empty) {
        return;
    }
    follow(world, requests, tick, only);
}

/// Applies waiting [`StructureRequests`] and stage changes now, between ticks, as the next
/// tick would (the `structure_*` operations, so their answer shows the result). Freed pieces
/// get their bodies in the next step.
pub fn apply_requests(world: &mut World) {
    let requests = world
        .get_resource_mut::<StructureRequests>()
        .map(|mut r| std::mem::take(&mut r.list))
        .unwrap_or_default();
    let tick = world.get_resource::<SimClock>().map_or(0, |c| c.tick);
    follow(world, requests, tick, None);
}

/// One structure's pieces as the pass changes them.
struct Work {
    id: u64,
    entity: Entity,
}

/// A freed piece waiting to become an entity: what its entity will own.
struct Freed {
    structure: u64,
    piece: u32,
    why: &'static str,
    transform: Transform,
    density: f32,
    asset: String,
    mesh: String,
    name: String,
    material: String,
}

/// An event waiting for the log: kind, structure, other entity, detail.
type Pending = (&'static str, u64, Option<u64>, serde_json::Value);

/// Applies stages and requests to every structure that needs it, frees and caps pieces, and
/// keeps each standing body's collider equal to its standing pieces.
fn follow(world: &mut World, requests: Vec<StructureRequest>, tick: u64, only: Option<Vec<Entity>>) {
    let asked: BTreeSet<u64> = requests.iter().map(|r| r.structure).collect();
    let mut todo: Vec<Work> = Vec::new();
    {
        let mut q = world.query_filtered::<(Entity, &SceneId, &Structure, Option<&StructureState>, &Transform), Without<Off>>();
        let bodies = match world.get_resource::<Physics>() {
            Some(Physics::D3(s)) => Some(&**s),
            _ => None,
        };
        let mut look =
            |(e, id, s, st, t): (Entity, &SceneId, &Structure, Option<&StructureState>, &Transform)| {
                let needs = match st {
                    None => true,
                    Some(st) => {
                        st.stage != s.stage
                            || asked.contains(&id.0)
                            || bodies.is_some_and(|b| body_stale(b, id.0, !st.standing.is_empty(), t))
                    }
                };
                if needs {
                    todo.push(Work { id: id.0, entity: e });
                }
            };
        match &only {
            Some(list) => list
                .iter()
                .filter_map(|&e| q.get(world, e).ok())
                .for_each(&mut look),
            None => q.iter(world).for_each(&mut look),
        }
    }
    if todo.is_empty() && requests.is_empty() {
        note_bodies(world);
        return;
    }
    todo.sort_by_key(|w| w.id);
    let Some(mut plans) = world.remove_resource::<StructurePlans>() else {
        // A structure added while the game runs, in a scene that had none at load.
        world.insert_resource(StructurePlans::default());
        BulkDrawHooks::add(world, draw);
        return follow(world, requests, tick, None);
    };
    let mut physics = world.remove_resource::<Physics>();
    let dir = world
        .get_resource::<SceneDir>()
        .map(|d| d.0.clone()) // the folder is held while the world changes
        .unwrap_or_default();
    let limits = world
        .get_resource::<StructureLimits>()
        .copied()
        .unwrap_or_default();
    let mut events: Vec<Pending> = Vec::new();
    let mut freed: Vec<Freed> = Vec::new();
    let mut left = limits.freed_per_tick;
    for w in &todo {
        let (Some(s), Some(t)) = (world.get::<Structure>(w.entity), world.get::<Transform>(w.entity)) else {
            continue;
        };
        let t = *t;
        let (file, stage, support) = (s.pieces.clone(), s.stage, s.support); // the name is a key below while the world changes
        let known = plans.failed.contains_key(&file);
        let fresh = !plans.plans.contains_key(&file);
        let loaded = plans.load(&file, &dir);
        if fresh && loaded.is_ok() {
            store_meshes(world, &plans, &file);
        }
        if let Err(m) = loaded {
            // Reported once per file, and again for each request that names the structure.
            if !known || asked.contains(&w.id) {
                events.push((ERROR, w.id, None, json!({ "code": codes::FILE, "message": m })));
            }
            continue;
        }
        let Some(plan) = plans.plans.get(&file) else {
            continue;
        };
        let old = world.get::<StructureState>(w.entity).cloned(); // a short list, changed below and written back
        let fresh = old.is_none();
        let mut state = old.unwrap_or_else(|| StructureState {
            stage,
            standing: plan.at_stage(stage),
            freed: 0,
        });
        if state.standing.iter().any(|&i| i as usize >= plan.pieces.len()) {
            state.standing = plan.at_stage(state.stage);
        }
        if !fresh && state.stage != stage {
            let now = plan.at_stage(stage);
            for &i in now.iter().filter(|i| state.standing.binary_search(i).is_err()) {
                events.push(piece_event(PIECE_ADDED, w.id, None, plan, i, "stage"));
            }
            for &i in state.standing.iter().filter(|i| now.binary_search(i).is_err()) {
                events.push(piece_event(PIECE_REMOVED, w.id, None, plan, i, "stage"));
            }
            state.standing = now;
            state.stage = stage;
        }
        let mut lost = false;
        let mut broke: Vec<(u32, &'static str)> = Vec::new();
        for r in requests.iter().filter(|r| r.structure == w.id) {
            apply(
                plan,
                &t,
                r,
                &mut state.standing,
                &mut broke,
                &mut lost,
                &mut events,
            );
        }
        if support && lost {
            for i in unsupported(plan, &state.standing) {
                if let Ok(k) = state.standing.binary_search(&i) {
                    state.standing.remove(k);
                    broke.push((i, "support"));
                }
            }
        }
        if !broke.is_empty() && state.standing.is_empty() {
            events.push((FALLEN, w.id, None, json!({ "freed": broke.len() })));
        }
        for (i, why) in broke {
            state.freed += 1;
            if left == 0 {
                events.push(piece_event(PIECE_REMOVED, w.id, None, plan, i, "cap_tick"));
                continue;
            }
            left -= 1;
            if let Some(p) = plan.pieces.get(i as usize) {
                // The plan's volume has the node's scale in it; the structure's scale is added.
                let k = (t.scale.x * t.scale.y * t.scale.z).abs();
                freed.push(Freed {
                    structure: w.id,
                    piece: i,
                    why,
                    transform: piece_transform(&t, p),
                    density: p.mass / (p.volume * k).max(1e-9),
                    // The new entity owns these; copied once per freed piece.
                    asset: p.asset.clone(),
                    mesh: format!("mesh:{}", mesh_of(&file, &p.name)),
                    name: p.name.clone(),
                    material: p.material.clone(),
                });
            }
        }
        if let Some(Physics::D3(b)) = physics.as_mut() {
            rebuild(
                std::sync::Arc::make_mut(b),
                &mut plans,
                &file,
                &state.standing,
                &t,
                w.id,
            );
        }
        if let Ok(mut e) = world.get_entity_mut(w.entity) {
            e.insert(state);
        }
    }
    for id in asked
        .iter()
        .filter(|id| todo.binary_search_by_key(id, |w| &w.id).is_err())
    {
        events.push((
            ERROR,
            *id,
            None,
            json!({ "code": codes::PIECE, "message": format!("no standing structure {id}") }),
        ));
    }
    let spawned = !freed.is_empty();
    spawn_freed(world, freed, &mut events);
    if spawned {
        cap_all(world, limits.freed_max, &plans, &mut events);
    }
    if let Some(p) = physics {
        world.insert_resource(p);
    }
    world.insert_resource(plans);
    note_bodies(world);
    if !events.is_empty()
        && let Some(mut log) = world.get_resource_mut::<EventLog>()
    {
        for (kind, a, b, detail) in events {
            log.push(tick, kind, Some(a), b, detail);
        }
    }
}

/// Remembers how many bodies the physics world has, so the next pass knows whether any came
/// or went without a structure changing.
fn note_bodies(world: &mut World) {
    let n = match world.get_resource::<Physics>() {
        Some(Physics::D3(s)) => Some(s.entities.len()),
        _ => None,
    };
    if let Some(mut p) = world.get_resource_mut::<StructurePlans>() {
        p.bodies_seen = n;
    }
}

/// Whether a structure's body no longer matches it: missing while pieces stand, present
/// while none do, or not where its `Transform` is.
fn body_stale(b: &d3::State, id: u64, standing: bool, t: &Transform) -> bool {
    match b.entities.get(&id) {
        None => standing,
        Some(h) => {
            if !standing {
                return true;
            }
            let want = pose_of(t);
            b.world
                .bodies
                .get(h.body)
                .is_none_or(|body| *body.position() != want)
        }
    }
}

fn pose_of(t: &Transform) -> Pose {
    d3::conv::pose(
        [t.translation.x, t.translation.y, t.translation.z],
        [t.rotation.x, t.rotation.y, t.rotation.z, t.rotation.w],
    )
}

fn piece_event(kind: &'static str, id: u64, other: Option<u64>, plan: &Plan, i: u32, why: &str) -> Pending {
    let name = plan.pieces.get(i as usize).map_or("", |p| p.name.as_str());
    (kind, id, other, json!({ "piece": i, "name": name, "why": why }))
}

/// Applies one request to a structure's standing list (ascending). Pieces that break go to
/// `broke`; `lost` is set when anything stops standing.
fn apply(
    plan: &Plan,
    t: &Transform,
    r: &StructureRequest,
    standing: &mut Vec<u32>,
    broke: &mut Vec<(u32, &'static str)>,
    lost: &mut bool,
    events: &mut Vec<Pending>,
) {
    let unknown = |name: &str, events: &mut Vec<Pending>| {
        events.push((
            ERROR,
            r.structure,
            None,
            json!({ "code": codes::PIECE, "message": format!("the structure has no piece `{name}`") }),
        ));
    };
    for name in &r.add {
        match plan.index(name) {
            Some(i) => {
                if let Err(k) = standing.binary_search(&i) {
                    standing.insert(k, i);
                    events.push(piece_event(PIECE_ADDED, r.structure, None, plan, i, "request"));
                }
            }
            None => unknown(name, events),
        }
    }
    for (names, freeing) in [(&r.remove, false), (&r.free, true)] {
        for name in names {
            match plan.index(name) {
                Some(i) => {
                    if let Ok(k) = standing.binary_search(&i) {
                        standing.remove(k);
                        *lost = true;
                        if freeing {
                            broke.push((i, "break"));
                        } else {
                            events.push(piece_event(PIECE_REMOVED, r.structure, None, plan, i, "request"));
                        }
                    }
                }
                None => unknown(name, events),
            }
        }
    }
    if r.radius > 0.0 {
        let hit: Vec<u32> = standing
            .iter()
            .copied()
            .filter(|&i| {
                plan.pieces.get(i as usize).is_some_and(|p| {
                    let d = distance_to_box(t, p.lo, p.hi, [r.at.x, r.at.y, r.at.z]);
                    d <= r.radius && r.strength * (1.0 - d / r.radius) >= p.strength
                })
            })
            .collect();
        for i in hit {
            if let Ok(k) = standing.binary_search(&i) {
                standing.remove(k);
                *lost = true;
                broke.push((i, "break"));
            }
        }
    }
}

/// Distance from world point `p` to a piece's box, measured in the structure's space with
/// its scale applied (rotation and translation taken off).
fn distance_to_box(t: &Transform, lo: [f32; 3], hi: [f32; 3], p: [f32; 3]) -> f32 {
    let inv = [-t.rotation.x, -t.rotation.y, -t.rotation.z, t.rotation.w];
    let d = [
        p[0] - t.translation.x,
        p[1] - t.translation.y,
        p[2] - t.translation.z,
    ];
    let l = qrot(inv, d);
    let s = [t.scale.x.abs(), t.scale.y.abs(), t.scale.z.abs()];
    let mut sum = 0.0;
    for k in 0..3 {
        let c = l[k].clamp(lo[k] * s[k], hi[k] * s[k]);
        sum += (l[k] - c) * (l[k] - c);
    }
    sum.sqrt()
}

/// Standing pieces that no longer rest on the ground through standing pieces, ascending.
/// A piece with no supports rests on the ground; one with supports needs at least one of
/// them standing and held. Repeated passes in index order reach the same answer on every
/// machine (only comparisons).
fn unsupported(plan: &Plan, standing: &[u32]) -> Vec<u32> {
    let n = plan.pieces.len();
    let mut up = vec![false; n];
    let mut held = vec![false; n];
    for &i in standing {
        if let Some(u) = up.get_mut(i as usize) {
            *u = true;
        }
    }
    let mut changed = true;
    while changed {
        changed = false;
        for (i, p) in plan.pieces.iter().enumerate() {
            if !up[i] || held[i] {
                continue;
            }
            if p.rests_on.is_empty()
                || p.rests_on
                    .iter()
                    .any(|&j| held.get(j as usize).copied().unwrap_or(false))
            {
                held[i] = true;
                changed = true;
            }
        }
    }
    standing.iter().copied().filter(|&i| !held[i as usize]).collect()
}

/// Where a piece is in the world: the structure's place with the node's place in the model.
fn piece_transform(t: &Transform, p: &crate::structure_plan::Piece) -> Transform {
    let q = [t.rotation.x, t.rotation.y, t.rotation.z, t.rotation.w];
    let s = [t.scale.x, t.scale.y, t.scale.z];
    let local = [
        p.translation[0] * s[0],
        p.translation[1] * s[1],
        p.translation[2] * s[2],
    ];
    let at = add(
        [t.translation.x, t.translation.y, t.translation.z],
        qrot(q, local),
    );
    let r = qmul(q, p.rotation);
    Transform {
        translation: Vec3::new(at[0], at[1], at[2]),
        rotation: Quat {
            x: r[0],
            y: r[1],
            z: r[2],
            w: r[3],
        },
        scale: Vec3::new(s[0] * p.scale[0], s[1] * p.scale[1], s[2] * p.scale[2]),
    }
}

/// Makes a structure's body match its standing pieces: one fixed body whose collider is a
/// compound of their hulls, or no body when none stands.
fn rebuild(
    b: &mut d3::State,
    plans: &mut StructurePlans,
    file: &str,
    standing: &[u32],
    t: &Transform,
    id: u64,
) {
    if let Some(h) = b.entities.remove(&id) {
        b.world.remove_body(h.body);
    }
    if standing.is_empty() {
        return;
    }
    let Some(hulls) = plans.hulls(file, [t.scale.x, t.scale.y, t.scale.z]) else {
        return;
    };
    let parts: Vec<(Pose, SharedShape)> = standing
        .iter()
        .filter_map(|&i| hulls.get(i as usize))
        .flatten()
        .map(|h| (Pose::IDENTITY, SharedShape::clone(h)))
        .collect();
    if parts.is_empty() {
        return;
    }
    let body = RigidBodyBuilder::fixed()
        .pose(pose_of(t))
        .user_data(u128::from(id));
    let collider = ColliderBuilder::new(SharedShape::compound(parts))
        .friction(FRICTION)
        .user_data(u128::from(id));
    let (body, collider) = b.world.insert(body, collider);
    b.entities.insert(
        id,
        d3::Handles {
            body,
            collider,
            kind: 1,
        },
    );
}

/// Turns freed pieces into scene entities with dynamic bodies, in the order they broke.
fn spawn_freed(world: &mut World, freed: Vec<Freed>, events: &mut Vec<Pending>) {
    if freed.is_empty() {
        return;
    }
    let max = max_scene_id(world);
    let first = take_ids(world, freed.len() as u64, max);
    for (k, f) in freed.into_iter().enumerate() {
        let id = first + k as u64;
        events.push((
            PIECE_FREED,
            f.structure,
            Some(id),
            json!({ "piece": f.piece, "name": f.name, "material": f.material, "why": f.why }),
        ));
        world.spawn((
            SceneId(id),
            SceneName(f.name),
            f.transform,
            Velocity::default(),
            AngularVelocity::default(),
            RigidBody {
                kind: BodyKind::Dynamic,
                linear_damping: 0.0,
                angular_damping: 0.05,
                gravity_scale: 1.0,
                lock_rotations: false,
            },
            Collider {
                shape: ColliderShape::ConvexHull { model: f.mesh },
                friction: FRICTION,
                restitution: 0.0,
                density: f.density,
                sensor: false,
            },
            Model { asset: f.asset },
            StructurePiece {
                structure: f.structure,
                piece: f.piece,
            },
        ));
    }
}

/// Removes the oldest freed bodies past `max`, lowest scene id first.
fn cap_all(world: &mut World, max: u32, plans: &StructurePlans, events: &mut Vec<Pending>) {
    let mut live: Vec<(u64, Entity, StructurePiece)> = world
        .query_filtered::<(Entity, &SceneId, &StructurePiece), Without<Off>>()
        .iter(world)
        .map(|(e, id, p)| (id.0, e, *p))
        .collect();
    if live.len() <= max as usize {
        return;
    }
    live.sort_by_key(|(id, ..)| *id);
    let over = live.len() - max as usize;
    let names: BTreeMap<u64, String> = world
        .query::<(&SceneId, &Structure)>()
        .iter(world)
        .map(|(id, s)| (id.0, s.pieces.clone())) // file names, read only when a cap is reached
        .collect();
    for (id, e, p) in live.into_iter().take(over) {
        world.despawn(e);
        let name = names
            .get(&p.structure)
            .and_then(|f| plans.plans.get(f))
            .and_then(|pl| pl.pieces.get(p.piece as usize))
            .map_or("", |x| x.name.as_str());
        events.push((
            PIECE_REMOVED,
            p.structure,
            Some(id),
            json!({ "piece": p.piece, "name": name, "why": "cap_all" }),
        ));
    }
}

/// Draws every standing piece: one bulk draw per piece kind, a copy per structure that has it.
fn draw(world: &World, _ctx: &BulkDrawContext, out: &mut Vec<BulkDraw>) {
    let Some(plans) = world.get_resource::<StructurePlans>() else {
        return;
    };
    let Some(mut q) = world.try_query_filtered::<(&Structure, &StructureState, &Transform), Without<Off>>()
    else {
        return;
    };
    let mut lists: BTreeMap<&str, Vec<[f32; 12]>> = BTreeMap::new();
    for (s, st, t) in q.iter(world) {
        let Some(plan) = plans.plans.get(&s.pieces) else {
            continue;
        };
        let w = engine_assets::glam::Mat4::from_scale_rotation_translation(
            engine_assets::glam::Vec3::new(t.scale.x, t.scale.y, t.scale.z),
            engine_assets::glam::Quat::from_xyzw(t.rotation.x, t.rotation.y, t.rotation.z, t.rotation.w),
            engine_assets::glam::Vec3::new(t.translation.x, t.translation.y, t.translation.z),
        );
        for &i in &st.standing {
            let Some(p) = plan.pieces.get(i as usize) else {
                continue;
            };
            let m = (w * engine_assets::glam::Mat4::from_cols_array(&p.rest)).to_cols_array();
            lists.entry(p.asset.as_str()).or_default().push([
                m[0], m[1], m[2], m[4], m[5], m[6], m[8], m[9], m[10], m[12], m[13], m[14],
            ]);
        }
    }
    for (asset, transforms) in lists {
        out.push(BulkDraw {
            asset: asset.to_string(),
            transforms,
            ..Default::default()
        });
    }
}

/// One structure as `structure_info` reports it.
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct StructureInfo {
    pub id: u64,
    pub file: String,
    pub stage: u32,
    /// Stage names from the file.
    pub stages: Vec<String>,
    pub pieces: usize,
    /// Names of the standing pieces, in file order.
    pub standing: Vec<String>,
    pub freed: u32,
    /// Freed bodies of this structure still alive (scene ids, ascending).
    pub bodies: Vec<u64>,
}

/// What stands of every structure (or of `only`), in scene id order. A file that has not
/// loaded is loaded now.
pub fn info(world: &mut World, only: Option<u64>) -> Result<Vec<StructureInfo>, String> {
    let dir = world
        .get_resource::<SceneDir>()
        .map(|d| d.0.clone()) // the folder is held while the world changes
        .unwrap_or_default();
    let mut rows: Vec<(u64, String, u32, Vec<u32>, u32)> = world
        .query::<(&SceneId, &Structure, Option<&StructureState>)>()
        .iter(world)
        .filter(|(id, ..)| only.is_none_or(|o| o == id.0))
        .map(|(id, s, st)| {
            let st = st.cloned().unwrap_or_default(); // a short list, for a report
            (id.0, s.pieces.clone(), st.stage, st.standing, st.freed)
        })
        .collect();
    rows.sort_by_key(|r| r.0);
    let mut bodies: BTreeMap<u64, Vec<u64>> = BTreeMap::new();
    for (id, p) in world.query::<(&SceneId, &StructurePiece)>().iter(world) {
        bodies.entry(p.structure).or_default().push(id.0);
    }
    let mut plans = world.remove_resource::<StructurePlans>().unwrap_or_default();
    let mut out = Vec::with_capacity(rows.len());
    let mut err = None;
    for (id, file, stage, standing, freed) in rows {
        if let Err(m) = plans.load(&file, &dir) {
            err = Some(m);
            break;
        }
        let Some(plan) = plans.plans.get(&file) else {
            continue;
        };
        let mut b = bodies.remove(&id).unwrap_or_default();
        b.sort();
        out.push(StructureInfo {
            id,
            stages: plan.stages.clone(), // a few names, for a report
            pieces: plan.pieces.len(),
            standing: standing
                .iter()
                .filter_map(|&i| plan.pieces.get(i as usize).map(|p| p.name.clone()))
                .collect(),
            file,
            stage,
            freed,
            bodies: b,
        });
    }
    world.insert_resource(plans);
    match err {
        Some(m) => Err(m),
        None => Ok(out),
    }
}
