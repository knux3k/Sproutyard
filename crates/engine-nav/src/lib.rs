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
//! - [`NavLink`] joins two points an agent cannot walk between (a jump, a drop, a ladder), at a
//!   cost; a door link closes a doorway. [`NavCost`] makes the cells in a box dearer or cheaper
//!   (mud, road). [`NavFloors`] lets a flat area hold several floors per cell (bridges, storeys).
//!   [`NavSize`] keeps a larger agent further from walls. Scripts ask for routes with
//!   `engine.navPath` and `engine.navReachable`, capped per tick by [`NavSettings`] (decisions
//!   0487, 0488).
//! - [`NavGround`] beside a flat 3D area reads its ground from the terrain through the core
//!   ground seam and follows digs, raised ground, painted layers and tiles loading, a capped
//!   number of cells a tick (decision 0494, module [`ground`]).
//!
//! The grid and routes are plain integers and `+ - * / sqrt` floats, searched in a fixed
//! order, so a run is the same on every platform and thread count. Routes live in the module
//! state (saved in snapshots); [`NavAgentState`] is in the scene and the state hash.
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
#![deny(clippy::clone_on_ref_ptr)]

mod changed;
mod costs;
pub mod crowd;
mod debug;
pub mod decks;
pub mod grid;
pub mod ground;
pub mod search;
pub mod steer;
pub mod water;

use bevy_ecs::prelude::*;
use bevy_reflect::Reflect;
pub use decks::NavDeck;
use engine_core::active::Off;
use engine_core::builtin::{DEFAULT_DT, FixedStep, MoveIntent, SceneRef};
use engine_core::module::{
    OverlapQuery, PhysicsPlane, Pose, QueryFilter, QueryShape, RayCaster, RayFilter, ShapeCastQuery,
};
use engine_core::scene::SceneId;
use engine_core::spatial::{Transform, Vec3};
use engine_core::vmath::*;
use engine_core::{Diagnostic, Errors, Module, Registry, Result};
use engine_jobs::Jobs;
use grid::Grid;
pub use ground::{NavGround, NavGroundEdge};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, VecDeque};
pub use water::{NavWater, NavWaterBand};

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

/// Several floors per cell on a flat 3D area (decision 0488), beside its [`NavArea`]: the
/// ground probe looks below each floor it finds for another, up to `count`, so agents walk on a
/// bridge and under it, or on each storey of a building. Floors are joined where they meet
/// within a step (ramps, stairs) or by a [`NavLink`] (ladders). Without it an area has one
/// height per cell. Ignored in 2D.
#[derive(Component, Reflect, Debug, Clone, Copy, PartialEq)]
pub struct NavFloors {
    /// Floors per cell at most, 1 to 8.
    pub count: u32,
    /// Least free height over a floor, in metres: a floor with less room above it (under a
    /// table, in a crawl space) is not walkable. At least two steps.
    pub headroom: f32,
}

impl Default for NavFloors {
    fn default() -> Self {
        Self {
            count: 2,
            headroom: 2.0,
        }
    }
}

/// What a [`NavLink`] is (decision 0487).
#[derive(Reflect, Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum NavLinkKind {
    /// Across a gap; agents move in a straight line from `from` to `to`.
    #[default]
    Jump,
    /// Down a ledge (usually one way).
    Drop,
    /// Up or down; agents move in a straight line, at their speed.
    Ladder,
    /// A doorway from one side post (`from`) to the other (`to`), walked as ground. While
    /// closed, the cells along it are blocked (with the area's clearance). No edge is added.
    Door,
}

/// A way between two points of one surface or area that the ground does not give (decision
/// 0487): routes may take it, and agents cross it in a straight line at their own speed.
/// Points are in world space on the ground; each end joins the open cell nearest to it.
#[derive(Component, Reflect, Debug, Clone, Copy, PartialEq)]
pub struct NavLink {
    /// The entity with the `NavSurface` or `NavArea`.
    pub surface: SceneRef,
    pub from: Vec3,
    pub to: Vec3,
    pub kind: NavLinkKind,
    /// Metres added to the straight length when routes weigh it (a slow ladder: more).
    pub cost: f32,
    /// Also from `to` to `from`.
    pub both_ways: bool,
    /// False closes it: routes stop using it, and agents whose route took it plan again (a
    /// closed door blocks its doorway).
    pub open: bool,
}

/// Makes the cells inside a box dearer or cheaper to walk (decision 0487): mud, sand, a
/// road. The box is centred on the entity's `Transform` translation and aligned with the
/// area (on a round surface: a ball of radius `size.x / 2`). Where boxes overlap, the one with
/// the larger entity id wins. Blocked cells stay blocked.
#[derive(Component, Reflect, Debug, Clone, Copy, PartialEq)]
pub struct NavCost {
    /// The entity with the `NavSurface` or `NavArea`.
    pub surface: SceneRef,
    /// Metres: width (x), height (y) and depth (z) in 3D; in 2D width (x) and height (y).
    pub size: Vec3,
    /// Times the normal cost of walking a metre, 0.1 to 50 (2: twice as dear; 0.5: a road).
    pub cost: f32,
}

/// A size class for an agent (decision 0487), beside its [`NavAgent`]: it keeps `clearance`
/// metres more from blocked cells than the area's clearance, so a large agent does not plan
/// through a gap only a small one fits. Agents of one clearance share searches.
#[derive(Component, Reflect, Debug, Clone, Copy, PartialEq)]
pub struct NavSize {
    pub clearance: f32,
}

/// Written while an agent crosses a [`NavLink`] (decision 0487), removed after: a game plays
/// its climb or jump from it.
#[derive(Component, Reflect, Debug, Clone, Copy, PartialEq)]
pub struct NavCrossing {
    /// The entity with the `NavLink`.
    pub link: SceneRef,
    pub kind: NavLinkKind,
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
    /// Route searches started per tick at most (agents beyond wait in order). Scripts'
    /// `engine.navPath` and `engine.navReachable` calls have the same number per tick of their
    /// own (beyond: `null`).
    pub searches_per_tick: u32,
    /// Cells one search may expand before it settles for the closest place (also each
    /// script query).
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
    /// `ground`: heights from the ground seam per face instead of ray probes (NAV-7,
    /// decision 0359).
    Round {
        spec: NavSurface,
        ground: Option<NavGround>,
    },
    /// `two_d`: physics runs in 2D, the area lies in the world XY plane.
    Flat {
        area: NavArea,
        two_d: bool,
        /// Several floors per cell (3D only).
        floors: Option<NavFloors>,
        /// Ground from the ground seam (one floor, 3D only; decision 0494).
        ground: Option<NavGround>,
    },
}

/// Where a link edge starts and ends (surface-local points on the ground), for agents that
/// cross it and for drawn routes.
#[derive(Clone, Copy, Debug)]
struct LinkEnds {
    from: [f32; 3],
    to: [f32; 3],
    id: u64,
    kind: NavLinkKind,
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
    /// Cells changed this tick in a way only a whole look can tell (any change makes agents
    /// check their routes; see [`Surface::changed`]).
    dirty: bool,
    /// What of the grid's cost table is painted again at the next look (decision 0828).
    repaint: costs::Repaint,
    /// Cells changed this tick by obstacle stamps and cost boxes, each told: a crowd's tile graph is made
    /// again only round them when nothing else changed. Bounded by [`DIRTY_CELLS`]: past it
    /// the change counts as one of the whole area.
    dirty_cells: Vec<u32>,
    /// Cells blocked for being near a step (flat 3D areas) or near ground the probe found
    /// unwalkable (round surfaces baked after the physics step), stamped once into
    /// `grid.blocks`. Empty: the surface has no such ring.
    ledge: Vec<bool>,
    /// A surface waiting for its first probe: physics queries only see colliders after
    /// the first physics step, so the probe runs after it (`nav_bake`, Stage::Effects).
    /// Agents on it wait.
    pending: bool,
    /// Link edges by (from cell, to cell) (decision 0487). Empty without links.
    link_ends: BTreeMap<(u32, u32), LinkEnds>,
    /// An area that follows the ground (decision 0494): its waiting changes and costs.
    ground: Option<ground::GroundRt>,
    /// An area that follows the water on it (decision 0951).
    water: Option<water::WaterRt>,
    /// Bridges over it (decision 0951).
    decks: decks::DeckRt,
    /// A round surface on the ground seam (decision 0359): how its cells find the strip,
    /// worked out on first read.
    round: Option<ground::RoundMap>,
}

/// A quarter turn about -X: local +Z to world +Y, local +Y to world -Z.
/// Cells a surface notes one by one in a tick before the change counts as one of the whole
/// area (a 256 KiB list).
const DIRTY_CELLS: usize = 65_536;

const QUARTER_X: [f32; 4] = [
    -std::f32::consts::FRAC_1_SQRT_2,
    0.0,
    0.0,
    std::f32::consts::FRAC_1_SQRT_2,
];

impl Surface {
    /// Whether the surface's cells changed this tick, told cell by cell or not.
    fn changed(&self) -> bool {
        self.dirty || !self.dirty_cells.is_empty()
    }

    /// Notes cells an obstacle stamp or a cost box changed; past [`DIRTY_CELLS`] the change counts as one
    /// of the whole area.
    fn mark_cells(&mut self, cells: &[u32]) {
        if self.dirty {
            return;
        }
        if self.dirty_cells.len() + cells.len() > DIRTY_CELLS {
            self.dirty = true;
            self.dirty_cells.clear();
            return;
        }
        self.dirty_cells.extend_from_slice(cells);
    }

    fn clearance(&self) -> f32 {
        match self.kind {
            Kind::Round { spec, .. } => spec.clearance,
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

/// An area's water and decks in a snapshot (decision 0951).
type SavedWet = (Option<water::SavedWater>, decks::SavedDecks);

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
    /// Links as last applied: id and the bits of their values (decision 0487).
    links: Vec<(u64, [u32; 12])>,
    /// Cost boxes as last painted, in id order (decision 0828).
    costs: Vec<costs::CostBox>,
    /// Cells each closed door blocks, by link id.
    doors: BTreeMap<u64, (u64, Vec<u32>)>,
    /// A surface was (re)probed: links and costs are placed again next tick.
    stale: bool,
    /// Scripts' route queries this tick (decision 0488): the tick and the count.
    queries: (u64, u32),
    /// The number of the next ground change to read (decision 0897); `None` until the first
    /// read after a build, which starts where the last tick ended.
    ground_seen: Option<u64>,
}

impl NavWorld {
    /// The grid of a surface or area entity, if built.
    pub fn grid(&self, surface: u64) -> Option<&Grid> {
        self.surfaces.get(&surface).map(|s| &s.grid)
    }

    /// Cells of an area that follows the ground (decision 0494) still waiting to be read from
    /// the ground; `None` for any other surface.
    pub fn ground_waiting(&self, surface: u64) -> Option<usize> {
        let g = self.surfaces.get(&surface)?.ground.as_ref()?;
        Some(
            g.queue
                .iter()
                .map(|r| ((r[2] - r[0] + 1) * (r[3] - r[1] + 1)) as usize)
                .sum(),
        )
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
        r.register_component::<NavLink>();
        r.register_component::<NavCost>();
        r.register_component::<NavSize>();
        r.register_component::<NavFloors>();
        r.register_component::<NavCrossing>();
        r.register_component::<NavGround>();
        r.register_component::<NavGroundEdge>();
        r.register_component::<NavWater>();
        r.register_component::<NavDeck>();
    }

    fn add_systems(&self, schedule: &mut Schedule) {
        schedule.add_systems(nav_tick.in_set(engine_core::sets::LogicSet::Nav));
        schedule.add_systems(nav_bake.in_set(engine_core::sets::EffectsSet::Nav));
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
        // Scripts ask for routes through core (decision 0488).
        world.insert_resource(engine_core::module::NavAccess { path: script_path });
        let mut nav = NavWorld::default();
        let mut q = NavQueries::new(world);
        sync_surfaces(world, &mut nav, &mut q);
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
        let mut bytes = postcard::to_allocvec(&saved).ok()?;
        // Areas that follow the ground (decision 0494) add their waiting changes and costs
        // after the rest, so a save without them keeps its old bytes.
        let ground: BTreeMap<u64, &ground::GroundRt> = nav
            .surfaces
            .iter()
            .filter_map(|(id, s)| s.ground.as_ref().map(|g| (*id, g)))
            .collect();
        // Areas under water or with decks (decision 0951) come after those, in the same way.
        let wet: BTreeMap<u64, SavedWet> = nav
            .surfaces
            .iter()
            .filter(|(_, s)| s.water.is_some() || !s.decks.is_empty())
            .map(|(id, s)| (*id, (s.water.as_ref().map(water::WaterRt::save), s.decks.save())))
            .collect();
        // Then what changed since the last step (decision 0952), only when something did; a
        // ground change still owed (decision 0897) is part of it.
        let since = changed::Since::of(world, nav);
        let some = !since.is_empty();
        if !ground.is_empty() || !wet.is_empty() || some {
            bytes.extend(postcard::to_allocvec(&ground).ok()?);
        }
        if !wet.is_empty() || some {
            bytes.extend(postcard::to_allocvec(&wet).ok()?);
        }
        if some {
            bytes.extend(postcard::to_allocvec(&since).ok()?);
        }
        Some(bytes)
    }

    fn load(&self, world: &mut World, bytes: &[u8]) -> Result<()> {
        let bad = |e: postcard::Error| {
            Errors::from(Diagnostic::error(
                codes::SNAPSHOT,
                format!("cannot restore navigation state: {e}"),
            ))
        };
        let (saved, rest): (Saved, &[u8]) = postcard::take_from_bytes(bytes).map_err(bad)?;
        let (mut grounds, rest): (BTreeMap<u64, ground::GroundRt>, &[u8]) = if rest.is_empty() {
            (BTreeMap::new(), rest)
        } else {
            postcard::take_from_bytes(rest).map_err(bad)?
        };
        let (mut wet, rest): (BTreeMap<u64, SavedWet>, &[u8]) = if rest.is_empty() {
            (BTreeMap::new(), rest)
        } else {
            postcard::take_from_bytes(rest).map_err(bad)?
        };
        let since: changed::Since = if rest.is_empty() {
            changed::Since::default()
        } else {
            postcard::from_bytes(rest).map_err(bad)?
        };
        let mut nav = world.remove_resource::<NavWorld>().unwrap_or_default();
        nav.ground_seen = since.ground;
        for (id, s) in saved.surfaces {
            if let Some(surf) = nav.surfaces.get_mut(&id)
                && surf.grid.base.len() == s.base.len()
            {
                surf.grid.base = s.base;
                surf.grid.height = s.height;
                surf.grid.blocks.fill(0);
                surf.grid.wall_mm.clear();
                surf.grid.relink_floors(None);
                surf.pending = false;
                let (water, decks) = wet.remove(&id).unwrap_or_default();
                surf.decks = decks::DeckRt::restored(decks, surf.grid.cells());
                surf.water = (water.is_some() || surf.water.is_some())
                    .then(|| water::WaterRt::restored(water, surf.grid.cells()));
                if let Some(g) = surf.ground.as_mut() {
                    match grounds.remove(&id) {
                        Some(saved) if saved.pct.len() == g.pct.len() => *g = saved,
                        // Saved before the area followed the ground: read it all next tick.
                        _ => surf.pending = true,
                    }
                }
                if !surf.ledge.is_empty() {
                    surf.ledge.fill(false);
                    update_ledges(surf, None);
                    update_walls(surf, None);
                }
            }
        }
        nav.ids = saved.agents.keys().copied().collect();
        nav.rts = saved.agents.into_values().collect();
        nav.queue = saved.queue;
        // Obstacles, links, doors, closed water and costs go back as the last step left them;
        // what differs from the components now is a change for the next step, as in the world
        // the snapshot was taken of.
        nav.obstacles.clear();
        nav.links.clear();
        nav.doors.clear();
        nav.costs.clear();
        for s in nav.surfaces.values_mut() {
            water::restamp(s);
            s.repaint.whole();
        }
        nav.stale = true;
        let mut q = NavQueries::new(world);
        let list = since.obstacles_then(obstacles_of(world, &mut q.obstacles));
        sync_obstacles(&mut nav, list, true);
        let list = since.links_then(links_of(world, &mut q.links));
        sync_links(&mut nav, &list, true);
        let list = since.costs_then(costs::boxes_of(world, &mut q.costs));
        costs::sync(&mut nav, &list, true);
        since.mark(&mut nav);
        world.insert_resource(nav);
        Ok(())
    }
}

type SurfaceQuery = QueryState<(
    &'static SceneId,
    &'static NavSurface,
    Option<&'static Transform>,
    Option<&'static NavGround>,
)>;
type AreaQuery = QueryState<(
    &'static SceneId,
    &'static NavArea,
    Option<&'static Transform>,
    Option<&'static NavFloors>,
    Option<&'static NavGround>,
)>;
type ObstacleQuery =
    QueryState<(&'static SceneId, &'static NavObstacle, Option<&'static Transform>), Without<Off>>;
type LinkQuery = QueryState<(&'static SceneId, &'static NavLink), Without<Off>>;
type CostQuery = QueryState<(&'static SceneId, &'static NavCost, Option<&'static Transform>), Without<Off>>;
type WaterQuery = QueryState<(&'static SceneId, &'static NavWater), Without<Off>>;
type DeckQuery = QueryState<(&'static SceneId, &'static NavDeck, Option<&'static Transform>), Without<Off>>;
type AgentQuery = QueryState<
    (
        Entity,
        &'static SceneId,
        &'static NavAgent,
        Option<&'static Transform>,
        Option<&'static NavAgentState>,
        Option<&'static NavPassing>,
        Option<&'static NavSize>,
    ),
    Without<Off>,
>;

/// The queries the navigation step reads every tick. Building a query matches it against
/// every archetype of the world, which cost more than the step itself on a still area, so
/// `nav_tick` keeps one set for its world (a new schedule, and so a new set, comes with every
/// new world); a rare caller builds its own with [`NavQueries::new`].
struct NavQueries {
    surfaces: SurfaceQuery,
    areas: AreaQuery,
    obstacles: ObstacleQuery,
    links: LinkQuery,
    costs: CostQuery,
    water: WaterQuery,
    decks: DeckQuery,
    agents: AgentQuery,
}

impl NavQueries {
    fn new(world: &mut World) -> Self {
        Self {
            surfaces: world.query(),
            areas: world.query(),
            obstacles: world.query_filtered(),
            links: world.query_filtered(),
            costs: world.query_filtered(),
            water: world.query_filtered(),
            decks: world.query_filtered(),
            agents: world.query_filtered(),
        }
    }
}

impl FromWorld for NavQueries {
    fn from_world(world: &mut World) -> Self {
        Self::new(world)
    }
}

/// Builds grids for new surfaces (probing the ground), drops removed ones, and follows
/// moving ones.
fn sync_surfaces(world: &mut World, nav: &mut NavWorld, q: &mut NavQueries) {
    let mut found: Vec<(u64, Kind, Transform)> = q
        .surfaces
        .iter(world)
        .map(|(id, s, t, g)| {
            let kind = Kind::Round {
                spec: *s,
                ground: g.copied(),
            };
            (id.0, kind, t.copied().unwrap_or_default())
        })
        .collect();
    let two_d = world.get_resource::<PhysicsPlane>().is_some_and(|p| p.two_d);
    let mut areas: Vec<(u64, Kind, Transform)> = q
        .areas
        .iter(world)
        .map(|(id, a, t, f, g)| {
            let floors = f.copied().filter(|f| !two_d && f.count > 1);
            (
                id.0,
                Kind::Flat {
                    area: *a,
                    two_d,
                    floors,
                    // Ground from the seam: one floor in 3D (decision 0494).
                    ground: g.copied().filter(|_| !two_d && floors.is_none()),
                },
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
            Kind::Round { spec, .. } => Grid::new(spec.resolution, spec.radius),
            Kind::Flat {
                area, two_d, floors, ..
            } => {
                let depth = if two_d { area.size.y } else { area.size.z };
                let cells = |m: f32| (m / area.cell.max(1e-3)).ceil().max(1.0) as u32;
                let (w, h) = (cells(area.size.x), cells(depth));
                match floors {
                    Some(f) => Grid::flat_floors(w, h, area.cell, area.step_height, f.count),
                    None => Grid::flat(w, h, area.cell, area.step_height),
                }
            }
        };
        let ledge = match kind {
            Kind::Flat { two_d: false, .. } => vec![false; grid.cells()],
            Kind::Round { ground: Some(_), .. } => vec![false; grid.cells()],
            Kind::Round { spec, .. } if spec.probe > 0.0 && world.contains_resource::<PhysicsPlane>() => {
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
            dirty_cells: Vec::new(),
            repaint: costs::Repaint::default(),
            ledge,
            pending: false,
            link_ends: BTreeMap::new(),
            ground: None,
            water: None,
            decks: decks::DeckRt::default(),
            round: None,
        };
        match kind {
            // The ground module may build its ground after this one starts: read after the
            // first tick's logic (decision 0494), like a probe after the physics step.
            Kind::Flat { ground: Some(_), .. } => {
                s.ground = Some(ground::GroundRt::new(s.grid.cells()));
                s.pending = true;
            }
            // A round surface on the seam (NAV-7): read whole after the first tick's logic too.
            // Until then, and where the seam never answers, cells stand on the sphere.
            Kind::Round {
                spec,
                ground: Some(_),
            } => {
                s.ground = Some(ground::GroundRt::new(s.grid.cells()));
                if spec.sea_level > spec.radius {
                    s.grid.base.fill(0);
                }
                s.pending = true;
            }
            // With physics, the ray casts see colliders only after the first physics step
            // (decision 0489): baked then, by `nav_bake`, like a flat area.
            Kind::Round { spec, .. } if spec.probe > 0.0 && world.contains_resource::<PhysicsPlane>() => {
                s.pending = true;
            }
            Kind::Round { spec, .. } if spec.probe > 0.0 => {
                let all: Vec<u32> = (0..s.grid.cells() as u32).collect();
                probe_cells(world, &mut s, &all);
            }
            Kind::Round { spec, .. } if spec.sea_level > spec.radius => s.grid.base.fill(0),
            Kind::Round { .. } => {}
            Kind::Flat { .. } if world.contains_resource::<PhysicsPlane>() => s.pending = true,
            Kind::Flat { .. } => {
                let all: Vec<u32> = (0..s.grid.cells() as u32).collect();
                probe_flat(world, &mut s, &all);
                update_ledges(&mut s, None);
            }
        }
        // Obstacles, doors, links and costs of a rebuilt surface are placed again.
        nav.obstacles.retain(|_, o| o.surface != id);
        nav.doors.retain(|_, d| d.0 != id);
        nav.links.clear();
        nav.surfaces.insert(id, s);
    }
}

/// Probes the ground of a round surface's `cells` with the physics ray cast (in parallel,
/// results in order). Flat areas go to [`probe_flat`].
fn probe_cells(world: &World, s: &mut Surface, cells: &[u32]) {
    if let Kind::Round { ground: Some(_), .. } = s.kind {
        // Ground from the seam (decision 0359), not rays.
        ground::read_cells(world, s, cells, &mut ground::Scratch::default());
        return;
    }
    let Kind::Round { spec, .. } = s.kind else {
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
    let Kind::Flat {
        area,
        two_d,
        floors,
        ground: g,
    } = s.kind
    else {
        return;
    };
    if g.is_some() {
        // Ground from the seam, not casts (decision 0494): the cells' rectangle.
        let (mut i0, mut j0, mut i1, mut j1) = (u32::MAX, u32::MAX, 0, 0);
        for &c in cells {
            let (_, i, j) = s.grid.coords(c);
            (i0, j0, i1, j1) = (i0.min(i), j0.min(j), i1.max(i), j1.max(j));
        }
        if i0 <= i1 {
            ground::read_rect(world, s, [i0, j0, i1, j1], &mut ground::Scratch::default());
        }
        return;
    }
    if let Some(f) = floors {
        let cols: BTreeSet<u32> = cells.iter().map(|&c| s.grid.column(c)).collect();
        let cols: Vec<u32> = cols.into_iter().collect();
        probe_floors(world, s, &cols, area, f);
        return;
    }
    s.dirty = true;
    let queries = (
        world.get_resource::<PhysicsPlane>(),
        world.get_resource::<ShapeCastQuery>().map(|q| q.0),
        world.get_resource::<OverlapQuery>().map(|q| q.0),
    );
    let (Some(_), Some(cast), Some(overlap)) = queries else {
        for &c in cells {
            let (h, w) = s.decks.ground_of(&mut s.grid, c as usize);
            (*h, *w) = (0.0, 1);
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
    for (&c, now) in cells.iter().zip(results.into_iter().flatten()) {
        let (h, w) = s.decks.ground_of(&mut s.grid, c as usize);
        (*h, *w) = now;
    }
}

/// Probes the floors of a layered flat area's columns `cols` (decision 0488), top first: a thin
/// box falls from the top of the area; where it lands is a floor; it is then moved down through
/// what it landed on until it is free, and falls again. A floor with less than `headroom`
/// under the one above is skipped. Then the columns' floors are linked to their neighbours'.
fn probe_floors(world: &World, s: &mut Surface, cols: &[u32], area: NavArea, floors: NavFloors) {
    let grid::Shape::Flat {
        w, h, step, layers, ..
    } = s.grid.shape
    else {
        return;
    };
    s.dirty = true;
    let wh = w * h;
    let queries = (
        world.get_resource::<PhysicsPlane>(),
        world.get_resource::<ShapeCastQuery>().map(|q| q.0),
        world.get_resource::<OverlapQuery>().map(|q| q.0),
    );
    let jobs = world.get_resource::<Jobs>().cloned().unwrap_or_default();
    let grid = &s.grid;
    let cell = grid.min_step;
    let (pos, rot) = (s.pos, s.rot);
    let filter = QueryFilter {
        exclude: None,
        skip_sensors: true,
        layers: 0,
    };
    let top = area.size.y * 0.5;
    let bottom = -top;
    let hy = (cell * 0.05).min(0.05);
    let up = qrot(rot, [0.0, 1.0, 0.0]);
    let headroom = floors.headroom.max(2.0 * step + 0.01);
    // How far the box moves down per try while it is inside what it landed on.
    let stride = (cell * 0.5).clamp(0.05, 0.25);
    let tries = ((area.size.y / stride) as u32 + 1).min(4096);
    let shape = QueryShape::Cuboid {
        half_extents: [cell * 0.49, hy, cell * 0.49],
    };
    let results: Vec<Vec<Vec<(f32, u8)>>> = jobs.map_chunks_heavy(cols.len(), 64, |range| {
        cols[range]
            .iter()
            .map(|&col| {
                let p = grid.centre[col as usize];
                let (Some(_), Some(cast), Some(overlap)) = queries else {
                    return vec![(0.0, 1)];
                };
                let at = |y: f32| Pose {
                    position: add(pos, qrot(rot, [p[0], y, p[2]])),
                    rotation: rot,
                };
                let mut out: Vec<(f32, u8)> = Vec::new();
                // Box centre height, and the underside of the floor above (none at the top).
                let mut y = top - hy;
                let mut ceiling: Option<f32> = None;
                while out.len() < layers as usize {
                    let reach = (y - hy - bottom).max(0.0);
                    let hit = cast(world, shape, at(y), scale(up, -1.0), reach, filter)
                        .ok()
                        .flatten();
                    let ground = match hit {
                        None => {
                            // No collider below: ground at the entity's height, if below.
                            if y - hy > 0.0 && ceiling.is_none_or(|c| c >= headroom) {
                                out.push((0.0, 1));
                            }
                            break;
                        }
                        Some(h) if h.distance <= 0.0 && ceiling.is_none() => {
                            out.push((top, 0));
                            break;
                        }
                        Some(h) => y - hy - h.distance.max(0.0),
                    };
                    let room = ceiling.is_none_or(|c| c - ground >= headroom);
                    if room && let Some(h) = hit {
                        out.push((ground, grade_weight(area.max_grade, dot(h.normal, up))));
                    }
                    // Down through what it landed on until the box is free.
                    y = ground - hy - 0.01;
                    let mut free = false;
                    for _ in 0..tries {
                        if y - hy <= bottom {
                            break;
                        }
                        if overlap(world, shape, at(y), filter).is_ok_and(|v| v.is_empty()) {
                            free = true;
                            break;
                        }
                        y -= stride;
                    }
                    if !free {
                        break;
                    }
                    ceiling = Some(y + hy);
                }
                if out.is_empty() {
                    out.push((0.0, 1));
                }
                out
            })
            .collect()
    });
    for (&col, found) in cols.iter().zip(results.into_iter().flatten()) {
        for l in 0..layers {
            let c = (l * wh + col) as usize;
            let (hgt, wt) = found.get(l as usize).copied().unwrap_or((grid::ABSENT, 0));
            s.grid.height[c] = hgt;
            s.grid.base[c] = wt;
        }
    }
    // Link the probed columns and the ring round them.
    let (mut i0, mut j0, mut i1, mut j1) = (u32::MAX, u32::MAX, 0, 0);
    for &col in cols {
        let (i, j) = (col % w, col / w);
        (i0, j0, i1, j1) = (i0.min(i), j0.min(j), i1.max(i), j1.max(j));
    }
    if i0 <= i1 {
        s.grid
            .relink_floors(Some([i0.saturating_sub(1), j0.saturating_sub(1), i1 + 1, j1 + 1]));
    }
}

/// Probes surfaces built this tick (flat areas, and round ones that probe in a physics scene),
/// after the physics step (Stage::Effects): only then do physics queries see the scene's
/// colliders.
fn nav_bake(world: &mut World) {
    let Some(mut nav) = world.remove_resource::<NavWorld>() else {
        return;
    };
    let mut scratch = ground::Scratch::default();
    for s in nav.surfaces.values_mut().filter(|s| s.pending) {
        if ground::spec(s).is_some() {
            ground::read_all(world, s, &mut scratch);
        } else {
            let all: Vec<u32> = (0..s.grid.cells() as u32).collect();
            probe_cells(world, s, &all);
        }
        update_ledges(s, None);
        update_walls(s, None);
        s.grid.wall_mm.clear();
        s.pending = false;
        s.repaint.whole();
        // Link ends and cost boxes depend on the probed floors.
        nav.stale = true;
    }
    follow_ground(world, &mut nav, &mut scratch);
    water::read(world, &mut nav);
    // Placed now, so the first routes planned next tick (and scripts' queries before them)
    // already have them.
    if nav.stale {
        // Rare (a surface was baked or its ground read): queries made for this call.
        let mut q = NavQueries::new(world);
        sync_links(&mut nav, &links_of(world, &mut q.links), false);
        costs::sync(&mut nav, &costs::boxes_of(world, &mut q.costs), false);
        nav.stale = false;
    }
    world.insert_resource(nav);
}

/// Areas that follow the ground (decision 0494): queues the cells under this tick's changed
/// ground (areas baked whole this tick skip it), then reads each area's waiting cells up to its
/// cap. Costs and link ends are placed again when any cell was read.
fn follow_ground(world: &World, nav: &mut NavWorld, scratch: &mut ground::Scratch) {
    if !nav.surfaces.values().any(|s| s.ground.is_some()) {
        return;
    }
    let Some(access) = world.get_resource::<engine_core::ground::GroundAccess>().copied() else {
        return;
    };
    let mut rects = Vec::new();
    // Numbered changes, so a change made after this read in the same tick is read at the next
    // one (decision 0897); ground without numbers gives what changed since the last tick.
    match engine_core::ground::GroundChanges::since(world, nav.ground_seen, &mut rects) {
        Some(next) => nav.ground_seen = Some(next),
        None => (access.changed)(world, &mut rects),
    }
    for s in nav.surfaces.values_mut() {
        if s.pending || s.ground.is_none() {
            continue;
        }
        for r in &rects {
            if !s.grid.is_flat() {
                ground::push_round(world, s, r);
            } else if let Some(c) = ground::cells_under(s, r)
                && let Some(g) = s.ground.as_mut()
            {
                g.push(c);
            }
        }
        // A round area marks itself changed only where a read found other ground than it held
        // (it reads the same ground whether tiles are loaded, TLS-17), so tiles streaming
        // under it start no route check and no flow-field rebuild.
        let read = ground::read_queued(world, s, scratch);
        if read > 0 && (s.grid.is_flat() || s.changed()) {
            nav.stale = true;
            if let Some(g) = s.ground.as_mut() {
                g.read = true;
            }
        }
    }
}

/// Flat 3D areas: blocks the cells within the clearance of a step higher than `step_height`
/// (walls, ledges, both sides), in a cell rectangle (`None`: all). Changes go into
/// `grid.blocks` as one stamp per cell, so obstacles keep their own counts.
fn update_ledges(s: &mut Surface, rect: Option<[u32; 4]>) {
    let Kind::Flat {
        area, two_d: false, ..
    } = s.kind
    else {
        return;
    };
    if s.grid.layers() > 1 {
        update_ledges_floors(s, area, rect);
        return;
    }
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
            let c = j * w + i;
            let near = if s.decks.covers(c) {
                // Under a deck only what stands higher counts (decision 0951).
                decks::beside_wall(s, c, step, area.clearance)
            } else {
                (-k..=k).any(|dj| {
                    (-k..=k).any(|di| {
                        let (ni, nj) = (i as i64 + di, j as i64 + dj);
                        if ni < 0 || nj < 0 || ni >= w as i64 || nj >= h as i64 {
                            return false;
                        }
                        let d2 = ((di * di + dj * dj) as f32) * cell * cell;
                        if (di != 0 || dj != 0) && d2 > r2 {
                            return false;
                        }
                        is_ledge(nj as u32 * w + ni as u32)
                    })
                })
            };
            if near != s.ledge[c as usize] {
                changes.push((c, near));
            }
        }
    }
    // Told cell by cell: a deck that moves makes a crowd's graph again only round it.
    let cells: Vec<u32> = changes.iter().map(|c| c.0).collect();
    s.mark_cells(&cells);
    for (c, near) in changes {
        let b = &mut s.grid.blocks[c as usize];
        *b = if near {
            b.saturating_add(1)
        } else {
            b.saturating_sub(1)
        };
        s.ledge[c as usize] = near;
    }
}

/// [`update_ledges`] on a layered area (decision 0488): a floor cell is a ledge when a
/// neighbouring column inside the area has no floor within a step of it (a wall, a drop, the
/// edge of a storey); cells within the clearance of a ledge along their floor are blocked.
fn update_ledges_floors(s: &mut Surface, area: NavArea, rect: Option<[u32; 4]>) {
    let grid::Shape::Flat { w, h, layers, .. } = s.grid.shape else {
        return;
    };
    let [i0, j0, i1, j1] = rect.unwrap_or([0, 0, w - 1, h - 1]);
    let g = &s.grid;
    let is_ledge = |c: u32| {
        if !g.present(c) {
            return false;
        }
        let (_, i, j) = g.coords(c);
        grid::OFFSETS.iter().enumerate().any(|(k, (di, dj))| {
            let (ni, nj) = (i as i64 + *di as i64, j as i64 + *dj as i64);
            ni >= 0 && nj >= 0 && ni < w as i64 && nj < h as i64 && g.nbr[c as usize][k] == grid::NONE
        })
    };
    let mut changes: Vec<(u32, bool)> = Vec::new();
    for l in 0..layers {
        for j in j0..=j1.min(h - 1) {
            for i in i0..=i1.min(w - 1) {
                let c = g.index(l, i, j);
                let near = g.present(c)
                    && (is_ledge(c)
                        || g.cells_within(g.centre[c as usize], area.clearance)
                            .into_iter()
                            .any(is_ledge));
                if near != s.ledge[c as usize] {
                    changes.push((c, near));
                }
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
            s.grid.wall_mm.clear();
            Ok(())
        }
        Some(s) => {
            let local = s.to_local(centre);
            let cells = s.grid.cells_within(local, radius);
            probe_cells(world, s, &cells);
            update_walls(s, Some((local, radius)));
            s.grid.wall_mm.clear();
            Ok(())
        }
        None => Err(no_surface(surface)),
    };
    // Link ends and cost boxes are placed again on the new ground.
    nav.stale = true;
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
    // Every floor of the columns (one floor: the cells themselves).
    let layers = s.grid.layers();
    let cells: Vec<u32> = (0..layers)
        .flat_map(|l| (j0..=j1).flat_map(move |j| (i0..=i1).map(move |i| l * w * h + j * w + i)))
        .collect();
    probe_flat(world, s, &cells);
    s.repaint.rect([i0, j0, i1, j1]);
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
            // A layered area takes the function as its only floor (layer 0).
            let one = grid.cells() / grid.layers() as usize;
            let vals: Vec<Vec<(f32, u8)>> = jobs.map_chunks_heavy(one, 4096, |r| {
                r.map(|c| {
                    let p = grid.centre[c];
                    f(if grid.is_flat() { [p[0], 0.0, p[2]] } else { p })
                })
                .collect()
            });
            for (c, now) in vals.into_iter().flatten().enumerate() {
                let (h, w) = s.decks.ground_of(&mut s.grid, c);
                (*h, *w) = now;
            }
            for c in one..s.grid.cells() {
                s.grid.height[c] = grid::ABSENT;
                s.grid.base[c] = 0;
            }
            s.grid.relink_floors(None);
            s.grid.wall_mm.clear();
            s.repaint.whole();
            s.dirty = true;
            // The game's own terrain wins over a probe still waiting for the physics step.
            s.pending = false;
            update_ledges(s, None);
            Ok(())
        }
        None => Err(no_surface(surface)),
    };
    nav.stale = true;
    world.insert_resource(nav);
    out
}

/// A route between two world points on a surface (corner points in world space, on the
/// ground), and whether it reaches `to`. For tools and scripts; agents plan by themselves.
/// The ends of each link the route takes are corners.
pub fn find_path(world: &World, surface: u64, from: [f32; 3], to: [f32; 3]) -> Option<(Vec<[f32; 3]>, bool)> {
    let nav = world.get_resource::<NavWorld>()?;
    let s = nav.surfaces.get(&surface).filter(|s| !s.pending)?;
    let settings = world.get_resource::<NavSettings>().copied().unwrap_or_default();
    route_between(s, settings.search_budget, from, to, 0)
}

/// [`find_path`] for an agent that keeps `clearance` metres more from blocked cells
/// (`NavSize`, decision 0487). Measures the distance to walls first when it is not known
/// that far.
pub fn find_path_for(
    world: &mut World,
    surface: u64,
    from: [f32; 3],
    to: [f32; 3],
    clearance: f32,
) -> Option<(Vec<[f32; 3]>, bool)> {
    let clear = clear_mm(clearance);
    let budget = world
        .get_resource::<NavSettings>()
        .copied()
        .unwrap_or_default()
        .search_budget;
    let mut nav = world.get_resource_mut::<NavWorld>()?;
    let s = nav.surfaces.get_mut(&surface).filter(|s| !s.pending)?;
    ensure_walls(s, clear);
    route_between(s, budget, from, to, clear)
}

/// Millimetres of extra clearance (the searches' unit).
fn clear_mm(metres: f32) -> u32 {
    (metres.max(0.0) * 1000.0) as u32
}

/// Makes sure a surface knows each cell's distance to walls at least `clear` millimetres out.
fn ensure_walls(s: &mut Surface, clear: u32) {
    if clear > 0 && (s.grid.wall_mm.is_empty() || s.grid.wall_cap < clear) {
        let cap = clear.max(s.grid.wall_cap);
        s.grid.update_wall_mm(cap);
    }
}

fn route_between(
    s: &Surface,
    budget: u32,
    from: [f32; 3],
    to: [f32; 3],
    clear: u32,
) -> Option<(Vec<[f32; 3]>, bool)> {
    let a = s.grid.cell_of(s.to_local(from));
    let goal_local = s.to_local(to);
    let b = search::nearest_open_for(&s.grid, ground::goal_cell(s, goal_local, a), 256, clear)?;
    let r = search::astar_for(&s.grid, a, b, budget, &[], 0, clear);
    let cells = search::smooth_for(&s.grid, &r.cells, clear);
    // A goal where the ground is not (decision 0494): the route ends at the ground's edge.
    let complete = r.complete && !ground::off_ground(s, goal_local);
    Some((route_points(s, &cells, goal_local, complete), complete))
}

/// World points of a route's corners on the ground: cell centres, the goal last when the
/// route reaches it, and each link's own two ends where the route takes one.
fn route_points(s: &Surface, cells: &[u32], goal_local: [f32; 3], complete: bool) -> Vec<[f32; 3]> {
    let ground = |p: [f32; 3]| s.to_world(s.on_ground(p, 0.0));
    if s.link_ends.is_empty() {
        let mut pts: Vec<[f32; 3]> = cells.iter().map(|c| ground(s.grid.centre[*c as usize])).collect();
        if complete && let Some(last) = pts.last_mut() {
            *last = ground(goal_local);
        }
        return pts;
    }
    let mut pts = Vec::with_capacity(cells.len() + 2);
    for (k, &c) in cells.iter().enumerate() {
        let came = k
            .checked_sub(1)
            .and_then(|p| s.link_ends.get(&(cells[p], c)))
            .map(|l| l.to);
        let goes = cells
            .get(k + 1)
            .and_then(|&n| s.link_ends.get(&(c, n)))
            .map(|l| l.from);
        match (came, goes) {
            (None, None) if complete && k + 1 == cells.len() => pts.push(ground(goal_local)),
            (None, None) => pts.push(ground(s.grid.centre[c as usize])),
            (a, b) => pts.extend(a.into_iter().chain(b).map(ground)),
        }
    }
    pts
}

/// `NavAccess::path` (decision 0488): a script's route query, at most
/// `NavSettings::searches_per_tick` a tick, each expanding up to `search_budget` cells.
fn script_path(
    world: &mut World,
    surface: u64,
    from: [f32; 3],
    to: [f32; 3],
    clearance: f32,
) -> std::result::Result<Option<engine_core::module::NavRoute>, String> {
    let tick = world
        .get_resource::<engine_core::builtin::SimClock>()
        .map_or(0, |c| c.tick);
    let cap = world
        .get_resource::<NavSettings>()
        .copied()
        .unwrap_or_default()
        .searches_per_tick;
    {
        let Some(mut nav) = world.get_resource_mut::<NavWorld>() else {
            return Err(format!("entity {surface} has no NavSurface or NavArea"));
        };
        let Some(s) = nav.surfaces.get(&surface) else {
            return Err(format!("entity {surface} has no NavSurface or NavArea"));
        };
        if s.pending {
            return Ok(None);
        }
        if nav.queries.0 != tick {
            nav.queries = (tick, 0);
        }
        if nav.queries.1 >= cap {
            return Ok(None);
        }
        nav.queries.1 += 1;
    }
    Ok(find_path_for(world, surface, from, to, clearance)
        .map(|(corners, complete)| engine_core::module::NavRoute { corners, complete }))
}

/// The bits of a link's values, its surface's id in the last two that are used.
type LinkKey = [u32; 12];

fn link_key(l: &NavLink) -> LinkKey {
    let (f, t, surface) = (l.from, l.to, l.surface.0);
    [
        f.x.to_bits(),
        f.y.to_bits(),
        f.z.to_bits(),
        t.x.to_bits(),
        t.y.to_bits(),
        t.z.to_bits(),
        l.kind as u32,
        l.cost.to_bits(),
        u32::from(l.both_ways) | u32::from(l.open) << 1,
        surface as u32,
        (surface >> 32) as u32,
        0,
    ]
}

/// The links there are, in id order. An off link is not there (decision 0342).
fn links_of(world: &World, q: &mut LinkQuery) -> Vec<(u64, NavLink)> {
    let mut found: Vec<(u64, NavLink)> = q.iter(world).map(|(id, l)| (id.0, *l)).collect();
    found.sort_by_key(|f| f.0);
    found
}

/// Places links (decision 0487) on their surfaces: link edges and their ends, and the cells
/// each closed door blocks. Done again when any link changed or a surface was probed; a link
/// whose surface is not built yet waits.
fn sync_links(nav: &mut NavWorld, found: &[(u64, NavLink)], quiet: bool) {
    let keys: Vec<(u64, LinkKey)> = found.iter().map(|(id, l)| (*id, link_key(l))).collect();
    if keys == nav.links && !nav.stale {
        return;
    }
    // Every surface that had or has a link changes.
    let mut touched: BTreeSet<u64> = nav.doors.values().map(|d| d.0).collect();
    for (id, (sf, cells)) in std::mem::take(&mut nav.doors) {
        let _ = id;
        if let Some(s) = nav.surfaces.get_mut(&sf) {
            for &c in &cells {
                s.grid.blocks[c as usize] = s.grid.blocks[c as usize].saturating_sub(1);
            }
        }
    }
    let mut edges: BTreeMap<u64, Vec<grid::Edge>> = BTreeMap::new();
    for s in nav.surfaces.values_mut() {
        if !s.link_ends.is_empty() {
            s.link_ends.clear();
        }
    }
    for id in nav
        .surfaces
        .iter()
        .filter(|(_, s)| !s.grid.links.is_empty())
        .map(|(id, _)| *id)
    {
        touched.insert(id);
        edges.entry(id).or_default();
    }
    let mut all_placed = true;
    for (id, l) in found {
        let Some(s) = nav.surfaces.get_mut(&l.surface.0) else {
            continue;
        };
        if s.pending {
            all_placed = false;
            continue;
        }
        touched.insert(l.surface.0);
        let from = s.to_local([l.from.x, l.from.y, l.from.z]);
        let to = s.to_local([l.to.x, l.to.y, l.to.z]);
        if l.kind == NavLinkKind::Door {
            if l.open {
                continue;
            }
            // The doorway: cells within the clearance and half a cell of the line.
            let cell_m = s.grid.min_step * s.grid.radius;
            let r = s.clearance() + 0.5 * cell_m;
            let gap = sub(to, from);
            let steps = (len(gap) / (0.5 * cell_m).max(1e-3)) as u32 + 1;
            let mut cells: BTreeSet<u32> = BTreeSet::new();
            for k in 0..=steps {
                let p = add(from, scale(gap, k as f32 / steps as f32));
                let p = if s.grid.is_flat() { p } else { norm(p).unwrap_or(p) };
                cells.extend(s.grid.cells_within(p, r));
            }
            let cells: Vec<u32> = cells.into_iter().collect();
            for &c in &cells {
                s.grid.blocks[c as usize] = s.grid.blocks[c as usize].saturating_add(1);
            }
            nav.doors.insert(*id, (l.surface.0, cells));
            continue;
        }
        if !l.open {
            continue;
        }
        let dir = |p: [f32; 3]| if s.grid.is_flat() { p } else { norm(p).unwrap_or(p) };
        let (Some(a), Some(b)) = (
            search::nearest_open(&s.grid, s.grid.cell_of(dir(from)), 256),
            search::nearest_open(&s.grid, s.grid.cell_of(dir(to)), 256),
        ) else {
            continue;
        };
        if a == b {
            continue;
        }
        let (gf, gt) = (s.on_ground(from, 0.0), s.on_ground(to, 0.0));
        let length = (len(sub(gt, gf)) * 1000.0) as u64;
        let cost = length.max(s.grid.estimate(a, b)) + (l.cost.max(0.0) * 1000.0) as u64;
        let list = edges.entry(l.surface.0).or_default();
        let ends = LinkEnds {
            from,
            to,
            id: *id,
            kind: l.kind,
        };
        list.push((a, b, cost));
        s.link_ends.entry((a, b)).or_insert(ends);
        if l.both_ways {
            list.push((b, a, cost));
            s.link_ends.entry((b, a)).or_insert(LinkEnds {
                from: to,
                to: from,
                ..ends
            });
        }
    }
    for (id, list) in edges {
        if let Some(s) = nav.surfaces.get_mut(&id) {
            s.grid.set_links(list);
        }
    }
    for id in touched {
        if let Some(s) = nav.surfaces.get_mut(&id)
            && !quiet
        {
            s.dirty = true;
        }
    }
    // A link waiting for its surface's probe is placed when the probe is done (`stale`).
    nav.links = if all_placed { keys } else { Vec::new() };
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

/// An obstacle with its world point.
type Placed = (u64, NavObstacle, [f32; 3]);

/// The bits of an obstacle's values, its surface aside.
fn obstacle_key(o: &NavObstacle, p: [f32; 3]) -> [u32; 5] {
    [
        p[0].to_bits(),
        p[1].to_bits(),
        p[2].to_bits(),
        o.radius.to_bits(),
        0,
    ]
}

/// The obstacles there are, in id order. An off obstacle stops blocking (decision 0342).
fn obstacles_of(world: &World, q: &mut ObstacleQuery) -> Vec<Placed> {
    let mut found: Vec<Placed> = q
        .iter(world)
        .map(|(id, o, t)| {
            let t = t.copied().unwrap_or_default().translation;
            (id.0, *o, [t.x, t.y, t.z])
        })
        .collect();
    found.sort_by_key(|f| f.0);
    found
}

/// Updates obstacle stamps; tells the cells that changed, unless `quiet`.
fn sync_obstacles(nav: &mut NavWorld, found: Vec<Placed>, quiet: bool) {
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
        let key = obstacle_key(&ob, p);
        if let Some(old) = nav.obstacles.get(&id)
            && old.key == key
            && old.surface == ob.surface.0
        {
            continue;
        }
        let cells = nav
            .surfaces
            .get(&ob.surface.0)
            .map(|s| s.grid.cells_within(s.to_local(p), ob.radius + s.clearance()));
        if let Some(old) = nav.obstacles.get_mut(&id) {
            // Moved within the same cells: nothing changed for a route or a flow field.
            if old.surface == ob.surface.0 && cells.as_ref() == Some(&old.cells) {
                old.key = key;
                continue;
            }
            if let Some(old) = nav.obstacles.remove(&id) {
                unstamp(nav, &old);
            }
        }
        let (Some(s), Some(cells)) = (nav.surfaces.get_mut(&ob.surface.0), cells) else {
            continue;
        };
        for &c in &cells {
            s.grid.blocks[c as usize] = s.grid.blocks[c as usize].saturating_add(1);
        }
        if !quiet {
            s.mark_cells(&cells);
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
        s.mark_cells(&o.cells);
    }
}

/// An agent gathered for this tick.
#[derive(Clone, Copy)]
struct AgentIn {
    id: u64,
    entity: Entity,
    agent: NavAgent,
    pass: Option<NavPassing>,
    /// Extra clearance in millimetres (`NavSize`; 0 without).
    clear: u32,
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
    /// Extra clearance of the agents (size class), millimetres.
    clear: u32,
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
    /// Crossing a link toward `target` (decision 0487): its id and kind.
    link: Option<(u64, NavLinkKind)>,
}

/// Whether the rest of an agent's route is still open from cell `at`: each walked stretch
/// in sight, each link still there (decision 0487). An agent crossing a link resumes the check
/// at its far end.
fn route_open(s: &Surface, rt: &AgentRt, at: u32, clear: u32) -> bool {
    let route = &rt.route;
    let mut from = rt.next as usize;
    let mut prev = at;
    if from >= 1 && from < route.len() && s.link_ends.contains_key(&(route[from - 1], route[from])) {
        prev = route[from];
        from += 1;
    }
    for &c in route.iter().skip(from) {
        let open = if s.link_ends.contains_key(&(prev, c)) {
            s.grid.open_for(c, clear)
        } else {
            s.grid.line_open_for(prev, c, clear)
        };
        if !open {
            return false;
        }
        prev = c;
    }
    true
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
fn nav_tick(world: &mut World, mut q: Local<NavQueries>) {
    let Some(mut nav) = world.remove_resource::<NavWorld>() else {
        return;
    };
    let settings = world.get_resource::<NavSettings>().copied().unwrap_or_default();
    let dt = world.get_resource::<FixedStep>().map_or(DEFAULT_DT, |s| s.dt);
    let jobs = world.get_resource::<Jobs>().cloned().unwrap_or_default();
    sync_surfaces(world, &mut nav, &mut q);
    water::take_up(world, &mut nav, &mut q);
    decks::sync(world, &mut nav, &mut q);
    water::advance(&mut nav);
    sync_obstacles(&mut nav, obstacles_of(world, &mut q.obstacles), false);
    sync_links(&mut nav, &links_of(world, &mut q.links), false);
    costs::sync(&mut nav, &costs::boxes_of(world, &mut q.costs), false);
    nav.stale = false;
    // Distances to walls (size classes) are measured again where cells changed.
    for s in nav.surfaces.values_mut() {
        if s.changed() && !s.grid.wall_mm.is_empty() {
            s.grid.wall_mm.clear();
            s.grid.wall_cap = 0;
        }
    }
    let any_links = nav.surfaces.values().any(|s| !s.link_ends.is_empty());
    let any_ground = nav.surfaces.values().any(|s| s.ground.is_some());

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
    // Off agents are left out and keep their state (decision 0342).
    let mut agents: Vec<AgentIn> = q
        .agents
        .iter(world)
        .map(|(e, id, a, t, st, pass, size)| {
            let t = t.copied().unwrap_or_default().translation;
            let v = st.copied().unwrap_or_default().velocity;
            AgentIn {
                id: id.0,
                entity: e,
                agent: *a,
                pass: pass.copied(),
                clear: size.map_or(0, |s| clear_mm(s.clearance)),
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
    // Size classes (decision 0487): each surface knows how far its cells are from walls, as
    // far out as its largest agent needs.
    let mut caps: BTreeMap<u64, u32> = BTreeMap::new();
    for a in agents.iter().filter(|a| a.clear > 0) {
        let c = caps.entry(a.agent.surface.0).or_default();
        *c = (*c).max(a.clear);
    }
    for (id, cap) in caps {
        if let Some(s) = nav.surfaces.get_mut(&id).filter(|s| !s.pending) {
            ensure_walls(s, cap);
        }
    }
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
            if !replan && s.changed() && !rt.arrived && !rt.queued {
                // The world changed: give unreachable goals another try, and check that the
                // rest of the route is still open.
                if rt.partial {
                    replan = true;
                } else {
                    replan = !route_open(s, rt, s.grid.cell_of(s.to_local(a.pos)), a.clear);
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
    // Keyed by surface, goal, size class and, for a jammed agent's own search, its index.
    let mut groups: BTreeMap<(u64, u32, u32, usize), Job> = BTreeMap::new();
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
        let goal_cell = ground::goal_cell(s, rt.goal_local, start);
        let Some(goal) = search::nearest_open_for(&s.grid, goal_cell, 256, a.clear) else {
            rt.partial = true;
            continue;
        };
        rt.exact = goal == goal_cell && !ground::off_ground(s, rt.goal_local);
        let avoid = jams.remove(&i).unwrap_or_default();
        // Millimetres at weight 1, the searches' unit.
        let penalty = a.pass.map_or(0, |p| (p.jam_cost.max(0.0) * 1000.0) as u64);
        let solo = if avoid.is_empty() { usize::MAX } else { i };
        let job = groups
            .entry((rt.surface, goal, a.clear, solo))
            .or_insert_with(|| Job {
                surface: rt.surface,
                goal,
                starts: Vec::new(),
                agents: Vec::new(),
                avoid,
                penalty,
                clear: a.clear,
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
                        let r = search::astar_for(
                            g,
                            job.starts[0],
                            job.goal,
                            budget,
                            &job.avoid,
                            job.penalty,
                            job.clear,
                        );
                        let cells = search::smooth_for(g, &r.cells, job.clear);
                        return vec![(
                            job.agents[0],
                            search::Route {
                                cells,
                                complete: r.complete,
                            },
                        )];
                    }
                    let routes = search::together(g, job.goal, &job.starts, budget, job.clear);
                    job.agents
                        .iter()
                        .zip(routes)
                        .map(|(&i, r)| {
                            let cells = search::smooth_for(g, &r.cells, job.clear);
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
        // A goal where the ground is not (decision 0494) is never reached: the route ends at
        // the edge of the ground.
        let off = nav
            .surfaces
            .get(&nav.rts[i].surface)
            .is_some_and(|s| s.ground.is_some() && ground::off_ground(s, nav.rts[i].goal_local));
        let rt = &mut nav.rts[i];
        rt.partial = !route.complete || off;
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
        let (agents, bodies, wants, aims) = (&agents, &bodies, &wants, &aims);
        jobs.map_chunks_heavy(agents.len(), 256, |r| {
            r.map(|i| {
                let a = &agents[i];
                match surfaces.get(&a.agent.surface.0) {
                    Some(s) if s.pending => Moved {
                        vel: [0.0; 3],
                        place: None,
                        blocked: None,
                    },
                    Some(s) if a.agent.active && aims[i].link.is_some() => match wants[i].target {
                        Some(t) => cross_link(s, a, bodies[i].pos, t, dt),
                        None => move_agent(s, a, bodies[i].pos, [0.0; 3], dt),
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
        // A goal where a ground-following area has no ground (decision 0494).
        let edge = match nav.surfaces.get(&a.agent.surface.0) {
            Some(s)
                if any_ground && matches!(aims[i].status, NavStatus::Partial | NavStatus::Unreachable) =>
            {
                let g = a.agent.goal;
                ground::off_ground(s, s.to_local([g.x, g.y, g.z])).then_some(NavGroundEdge { goal: g })
            }
            _ => None,
        };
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
        if any_links {
            let crossing = aims[i].link.map(|(id, kind)| NavCrossing {
                link: SceneRef(id),
                kind,
            });
            let had = world.get::<NavCrossing>(a.entity).copied();
            if had != crossing {
                match crossing {
                    Some(c) => {
                        world.entity_mut(a.entity).insert(c);
                    }
                    None => {
                        world.entity_mut(a.entity).remove::<NavCrossing>();
                    }
                }
            }
        } else if world.get::<NavCrossing>(a.entity).is_some() {
            world.entity_mut(a.entity).remove::<NavCrossing>();
        }
        if any_ground && world.get::<NavGroundEdge>(a.entity).copied() != edge {
            match edge {
                Some(e) => {
                    world.entity_mut(a.entity).insert(e);
                }
                None => {
                    world.entity_mut(a.entity).remove::<NavGroundEdge>();
                }
            }
        }
    }
    // Crowds (decision 0492) repair their flow fields over the surfaces that changed this tick.
    if let Some(mut crowds) = world.get_resource_mut::<crowd::CrowdWorld>() {
        for (id, s) in &nav.surfaces {
            if s.dirty {
                crowds.note_changed(*id, None);
            } else if !s.dirty_cells.is_empty() {
                crowds.note_changed(*id, Some((&s.grid, &s.dirty_cells)));
            }
        }
    }
    for s in nav.surfaces.values_mut() {
        s.dirty = false;
        s.dirty_cells.clear();
        if let Some(g) = s.ground.as_mut() {
            g.read = false;
        }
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
        link: None,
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
        let at = rt.route[n.min(rt.route.len() - 1)];
        // Links (decision 0487): this corner is the far end of a link being crossed, or the
        // near end of one about to be taken. Both are the link's own points.
        let (crossing, taking) = if s.link_ends.is_empty() {
            (None, None)
        } else {
            (
                n.checked_sub(1).and_then(|p| s.link_ends.get(&(rt.route[p], at))),
                rt.route.get(n + 1).and_then(|&b| s.link_ends.get(&(at, b))),
            )
        };
        let point = if let Some(l) = crossing {
            l.to
        } else if let Some(l) = taking {
            l.from
        } else if is_last && !rt.partial && rt.exact {
            rt.goal_local
        } else {
            s.grid.centre[at as usize]
        };
        let point = s.on_ground(point, a.agent.height);
        // Across a link the whole distance counts (a ladder's top is above its foot).
        let d = if crossing.is_some() {
            len(sub(point, pos))
        } else {
            flat(point)
        };
        out.link = crossing.map(|l| (l.id, l.kind));
        if is_last {
            if d <= a.agent.arrive_distance.max(1e-3) {
                out.status = if rt.partial {
                    NavStatus::Unreachable
                } else {
                    NavStatus::Arrived
                };
                out.link = None;
            } else {
                out.target = Some(point);
                out.last = crossing.is_none();
            }
            return out;
        }
        if crossing.is_some() || taking.is_some() {
            // A link's ends are reached, never cut.
            if d <= reach {
                out.next += 1;
                out.link = None;
                continue;
            }
            out.target = Some(point);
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

/// Moves an agent crossing a link (decision 0487) straight toward `target` (surface-local) at
/// its speed, off the grid: no sliding, no avoidance. 2D agents keep their z.
fn cross_link(s: &Surface, a: &AgentIn, pos: [f32; 3], target: [f32; 3], dt: f32) -> Moved {
    let gap = sub(target, pos);
    let d = len(gap);
    let stride = a.agent.speed.max(0.0) * dt;
    let v = if d > 1e-6 {
        scale(gap, a.agent.speed / d)
    } else {
        [0.0; 3]
    };
    if a.agent.drive != NavDrive::Direct {
        return Moved {
            vel: qrot(s.rot, v),
            place: None,
            blocked: None,
        };
    }
    let np = if d <= stride || d <= 1e-6 {
        target
    } else {
        add(pos, scale(gap, stride / d))
    };
    let mut at = s.to_world(np);
    if s.two_d() {
        at[2] = a.pos[2];
    }
    Moved {
        vel: qrot(s.rot, v),
        place: Some((at, None)),
        blocked: None,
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
