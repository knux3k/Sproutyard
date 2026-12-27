//! Paths and swept meshes (package WLD-2, decisions 0426 and 0427).
//!
//! - [`Path`] on an entity is a curve through points in the entity's own space: straight
//!   lines, a smooth curve through the points, or Bezier segments with handles. Pure
//!   functions in [`curve`] give the position, direction and length at a distance.
//! - [`PathSweep`] beside a `Path` is a recipe: a 2D outline swept along the path into a game
//!   mesh (`mesh:<name>`), with caps, banking and texture coordinates by length. Draw it with
//!   `Model`, collide with it through a `TriMesh` collider of the same name. The mesh is
//!   built when the scene loads and again whenever the path or the recipe changes.
//! - [`OnPath`] moves an entity along a path each tick: once, round and round, or back and
//!   forth. Scripts read any path with `engine.pathAt` ([`PathAccess`]).
//!
//! The components are scene data (saved, restored, in the state hash). What is built from
//! them (the arc-length tables and the meshes) is derived and rebuilt from them, so the module
//! saves nothing of its own.
//!
//! Ownership: the module's [`PathWorld`] resource owns one [`Curve`] per path behind an `Arc`
//! (lent to the movers and to scripts without copying the table) and the name of the mesh
//! each sweep made. Meshes live in `GameMeshes`.
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
#![deny(clippy::clone_on_ref_ptr)]

pub mod curve;
pub mod glb;
pub mod sweep;

use bevy_ecs::change_detection::Tick;
use bevy_ecs::prelude::*;
use bevy_reflect::Reflect;
use curve::Curve;
use engine_core::active::Off;
use engine_core::builtin::{FixedStep, Position, SceneRef, SimClock};
use engine_core::mesh::{GameMesh, GameMeshes};
use engine_core::module::{EventLog, PathAccess, PathPoint};
use engine_core::scene::SceneId;
use engine_core::spatial::{Transform, Vec2, Vec3};
use engine_core::vmath;
use engine_core::{Diagnostic, Errors, Module, Registry, Result};
use std::collections::BTreeMap;
use std::sync::Arc;
pub use sweep::SweepStats;

/// Stable error codes.
pub mod codes {
    /// A `Path` cannot be built (too few points, a point count that does not fit its kind,
    /// two points in a row at the same place).
    pub const PATH: &str = "path.path";
    /// A `PathSweep` cannot be built (outline, banks or size).
    pub const SWEEP: &str = "path.sweep";
}

/// How a [`Path`] runs between its points.
#[derive(Reflect, Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PathKind {
    /// Straight lines from point to point (corners stay sharp).
    #[default]
    Straight,
    /// A smooth curve through every point (centripetal Catmull-Rom).
    Smooth,
    /// Bezier segments: point, its out handle, the next point's in handle, the next point,
    /// and so on. Open: 3 per segment plus the last point; closed: 3 per segment.
    Handles,
}

/// A curve on this entity: roads, walls, rails, rivers, patrol routes, camera paths. Points
/// are in the entity's own space (its `Transform`, not its parents'); distances along it
/// are in the same units, so keep its scale 1 for metres.
#[derive(Component, Reflect, Debug, Clone, PartialEq)]
pub struct Path {
    pub points: Vec<Vec3>,
    /// The end joins the start.
    pub closed: bool,
    pub kind: PathKind,
}

/// How an [`OnPath`] entity behaves at the ends of an open path.
#[derive(Reflect, Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PathMode {
    /// Stops at the end and logs a `path_end` event.
    #[default]
    Once,
    /// Starts again from the other end (a closed path simply goes round).
    Loop,
    /// Turns round at each end (`speed` changes sign).
    BackAndForth,
}

/// Moves this entity along a path each tick (Logic stage, before physics): its
/// `Transform.translation` (and `Position`, if it has one) is set to the point `distance`
/// from the path's start, and `distance` grows by `speed` per second. A kinematic body
/// moved this way carries what stands on it.
#[derive(Component, Reflect, Debug, Clone, Copy, PartialEq)]
pub struct OnPath {
    /// The entity with the `Path`.
    pub path: SceneRef,
    /// Path units from the start.
    pub distance: f32,
    /// Path units per second; negative runs backwards.
    pub speed: f32,
    pub mode: PathMode,
    /// Turn to face along the path (local -Z forward, up as the path's +Y).
    pub face: bool,
}

/// A recipe beside a [`Path`]: a 2D outline swept along the path into the game mesh `mesh`
/// (draw it with `Model { asset: "mesh:<mesh>" }`, collide with a `TriMesh` collider of
/// the same name). Built in the path's own space; rebuilt when the path or this changes.
#[derive(Component, Reflect, Debug, Clone, PartialEq)]
pub struct PathSweep {
    /// Name of the game mesh made.
    pub mesh: String,
    /// The cross-section in path units, as seen looking along the path: `x` to the right,
    /// `y` up. Each edge faces to its left walking from one point to the next: list a road
    /// left to right, and a closed outline clockwise to face out. 2 to 256 points.
    pub outline: Vec<Vec2>,
    /// Texture u of each outline point (and of the first point again at the end of a closed
    /// outline). Empty: length along the outline over `uv_length`.
    pub u: Vec<f32>,
    /// The outline's last point joins its first (a tube, a wall with a top).
    pub closed: bool,
    /// Shared normals across outline points (round tubes); otherwise each edge is flat.
    pub smooth: bool,
    /// Close the two ends of an open path with flat caps (closed outlines only).
    pub caps: bool,
    /// Roll in degrees at each path point (each anchor of a path with handles), positive
    /// turning the right side down; interpolated by distance. Empty: no roll.
    pub banks: Vec<f32>,
    /// Path units between cross-sections on curves (0: 1).
    pub step: f32,
    /// Path units per texture repeat, along the path (v) and the outline (0: 1).
    pub uv_length: f32,
}

pub struct PathModule;

/// What the module built from the paths. Not simulation state.
#[derive(Resource, Default)]
pub struct PathWorld {
    curves: BTreeMap<Entity, Built>,
    sweeps: BTreeMap<Entity, Swept>,
}

struct Built {
    /// The `Path` change tick it was built from.
    changed: Tick,
    curve: Option<Arc<Curve>>,
}

struct Swept {
    path: Tick,
    recipe: Tick,
    mesh: String,
}

impl PathWorld {
    /// The built curve of a path entity, if it was built without error.
    pub fn curve(&self, e: Entity) -> Option<&Arc<Curve>> {
        self.curves.get(&e)?.curve.as_ref()
    }
}

impl Module for PathModule {
    fn name(&self) -> &'static str {
        "path"
    }

    fn register(&self, r: &mut Registry) {
        r.register_component::<Path>();
        r.register_component::<OnPath>();
        r.register_component::<PathSweep>();
    }

    fn add_systems(&self, schedule: &mut Schedule) {
        // Logic: after scripts (paths edited this tick), before physics (a platform moved
        // here carries its riders this tick, and a swept collider is current).
        schedule.add_systems(path_tick.in_set(engine_core::sets::LogicSet::Path));
    }

    fn init(&self, world: &mut World) -> Result<()> {
        world.remove_resource::<PathWorld>();
        world.insert_resource(PathAccess { at: path_at });
        let any = world
            .try_query::<&Path>()
            .is_some_and(|mut q| q.iter(world).next().is_some());
        if !any {
            return Ok(());
        }
        world.insert_resource(PathWorld::default());
        let errors = refresh(world);
        if errors.is_empty() {
            Ok(())
        } else {
            Err(Errors(errors))
        }
    }

    fn edited(&self, world: &mut World, _ids: &[u64]) -> Result<()> {
        world.get_resource_or_insert_with(PathWorld::default);
        let errors = refresh(world);
        if errors.is_empty() {
            Ok(())
        } else {
            Err(Errors(errors))
        }
    }
}

/// Builds a path's curve (pure; the module caches it).
pub fn build(path: &Path) -> std::result::Result<Curve, String> {
    let pts: Vec<[f32; 3]> = path.points.iter().map(|p| [p.x, p.y, p.z]).collect();
    Curve::new(&pts, path.closed, path.kind)
}

/// Builds the mesh a recipe makes along a path (pure; what the module stores in
/// `GameMeshes`, and what `mesh_sweep` writes to a `.glb`).
pub fn sweep_path(path: &Path, recipe: &PathSweep) -> std::result::Result<(GameMesh, SweepStats), String> {
    let curve = build(path)?;
    sweep::sweep(&curve, recipe)
}

/// Brings the built curves and meshes up to date with the components: builds what changed
/// since it was built, drops what is gone. Returns a diagnostic per path or recipe that
/// cannot be built. Does nothing in a world without [`PathWorld`].
pub fn refresh(world: &mut World) -> Vec<Diagnostic> {
    let mut errors = Vec::new();
    let Some(mut pw) = world.remove_resource::<PathWorld>() else {
        return errors;
    };
    // Curves: one change-tick check per path.
    let mut seen = Vec::new();
    let mut q = world.query::<(Entity, Ref<Path>, Option<&SceneId>)>();
    for (e, path, id) in q.iter(world) {
        seen.push(e);
        let changed = path.last_changed();
        if pw.curves.get(&e).is_some_and(|b| b.changed == changed) {
            continue;
        }
        let curve = match build(&path) {
            Ok(c) => Some(Arc::new(c)),
            Err(m) => {
                let mut d = Diagnostic::error(codes::PATH, m).component("Path").fix(
                    "see the `Path` component: points per kind, no two points in a row at the same place",
                );
                if let Some(id) = id {
                    d = d.entity(id.0);
                }
                errors.push(d);
                None
            }
        };
        pw.curves.insert(e, Built { changed, curve });
    }
    pw.curves.retain(|e, _| seen.contains(e));
    // Sweeps: rebuilt when the recipe or its path changed.
    let mut wanted: Vec<(Entity, Option<u64>, Tick, Tick)> = Vec::new();
    let mut q = world.query::<(Entity, Ref<PathSweep>, Option<&SceneId>)>();
    for (e, recipe, id) in q.iter(world) {
        let Some(built) = pw.curves.get(&e) else {
            continue; // a recipe without a path: nothing to sweep
        };
        wanted.push((e, id.map(|i| i.0), built.changed, recipe.last_changed()));
    }
    wanted.sort_by_key(|w| w.1);
    let mut names: BTreeMap<String, Entity> = BTreeMap::new();
    let mut made: Vec<(String, GameMesh)> = Vec::new();
    let mut gone: Vec<String> = Vec::new();
    for (e, id, path_tick, recipe_tick) in &wanted {
        let Some(recipe) = world.get::<PathSweep>(*e) else {
            continue;
        };
        let fail = |m: String| {
            let d = Diagnostic::error(codes::SWEEP, m).component("PathSweep");
            match id {
                Some(id) => d.entity(*id),
                None => d,
            }
        };
        if recipe.mesh.is_empty() {
            errors.push(fail("`mesh` is empty; name the game mesh to make".into()));
            continue;
        }
        if let Some(other) = names.insert(recipe.mesh.clone(), *e)
            && other != *e
        {
            errors.push(fail(format!(
                "another PathSweep already makes mesh `{}`",
                recipe.mesh
            )));
            continue;
        }
        let up_to_date = pw
            .sweeps
            .get(e)
            .is_some_and(|s| s.path == *path_tick && s.recipe == *recipe_tick && s.mesh == recipe.mesh);
        if up_to_date {
            continue;
        }
        if let Some(old) = pw.sweeps.remove(e)
            && old.mesh != recipe.mesh
        {
            gone.push(old.mesh);
        }
        let Some(curve) = pw.curve(*e) else { continue };
        match sweep::sweep(curve, recipe) {
            Ok((mesh, _)) => {
                made.push((recipe.mesh.clone(), mesh)); // the name outlives this borrow of the world
                pw.sweeps.insert(
                    *e,
                    Swept {
                        path: *path_tick,
                        recipe: *recipe_tick,
                        mesh: recipe.mesh.clone(), // kept to drop the mesh when the name changes
                    },
                );
            }
            Err(m) => {
                errors.push(fail(m));
                // Recorded as tried, so the same recipe is not swept and reported again every
                // tick; a change to the path or the recipe tries again. Any older mesh of the
                // name stays until then, and goes with the recipe.
                pw.sweeps.insert(
                    *e,
                    Swept {
                        path: *path_tick,
                        recipe: *recipe_tick,
                        mesh: recipe.mesh.clone(), // kept to drop the mesh when the name changes
                    },
                );
            }
        }
    }
    let keep: Vec<Entity> = wanted.iter().map(|w| w.0).collect();
    let dropped: Vec<Entity> = pw.sweeps.keys().filter(|e| !keep.contains(e)).copied().collect();
    for e in dropped {
        if let Some(s) = pw.sweeps.remove(&e) {
            gone.push(s.mesh);
        }
    }
    world.insert_resource(pw);
    let mut meshes = world.get_resource_or_insert_with(GameMeshes::default);
    for name in gone {
        if !made.iter().any(|(n, _)| *n == name) {
            meshes.remove(&name);
        }
    }
    for (name, mesh) in made {
        if let Err(m) = meshes.set(&name, mesh) {
            errors
                .push(Diagnostic::error(codes::SWEEP, format!("mesh `{name}`: {m}")).component("PathSweep"));
        }
    }
    errors
}

/// Where a path entity sits: translation, rotation, scale.
fn placement(world: &World, e: Entity) -> ([f32; 3], [f32; 4], [f32; 3]) {
    let t = world.get::<Transform>(e).copied().unwrap_or_default();
    let p = match world.get::<Position>(e) {
        Some(p) => [p.x, p.y, p.z],
        None => [t.translation.x, t.translation.y, t.translation.z],
    };
    let r = t.rotation;
    (p, [r.x, r.y, r.z, r.w], [t.scale.x, t.scale.y, t.scale.z])
}

/// A curve sample taken to world space.
fn to_world(place: &([f32; 3], [f32; 4], [f32; 3]), s: curve::Sample) -> ([f32; 3], [f32; 3]) {
    let (t, q, k) = place;
    let p = s.position;
    let pos = vmath::add(*t, vmath::qrot(*q, [p[0] * k[0], p[1] * k[1], p[2] * k[2]]));
    let d = s.tangent;
    let dir = vmath::norm(vmath::qrot(*q, [d[0] * k[0], d[1] * k[1], d[2] * k[2]])).unwrap_or(d);
    (pos, dir)
}

/// [`PathAccess::at`]: the cached curve when it is current, otherwise one built now.
fn path_at(world: &World, e: Entity, d: f64) -> Option<PathPoint> {
    let entity = world.get_entity(e).ok()?;
    let path = entity.get_ref::<Path>()?;
    let changed = path.last_changed();
    let cached = world
        .get_resource::<PathWorld>()
        .and_then(|w| w.curves.get(&e))
        .filter(|b| b.changed == changed)
        .and_then(|b| b.curve.as_ref().map(Arc::clone));
    let curve = match cached {
        Some(c) => c,
        None => Arc::new(build(&path).ok()?),
    };
    let (position, tangent) = to_world(&placement(world, e), curve.sample(d));
    Some(PathPoint {
        position,
        tangent,
        length: curve.length(),
    })
}

/// Entities the module works on: paths and their riders.
type PathOrRider = Or<(With<Path>, With<OnPath>)>;

/// `present` is kept by the system between ticks: building a query each tick allocates its
/// archetype lists in every scene, with paths or not.
fn path_tick(world: &mut World, present: &mut QueryState<(), PathOrRider>) {
    if !world.contains_resource::<PathWorld>() {
        if present.iter(world).next().is_none() {
            return;
        }
        world.insert_resource(PathWorld::default());
    }
    let tick = world.get_resource::<SimClock>().map_or(0, |c| c.tick);
    let mut events: Vec<(u64, &'static str, serde_json::Value)> = Vec::new();
    for d in refresh(world) {
        events.push((
            d.entity.unwrap_or(0),
            "path_error",
            serde_json::json!({ "code": d.code, "message": d.message }),
        ));
    }
    move_riders(world, &mut events);
    if events.is_empty() {
        return;
    }
    events.sort_by_key(|e| e.0);
    if let Some(mut log) = world.get_resource_mut::<EventLog>() {
        for (id, kind, detail) in events {
            log.push(tick, kind, Some(id), None, detail);
        }
    }
}

type Place = ([f32; 3], [f32; 4], [f32; 3]);

/// Moves every [`OnPath`] entity one tick along its path.
fn move_riders(world: &mut World, events: &mut Vec<(u64, &'static str, serde_json::Value)>) {
    let dt = f64::from(
        world
            .get_resource::<FixedStep>()
            .map_or(engine_core::builtin::DEFAULT_DT, |s| s.dt),
    );
    // The paths riders name, by scene id: their curve (shared) and where they sit.
    let wanted: Vec<u64> = {
        let mut q = world.query_filtered::<&OnPath, Without<Off>>();
        q.iter(world).map(|o| o.path.0).collect()
    };
    if wanted.is_empty() {
        return;
    }
    let mut paths: BTreeMap<u64, (Arc<Curve>, Place)> = BTreeMap::new();
    {
        let mut q = world.query_filtered::<(Entity, &SceneId), With<Path>>();
        let found: Vec<(Entity, u64)> = q
            .iter(world)
            .filter(|(_, id)| wanted.contains(&id.0))
            .map(|(e, id)| (e, id.0))
            .collect();
        let Some(pw) = world.get_resource::<PathWorld>() else {
            return;
        };
        for (e, id) in found {
            if let Some(c) = pw.curve(e) {
                paths.insert(id, (Arc::clone(c), placement(world, e)));
            }
        }
    }
    let mut q = world
        .query_filtered::<(&SceneId, &mut OnPath, &mut Transform, Option<&mut Position>), Without<Off>>();
    for (id, mut on, mut t, pos) in q.iter_mut(world) {
        let Some((curve, place)) = paths.get(&on.path.0) else {
            continue; // no such path, or one that cannot be built (reported as path_error)
        };
        let len = curve.length();
        let before = f64::from(on.distance);
        let mut d = before + f64::from(on.speed) * dt;
        let mut speed = on.speed;
        match on.mode {
            PathMode::Once => {
                d = d.clamp(0.0, len);
                let at_end = if speed >= 0.0 {
                    d >= len && before < len
                } else {
                    d <= 0.0 && before > 0.0
                };
                if at_end {
                    events.push((id.0, "path_end", serde_json::json!({ "path": on.path.0 })));
                }
            }
            PathMode::Loop => d = if len > 0.0 { d.rem_euclid(len) } else { 0.0 },
            PathMode::BackAndForth => {
                // One turn per tick at most: a step longer than the path stops at its end.
                if d > len {
                    d = 2.0 * len - d;
                    speed = -speed;
                } else if d < 0.0 {
                    d = -d;
                    speed = -speed;
                }
                d = d.clamp(0.0, len);
            }
        }
        let (position, mut dir) = to_world(place, curve.sample(d));
        // The way it moves on a back-and-forth path; along the path otherwise.
        if on.mode == PathMode::BackAndForth && speed < 0.0 {
            dir = vmath::scale(dir, -1.0);
        }
        on.distance = d as f32;
        on.speed = speed;
        t.translation = Vec3::new(position[0], position[1], position[2]);
        if on.face {
            let up = vmath::qrot(place.1, [0.0, 1.0, 0.0]);
            if let Some(q) = vmath::basis(up, dir) {
                t.rotation = engine_core::spatial::Quat {
                    x: q[0],
                    y: q[1],
                    z: q[2],
                    w: q[3],
                };
            }
        }
        if let Some(mut p) = pos {
            p.x = position[0];
            p.y = position[1];
            p.z = position[2];
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A sweep that cannot be built is reported once, not again every tick, and tried again
    /// when its recipe changes.
    #[test]
    fn a_failed_sweep_is_reported_once_until_it_changes() {
        let mut w = World::new();
        w.insert_resource(PathWorld::default());
        let points = [0.0, 10.0].map(|x| Vec3 { x, y: 0.0, z: 0.0 }).to_vec();
        let recipe = PathSweep {
            mesh: "m".into(),
            outline: [-1.0, 1.0].map(|x| Vec2 { x, y: 0.0 }).to_vec(),
            u: vec![],
            closed: false,
            smooth: false,
            caps: false,
            banks: vec![],
            step: 0.01,
            uv_length: 1.0,
        };
        let path = Path {
            points,
            closed: false,
            kind: PathKind::Smooth,
        };
        let e = w.spawn((path, recipe)).id();
        assert_eq!(refresh(&mut w).len(), 1);
        for _ in 0..3 {
            w.increment_change_tick();
            assert!(refresh(&mut w).is_empty());
        }
        if let Some(mut r) = w.get_mut::<PathSweep>(e) {
            r.step = 1.0;
        }
        w.increment_change_tick();
        assert!(refresh(&mut w).is_empty());
        assert!(w.resource::<GameMeshes>().get("m").is_some());
    }
}
