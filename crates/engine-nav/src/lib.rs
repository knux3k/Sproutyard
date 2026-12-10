//! Navigation for round and flat, changing worlds (decisions 0231, 0232, 0485): a
//! replacement for a baked navigation mesh that works on spheres, on flat 3D levels, in 2D,
//! on terrain made at run time, and while the world changes, for thousands of agents.
//!
//! - [`NavArea`] on an entity makes a flat rectangle of cells (3D: the entity's XZ plane,
//!   ground from downward box casts against colliders; 2D physics: the XY plane, cells
//!   blocked by colliders). Everything below works the same on it.
//! - [`NavSurface`] on a world's entity (centre and turn = its `Transform`) builds a
//!   cube-sphere cell grid ([`grid::Grid`]). After the first physics step (decision 0489)
//!   each cell probes the ground with the physics ray cast for its height and slope; a game
//!   with its own terrain function calls [`bake_with`] instead, and [`rebake`] after it
//!   edits terrain.
//! - [`NavObstacle`] blocks the cells around it. Moving, adding or removing one updates only
//!   the cells it covers, and only agents whose route crosses a changed cell plan again.
//! - [`NavAgent`] walks to `goal`. Agents with the same goal cell share one search; route
//!   searches and steering run on the job pool; each agent avoids the others. `Direct` agents
//!   are moved along the ground by navigation (cheapest, for crowds); `Intent` agents write a
//!   `MoveIntent` for a character controller (`PlanetCharacter`) or a game system.
//!
//! The grid and routes are plain integers and `+ - * / sqrt` floats, searched in a fixed
//! order, so a run is the same on every platform and thread count. Routes live in the module
//! state (saved in snapshots); [`NavAgentState`] is in the scene and the state hash.
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
#![deny(clippy::clone_on_ref_ptr)]

pub mod crowd;
mod debug;
pub mod grid;
pub mod search;
pub mod steer;

use bevy_ecs::prelude::*;
use bevy_reflect::Reflect;
use engine_core::active::Off;
use engine_core::builtin::{DEFAULT_DT, FixedStep, MoveIntent, SceneRef};
use engine_core::module::{
    OverlapQuery, PhysicsPlane, Pose, QueryFilter, QueryShape, RayCaster, RayFilter, ShapeCastQuery, Stage,
};
use engine_core::scene::SceneId;
use engine_core::spatial::{Transform, Vec3};
use engine_core::vmath::*;
use engine_core::{Diagnostic, Errors, Module, Registry, Result};
use engine_jobs::Jobs;
use grid::Grid;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, VecDeque};

/// Stable error codes.
pub mod codes {
    pub const SNAPSHOT: &str = "nav.snapshot";
    pub const NO_SURFACE: &str = "nav.no_surface";
    /// A `Crowd` has a value it cannot run with, or its state text cannot be read.
    pub const CROWD: &str = "nav.crowd";
}

/// A walkable round world. Put it on the world's entity; its `Transform` translation is the
/// centre and its rotation turns the grid with the world.
#[derive(Component, Reflect, Debug, Clone, Copy, PartialEq)]
pub struct NavSurface {
    /// Ground radius in metres where there is no terrain to probe.
    pub radius: f32,
    /// Cells per cube-face edge (6 × resolution² cells; 128 gives cells of about
    /// radius / 80 metres). 4 to 1024.
    pub resolution: u32,
    /// Steepest walkable ground as rise over run (1 = 45°).
    pub max_grade: f32,
    /// Ground is probed from `radius + probe` down to `radius - probe` (0 = no probing:
    /// a smooth sphere at `radius`).
    pub probe: f32,
    /// Ground below this distance from the centre is water and not walkable (0 = none).
    pub sea_level: f32,
    /// Extra metres added around every obstacle (agent body clearance).
    pub clearance: f32,
}

/// A walkable flat area (decision 0485): a rectangle of square cells placed by the entity's
/// `Transform`. In 3D it lies in the entity's XZ plane, centred on it, and each cell's ground
/// comes from a downward box cast against colliders (no hit: ground at the entity's height);
/// in 2D physics it lies in the XY plane and cells touched by a collider are blocked.
/// One ground height per cell: no bridges or floors over walkable ground, and an overhang
/// (a table top) counts as ground. Agents, obstacles, `rebake`, `nav_path` and `nav_agents`
/// take this entity like a `NavSurface`.
#[derive(Component, Reflect, Debug, Clone, Copy, PartialEq)]
pub struct NavArea {
    /// Metres, centred on the entity. 3D: width (x), height of the box searched for ground
    /// (y, half above and half below the entity), depth (z). 2D: width (x) and height (y).
    pub size: Vec3,
    /// Cell edge in metres (a 256 × 256 cell area is 65,536 cells).
    pub cell: f32,
    /// Steepest walkable ground as rise over run (1 = 45°). 3D only.
    pub max_grade: f32,
    /// Highest ground step between neighbouring cells that agents walk up or down. Cells
    /// next to a higher step (walls, ledges) are blocked. 3D only.
    pub step_height: f32,
    /// Metres kept free round walls, ledges, colliders (2D) and obstacles (agent body
    /// clearance).
    pub clearance: f32,
}

/// Blocks the surface cells within `radius` (plus the surface's clearance) of this entity's
/// `Transform` translation, while the entity exists.
#[derive(Component, Reflect, Debug, Clone, Copy, PartialEq)]
pub struct NavObstacle {
    /// The entity with the `NavSurface` or `NavArea`.
    pub surface: SceneRef,
    pub radius: f32,
}

#[derive(Reflect, Debug, Clone, Copy, PartialEq, Eq)]
pub enum NavDrive {
    /// Navigation moves the `Transform` along the ground (no physics body needed).
    Direct,
    /// Navigation writes a `MoveIntent`; something else moves the entity.
    Intent,
}

/// An agent that walks to `goal` over a `NavSurface` or a `NavArea`.
#[derive(Component, Reflect, Debug, Clone, Copy, PartialEq)]
pub struct NavAgent {
    /// The entity with the `NavSurface` or `NavArea`.
    pub surface: SceneRef,
    /// Destination in world space. Changing it plans a new route.
    pub goal: Vec3,
    /// False stands still (and drops the route).
    pub active: bool,
    /// Top speed in m/s.
    pub speed: f32,
    /// m/s².
    pub acceleration: f32,
    /// Body radius for avoidance, in metres.
    pub radius: f32,
    /// `Direct` only: height of the entity's origin above the ground (unused in 2D, where
    /// agents keep their z and rotation).
    pub height: f32,
    /// Counts as arrived within this many metres of the goal.
    pub arrive_distance: f32,
    pub drive: NavDrive,
}

/// Opt-in passing for a crowd (decisions 0490 and 0491), beside a [`NavAgent`]: the agent
/// takes route corners by sight, plans round jams and plans again when pushed off its route,
/// so that opposing streams pass instead of jamming in gaps and at corners. Steering itself
/// is the shared rule (decision 0232). Without this component the agent behaves, and scenes
/// hash, exactly as before.
#[derive(Component, Reflect, Debug, Clone, Copy, PartialEq)]
pub struct NavPassing {
    /// Metres from a route corner within which the agent takes it as passed once the corner
    /// after it is in sight for its whole body (0: only within its radius, as without
    /// passing).
    pub corner_sight: f32,
    /// Metres added to a route for each cell of a jam it crosses, when the agent has made no
    /// headway for a while and plans again (0: plans through jams as without passing).
    pub jam_cost: f32,
}

impl Default for NavPassing {
    fn default() -> Self {
        Self {
            corner_sight: 4.0,
            jam_cost: 4.0,
        }
    }
}

#[derive(Reflect, Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum NavStatus {
    #[default]
    Idle,
    /// Waiting for a route search (searches per tick are capped).
    Waiting,
    Moving,
    /// The goal cannot be reached; moving to the closest reachable place.
    Partial,
    Arrived,
    /// No route and no closer place (for example, standing inside a blocked area).
    Unreachable,
}

/// Navigation's view of an agent. Written by navigation.
#[derive(Component, Reflect, Debug, Clone, Copy, PartialEq, Default)]
pub struct NavAgentState {
    pub status: NavStatus,
    /// World-space velocity in m/s.
    pub velocity: Vec3,
    /// Route corners left before the goal.
    pub corners: u32,
}

/// Navigation tunables (optional resource; these defaults apply without it).
#[derive(Resource, Reflect, Debug, Clone, Copy, PartialEq)]
pub struct NavSettings {
    /// Route searches started per tick at most (agents beyond wait in order).
    pub searches_per_tick: u32,
    /// Cells one search may expand before it settles for the closest place.
    pub search_budget: u32,
    /// Agents closer than this (metres) are considered for avoidance.
    pub neighbour_distance: f32,
    /// Seconds ahead that avoidance looks.
    pub horizon: f32,
}

impl Default for NavSettings {
    fn default() -> Self {
        Self {
            searches_per_tick: 256,
            search_budget: 200_000,
            neighbour_distance: 3.0,
            horizon: 1.5,
        }
    }
}

pub struct NavModule;

/// What a surface was built from.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Kind {
    Round(NavSurface),
    /// `two_d`: physics runs in 2D, the area lies in the world XY plane.
    Flat {
        area: NavArea,
        two_d: bool,
    },
}

/// One surface's grid and placement.
struct Surface {
    grid: Grid,
    kind: Kind,
    pos: [f32; 3],
    /// Local to world turn (a 2D area adds a quarter turn about X: local XZ is world XY).
    rot: [f32; 4],
    /// The entity's own rotation (2D box probes are turned by it).
    own_rot: [f32; 4],
    /// Cells changed this tick (any change makes agents check their routes).
    dirty: bool,
    /// Cells blocked for being near a step (flat 3D areas) or near ground the probe found
    /// unwalkable (round surfaces baked after the physics step), stamped once into
    /// `grid.blocks`. Empty: the surface has no such ring.
    ledge: Vec<bool>,
    /// A surface waiting for its first probe: physics queries only see colliders after
    /// the first physics step, so the probe runs after it (`nav_bake`, Stage::Effects).
    /// Agents on it wait.
    pending: bool,
}

/// A quarter turn about -X: local +Z to world +Y, local +Y to world -Z.
const QUARTER_X: [f32; 4] = [
    -std::f32::consts::FRAC_1_SQRT_2,
    0.0,
    0.0,
    std::f32::consts::FRAC_1_SQRT_2,
];

impl Surface {
    fn clearance(&self) -> f32 {
        match self.kind {
            Kind::Round(spec) => spec.clearance,
            Kind::Flat { area, .. } => area.clearance,
        }
    }
    fn two_d(&self) -> bool {
        matches!(self.kind, Kind::Flat { two_d: true, .. })
    }
    fn to_local(&self, p: [f32; 3]) -> [f32; 3] {
        qrot(qconj(self.rot), sub(p, self.pos))
    }
    fn to_world(&self, p: [f32; 3]) -> [f32; 3] {
        add(self.pos, qrot(self.rot, p))
    }
    /// Local point on the ground (plus `lift`) under local direction `d` (sphere) or local
    /// point `d` (flat).
    fn on_ground(&self, d: [f32; 3], lift: f32) -> [f32; 3] {
        if self.grid.is_flat() {
            return [d[0], self.grid.ground(d) + lift, d[2]];
        }
        let u = norm(d).unwrap_or([0.0, 1.0, 0.0]);
        scale(u, self.grid.ground(u) + lift)
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
struct AgentRt {
    surface: u64,
    goal_bits: [u32; 3],
    /// Route corners (cells), the goal last.
    route: Vec<u32>,
    next: u32,
    goal_local: [f32; 3],
    stuck: u16,
    planned: bool,
    partial: bool,
    arrived: bool,
    /// The goal's own cell is open (otherwise the route ends at the nearest open cell).
    exact: bool,
    /// Blocked off the cell-centre line: walk back to this cell's centre first (from there
    /// the next corner is in sight).
    recentre: Option<u32>,
    /// In the search queue.
    queued: bool,
}

#[derive(Clone, Debug)]
struct ObstacleRt {
    surface: u64,
    key: [u32; 5],
    cells: Vec<u32>,
}

/// Saved per surface: the baked weights and heights (they may have been edited).
#[derive(Serialize, Deserialize)]
struct SavedSurface {
    base: Vec<u8>,
    height: Vec<f32>,
}

#[derive(Serialize, Deserialize)]
struct Saved {
    agents: BTreeMap<u64, AgentRt>,
    queue: VecDeque<u64>,
    surfaces: BTreeMap<u64, SavedSurface>,
}

/// Navigation's runtime: grids, obstacle stamps, routes. Not a scene resource.
#[derive(Resource, Default)]
pub struct NavWorld {
    surfaces: BTreeMap<u64, Surface>,
    /// Agent ids in order, and their runtime at the same index.
    ids: Vec<u64>,
    rts: Vec<AgentRt>,
    obstacles: BTreeMap<u64, ObstacleRt>,
    /// Agents waiting for a search, oldest first.
    queue: VecDeque<u64>,
    /// After a restore, obstacles are stamped again without counting as a change.
    quiet_restamp: bool,
}

impl NavWorld {
    /// The grid of a surface or area entity, if built.
    pub fn grid(&self, surface: u64) -> Option<&Grid> {
        self.surfaces.get(&surface).map(|s| &s.grid)
    }
}

impl Module for NavModule {
    fn name(&self) -> &'static str {
        "nav"
    }

    fn register(&self, r: &mut Registry) {
        r.register_resource::<NavSettings>();
        r.register_component::<NavSurface>();
        r.register_component::<NavArea>();
        r.register_component::<NavObstacle>();
        r.register_component::<NavAgent>();
        r.register_component::<NavAgentState>();
        r.register_component::<NavPassing>();
    }

    fn add_systems(&self, schedule: &mut Schedule) {
        schedule.add_systems(nav_tick.in_set(Stage::Logic));
        schedule.add_systems(nav_bake.in_set(Stage::Effects));
    }

    /// The navigation world exists only when the built world had a surface or an area (decision
    /// 0351).
    fn reload_on_edit(&self) -> &'static [&'static str] {
        &["NavSurface", "NavArea"]
    }

    fn init(&self, world: &mut World) -> Result<()> {
        debug::install(world);
        // A hand pointing at an agent says so (decision 0517).
        engine_core::module::HitKinds::add(world, |w, e| {
            w.get::<NavAgent>(e).map(|_| engine_core::module::HitKind::Agent)
        });
        world.remove_resource::<NavWorld>();
        let any = world
            .try_query::<&NavSurface>()
            .is_some_and(|mut q| q.iter(world).next().is_some())
            || world
                .try_query::<&NavArea>()
                .is_some_and(|mut q| q.iter(world).next().is_some());
        if !any {
            return Ok(());
        }
        if !world.contains_resource::<Jobs>() {
            world.insert_resource(Jobs::shared());
        }
        let mut nav = NavWorld::default();
        sync_surfaces(world, &mut nav);
        world.insert_resource(nav);
        Ok(())
    }

    fn save(&self, world: &World) -> Option<Vec<u8>> {
        let nav = world.get_resource::<NavWorld>()?;
        let saved = Saved {
            agents: nav.ids.iter().copied().zip(nav.rts.iter().cloned()).collect(),
            queue: nav.queue.clone(),
            surfaces: nav
                .surfaces
                .iter()
                .map(|(id, s)| {
                    (
                        *id,
                        SavedSurface {
                            base: s.grid.base.clone(),
                            height: s.grid.height.clone(),
                        },
                    )
                })
                .collect(),
        };
        postcard::to_allocvec(&saved).ok()
    }

    fn load(&self, world: &mut World, bytes: &[u8]) -> Result<()> {
        let saved: Saved = postcard::from_bytes(bytes).map_err(|e| {
            Errors::from(Diagnostic::error(
                codes::SNAPSHOT,
                format!("cannot restore navigation state: {e}"),
            ))
        })?;
        let mut nav = world.remove_resource::<NavWorld>().unwrap_or_default();
        for (id, s) in saved.surfaces {
            if let Some(surf) = nav.surfaces.get_mut(&id)
                && surf.grid.base.len() == s.base.len()
            {
                surf.grid.base = s.base;
                surf.grid.height = s.height;
                surf.grid.blocks.fill(0);
                surf.pending = false;
                if !surf.ledge.is_empty() {
                    surf.ledge.fill(false);
                    update_ledges(surf, None);
                    update_walls(surf, None);
                }
            }
        }
        // A snapshot is taken between ticks, when nothing is marked changed.
        for surf in nav.surfaces.values_mut() {
            surf.dirty = false;
        }
        nav.obstacles.clear();
        nav.ids = saved.agents.keys().copied().collect();
        nav.rts = saved.agents.into_values().collect();
        nav.queue = saved.queue;
        nav.quiet_restamp = true;
        world.insert_resource(nav);
        Ok(())
    }
}

/// Builds grids for new surfaces (probing the ground), drops removed ones, and follows
/// moving ones.
fn sync_surfaces(world: &mut World, nav: &mut NavWorld) {
    let mut found: Vec<(u64, Kind, Transform)> = world
        .query::<(&SceneId, &NavSurface, Option<&Transform>)>()
        .iter(world)
        .map(|(id, s, t)| (id.0, Kind::Round(*s), t.copied().unwrap_or_default()))
        .collect();
    let two_d = world.get_resource::<PhysicsPlane>().is_some_and(|p| p.two_d);
    let mut areas: Vec<(u64, Kind, Transform)> = world
        .query::<(&SceneId, &NavArea, Option<&Transform>)>()
        .iter(world)
        .map(|(id, a, t)| {
            (
                id.0,
                Kind::Flat { area: *a, two_d },
                t.copied().unwrap_or_default(),
            )
        })
        .collect();
    if !areas.is_empty() {
        // An entity with both is a round surface.
        let round: BTreeSet<u64> = found.iter().map(|f| f.0).collect();
        areas.retain(|a| !round.contains(&a.0));
        found.append(&mut areas);
    }
    found.sort_by_key(|f| f.0);
    let ids: BTreeSet<u64> = found.iter().map(|f| f.0).collect();
    nav.surfaces.retain(|id, _| ids.contains(id));
    for (id, kind, t) in found {
        let pos = [t.translation.x, t.translation.y, t.translation.z];
        let own_rot = qnorm([t.rotation.x, t.rotation.y, t.rotation.z, t.rotation.w]);
        let rot = match kind {
            Kind::Flat { two_d: true, .. } => qmul(own_rot, QUARTER_X),
            _ => own_rot,
        };
        if let Some(s) = nav.surfaces.get_mut(&id)
            && s.kind == kind
        {
            s.pos = pos;
            s.rot = rot;
            s.own_rot = own_rot;
            continue;
        }
        let grid = match kind {
            Kind::Round(spec) => Grid::new(spec.resolution, spec.radius),
            Kind::Flat { area, two_d } => {
                let depth = if two_d { area.size.y } else { area.size.z };
                let cells = |m: f32| (m / area.cell.max(1e-3)).ceil().max(1.0) as u32;
                Grid::flat(cells(area.size.x), cells(depth), area.cell, area.step_height)
            }
        };
        let ledge = match kind {
            Kind::Flat { two_d: false, .. } => vec![false; grid.cells()],
            Kind::Round(spec) if spec.probe > 0.0 && world.contains_resource::<PhysicsPlane>() => {
                vec![false; grid.cells()]
            }
            _ => Vec::new(),
        };
        let mut s = Surface {
            grid,
            kind,
            pos,
            rot,
            own_rot,
            dirty: true,
            ledge,
            pending: false,
        };
        match kind {
            // With physics, the ray casts see colliders only after the first physics step
            // (decision 0489): baked then, by `nav_bake`, like a flat area.
            Kind::Round(spec) if spec.probe > 0.0 && world.contains_resource::<PhysicsPlane>() => {
                s.pending = true;
            }
            Kind::Round(spec) if spec.probe > 0.0 => {
                let all: Vec<u32> = (0..s.grid.cells() as u32).collect();
                probe_cells(world, &mut s, &all);
            }
            Kind::Round(spec) if spec.sea_level > spec.radius => s.grid.base.fill(0),
            Kind::Round(_) => {}
            Kind::Flat { .. } if world.contains_resource::<PhysicsPlane>() => s.pending = true,
            Kind::Flat { .. } => {
                let all: Vec<u32> = (0..s.grid.cells() as u32).collect();
                probe_flat(world, &mut s, &all);
                update_ledges(&mut s, None);
            }
        }
        // Obstacles of a rebuilt surface are stamped again.
        nav.obstacles.retain(|_, o| o.surface != id);
        nav.surfaces.insert(id, s);
    }
}

/// Probes the ground of a round surface's `cells` with the physics ray cast (in parallel,
/// results in order). Flat areas go to [`probe_flat`].
fn probe_cells(world: &World, s: &mut Surface, cells: &[u32]) {
    let Kind::Round(spec) = s.kind else {
        probe_flat(world, s, cells);
        return;
    };
    let caster = world.get_resource::<RayCaster>().map(|r| r.0);
    let jobs = world.get_resource::<Jobs>().cloned().unwrap_or_default();
    let grid = &s.grid;
    let (pos, rot) = (s.pos, s.rot);
    let results: Vec<Vec<(f32, u8)>> = jobs.map_chunks_heavy(cells.len(), 512, |range| {
        cells[range]
            .iter()
            .map(|&c| {
                let d = grid.centre[c as usize];
                let world_up = qrot(rot, d);
                let origin = add(pos, scale(world_up, spec.radius + spec.probe));
                let hit = caster.and_then(|cast| {
                    cast(
                        world,
                        origin,
                        scale(world_up, -1.0),
                        2.0 * spec.probe,
                        RayFilter {
                            exclude: None,
                            skip_sensors: true,
                        },
                    )
                });
                match hit {
                    None => (spec.radius, walk_weight(spec, spec.radius, 1.0)),
                    Some(h) if h.distance <= 0.0 => (spec.radius + spec.probe, 0),
                    Some(h) => {
                        let height = len(sub(h.point, pos));
                        let cos = dot(h.normal, world_up);
                        (height, walk_weight(spec, height, cos))
                    }
                }
            })
            .collect()
    });
    for (&c, (h, w)) in cells.iter().zip(results.into_iter().flatten()) {
        s.grid.height[c as usize] = h;
        s.grid.base[c as usize] = w;
    }
    s.dirty = true;
}

/// Weight of ground at `height` whose normal makes cosine `cos` with up.
fn walk_weight(spec: NavSurface, height: f32, cos: f32) -> u8 {
    if spec.sea_level > 0.0 && height < spec.sea_level {
        return 0;
    }
    grade_weight(spec.max_grade, cos)
}

/// 1 when ground whose normal makes cosine `cos` with up is no steeper than `max_grade`, else
/// 0 (no trigonometry: grade² = (1 - cos²) / cos²).
fn grade_weight(max_grade: f32, cos: f32) -> u8 {
    if cos <= 0.0 {
        return 0;
    }
    let g2 = max_grade * max_grade;
    if 1.0 - cos * cos > g2 * cos * cos { 0 } else { 1 }
}

/// Probes a flat area's `cells` with the physics box cast (in parallel, results in order).
/// 3D: a thin box of the cell's footprint falls from the top of the area; the first collider
/// it meets is the ground (none: ground at height 0; touching at the top: blocked). 2D: a box
/// of the cell grown by the clearance; any collider touching it blocks the cell. Without
/// physics every cell is open at height 0.
fn probe_flat(world: &World, s: &mut Surface, cells: &[u32]) {
    let Kind::Flat { area, two_d } = s.kind else {
        return;
    };
    s.dirty = true;
    let queries = (
        world.get_resource::<PhysicsPlane>(),
        world.get_resource::<ShapeCastQuery>().map(|q| q.0),
        world.get_resource::<OverlapQuery>().map(|q| q.0),
    );
    let (Some(_), Some(cast), Some(overlap)) = queries else {
        for &c in cells {
            s.grid.height[c as usize] = 0.0;
            s.grid.base[c as usize] = 1;
        }
        return;
    };
    let jobs = world.get_resource::<Jobs>().cloned().unwrap_or_default();
    let grid = &s.grid;
    let cell = grid.min_step;
    let (pos, rot, own_rot) = (s.pos, s.rot, s.own_rot);
    let filter = QueryFilter {
        exclude: None,
        skip_sensors: true,
        layers: 0,
    };
    let top = area.size.y * 0.5;
    let hy = (cell * 0.05).min(0.05);
    let up = qrot(rot, [0.0, 1.0, 0.0]);
    let results: Vec<Vec<(f32, u8)>> = jobs.map_chunks_heavy(cells.len(), 256, |range| {
        cells[range]
            .iter()
            .map(|&c| {
                let p = grid.centre[c as usize];
                if two_d {
                    let half = cell * 0.49 + area.clearance;
                    let shape = QueryShape::Cuboid {
                        half_extents: [half, half, 1.0],
                    };
                    let at = Pose {
                        position: add(pos, qrot(rot, p)),
                        rotation: own_rot,
                    };
                    let hit = overlap(world, shape, at, filter).is_ok_and(|v| !v.is_empty());
                    return (0.0, if hit { 0 } else { 1 });
                }
                let start = Pose {
                    position: add(pos, qrot(rot, [p[0], top - hy, p[2]])),
                    rotation: rot,
                };
                let shape = QueryShape::Cuboid {
                    half_extents: [cell * 0.49, hy, cell * 0.49],
                };
                let reach = (area.size.y - 2.0 * hy).max(0.0);
                match cast(world, shape, start, scale(up, -1.0), reach, filter)
                    .ok()
                    .flatten()
                {
                    None => (0.0, 1),
                    Some(h) if h.distance <= 0.0 => (top, 0),
                    Some(h) => (
                        top - 2.0 * hy - h.distance,
                        grade_weight(area.max_grade, dot(h.normal, up)),
                    ),
                }
            })
            .collect()
    });
    for (&c, (h, w)) in cells.iter().zip(results.into_iter().flatten()) {
        s.grid.height[c as usize] = h;
        s.grid.base[c as usize] = w;
    }
}

/// Probes surfaces built this tick (flat areas, and round ones that probe in a physics scene),
/// after the physics step (Stage::Effects): only then do physics queries see the scene's
/// colliders.
fn nav_bake(world: &mut World) {
    let Some(mut nav) = world.remove_resource::<NavWorld>() else {
        return;
    };
    for s in nav.surfaces.values_mut().filter(|s| s.pending) {
        let all: Vec<u32> = (0..s.grid.cells() as u32).collect();
        probe_cells(world, s, &all);
        update_ledges(s, None);
        update_walls(s, None);
        s.pending = false;
    }
    world.insert_resource(nav);
}

/// Flat 3D areas: blocks the cells within the clearance of a step higher than `step_height`
/// (walls, ledges, both sides), in a cell rectangle (`None`: all). Changes go into
/// `grid.blocks` as one stamp per cell, so obstacles keep their own counts.
fn update_ledges(s: &mut Surface, rect: Option<[u32; 4]>) {
    let Kind::Flat { area, two_d: false } = s.kind else {
        return;
    };
    let grid::Shape::Flat { w, h, cell, step, .. } = s.grid.shape else {
        return;
    };
    let [i0, j0, i1, j1] = rect.unwrap_or([0, 0, w - 1, h - 1]);
    let k = (area.clearance / cell).ceil().max(0.0) as i64;
    let r2 = area.clearance * area.clearance;
    let g = &s.grid;
    let is_ledge = |c: u32| {
        let hc = g.height[c as usize];
        g.nbr[c as usize]
            .iter()
            .any(|&o| o != grid::NONE && (g.height[o as usize] - hc).abs() > step)
    };
    let mut changes: Vec<(u32, bool)> = Vec::new();
    for j in j0..=j1.min(h - 1) {
        for i in i0..=i1.min(w - 1) {
            let mut near = false;
            'scan: for dj in -k..=k {
                for di in -k..=k {
                    let (ni, nj) = (i as i64 + di, j as i64 + dj);
                    if ni < 0 || nj < 0 || ni >= w as i64 || nj >= h as i64 {
                        continue;
                    }
                    let d2 = ((di * di + dj * dj) as f32) * cell * cell;
                    if (di != 0 || dj != 0) && d2 > r2 {
                        continue;
                    }
                    if is_ledge(nj as u32 * w + ni as u32) {
                        near = true;
                        break 'scan;
                    }
                }
            }
            let c = j * w + i;
            if near != s.ledge[c as usize] {
                changes.push((c, near));
            }
        }
    }
    for (c, near) in changes {
        let b = &mut s.grid.blocks[c as usize];
        *b = if near {
            b.saturating_add(1)
        } else {
            b.saturating_sub(1)
        };
        s.ledge[c as usize] = near;
        s.dirty = true;
    }
}

/// Round surfaces baked after the physics step (decision 0489): blocks the cells within the
/// clearance of a cell the probe found unwalkable (a wall, a cliff, water), as flat areas do
/// next to steps, so agents keep their bodies off walls. One stamp per cell in `grid.blocks`,
/// remembered in `ledge`. `around`: re-check only near a local direction and radius in metres
/// (a rebake); `None`: every cell.
fn update_walls(s: &mut Surface, around: Option<([f32; 3], f32)>) {
    if s.ledge.is_empty() || s.grid.is_flat() {
        return;
    }
    let clearance = s.clearance();
    let g = &s.grid;
    // Mean cell edge in metres (a cube face's quarter circle over n cells).
    let edge = g.radius * std::f32::consts::FRAC_PI_2 / g.n.max(1) as f32;
    // The wall may stand anywhere in its cell: measure from the cell's near side, not its
    // centre (with a clearance under a cell, the next cells are still kept off it).
    let reach = clearance + 0.5 * edge;
    let margin = 2.0 * edge;
    // Cells whose ring may change (`None`: the same as `sources`), and the unwalkable cells
    // that can reach them.
    let (check, sources): (Option<Vec<u32>>, Vec<u32>) = match around {
        None => (None, (0..g.cells() as u32).collect()),
        Some((d, r)) => (
            Some(g.cells_within(d, r + reach + margin)),
            g.cells_within(d, r + 2.0 * (reach + margin)),
        ),
    };
    let check = check.as_deref().unwrap_or(&sources);
    // One flag per cell of the grid: a bake or rebake is rare, and this keeps it a plain array.
    let mut near = vec![false; g.cells()];
    for &b in sources.iter().filter(|&&b| g.base[b as usize] == 0) {
        for o in g.cells_within(g.centre[b as usize], reach) {
            near[o as usize] = true;
        }
    }
    let changes: Vec<(u32, bool)> = check
        .iter()
        .map(|&c| (c, near[c as usize] && g.base[c as usize] != 0))
        .filter(|&(c, want)| want != s.ledge[c as usize])
        .collect();
    for (c, want) in changes {
        let b = &mut s.grid.blocks[c as usize];
        *b = if want {
            b.saturating_add(1)
        } else {
            b.saturating_sub(1)
        };
        s.ledge[c as usize] = want;
        s.dirty = true;
    }
}

/// Probes the ground again around a world point (after terrain or colliders changed):
/// cells within `radius` metres on a round surface; on a flat area every cell of the tiles
/// (16 × 16 cells) within `radius` plus the clearance, and the step-clearance ring round them.
/// Nothing outside changes. Agents whose routes cross changed cells plan again.
pub fn rebake(world: &mut World, surface: u64, centre: [f32; 3], radius: f32) -> Result<()> {
    let Some(mut nav) = world.remove_resource::<NavWorld>() else {
        return Err(no_surface(surface));
    };
    let out = match nav.surfaces.get_mut(&surface) {
        // Baked in full after this tick's physics step.
        Some(s) if s.pending => Ok(()),
        Some(s) if s.grid.is_flat() => {
            rebake_flat(world, s, s.to_local(centre), radius);
            Ok(())
        }
        Some(s) => {
            let local = s.to_local(centre);
            let cells = s.grid.cells_within(local, radius);
            probe_cells(world, s, &cells);
            update_walls(s, Some((local, radius)));
            Ok(())
        }
        None => Err(no_surface(surface)),
    };
    world.insert_resource(nav);
    out
}

/// The tiles of a flat area within `radius` (plus clearance and a cell) of local point `p`:
/// probed again, then steps re-checked one clearance further out.
fn rebake_flat(world: &World, s: &mut Surface, p: [f32; 3], radius: f32) {
    let grid::Shape::Flat { w, h, cell, .. } = s.grid.shape else {
        return;
    };
    let r = radius.max(0.0) + s.clearance() + cell;
    let at = |x: f32, z: f32| {
        let c = s.grid.cell_of([x, 0.0, z]);
        (c % w, c / w)
    };
    let (i0, j0) = at(p[0] - r, p[2] - r);
    let (i1, j1) = at(p[0] + r, p[2] + r);
    let t = grid::TILE;
    let (i0, j0) = (i0 / t * t, j0 / t * t);
    let (i1, j1) = (((i1 / t + 1) * t).min(w) - 1, ((j1 / t + 1) * t).min(h) - 1);
    let cells: Vec<u32> = (j0..=j1)
        .flat_map(|j| (i0..=i1).map(move |i| j * w + i))
        .collect();
    probe_flat(world, s, &cells);
    let k = (s.clearance() / cell).ceil() as u32 + 1;
    update_ledges(
        s,
        Some([i0.saturating_sub(k), j0.saturating_sub(k), i1 + k, j1 + k]),
    );
}

/// Sets every cell from a game's own terrain function, given the cell's local unit
/// direction (round surface) or local centre at height 0 (flat area): `(ground distance from
/// centre or local height, weight)` with weight 0 = blocked, 1 = normal, up to 255 = dearer
/// (paths avoid it). For terrain that is a function, not colliders.
pub fn bake_with(world: &mut World, surface: u64, f: impl Fn([f32; 3]) -> (f32, u8) + Sync) -> Result<()> {
    let Some(mut nav) = world.remove_resource::<NavWorld>() else {
        return Err(no_surface(surface));
    };
    let jobs = world.get_resource::<Jobs>().cloned().unwrap_or_default();
    let out = match nav.surfaces.get_mut(&surface) {
        Some(s) => {
            let grid = &s.grid;
            let vals: Vec<Vec<(f32, u8)>> =
                jobs.map_chunks_heavy(grid.cells(), 4096, |r| r.map(|c| f(grid.centre[c])).collect());
            for (c, (h, w)) in vals.into_iter().flatten().enumerate() {
                s.grid.height[c] = h;
                s.grid.base[c] = w;
            }
            s.dirty = true;
            // The game's own terrain wins over a probe still waiting for the physics step.
            s.pending = false;
            update_ledges(s, None);
            Ok(())
        }
        None => Err(no_surface(surface)),
    };
    world.insert_resource(nav);
    out
}

/// A route between two world points on a surface (corner points in world space, on the
/// ground), and whether it reaches `to`. For tools and scripts; agents plan by themselves.
pub fn find_path(world: &World, surface: u64, from: [f32; 3], to: [f32; 3]) -> Option<(Vec<[f32; 3]>, bool)> {
    let nav = world.get_resource::<NavWorld>()?;
    let s = nav.surfaces.get(&surface).filter(|s| !s.pending)?;
    let settings = world.get_resource::<NavSettings>().copied().unwrap_or_default();
    let a = s.grid.cell_of(s.to_local(from));
    let goal_local = s.to_local(to);
    let b = search::nearest_open(&s.grid, s.grid.cell_of(goal_local), 256)?;
    let r = search::astar(&s.grid, a, b, settings.search_budget);
    let cells = search::smooth(&s.grid, &r.cells);
    let mut pts: Vec<[f32; 3]> = cells
        .iter()
        .map(|c| s.to_world(s.on_ground(s.grid.centre[*c as usize], 0.0)))
        .collect();
    if r.complete
        && let Some(last) = pts.last_mut()
    {
        *last = s.to_world(s.on_ground(goal_local, 0.0));
    }
    Some((pts, r.complete))
}

fn no_surface(id: u64) -> Errors {
    Diagnostic::error(
        codes::NO_SURFACE,
        format!("entity {id} has no built NavSurface or NavArea"),
    )
    .entity(id)
    .fix("add a NavSurface (round world) or NavArea (flat or 2D) component to the entity")
    .into()
}

/// Updates obstacle stamps; returns nothing, marks surfaces dirty.
fn sync_obstacles(world: &mut World, nav: &mut NavWorld) {
    let mut found: Vec<(u64, NavObstacle, [f32; 3])> = world
        // An off obstacle stops blocking (decision 0342).
        .query_filtered::<(&SceneId, &NavObstacle, Option<&Transform>), Without<Off>>()
        .iter(world)
        .map(|(id, o, t)| {
            let t = t.copied().unwrap_or_default().translation;
            (id.0, *o, [t.x, t.y, t.z])
        })
        .collect();
    found.sort_by_key(|f| f.0);
    let quiet = std::mem::take(&mut nav.quiet_restamp);
    let ids: BTreeSet<u64> = found.iter().map(|f| f.0).collect();
    let gone: Vec<u64> = nav
        .obstacles
        .keys()
        .filter(|k| !ids.contains(k))
        .copied()
        .collect();
    for id in gone {
        if let Some(o) = nav.obstacles.remove(&id) {
            unstamp(nav, &o);
        }
    }
    for (id, ob, p) in found {
        let key = [
            p[0].to_bits(),
            p[1].to_bits(),
            p[2].to_bits(),
            ob.radius.to_bits(),
            0,
        ];
        if let Some(old) = nav.obstacles.get(&id) {
            if old.key == key && old.surface == ob.surface.0 {
                continue;
            }
            if let Some(old) = nav.obstacles.remove(&id) {
                unstamp(nav, &old);
            }
        }
        let Some(s) = nav.surfaces.get_mut(&ob.surface.0) else {
            continue;
        };
        let cells = s.grid.cells_within(s.to_local(p), ob.radius + s.clearance());
        for &c in &cells {
            s.grid.blocks[c as usize] = s.grid.blocks[c as usize].saturating_add(1);
        }
        if !quiet {
            s.dirty = true;
        }
        nav.obstacles.insert(
            id,
            ObstacleRt {
                surface: ob.surface.0,
                key,
                cells,
            },
        );
    }
}

fn unstamp(nav: &mut NavWorld, o: &ObstacleRt) {
    if let Some(s) = nav.surfaces.get_mut(&o.surface) {
        for &c in &o.cells {
            s.grid.blocks[c as usize] = s.grid.blocks[c as usize].saturating_sub(1);
        }
        s.dirty = true;
    }
}

/// An agent gathered for this tick.
#[derive(Clone, Copy)]
struct AgentIn {
    id: u64,
    entity: Entity,
    agent: NavAgent,
    pass: Option<NavPassing>,
    /// In the frame of its surface's cell (decision 0379; the agent's own frame without cell
    /// positions).
    pos: [f32; 3],
    vel: [f32; 3],
    /// The agent's cell and its surface's, when they differ: the way back after moving.
    cells: Option<([i32; 3], [i32; 3])>,
}

/// A search job: one goal cell on one surface, the agents (indices) heading there.
struct Job {
    surface: u64,
    goal: u32,
    starts: Vec<u32>,
    agents: Vec<usize>,
    /// A jammed agent's own search: cells round the jam, sorted, and the extra cost of
    /// stepping into one, in millimetres at weight 1 (decision 0491).
    avoid: Vec<u32>,
    penalty: u64,
}

/// The cells a jammed agent `i` should route round (decision 0491), sorted: those under and
/// next to neighbours (within the buckets round it) that are not walking its way toward
/// `corner`, its next route corner.
fn jam_cells(
    s: &Surface,
    bodies: &[steer::Body],
    buckets: &steer::Buckets,
    i: usize,
    corner: [f32; 3],
) -> Vec<u32> {
    let me = bodies[i];
    let to = sub(corner, me.pos);
    let Some(dir) = norm(sub(to, scale(me.up, dot(to, me.up)))) else {
        return Vec::new();
    };
    let dirs = |p: [f32; 3]| {
        if s.grid.is_flat() {
            p
        } else {
            norm(p).unwrap_or(me.up)
        }
    };
    let mut out = Vec::new();
    buckets.around(me.surface, me.pos, |j| {
        let o = bodies[j as usize];
        if j as usize == i || dot(o.vel, dir) > JAM_SPEED {
            return;
        }
        let c = s.grid.cell_of(dirs(o.pos));
        out.push(c);
        out.extend(
            s.grid.nbr[c as usize]
                .iter()
                .copied()
                .filter(|&n| n != grid::NONE),
        );
    });
    out.sort_unstable();
    out.dedup();
    out
}

/// A neighbour slower than this (m/s) along an agent's way is part of a jam.
const JAM_SPEED: f32 = 0.5;

/// Per-agent result of the target phase.
#[derive(Clone, Copy)]
struct Aim {
    status: NavStatus,
    target: Option<[f32; 3]>,
    last: bool,
    next: u32,
    recentre: Option<u32>,
}

/// Per-agent result of the move phase.
#[derive(Clone, Copy)]
struct Moved {
    /// World-space velocity.
    vel: [f32; 3],
    /// `Direct` agents: new world position and rotation.
    place: Option<([f32; 3], Option<[f32; 4]>)>,
    /// Blocked: walk back to this cell's centre.
    blocked: Option<u32>,
}

/// Lines `nav.rts` up with this tick's sorted agent ids, keeping known agents' runtime.
fn align(nav: &mut NavWorld, ids: &[u64]) {
    if nav.ids == ids {
        return;
    }
    let mut old: BTreeMap<u64, AgentRt> = std::mem::take(&mut nav.ids)
        .into_iter()
        .zip(std::mem::take(&mut nav.rts))
        .collect();
    nav.rts = ids.iter().map(|id| old.remove(id).unwrap_or_default()).collect();
    nav.ids = ids.to_vec();
    let live: BTreeSet<u64> = ids.iter().copied().collect();
    nav.queue.retain(|id| live.contains(id));
}

/// The navigation step (Stage::Logic, before physics).
fn nav_tick(world: &mut World) {
    let Some(mut nav) = world.remove_resource::<NavWorld>() else {
        return;
    };
    let settings = world.get_resource::<NavSettings>().copied().unwrap_or_default();
    let dt = world.get_resource::<FixedStep>().map_or(DEFAULT_DT, |s| s.dt);
    let jobs = world.get_resource::<Jobs>().cloned().unwrap_or_default();
    sync_surfaces(world, &mut nav);
    sync_obstacles(world, &mut nav);

    // Cells of surfaces (decision 0379): an agent moves in its surface's cell's frame.
    let cell_m = engine_core::frame::cell_m(world);
    let surface_cells: BTreeMap<u64, [i32; 3]> = match cell_m {
        None => BTreeMap::new(),
        Some(_) => world
            .query_filtered::<(&SceneId, &engine_core::frame::CellPosition), With<NavSurface>>()
            .iter(world)
            .map(|(id, c)| (id.0, c.cell()))
            .collect(),
    };
    // Gather agents in id order.
    let mut agents: Vec<AgentIn> = world
        // Off agents are left out and keep their state (decision 0342).
        .query_filtered::<(
            Entity,
            &SceneId,
            &NavAgent,
            Option<&Transform>,
            Option<&NavAgentState>,
            Option<&NavPassing>,
        ), Without<Off>>()
        .iter(world)
        .map(|(e, id, a, t, st, pass)| {
            let t = t.copied().unwrap_or_default().translation;
            let v = st.copied().unwrap_or_default().velocity;
            AgentIn {
                id: id.0,
                entity: e,
                agent: *a,
                pass: pass.copied(),
                pos: [t.x, t.y, t.z],
                vel: [v.x, v.y, v.z],
                cells: None,
            }
        })
        .collect();
    if let Some(cm) = cell_m {
        use engine_core::frame::CellPoint;
        for a in &mut agents {
            let mine = engine_core::frame::cell_of(world, a.entity);
            let theirs = surface_cells.get(&a.agent.surface.0).copied().unwrap_or([0; 3]);
            if mine != theirs {
                a.pos = CellPoint::new(mine, a.pos).minus(&CellPoint::new(theirs, [0.0; 3]), cm);
                a.cells = Some((mine, theirs));
            }
        }
    }
    agents.sort_unstable_by_key(|a| a.id);
    let ids: Vec<u64> = agents.iter().map(|a| a.id).collect();
    align(&mut nav, &ids);
    // Agents as steering sees them (surface-local), and their neighbour buckets: made before
    // the route phase, which reads them to find jams (decision 0491).
    let bodies: Vec<steer::Body> = agents
        .iter()
        .map(|a| match nav.surfaces.get(&a.agent.surface.0) {
            Some(s) => {
                let pos = s.to_local(a.pos);
                steer::Body {
                    pos,
                    vel: qrot(qconj(s.rot), a.vel),
                    up: s.grid.up(pos),
                    radius: a.agent.radius,
                    surface: a.agent.surface.0,
                }
            }
            None => steer::Body {
                pos: a.pos,
                vel: [0.0; 3],
                up: [0.0, 1.0, 0.0],
                radius: a.agent.radius,
                surface: u64::MAX,
            },
        })
        .collect();
    let buckets = steer::Buckets::new(&bodies, settings.neighbour_distance);
    let index: BTreeMap<u64, usize> = if nav.queue.is_empty() {
        BTreeMap::new()
    } else {
        ids.iter().enumerate().map(|(i, id)| (*id, i)).collect()
    };

    // Who needs a route. Passing agents stuck in a jam (decision 0491) note the cells of
    // the jam for this tick's search.
    let mut jams: BTreeMap<usize, Vec<u32>> = BTreeMap::new();
    {
        let NavWorld {
            surfaces, rts, queue, ..
        } = &mut nav;
        for (i, a) in agents.iter().enumerate() {
            let rt = &mut rts[i];
            let Some(s) = surfaces.get(&a.agent.surface.0).filter(|s| !s.pending) else {
                continue;
            };
            if !a.agent.active {
                if rt.planned {
                    let queued = rt.queued;
                    *rt = AgentRt {
                        queued,
                        ..AgentRt::default()
                    };
                }
                continue;
            }
            let gb = [
                a.agent.goal.x.to_bits(),
                a.agent.goal.y.to_bits(),
                a.agent.goal.z.to_bits(),
            ];
            let fresh = !rt.planned || rt.goal_bits != gb || rt.surface != a.agent.surface.0;
            let mut replan = fresh || rt.stuck >= STUCK_TICKS;
            if !replan && s.dirty && !rt.arrived && !rt.queued {
                // The world changed: give unreachable goals another try, and check that the
                // rest of the route is still open.
                if rt.partial {
                    replan = true;
                } else {
                    let mut prev = s.grid.cell_of(s.to_local(a.pos));
                    for &c in rt.route.iter().skip(rt.next as usize) {
                        if !s.grid.line_open(prev, c) {
                            replan = true;
                            break;
                        }
                        prev = c;
                    }
                }
            }
            if replan
                && !fresh
                && a.pass.is_some_and(|p| p.jam_cost > 0.0)
                && rt.stuck >= STUCK_TICKS
                && !rt.route.is_empty()
            {
                let corner = s.on_ground(
                    s.grid.centre[rt.route[(rt.next as usize).min(rt.route.len() - 1)] as usize],
                    0.0,
                );
                jams.insert(i, jam_cells(s, &bodies, &buckets, i, corner));
            }
            if replan {
                rt.goal_bits = gb;
                rt.surface = a.agent.surface.0;
                rt.goal_local = s.to_local([a.agent.goal.x, a.agent.goal.y, a.agent.goal.z]);
                rt.planned = true;
                rt.arrived = false;
                rt.partial = false;
                rt.recentre = None;
                rt.stuck = 0;
                rt.route.clear();
                rt.next = 0;
                if !rt.queued {
                    rt.queued = true;
                    queue.push_back(a.id);
                }
            }
        }
    }

    // Take up to the cap from the queue, group by (surface, goal cell).
    let index = if index.is_empty() && !nav.queue.is_empty() {
        ids.iter().enumerate().map(|(i, id)| (*id, i)).collect()
    } else {
        index
    };
    let take = (settings.searches_per_tick as usize).min(nav.queue.len());
    // Keyed by surface, goal and, for a jammed agent's own search, its index.
    let mut groups: BTreeMap<(u64, u32, usize), Job> = BTreeMap::new();
    let taken: Vec<u64> = nav.queue.drain(..take).collect();
    for id in taken {
        let i = index[&id];
        let a = &agents[i];
        let rt = &mut nav.rts[i];
        rt.queued = false;
        let Some(s) = nav.surfaces.get(&rt.surface) else {
            continue;
        };
        let start = s.grid.cell_of(s.to_local(a.pos));
        let goal_cell = s.grid.cell_of(rt.goal_local);
        let Some(goal) = search::nearest_open(&s.grid, goal_cell, 256) else {
            rt.partial = true;
            continue;
        };
        rt.exact = goal == goal_cell;
        let avoid = jams.remove(&i).unwrap_or_default();
        // Millimetres at weight 1, the searches' unit.
        let penalty = a.pass.map_or(0, |p| (p.jam_cost.max(0.0) * 1000.0) as u64);
        let solo = if avoid.is_empty() { usize::MAX } else { i };
        let job = groups.entry((rt.surface, goal, solo)).or_insert_with(|| Job {
            surface: rt.surface,
            goal,
            starts: Vec::new(),
            agents: Vec::new(),
            avoid,
            penalty,
        });
        job.starts.push(start);
        job.agents.push(i);
    }
    let job_list: Vec<Job> = groups.into_values().collect();
    let budget = settings.search_budget;
    let results: Vec<Vec<Vec<(usize, search::Route)>>> = {
        let surfaces = &nav.surfaces;
        jobs.map_chunks_heavy(job_list.len(), 1, |range| {
            range
                .map(|j| {
                    let job = &job_list[j];
                    let g = &surfaces[&job.surface].grid;
                    if !job.avoid.is_empty() {
                        let r = search::astar_avoiding(
                            g,
                            job.starts[0],
                            job.goal,
                            budget,
                            &job.avoid,
                            job.penalty,
                        );
                        let cells = search::smooth(g, &r.cells);
                        return vec![(
                            job.agents[0],
                            search::Route {
                                cells,
                                complete: r.complete,
                            },
                        )];
                    }
                    let shared = if job.starts.len() > 1 {
                        search::shared(g, job.goal, &job.starts, budget)
                    } else {
                        vec![None]
                    };
                    job.agents
                        .iter()
                        .zip(&job.starts)
                        .zip(shared)
                        .map(|((&i, &st), r)| {
                            let r = r.unwrap_or_else(|| search::astar(g, st, job.goal, budget));
                            let cells = search::smooth(g, &r.cells);
                            (
                                i,
                                search::Route {
                                    cells,
                                    complete: r.complete,
                                },
                            )
                        })
                        .collect()
                })
                .collect()
        })
    };
    for (i, route) in results.into_iter().flatten().flatten() {
        let rt = &mut nav.rts[i];
        rt.partial = !route.complete;
        rt.route = route.cells;
        // Skip the start cell: steer to the next corner.
        rt.next = if rt.route.len() > 1 { 1 } else { 0 };
    }

    // Aim: status and the point each agent heads for (parallel, surface-local).
    let aims: Vec<Aim> = {
        let (surfaces, rts) = (&nav.surfaces, &nav.rts);
        let agents = &agents;
        jobs.map_chunks_heavy(agents.len(), 512, |r| {
            r.map(|i| aim(&agents[i], &rts[i], surfaces.get(&agents[i].agent.surface.0)))
                .collect::<Vec<_>>()
        })
        .into_iter()
        .flatten()
        .collect()
    };
    for (rt, a) in nav.rts.iter_mut().zip(&aims) {
        rt.next = a.next;
        rt.recentre = a.recentre;
        if matches!(a.status, NavStatus::Arrived | NavStatus::Unreachable) {
            if !rt.route.is_empty() {
                rt.route.clear();
            }
            rt.arrived = a.status == NavStatus::Arrived;
        }
    }

    // Steer and move (parallel; each agent reads everyone, writes only its own result).
    let wants: Vec<steer::Want> = agents
        .iter()
        .zip(&aims)
        .map(|(a, aim)| steer::Want {
            target: aim.target,
            last: aim.last,
            speed: a.agent.speed,
            accel: a.agent.acceleration,
        })
        .collect();
    let params = steer::Params {
        neighbour_distance: settings.neighbour_distance,
        horizon: settings.horizon,
        max_neighbours: 16,
        dt,
    };
    let moved: Vec<Moved> = {
        let surfaces = &nav.surfaces;
        let (agents, bodies, wants) = (&agents, &bodies, &wants);
        jobs.map_chunks_heavy(agents.len(), 256, |r| {
            r.map(|i| {
                let a = &agents[i];
                match surfaces.get(&a.agent.surface.0) {
                    Some(s) if s.pending => Moved {
                        vel: [0.0; 3],
                        place: None,
                        blocked: None,
                    },
                    Some(s) if a.agent.active && wants[i].target.is_some() => {
                        let v = steer::velocity(i, bodies, wants, &buckets, &params);
                        move_agent(s, a, bodies[i].pos, v, dt)
                    }
                    Some(s) => move_agent(s, a, bodies[i].pos, [0.0; 3], dt),
                    None => Moved {
                        vel: [0.0; 3],
                        place: None,
                        blocked: None,
                    },
                }
            })
            .collect::<Vec<_>>()
        })
        .into_iter()
        .flatten()
        .collect()
    };

    // Write back (serial, id order).
    for (i, a) in agents.iter().enumerate() {
        if !nav.surfaces.contains_key(&a.agent.surface.0) {
            continue;
        }
        let m = moved[i];
        let rt = &mut nav.rts[i];
        // A passing agent pushed off its route (decision 0491) may not see its next corner
        // from the cell it walks back to: it plans again from there instead of circling.
        let mut lost = false;
        if let Some(c) = m.blocked {
            rt.recentre = Some(c);
            if a.pass.is_some()
                && let (Some(&corner), Some(s)) = (
                    rt.route.get(rt.next as usize),
                    nav.surfaces.get(&a.agent.surface.0),
                )
            {
                lost = !s.grid.line_open(c, corner);
            }
        }
        let speed = len(m.vel);
        // A passing agent (decision 0491) is stuck while it gains less than a quarter of its
        // speed toward its target: in a crowd it is pushed about without getting anywhere.
        let slow = match (a.pass, wants[i].target, nav.surfaces.get(&a.agent.surface.0)) {
            (Some(_), Some(t), Some(s)) => {
                let to = sub(t, bodies[i].pos);
                let gain = norm(to).map_or(0.0, |d| dot(qrot(qconj(s.rot), m.vel), d));
                gain < 0.25 * a.agent.speed
            }
            _ => speed < 0.05 * a.agent.speed,
        };
        if wants[i].target.is_some() && slow {
            rt.stuck = rt.stuck.saturating_add(1);
        } else {
            rt.stuck = 0;
        }
        if lost {
            rt.stuck = rt.stuck.max(STUCK_TICKS);
        }
        match (a.agent.drive, m.place) {
            (NavDrive::Direct, Some((p, rot))) => {
                let p = match (a.cells, cell_m) {
                    (Some((mine, theirs)), Some(cm)) => engine_core::frame::CellPoint::new(theirs, p)
                        .minus(&engine_core::frame::CellPoint::new(mine, [0.0; 3]), cm),
                    _ => p,
                };
                if let Some(mut t) = world.get_mut::<Transform>(a.entity) {
                    t.translation = Vec3::new(p[0], p[1], p[2]);
                    if let Some(q) = rot {
                        t.rotation.x = q[0];
                        t.rotation.y = q[1];
                        t.rotation.z = q[2];
                        t.rotation.w = q[3];
                    }
                }
            }
            _ => {
                let velocity = Vec3::new(m.vel[0], m.vel[1], m.vel[2]);
                match world.get_mut::<MoveIntent>(a.entity) {
                    Some(mut mi) => {
                        if mi.velocity != velocity {
                            mi.velocity = velocity;
                        }
                    }
                    None => {
                        world.entity_mut(a.entity).insert(MoveIntent {
                            velocity,
                            jump: false,
                        });
                    }
                }
            }
        }
        let state = NavAgentState {
            status: aims[i].status,
            velocity: Vec3::new(m.vel[0], m.vel[1], m.vel[2]),
            corners: rt.route.len().saturating_sub(rt.next as usize) as u32,
        };
        match world.get_mut::<NavAgentState>(a.entity) {
            Some(mut st) => {
                if *st != state {
                    *st = state;
                }
            }
            None => {
                world.entity_mut(a.entity).insert(state);
            }
        }
    }
    // Crowds (decision 0492) repair their flow fields over the surfaces that changed this tick.
    if let Some(mut crowds) = world.get_resource_mut::<crowd::CrowdWorld>() {
        crowds.note_changed(nav.surfaces.iter().filter(|(_, s)| s.dirty).map(|(id, _)| *id));
    }
    for s in nav.surfaces.values_mut() {
        s.dirty = false;
    }
    world.insert_resource(nav);
}

/// Status and target point of one agent.
fn aim(a: &AgentIn, rt: &AgentRt, s: Option<&Surface>) -> Aim {
    let mut out = Aim {
        status: NavStatus::Idle,
        target: None,
        last: false,
        next: rt.next,
        recentre: rt.recentre,
    };
    let Some(s) = s else {
        return out;
    };
    if s.pending {
        out.status = NavStatus::Waiting;
        return out;
    }
    out.status = if !a.agent.active {
        NavStatus::Idle
    } else if rt.queued {
        NavStatus::Waiting
    } else if rt.arrived {
        NavStatus::Arrived
    } else if rt.route.is_empty() {
        if rt.partial {
            NavStatus::Unreachable
        } else {
            NavStatus::Idle
        }
    } else if rt.partial {
        NavStatus::Partial
    } else {
        NavStatus::Moving
    };
    if !matches!(out.status, NavStatus::Moving | NavStatus::Partial) {
        return out;
    }
    let pos = s.to_local(a.pos);
    let up = s.grid.up(pos);
    let flat = |point: [f32; 3]| {
        let gap = sub(point, pos);
        len(sub(gap, scale(up, dot(gap, up))))
    };
    let reach = a.agent.radius.max(s.grid.min_step * s.grid.radius * 0.5);
    if let Some(c) = out.recentre {
        let point = s.on_ground(s.grid.centre[c as usize], a.agent.height);
        if flat(point) <= reach * 0.3 {
            out.recentre = None;
        } else {
            out.target = Some(point);
            return out;
        }
    }
    loop {
        let n = out.next as usize;
        let is_last = n + 1 >= rt.route.len();
        let point = if is_last && !rt.partial && rt.exact {
            rt.goal_local
        } else {
            s.grid.centre[rt.route[n.min(rt.route.len() - 1)] as usize]
        };
        let point = s.on_ground(point, a.agent.height);
        let d = flat(point);
        if is_last {
            if d <= a.agent.arrive_distance.max(1e-3) {
                out.status = if rt.partial {
                    NavStatus::Unreachable
                } else {
                    NavStatus::Arrived
                };
            } else {
                out.target = Some(point);
                out.last = true;
            }
            return out;
        }
        // A corner within reach counts as passed. On a flat grid, whose cells can be smaller
        // than an agent, only when the corner after it is in sight from here (cutting it
        // would clip a blocked cell) or the agent is on it (from there smoothing saw it).
        if d <= reach
            && (!s.grid.is_flat()
                || d <= reach * 0.3
                || s.grid
                    .line_open_dirs(pos, s.grid.centre[rt.route[n + 1] as usize]))
        {
            out.next += 1;
            continue;
        }
        // Passing agents (decision 0491) take a corner as passed from further off, as soon
        // as the corner after it is in sight: a crowd cannot all touch one corner, and two
        // streams that must touch the same corner from both sides jam on it.
        if a.pass.is_some_and(|p| d <= p.corner_sight)
            && wide_open(s, pos, up, rt.route[n + 1], a.agent.radius)
        {
            out.next += 1;
            continue;
        }
        out.target = Some(point);
        return out;
    }
}

/// Whether the way from local point `pos` to cell `to` is open for a body of `radius`: the
/// centre line and the two lines a radius to either side. A line test samples every half
/// cell and can miss a cell's corner; a body that steers along the line also sways, so the
/// side lines keep a corner taken by sight from leading it into a blocked cell.
fn wide_open(s: &Surface, pos: [f32; 3], up: [f32; 3], to: u32, radius: f32) -> bool {
    let end = s.on_ground(s.grid.centre[to as usize], 0.0);
    let gap = sub(end, pos);
    let Some(side) = norm(cross(sub(gap, scale(up, dot(gap, up))), up)) else {
        return true;
    };
    let dirs = |p: [f32; 3]| {
        if s.grid.is_flat() {
            p
        } else {
            norm(p).unwrap_or(up)
        }
    };
    [0.0, radius, -radius].into_iter().all(|k| {
        let o = scale(side, k);
        s.grid.line_open_dirs(dirs(add(pos, o)), dirs(add(end, o)))
    })
}

/// Moves one agent by velocity `v` (surface-local) for `dt`: `Direct` agents slide along
/// blocked cells and stay on the ground; `Intent` agents only report the velocity.
fn move_agent(s: &Surface, a: &AgentIn, pos: [f32; 3], v: [f32; 3], dt: f32) -> Moved {
    if a.agent.drive != NavDrive::Direct {
        return Moved {
            vel: qrot(s.rot, v),
            place: None,
            blocked: None,
        };
    }
    let (np, v, stopped) = slide(s, pos, v, dt);
    if s.two_d() {
        // 2D agents keep their own z (draw order, exactly) and rotation.
        let mut at = s.to_world([np[0], pos[1], np[2]]);
        at[2] = a.pos[2];
        return Moved {
            vel: qrot(s.rot, v),
            place: Some((at, None)),
            blocked: stopped,
        };
    }
    let np = s.on_ground(np, a.agent.height);
    let up = s.grid.up(np);
    let rot = if len(v) > 1e-3 {
        basis(up, v).map(|q| qmul(s.rot, q))
    } else {
        None
    };
    Moved {
        vel: qrot(s.rot, v),
        place: Some((s.to_world(np), rot)),
        blocked: stopped,
    }
}

/// Moves local point `pos` by velocity `v` for `dt` over the grid: a step into a blocked cell
/// slides along it (the part of the velocity into the cell is dropped), and a step that is
/// still blocked stands. Returns the new point, the velocity kept, and the cell to walk back
/// to when it stood. Shared by agents and crowd rows (decision 0492).
fn slide(s: &Surface, pos: [f32; 3], mut v: [f32; 3], dt: f32) -> ([f32; 3], [f32; 3], Option<u32>) {
    let here = s.grid.cell_of(pos);
    let blocked = |p: [f32; 3]| {
        let c = s.grid.cell_of(p);
        (c != here && s.grid.weight(c) == 0).then_some(c)
    };
    let mut np = s.grid.clamp(add(pos, scale(v, dt)));
    let mut stopped = None;
    if let Some(c) = blocked(np) {
        // Slide along the blocked cell: drop the part of the velocity into it.
        let up = s.grid.up(pos);
        let toward = if s.grid.is_flat() {
            s.grid.centre[c as usize]
        } else {
            scale(s.grid.centre[c as usize], len(pos))
        };
        let into = sub(toward, pos);
        let into = sub(into, scale(up, dot(into, up)));
        if let Some(n) = norm(into) {
            let k = dot(v, n);
            if k > 0.0 {
                v = sub(v, scale(n, k));
            }
        }
        np = s.grid.clamp(add(pos, scale(v, dt)));
        if blocked(np).is_some() {
            np = pos;
            v = [0.0; 3];
            stopped = Some(here);
        }
    }
    (np, v, stopped)
}

/// Ticks of no progress before an agent plans again.
const STUCK_TICKS: u16 = 45;
