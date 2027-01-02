//! Crowds in the thousands (package NAV-5, decisions 0492 and 0493).
//!
//! - [`Crowd`] on an entity holds a crowd's agents as rows ([`Row`]: position, velocity,
//!   goal, kind, a tag and two numbers the game owns), not as entities. Its `kinds` give
//!   speed, size and the `CrowdDraw` entity that draws them (package ANI-8); its `goals` are
//!   points a row heads for by index.
//! - Rows with the same goal share one flow field ([`Field`]): a Dijkstra from the goal's
//!   cell over the whole `NavArea` or `NavSurface`, built a capped number of cells per tick
//!   on the job pool (one field per thread), kept in a cache of at most [`MAX_FIELDS`] per
//!   crowd. A tick in which the area's cells changed (an obstacle moved, a rebake, NAV-6's
//!   dug ground) starts a new build of every field on it; rows follow the old field until
//!   the new one is complete, so a wall reroutes within `cells / field_cells_per_tick + 1`
//!   ticks.
//! - Bands (decision 0493) come from the world cells module (`CellAccess::band`, package
//!   WLD-11): band 0 rows steer and avoid each other as navigation agents do; band 1 rows
//!   walk the field every tick without avoidance; rows further out move a whole pass at a
//!   time in a slow system (package CORE-10), whose units are the occupied far cells. A row
//!   keeps its place and its row when it changes band. Without world cells every row is in
//!   band 0.
//! - The game gives meaning: operations (`crowd_*`), script calls (`engine.crowd*` through
//!   `CrowdAccess`) and these functions add and remove rows, set goals by filter, count rows
//!   per cell and goal, and take one row out as a real entity ([`CrowdMember`]) and put it
//!   back. Events `crowd_arrived` and `crowd_blocked` go to the event log, a capped number
//!   per crowd and tick.
//!
//! State: the rows are scene data, written into `Crowd::state` as text before every read of
//! the scene (snapshot, save, state hash) and read from it when the module starts. The flow
//! fields and the far list are runtime, saved in the module's snapshot bytes.
//!
//! Ownership in C terms: [`CrowdWorld`] is one struct the ECS world owns (a global behind a
//! pointer); per crowd it owns the row array (`Vec<Row>`, one heap block, rows are plain
//! old data) and per goal a field's cost array. A tick takes the struct out of the world,
//! lends read-only slices of it to the job threads and writes the results back in row
//! order, so the thread count never changes a result.

#[path = "crowd_graph.rs"]
mod graph;
#[path = "crowd_near.rs"]
mod near;
#[path = "crowd_route.rs"]
mod route;

use super::{NavWorld, Surface, codes, grid, search, slide, steer};
use bevy_ecs::prelude::*;
use bevy_reflect::Reflect;
use engine_core::active::Off;
use engine_core::builtin::{DEFAULT_DT, FixedStep, SceneRef, SimClock};
use engine_core::cells::CellAccess;
use engine_core::gait::{CrowdGaits, CrowdLegs, GaitClock};
use engine_core::module::{
    BeforeExtract, CrowdAccess, CrowdFilter, CrowdRowLook, CrowdRowPose, CrowdRowView, CrowdTarget,
};
use engine_core::scene::SceneId;
use engine_core::slow::{SlowRegistry, SlowSystem};
use engine_core::spatial::{BulkDrawContext, CrowdCopies, CrowdCopy, CrowdDrawHooks, Quat, Transform, Vec3};
use engine_core::vmath::*;
use engine_core::{Diagnostic, Errors, EventLog, Module, Registry, Result};
use engine_jobs::Jobs;
use grid::{Grid, NONE};
pub use route::{CrowdRouteSettings, OWN_GOAL};
use serde::{Deserialize, Serialize};
use std::cmp::Reverse;
use std::collections::{BTreeMap, BTreeSet, BinaryHeap};
use std::sync::Mutex;

/// Most rows one crowd may hold.
pub const MAX_CAPACITY: u32 = 100_000;
/// Most kinds and goals one crowd may have.
pub const MAX_KINDS: usize = 64;
pub const MAX_GOALS: usize = 64;
/// Most flow fields one crowd keeps (the cache bound): beyond it the field asked for least
/// recently goes.
pub const MAX_FIELDS: usize = 16;
/// Ticks of one pass of the far-band slow system (half a second at 60 Hz).
pub const FAR_PERIOD: u64 = 30;
/// The far-band slow system's name (its cursor in `SlowCursors`).
pub const FAR_SYSTEM: &str = "nav.crowd_far";
/// Rows per string of `Crowd::state`.
const CHUNK_ROWS: usize = 1024;
/// A cell the field has not reached.
const UNSET: u32 = u32::MAX;
/// Cells ahead along the field a near row looks for the furthest one in sight.
const LOOK: usize = 6;
/// Ticks between two band checks of a row.
const BAND_TICKS: u64 = 8;
/// Metres within which band 0 rows avoid each other.
const NEIGHBOUR_DISTANCE: f32 = 3.0;
/// Most cells a far row walks in one pass (a pass is half a second; cells are metres).
const FAR_STEPS: usize = 256;

/// A crowd: agents as rows in arrays (decision 0492). See the module text.
#[derive(Component, Reflect, Debug, Clone, PartialEq)]
pub struct Crowd {
    /// The entity with the `NavArea` or `NavSurface` the crowd walks on.
    pub area: SceneRef,
    /// Most rows (live and taken out), up to 100,000.
    pub capacity: u32,
    /// Kinds of agent, by index (up to 64).
    pub kinds: Vec<CrowdKind>,
    /// Goal points in world space, by index (up to 64). Rows with the same goal share one
    /// flow field.
    pub goals: Vec<Vec3>,
    /// A row has arrived within this many metres of its goal (it then stands, and other
    /// rows walk through it).
    pub arrive_distance: f32,
    /// The rows, written by the module (base64 text, 1,024 rows a string). Leave it empty in
    /// a scene file; add rows with `CrowdSpawn`, `crowd_add` or `engine.crowdAdd`.
    pub state: Vec<String>,
}

impl Default for Crowd {
    fn default() -> Self {
        Self {
            area: SceneRef(0),
            capacity: 10_000,
            kinds: vec![CrowdKind::default()],
            goals: Vec::new(),
            arrive_distance: 2.0,
            state: Vec::new(),
        }
    }
}

/// One kind of crowd agent.
#[derive(Reflect, Debug, Clone, PartialEq)]
pub struct CrowdKind {
    pub name: String,
    /// Walking speed in m/s.
    pub speed: f32,
    /// Body radius in metres (avoidance in band 0).
    pub radius: f32,
    /// The entity with the `CrowdDraw` that draws this kind (none: not drawn).
    pub draw: Option<SceneRef>,
    /// Clip indices in that bake: walking, and standing.
    pub walk_clip: u32,
    pub idle_clip: u32,
}

impl Default for CrowdKind {
    fn default() -> Self {
        Self {
            name: "walker".into(),
            speed: 1.4,
            radius: 0.3,
            draw: None,
            walk_clip: 0,
            idle_clip: 0,
        }
    }
}

/// Adds rows to a crowd: up to `per_tick` each tick until `count` is used up (it counts
/// down), at places scattered over a disc of `spread` metres round `at` (open cells only).
#[derive(Component, Reflect, Debug, Clone, Copy, PartialEq)]
pub struct CrowdSpawn {
    pub crowd: SceneRef,
    /// Rows still to add.
    pub count: u32,
    pub per_tick: u32,
    pub at: Vec3,
    pub spread: f32,
    pub goal: u32,
    pub kind: u32,
    pub tag: u32,
}

/// On an entity that stands for a row taken out of a crowd (`crowd_take`): the row waits,
/// undrawn, until `crowd_put` puts it back where the entity is. Destroying the entity
/// removes the row.
#[derive(Component, Reflect, Debug, Clone, Copy, PartialEq)]
pub struct CrowdMember {
    pub crowd: SceneRef,
    pub row: u32,
}

/// Crowd tunables (optional resource; these defaults apply without it).
#[derive(Resource, Reflect, Debug, Clone, Copy, PartialEq)]
pub struct CrowdSettings {
    /// Cells each flow field build expands per tick at most.
    pub field_cells_per_tick: u32,
    /// Events each crowd logs per tick at most (the rest are only counted).
    pub events_per_tick: u32,
}

impl Default for CrowdSettings {
    fn default() -> Self {
        Self {
            field_cells_per_tick: 32_768,
            events_per_tick: 64,
        }
    }
}

/// A row's state.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, PartialOrd, Ord)]
#[repr(u8)]
pub enum RowStatus {
    /// An empty slot.
    #[default]
    Free = 0,
    /// Its goal's flow field is not built yet.
    Waiting = 1,
    Moving = 2,
    Arrived = 3,
    /// No way to its goal from where it stands.
    Blocked = 4,
    /// Taken out as an entity.
    Out = 5,
}

impl RowStatus {
    fn from_u8(v: u64) -> Self {
        match v {
            1 => Self::Waiting,
            2 => Self::Moving,
            3 => Self::Arrived,
            4 => Self::Blocked,
            5 => Self::Out,
            _ => Self::Free,
        }
    }

    /// The word operations and scripts use.
    pub fn name(self) -> &'static str {
        match self {
            Self::Free => "free",
            Self::Waiting => "waiting",
            Self::Moving => "moving",
            Self::Arrived => "arrived",
            Self::Blocked => "blocked",
            Self::Out => "out",
        }
    }

    /// Whether a row in this state walks to its goal.
    fn walking(self) -> bool {
        matches!(self, Self::Waiting | Self::Moving | Self::Blocked)
    }
}

/// One crowd agent. Plain data (56 bytes); positions and velocities are local to the area.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Row {
    pub pos: [f32; 3],
    pub vel: [f32; 3],
    pub goal: u16,
    pub kind: u16,
    pub tag: u32,
    pub data: [f32; 2],
    pub status: RowStatus,
    pub band: u8,
    /// Times its kind's speed (decision 0950): 1 unless a game sets another, 0 to
    /// [`MAX_PACE`].
    pub pace: f32,
    /// The tick it last moved (far rows move a pass at a time).
    pub last: u64,
}

impl Default for Row {
    fn default() -> Self {
        Self {
            pos: [0.0; 3],
            vel: [0.0; 3],
            goal: 0,
            kind: 0,
            tag: 0,
            data: [0.0; 2],
            status: RowStatus::Free,
            band: 0,
            pace: 1.0,
            last: 0,
        }
    }
}

/// The largest pace a row can have.
pub const MAX_PACE: f32 = 10.0;

/// Bit set in a row's status number in `Crowd::state` when a pace other than 1 follows the
/// row (after its target).
const PACE_FLAG: u64 = 0x20;

/// A flow field toward one goal.
#[derive(Serialize, Deserialize, Clone, Debug, Default)]
struct Field {
    goal_cell: u32,
    /// Cost to the goal per cell (millimetres at weight 1; [`UNSET`] where not reached).
    /// Empty until the first build completes.
    cost: Vec<u32>,
    /// The build under way, if any.
    build: Option<Build>,
    /// The last tick a row asked for it.
    used: u64,
    /// Builds completed.
    version: u32,
    /// Per cell, the cell a row there heads for ([`ahead`]), filled as rows ask ([`UNSET`]:
    /// not asked yet). A cache of a pure function of the field and the grid: not saved,
    /// emptied with each new field and whenever the area's cells change.
    #[serde(skip)]
    ahead: Vec<u32>,
    /// The area changed while the build under way ran: another starts when it is done
    /// (decision 0777). Saved apart ([`CrowdModule`]'s `save`), so older saves still load.
    #[serde(skip)]
    again: bool,
}

/// A Dijkstra from the goal in progress: costs so far and the open cells, as (cost, cell).
/// Entries are unique (a cell is pushed only when its cost drops), so the pop order is a
/// total order and does not depend on the heap's layout after a restore.
#[derive(Serialize, Deserialize, Clone, Debug, Default)]
struct Build {
    cost: Vec<u32>,
    heap: Vec<(u32, u32)>,
}

/// One crowd's runtime.
#[derive(Default)]
struct CrowdRt {
    surface: u64,
    rows: Vec<Row>,
    fields: BTreeMap<u16, Field>,
    arrived: u64,
    blocked: u64,
    dropped_events: u64,
    /// Rows with targets of their own (package NAV-8).
    own: route::Own,
    /// Counts every change of the rows (a tick, a far slice, a call that edits them), so the
    /// nearby lookup knows when it is out of date (package NAV-9). Runtime.
    edits: u64,
    /// Who stands near whom, built when asked (package NAV-9). Runtime.
    near: near::NearIndex,
    /// Rows with a look of their own (package ANI-12), by row. Presentation: saved in the
    /// module's bytes, never in `Crowd::state` or the hash.
    looks: BTreeMap<u32, RowLook>,
    /// Rows drawn with a body of their own (package ANI-13, decision 0832): the row's index in
    /// the `BodyTable`. Presentation and runtime, like the table: a game sets them again after
    /// a load.
    bodies: BTreeMap<u32, u32>,
    /// Rows that hold a pose (decision 0953), by row. Presentation, saved like the looks.
    poses: BTreeMap<u32, RowPose>,
    /// Where each row is in its stride, when its draw entity has a `CrowdGait` (decision 0838);
    /// empty while none has. Presentation and runtime: a loaded crowd starts its strides anew.
    strides: Vec<RowStride>,
    /// Rows told how to walk ([`set_row_walk`]). Presentation and runtime, like `bodies`.
    walks: BTreeMap<u32, CrowdRowWalk>,
}

/// One row's stride clock and where the row stood when it was last moved on.
#[derive(Clone, Copy, Debug, Default)]
struct RowStride {
    clock: GaitClock,
    at: [f32; 3],
    /// Runs: the row was drawn by a crowd with legs last tick.
    on: bool,
}

/// How a row whose legs step is drawn beside its steps (decision 0838), see [`set_row_walk`].
#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub struct CrowdRowWalk {
    /// The clip on the bones its legs leave alone, such as one that carries something; `None`:
    /// its kind's idle clip.
    pub clip: Option<u32>,
    /// How much its front pair of legs follows that clip, 0 to 1 (`CrowdWalk::arms`).
    pub arms: f32,
    /// Which way the ground under it faces, in the world; zero: flat.
    pub ground: Vec3,
}

/// A row's pose as the crowd keeps it: `CrowdRowPose`, 8 bytes a row that has one.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq)]
pub struct RowPose {
    pub clip: u32,
    pub yaw_degrees: f32,
}

/// A row's look as the crowd keeps it: each value in 8 bits, as the renderer's instance holds
/// it (decision 0824), 12 bytes a row that has one.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq)]
pub struct RowLook {
    /// Red, green, blue, strength.
    pub second: [u8; 4],
    pub fade: u8,
    pub patch: u8,
    pub place: u8,
    pub hide: u32,
}

impl RowLook {
    fn of(l: &CrowdRowLook) -> Self {
        let unorm = |v: f32| (v.clamp(0.0, 1.0) * 255.0 + 0.5) as u8;
        Self {
            second: l.second.map(unorm),
            fade: unorm(l.fade),
            patch: l.patch.min(255) as u8,
            place: l.patch_place.min(255) as u8,
            hide: l.hide,
        }
    }

    fn is_plain(&self) -> bool {
        self.second[3] == 0 && self.fade == 255 && self.patch == 0 && self.hide == 0
    }
}

/// Row looks in a module save (after the own-target bytes), only when a crowd has one.
#[derive(Serialize, Deserialize, Default)]
struct SavedLooks {
    crowds: BTreeMap<u64, BTreeMap<u32, RowLook>>,
}

/// Row poses in a module save (after the graph parts), only when a crowd has one.
#[derive(Serialize, Deserialize, Default)]
struct SavedPoses {
    crowds: BTreeMap<u64, BTreeMap<u32, RowPose>>,
}

/// A far group: rows of one crowd, with one goal, in one cell.
#[derive(Serialize, Deserialize, Clone, Debug)]
struct Group {
    crowd: u64,
    goal: u16,
    cell: u32,
    rows: Vec<u32>,
}

#[derive(Serialize, Deserialize, Default)]
struct SavedCrowd {
    fields: BTreeMap<u16, Field>,
    arrived: u64,
    blocked: u64,
    dropped_events: u64,
}

#[derive(Serialize, Deserialize, Default)]
struct Saved {
    crowds: BTreeMap<u64, SavedCrowd>,
    far: Vec<Group>,
}

/// The crowds' runtime: rows, flow fields, the far list. Not a scene resource.
#[derive(Resource, Default)]
pub struct CrowdWorld {
    crowds: BTreeMap<u64, CrowdRt>,
    /// Surfaces whose cells changed this tick (noted by the navigation step), with the tiles
    /// the change touched when it was told cell by cell (`None`: anywhere).
    changed: BTreeMap<u64, Option<BTreeSet<u32>>>,
    /// The far-band slow system's groups for the current pass.
    far: Vec<Group>,
    /// Tile graphs of the areas that rows with places of their own walk (NAV-8), by area.
    graphs: BTreeMap<u64, graph::TileGraph>,
    /// Areas restored from a snapshot whose graph is built whole on the first tick, with the
    /// tick from which it is used.
    graphs_restored: BTreeMap<u64, graph::SavedGraph>,
}

impl CrowdWorld {
    /// Navigation notes a surface whose cells changed this tick: the cells, or `None` for a
    /// change anywhere.
    pub(crate) fn note_changed(&mut self, id: u64, cells: Option<(&crate::grid::Grid, &[u32])>) {
        let slot = self.changed.entry(id).or_insert_with(|| Some(BTreeSet::new()));
        match (slot.as_mut(), cells) {
            (Some(tiles), Some((g, cells))) => tiles.extend(cells.iter().map(|&c| g.tile_of(c))),
            _ => *slot = None,
        }
    }

    /// A crowd's rows, by crowd entity id.
    pub fn rows(&self, crowd: u64) -> Option<&[Row]> {
        self.crowds.get(&crowd).map(|c| c.rows.as_slice())
    }
}

/// The crowd module (decision 0492). It needs the navigation module, which owns the areas.
pub struct CrowdModule;

impl Module for CrowdModule {
    fn name(&self) -> &'static str {
        "crowd"
    }

    fn register(&self, r: &mut Registry) {
        r.register_component::<Crowd>();
        r.register_component::<CrowdSpawn>();
        r.register_component::<CrowdMember>();
        r.register_resource::<CrowdSettings>();
        r.register_resource::<CrowdRouteSettings>();
    }

    fn add_systems(&self, schedule: &mut Schedule) {
        schedule.add_systems(
            crowd_tick
                .in_set(engine_core::sets::LogicSet::Crowd)
                .after(super::nav_tick)
                .after(engine_core::slow::run),
        );
    }

    fn reload_on_edit(&self) -> &'static [&'static str] {
        &["Crowd"]
    }

    fn init(&self, world: &mut World) -> Result<()> {
        world.remove_resource::<CrowdWorld>();
        let crowds: Vec<(u64, Crowd)> = world
            .try_query::<(&SceneId, &Crowd)>()
            .map(|mut q| q.iter(world).map(|(id, c)| (id.0, c.clone())).collect())
            .unwrap_or_default();
        if crowds.is_empty() {
            return Ok(());
        }
        world.insert_resource(CrowdAccess {
            add: access_add,
            remove: access_remove,
            goal: access_goal,
            count: access_count,
            row: access_row,
            take: access_take,
            put: access_put,
            goal_row: access_goal_row,
            set_data: access_set_data,
            send: access_send,
            near: access_near,
            look: access_look,
            body: set_row_body,
            pose: set_row_pose,
            add_many: add_rows_at,
            send_many: send_rows_each,
            pace: set_row_pace,
        });
        BeforeExtract::add(world, "crowd", flush);
        CrowdDrawHooks::add(world, draw);
        SlowRegistry::add(
            world,
            SlowSystem {
                name: FAR_SYSTEM,
                period: FAR_PERIOD,
                units: far_units,
                run: far_slice,
            },
        )
        .map_err(|m| Errors::from(Diagnostic::error(codes::CROWD, m)))?;
        if !world.contains_resource::<Jobs>() {
            world.insert_resource(Jobs::shared());
        }
        let mut cw = CrowdWorld::default();
        let mut errors = Vec::new();
        for (id, c) in crowds {
            if let Err(m) = check(&c) {
                errors.push(Diagnostic::error(codes::CROWD, m).entity(id));
                continue;
            }
            match decode(&c.state) {
                Ok((rows, targets)) => {
                    let mut rt = CrowdRt {
                        surface: c.area.0,
                        rows,
                        ..CrowdRt::default()
                    };
                    // Every row with a target asks for its route, in row order; a restore then
                    // puts back the routes and the queue it saved.
                    rt.own.targets = targets;
                    rt.own.queue_all();
                    cw.crowds.insert(id, rt);
                }
                Err(m) => errors.push(
                    Diagnostic::error(codes::CROWD, format!("cannot read the crowd's state: {m}"))
                        .entity(id)
                        .fix("clear `state` to start the crowd empty"),
                ),
            }
        }
        world.insert_resource(cw);
        if errors.is_empty() {
            Ok(())
        } else {
            Err(Errors(errors))
        }
    }

    fn save(&self, world: &World) -> Option<Vec<u8>> {
        let cw = world.get_resource::<CrowdWorld>()?;
        let saved = Saved {
            crowds: cw
                .crowds
                .iter()
                .map(|(id, c)| {
                    (
                        *id,
                        SavedCrowd {
                            fields: c.fields.clone(),
                            arrived: c.arrived,
                            blocked: c.blocked,
                            dropped_events: c.dropped_events,
                        },
                    )
                })
                .collect(),
            far: cw.far.clone(),
        };
        let mut bytes = postcard::to_allocvec(&saved).ok()?;
        // Own routes follow, only when there is something of theirs: other crowds save what they did.
        let tick = world.get_resource::<SimClock>().map_or(0, |c| c.tick);
        // A graph restored but not built yet (saved again before a tick ran) is saved as it
        // was restored, so a second restore runs on as the first.
        let graphs: BTreeMap<u64, graph::SavedGraph> = cw
            .graphs
            .iter()
            .map(|(id, g)| (*id, g.saved(tick)))
            .chain(cw.graphs_restored.iter().map(|(id, g)| (*id, g.clone())))
            .collect();
        let own = route::SavedOwn {
            graphs: graphs.iter().map(|(id, g)| (*id, g.ready_at)).collect(),
            crowds: cw
                .crowds
                .iter()
                .filter(|(_, c)| !c.own.targets.is_empty() || !c.own.routes.is_empty())
                // Copies: a snapshot keeps its own state while the world runs on.
                .map(|(id, c)| {
                    (
                        *id,
                        route::SavedCrowd {
                            routes: c.own.routes.clone(),
                            queue: c.own.queue.clone(),
                            at: c.own.at.clone(),
                        },
                    )
                })
                .collect(),
            again: cw
                .crowds
                .iter()
                .flat_map(|(id, c)| {
                    let again = c.fields.iter().filter(|(_, f)| f.again);
                    again.map(|(g, _)| (*id, *g))
                })
                .collect(),
        };
        // Row looks follow the own-target bytes (written, empty, when only looks exist).
        let looks = SavedLooks {
            crowds: cw
                .crowds
                .iter()
                .filter(|(_, c)| !c.looks.is_empty())
                // A copy: a snapshot keeps its own looks while the world runs on.
                .map(|(id, c)| (*id, c.looks.clone()))
                .collect(),
        };
        // Then graphs of which a part is being made (written after empty looks if need be).
        let parts: BTreeMap<u64, graph::GraphPart> = graphs
            .into_iter()
            .filter_map(|(id, g)| Some((id, g.part?)))
            .collect();
        // Last the rows' poses. Each block is read by its place, so the ones before a block
        // that has something are written even when empty.
        let poses = SavedPoses {
            crowds: cw
                .crowds
                .iter()
                .filter(|(_, c)| !c.poses.is_empty())
                // A copy: a snapshot keeps its own poses while the world runs on.
                .map(|(id, c)| (*id, c.poses.clone()))
                .collect(),
        };
        let has_poses = !poses.crowds.is_empty();
        let has_parts = !parts.is_empty() || has_poses;
        let has_looks = !looks.crowds.is_empty() || has_parts;
        if !own.crowds.is_empty() || !own.graphs.is_empty() || !own.again.is_empty() || has_looks {
            bytes.extend(postcard::to_allocvec(&own).ok()?);
        }
        if has_looks {
            bytes.extend(postcard::to_allocvec(&looks).ok()?);
        }
        if has_parts {
            bytes.extend(postcard::to_allocvec(&parts).ok()?);
        }
        if has_poses {
            bytes.extend(postcard::to_allocvec(&poses).ok()?);
        }
        Some(bytes)
    }

    fn load(&self, world: &mut World, bytes: &[u8]) -> Result<()> {
        let bad = |e: postcard::Error| {
            Errors::from(Diagnostic::error(
                codes::SNAPSHOT,
                format!("cannot restore crowd state: {e}"),
            ))
        };
        let (saved, rest): (Saved, &[u8]) = postcard::take_from_bytes(bytes).map_err(bad)?;
        let (own, rest): (route::SavedOwn, &[u8]) = if rest.is_empty() {
            (route::SavedOwn::default(), rest)
        } else {
            postcard::take_from_bytes(rest).map_err(bad)?
        };
        let (looks, rest): (SavedLooks, &[u8]) = if rest.is_empty() {
            (SavedLooks::default(), rest)
        } else {
            postcard::take_from_bytes(rest).map_err(bad)?
        };
        let (mut parts, rest): (BTreeMap<u64, graph::GraphPart>, &[u8]) = if rest.is_empty() {
            (BTreeMap::new(), rest)
        } else {
            postcard::take_from_bytes(rest).map_err(bad)?
        };
        let poses: SavedPoses = if rest.is_empty() {
            SavedPoses::default()
        } else {
            postcard::from_bytes(rest).map_err(bad)?
        };
        let Some(mut cw) = world.get_resource_mut::<CrowdWorld>() else {
            return Ok(());
        };
        for (id, s) in saved.crowds {
            if let Some(c) = cw.crowds.get_mut(&id) {
                c.fields = s.fields;
                c.arrived = s.arrived;
                c.blocked = s.blocked;
                c.dropped_events = s.dropped_events;
            }
        }
        for (id, g) in own.again {
            if let Some(f) = cw.crowds.get_mut(&id).and_then(|c| c.fields.get_mut(&g)) {
                f.again = true;
            }
        }
        cw.graphs.clear();
        cw.graphs_restored = own
            .graphs
            .into_iter()
            .map(|(id, ready_at)| {
                let part = parts.remove(&id);
                (id, graph::SavedGraph { ready_at, part })
            })
            .collect();
        for (id, saved) in own.crowds {
            if let Some(c) = cw.crowds.get_mut(&id) {
                c.own.routes = saved.routes;
                c.own.queue = saved.queue;
                c.own.at = saved.at;
            }
        }
        for c in cw.crowds.values_mut() {
            c.looks.clear();
            c.poses.clear();
        }
        for (id, l) in looks.crowds {
            if let Some(c) = cw.crowds.get_mut(&id) {
                c.looks = l;
            }
        }
        for (id, p) in poses.crowds {
            if let Some(c) = cw.crowds.get_mut(&id) {
                c.poses = p;
            }
        }
        cw.far = saved.far;
        cw.changed.clear();
        Ok(())
    }
}

/// The values a crowd cannot run with.
fn check(c: &Crowd) -> std::result::Result<(), String> {
    if c.capacity > MAX_CAPACITY {
        return Err(format!("capacity {} is over {MAX_CAPACITY}", c.capacity));
    }
    if c.kinds.is_empty() || c.kinds.len() > MAX_KINDS {
        return Err(format!("a crowd needs 1 to {MAX_KINDS} kinds"));
    }
    if c.goals.len() > MAX_GOALS {
        return Err(format!("a crowd has at most {MAX_GOALS} goals"));
    }
    // NaN fails both tests.
    let ok = |v: f32| v.is_finite() && v >= 0.0;
    if c.kinds.iter().any(|k| !ok(k.speed) || !ok(k.radius)) {
        return Err("kind speeds and radii must be 0 or more".into());
    }
    Ok(())
}

// ---------------------------------------------------------------------------------------
// The tick.

/// Local point to the direction or point the grid takes.
fn cell_point(s: &Surface, p: [f32; 3]) -> [f32; 3] {
    if s.grid.is_flat() {
        p
    } else {
        norm(p).unwrap_or([0.0, 1.0, 0.0])
    }
}

fn cell_at(s: &Surface, p: [f32; 3]) -> u32 {
    s.grid.cell_of(cell_point(s, p))
}

/// Distance along the ground (the part of `b - a` across `up`).
fn flat_gap(a: [f32; 3], b: [f32; 3], up: [f32; 3]) -> f32 {
    let gap = sub(b, a);
    len(sub(gap, scale(up, dot(gap, up))))
}

/// How far a row at `a` is from its goal `b`: along the ground on a flat area; through
/// space on a round surface (PHY-15, decision 0608), where the far side of the world lies
/// straight below a row and has no distance across `up`. Within an arrival distance the
/// two differ by far less than a row's size.
fn goal_gap(g: &Grid, a: [f32; 3], b: [f32; 3]) -> f32 {
    match g.shape {
        grid::Shape::Sphere { .. } => len(sub(b, a)),
        _ => flat_gap(a, b, g.up(a)),
    }
}

/// The neighbour of `c` the field leads to: the open one with the least cost, lower than
/// `c`'s own (any, when `c` was not reached: a row standing on a cell that was blocked).
/// Ties by slot order.
fn downhill(g: &Grid, cost: &[u32], c: u32) -> Option<u32> {
    let here = cost[c as usize];
    let mut best: Option<(u32, u32)> = None;
    for k in 0..8 {
        let o = g.nbr[c as usize][k];
        if o == NONE || !g.can_step(c, k) {
            continue;
        }
        let v = cost[o as usize];
        if v == UNSET || v >= here {
            continue;
        }
        if best.is_none_or(|(b, _)| v < b) {
            best = Some((v, o));
        }
    }
    best.map(|b| b.1)
}

/// Runs up to `budget` cells of a field build; true when it is complete.
fn step_build(g: &Grid, b: &mut Build, budget: u32) -> bool {
    let mut heap: BinaryHeap<Reverse<(u32, u32)>> =
        std::mem::take(&mut b.heap).into_iter().map(Reverse).collect();
    let mut n = 0;
    while n < budget {
        let Some(Reverse((d, c))) = heap.pop() else {
            break;
        };
        if d > b.cost[c as usize] {
            continue;
        }
        n += 1;
        for k in 0..8 {
            let o = g.nbr[c as usize][k];
            if o == NONE {
                continue;
            }
            // The edge walked is o -> c: o open and allowed to step into c.
            let Some(back) = g.nbr[o as usize].iter().position(|x| *x == c) else {
                continue;
            };
            if g.weight(o) == 0 || !g.can_step(o, back) {
                continue;
            }
            let step = u32::try_from(g.step_cost(o, back)).unwrap_or(UNSET - 1);
            let nc = d.saturating_add(step).min(UNSET - 1);
            if nc < b.cost[o as usize] {
                b.cost[o as usize] = nc;
                heap.push(Reverse((nc, o)));
            }
        }
    }
    b.heap = heap.into_vec().into_iter().map(|r| r.0).collect();
    b.heap.is_empty()
}

fn new_build(cells: usize, goal: u32) -> Build {
    let mut cost = vec![UNSET; cells];
    cost[goal as usize] = 0;
    Build {
        cost,
        heap: vec![(0, goal)],
    }
}

/// The goal's cell: the open cell nearest the goal point.
fn goal_cell(s: &Surface, goal: [f32; 3]) -> Option<u32> {
    search::nearest_open(&s.grid, cell_at(s, s.to_local(goal)), 256)
}

/// The crowd step (Stage::Logic, after navigation and the slow systems).
fn crowd_tick(world: &mut World) {
    let Some(mut cw) = world.remove_resource::<CrowdWorld>() else {
        return;
    };
    let Some(nav) = world.remove_resource::<NavWorld>() else {
        world.insert_resource(cw);
        return;
    };
    let settings = world.get_resource::<CrowdSettings>().copied().unwrap_or_default();
    let dt = world.get_resource::<FixedStep>().map_or(DEFAULT_DT, |s| s.dt);
    let tick = world.get_resource::<SimClock>().map_or(0, |c| c.tick);
    let jobs = world.get_resource::<Jobs>().cloned().unwrap_or_default();
    let bands = world.get_resource::<CellAccess>().map(|a| a.band);

    // Crowds as the scene has them now, in id order (an off crowd stands still).
    let mut specs: Vec<(u64, Crowd)> = world
        .query_filtered::<(&SceneId, &Crowd), Without<Off>>()
        .iter(world)
        .map(|(id, c)| (id.0, c.clone()))
        .collect();
    specs.sort_by_key(|s| s.0);
    let all: BTreeSet<u64> = world
        .query::<(&SceneId, &Crowd)>()
        .iter(world)
        .map(|(id, _)| id.0)
        .collect();
    cw.crowds.retain(|id, _| all.contains(id));
    for (id, c) in &specs {
        let rt = cw.crowds.entry(*id).or_default();
        if rt.surface != c.area.0 {
            rt.surface = c.area.0;
            rt.fields.clear();
        }
    }

    for rt in cw.crowds.values_mut() {
        rt.edits += 1;
    }
    spawn_rows(world, &nav, &mut cw, tick);
    drop_lost_members(world, &mut cw);

    let changed = std::mem::take(&mut cw.changed);
    for (id, c) in &specs {
        let Some(rt) = cw.crowds.get_mut(id) else {
            continue;
        };
        let Some(s) = nav.surfaces.get(&rt.surface).filter(|s| !s.pending) else {
            continue;
        };
        let changed = changed.contains_key(&rt.surface);
        update_fields(s, rt, c, tick, changed, settings.field_cells_per_tick);
    }
    build_fields(&nav, &mut cw, &jobs, settings.field_cells_per_tick);
    let route_settings = world
        .get_resource::<CrowdRouteSettings>()
        .copied()
        .unwrap_or_default();
    let mut wanted = BTreeSet::new();
    for rt in cw.crowds.values() {
        route::followed(rt, &mut wanted);
    }
    let entities = route::entity_points(world, &wanted);
    update_graphs(&nav, &mut cw, &changed, &specs, tick, &route_settings, &jobs);

    let gaits = world
        .get_resource::<CrowdGaits>()
        .filter(|g| !g.0.is_empty())
        .cloned(); // a few shared handles
    let mut log: Vec<(u64, &'static str, serde_json::Value)> = Vec::new();
    for (id, c) in &specs {
        let Some(rt) = cw.crowds.get_mut(id) else {
            continue;
        };
        let Some(s) = nav.surfaces.get(&rt.surface).filter(|s| !s.pending) else {
            continue;
        };
        let mut events = Events {
            cap: settings.events_per_tick,
            crowd: *id,
            out: &mut log,
            logged: 0,
        };
        let graph = cw
            .graphs
            .get(&rt.surface)
            .filter(|g| g.complete() && tick >= g.ready_at);
        route::prepare(
            s,
            rt,
            c.arrive_distance.max(1e-3),
            &entities,
            changed.contains_key(&rt.surface),
            &route_settings,
            graph,
            &jobs,
            &mut events,
        );
        step_near(s, rt, c, bands, world, &jobs, dt, tick, &mut events);
        stride(s, rt, c, gaits.as_ref(), &jobs, dt);
    }
    if cw.far.is_empty() {
        cw.far = far_groups(&cw, &nav);
    }
    if !log.is_empty()
        && let Some(mut el) = world.get_resource_mut::<EventLog>()
    {
        for (crowd, kind, detail) in log {
            el.push(tick, kind, Some(crowd), None, detail);
        }
    }
    world.insert_resource(nav);
    world.insert_resource(cw);
}

/// Tile graphs (NAV-8): one per area a crowd with targets of its own walks, started when
/// missing or when the area's cells changed, built a slice a tick; a restored one is built
/// whole and used from the tick it was saved with.
fn update_graphs(
    nav: &NavWorld,
    cw: &mut CrowdWorld,
    changed: &BTreeMap<u64, Option<BTreeSet<u32>>>,
    specs: &[(u64, Crowd)],
    tick: u64,
    settings: &CrowdRouteSettings,
    jobs: &Jobs,
) {
    let wanted: BTreeSet<u64> = specs
        .iter()
        .filter_map(|(id, _)| cw.crowds.get(id))
        .filter(|rt| !rt.own.targets.is_empty())
        .map(|rt| rt.surface)
        .collect();
    cw.graphs.retain(|id, _| wanted.contains(id));
    let per_tick = settings.graph_tiles_per_tick.max(1);
    for id in wanted {
        let Some(s) = nav.surfaces.get(&id).filter(|s| !s.pending) else {
            continue;
        };
        if let Some(saved) = cw.graphs_restored.remove(&id) {
            let g = graph::TileGraph::restored(saved, &s.grid, tick, per_tick, jobs);
            cw.graphs.insert(id, g);
            // Cells that changed since the snapshot count like for a graph that ran on.
            if !changed.contains_key(&id) {
                continue;
            }
        }
        // The build's shares start next tick: the part round the changed tiles when the
        // change was told cell by cell, else the whole graph.
        match (changed.get(&id), cw.graphs.get_mut(&id)) {
            (Some(Some(tiles)), Some(g)) => {
                g.again(&s.grid, tick, per_tick, tiles);
                continue;
            }
            (Some(None), _) | (_, None) => {
                cw.graphs
                    .insert(id, graph::TileGraph::start(&s.grid, tick, per_tick));
                continue;
            }
            _ => {}
        }
        if let Some(g) = cw.graphs.get_mut(&id) {
            g.step(&s.grid, jobs, false);
        }
    }
}

/// Events of one crowd this tick, capped.
struct Events<'a> {
    cap: u32,
    crowd: u64,
    out: &'a mut Vec<(u64, &'static str, serde_json::Value)>,
    logged: u32,
}

impl Events<'_> {
    fn push(&mut self, rt: &mut CrowdRt, kind: &'static str, row: u32, goal: u16) {
        if self.logged >= self.cap {
            rt.dropped_events += 1;
            return;
        }
        self.logged += 1;
        self.out
            .push((self.crowd, kind, serde_json::json!({ "row": row, "goal": goal })));
    }
}

/// Near rows from which their aims and steps go to the job pool: below it, waking the pool
/// costs more than the rows' share saves (measured with 500 rows walking: 0.36 ms a tick on
/// one thread, 0.42 on four; with 2,000 rows four threads were a fifth faster).
const PARALLEL_ROWS: usize = 1_024;

/// The least ticks a set of goals keeps the fields when more than [`MAX_FIELDS`] are wanted.
const TURN: u64 = 300;

/// Which goals may have a field now. Up to [`MAX_FIELDS`] wanted goals: all of them. Beyond
/// that they take turns by goal number, each turn long enough to build the fields and walk by
/// them for a while. A function of the tick alone, so there is nothing to save.
fn in_turn(wanted: BTreeSet<u16>, goals: usize, tick: u64, build_ticks: u64) -> BTreeSet<u16> {
    if wanted.len() <= MAX_FIELDS {
        return wanted;
    }
    let goals = goals.clamp(1, MAX_GOALS) as u64;
    let turn = tick / TURN.max(4 * build_ticks);
    let first = (turn * MAX_FIELDS as u64 % goals) as u16;
    wanted
        .range(first..)
        .chain(wanted.range(..first))
        .take(MAX_FIELDS)
        .copied()
        .collect()
}

/// Fields the crowd's walking rows need: made when missing, rebuilt when the area changed,
/// the least recently asked for dropped past [`MAX_FIELDS`]. `budget`: cells of a build a tick.
fn update_fields(s: &Surface, rt: &mut CrowdRt, c: &Crowd, tick: u64, changed: bool, budget: u32) {
    // One flag per goal (at most 64): a scan of the rows with no allocation per row.
    let mut flags = [false; MAX_GOALS];
    for r in rt.rows.iter().filter(|r| r.status.walking()) {
        if let Some(f) = flags.get_mut(r.goal as usize) {
            *f = true;
        }
    }
    let wanted: BTreeSet<u16> = (0..c.goals.len().min(MAX_GOALS))
        .filter(|&g| flags[g])
        .map(|g| g as u16)
        .collect();
    let build_ticks = s.grid.cells() as u64 / u64::from(budget.max(1)) + 1;
    let wanted = in_turn(wanted, c.goals.len(), tick, build_ticks);
    for &g in &wanted {
        if let Some(f) = rt.fields.get_mut(&g) {
            f.used = tick;
            continue;
        }
        if rt.fields.len() >= MAX_FIELDS {
            // Least recently used first, then by goal: a fixed order. Never one in `wanted`,
            // which holds no more than fit: dropping it would start its build over each tick.
            let oldest = rt
                .fields
                .iter()
                .filter(|(k, _)| !wanted.contains(k))
                .min_by_key(|(k, f)| (f.used, **k))
                .map(|(k, _)| *k);
            if let Some(k) = oldest {
                rt.fields.remove(&k);
            }
        }
        let goal = c.goals[g as usize];
        let Some(cell) = goal_cell(s, [goal.x, goal.y, goal.z]) else {
            continue;
        };
        rt.fields.insert(
            g,
            Field {
                goal_cell: cell,
                build: Some(new_build(s.grid.cells(), cell)),
                used: tick,
                ..Field::default()
            },
        );
    }
    for (g, f) in rt.fields.iter_mut() {
        if changed {
            // The cache read the old cells: it holds only answers for the grid as it is now,
            // so a restored world, which starts with none, finds the same ones.
            f.ahead.clear();
            // One made just now has seen no cell yet, so nothing of it is out of date.
            f.again = f
                .build
                .as_ref()
                .is_none_or(|b| b.heap.first() != Some(&(0, f.goal_cell)));
        }
        // A build under way is finished first: thrown away at each change, none would ever be
        // done on an area that something moves over all the time (decision 0777).
        if f.again && f.build.is_none() {
            f.again = false;
            let goal = c.goals.get(*g as usize).copied().unwrap_or_default();
            if let Some(cell) = goal_cell(s, [goal.x, goal.y, goal.z]) {
                f.goal_cell = cell;
                f.build = Some(new_build(s.grid.cells(), cell));
            }
        }
    }
}

/// Runs every field build for this tick, one field per job, and swaps in the complete ones.
fn build_fields(nav: &NavWorld, cw: &mut CrowdWorld, jobs: &Jobs, budget: u32) {
    // Each build is behind its own lock so that the jobs can each take one; no lock is ever
    // contended, and the results do not depend on which thread ran which.
    let mut work: Vec<(u64, u16, Mutex<Build>)> = Vec::new();
    for (id, rt) in cw.crowds.iter_mut() {
        if nav.surfaces.get(&rt.surface).is_none_or(|s| s.pending) {
            continue;
        }
        for (g, f) in rt.fields.iter_mut() {
            if let Some(b) = f.build.take() {
                work.push((*id, *g, Mutex::new(b)));
            }
        }
    }
    if work.is_empty() {
        return;
    }
    let done: Vec<bool> = {
        let work = &work;
        let crowds = &cw.crowds;
        jobs.map_chunks_heavy(work.len(), 1, |r| {
            r.map(|i| {
                let (id, _, b) = &work[i];
                let Some(s) = crowds.get(id).and_then(|rt| nav.surfaces.get(&rt.surface)) else {
                    return false;
                };
                match b.lock() {
                    Ok(mut b) => step_build(&s.grid, &mut b, budget),
                    Err(_) => false,
                }
            })
            .collect::<Vec<_>>()
        })
        .into_iter()
        .flatten()
        .collect()
    };
    for ((id, g, b), complete) in work.into_iter().zip(done) {
        let Ok(b) = b.into_inner() else {
            continue;
        };
        let Some(f) = cw.crowds.get_mut(&id).and_then(|rt| rt.fields.get_mut(&g)) else {
            continue;
        };
        if complete {
            f.cost = b.cost;
            f.ahead.clear();
            f.version += 1;
        } else {
            f.build = Some(b);
        }
    }
}

/// The cell a row in cell `c` heads for: the furthest cell within [`LOOK`] steps down the
/// field that a straight line from `c`'s centre reaches through open cells. A pure function
/// of the field and the grid, so it is cached per cell ([`Field::ahead`]) without changing
/// any result.
fn ahead(g: &Grid, f: &Field, c: u32) -> Option<u32> {
    let first = downhill(g, &f.cost, c)?;
    let mut best = first;
    let mut cur = first;
    for _ in 1..LOOK {
        if cur == f.goal_cell {
            break;
        }
        let Some(n) = downhill(g, &f.cost, cur) else {
            break;
        };
        if !g.line_open(c, n) {
            break;
        }
        // Where cells have costs the straight line must be no dearer than the way down the
        // field, or rows would cut through mud and off a road (decision 0829).
        let (here, there) = (f.cost[c as usize], f.cost[n as usize]);
        if !g.cost_pct.is_empty()
            && here != UNSET
            && g.line_cost(c, n) > u64::from(here.saturating_sub(there))
        {
            break;
        }
        best = n;
        cur = n;
    }
    Some(best)
}

/// A near row's heading. `None` target: no way on.
struct Aim {
    target: Option<[f32; 3]>,
    /// The target is the goal itself (slow down to it).
    last: bool,
    status: RowStatus,
    /// A cell's [`ahead`] found this tick, for the cache.
    found: Option<(u32, u32)>,
    /// A row on its own route: the corner it heads for now.
    next: Option<u32>,
    /// A row on its own route that must search again from where it stands.
    replan: bool,
}

fn aim(s: &Surface, f: &Field, row: &Row, goal_local: [f32; 3]) -> Aim {
    let mut out = Aim {
        target: None,
        last: false,
        status: RowStatus::Waiting,
        found: None,
        next: None,
        replan: false,
    };
    if f.cost.is_empty() {
        return out;
    }
    let g = &s.grid;
    let c = cell_at(s, row.pos);
    out.status = RowStatus::Moving;
    if c == f.goal_cell {
        out.target = Some(goal_local);
        out.last = true;
        return out;
    }
    // A row that stood still last tick (just started, pushed into a wall's ring, held by a
    // corner) takes one step to the next cell's centre: from anywhere in its cell that step
    // stays in open cells.
    let next = if len(row.vel) < 1e-3 {
        downhill(g, &f.cost, c)
    } else {
        match f.ahead.get(c as usize).copied().filter(|a| *a != UNSET) {
            Some(a) => Some(a),
            None => {
                let a = ahead(g, f, c);
                out.found = a.map(|a| (c, a));
                a
            }
        }
    };
    match next {
        None => out.status = RowStatus::Blocked,
        Some(n) if n == f.goal_cell => {
            out.target = Some(goal_local);
            out.last = true;
        }
        Some(n) => out.target = Some(s.on_ground(g.centre[n as usize], 0.0)),
    }
    out
}

/// What the near step decided for one row.
#[derive(Clone, Copy)]
struct Step {
    row: u32,
    pos: [f32; 3],
    vel: [f32; 3],
    status: RowStatus,
}

/// Moves the crowd's near rows (bands 0 and 1) one tick, and gives every walking row its
/// band.
#[allow(clippy::too_many_arguments)]
fn step_near(
    s: &Surface,
    rt: &mut CrowdRt,
    c: &Crowd,
    bands: Option<engine_core::cells::BandFn>,
    world: &World,
    jobs: &Jobs,
    dt: f32,
    tick: u64,
    events: &mut Events<'_>,
) {
    // Bands, in parallel: each row is checked every [`BAND_TICKS`] ticks, rows spread over
    // them by index (a band follows anchors that move at walking pace; one cheap distance test
    // per row and anchor).
    if let Some(band) = bands {
        let rows = &rt.rows;
        let found: Vec<u8> = jobs
            .map_chunks(rows.len(), 1024, |r| {
                r.map(|i| {
                    let row = &rows[i];
                    if row.status == RowStatus::Free
                        || row.status == RowStatus::Out
                        || !(tick + i as u64).is_multiple_of(BAND_TICKS)
                    {
                        return row.band;
                    }
                    band(world, s.to_world(row.pos)).map_or(0, |b| b.min(255) as u8)
                })
                .collect::<Vec<_>>()
            })
            .into_iter()
            .flatten()
            .collect();
        for (row, b) in rt.rows.iter_mut().zip(found) {
            row.band = b;
        }
    }
    let near: Vec<u32> = rt
        .rows
        .iter()
        .enumerate()
        .filter(|(_, r)| r.status.walking() && r.band <= 1)
        .map(|(i, _)| i as u32)
        .collect();
    if near.is_empty() {
        return;
    }
    let goals: Vec<[f32; 3]> = c.goals.iter().map(|g| s.to_local([g.x, g.y, g.z])).collect();
    let empty = Field::default();
    let aims: Vec<Aim> = {
        let (rows, near, goals, fields, own) = (&rt.rows, &near, &goals, &rt.fields, &rt.own);
        let empty = &empty;
        jobs.map_chunks_when(near.len(), 512, near.len() >= PARALLEL_ROWS, |r| {
            r.map(|k| {
                let i = near[k];
                let row = &rows[i as usize];
                if row.goal == OWN_GOAL {
                    let a = route::aim(
                        s,
                        own.routes.get(&i),
                        row,
                        own.at.get(i as usize).copied().flatten(),
                        (tick + u64::from(i)).is_multiple_of(route::LOOK_TICKS),
                    );
                    return Aim {
                        target: a.target,
                        last: a.last,
                        status: a.status,
                        found: None,
                        next: Some(a.next),
                        replan: a.replan,
                    };
                }
                match goals.get(row.goal as usize) {
                    Some(&g) => aim(s, fields.get(&row.goal).unwrap_or(empty), row, g),
                    None => Aim {
                        target: None,
                        last: false,
                        status: RowStatus::Blocked,
                        found: None,
                        next: None,
                        replan: false,
                    },
                }
            })
            .collect::<Vec<_>>()
        })
        .into_iter()
        .flatten()
        .collect()
    };
    // Own routes move on to the corner the aim chose, and rows pushed off theirs ask again
    // (row order).
    for (k, a) in aims.iter().enumerate() {
        if let Some(next) = a.next
            && let Some(r) = rt.own.routes.get_mut(&near[k])
        {
            r.next = next;
            if a.replan && !r.queued {
                r.queued = true;
                rt.own.queue.push_back(near[k]);
            }
        }
    }
    // Cache what the aims found (row order; every value is the same pure function).
    for (k, a) in aims.iter().enumerate() {
        let Some((cell, to)) = a.found else {
            continue;
        };
        let goal = rt.rows[near[k] as usize].goal;
        if let Some(f) = rt.fields.get_mut(&goal) {
            if f.ahead.len() != f.cost.len() {
                f.ahead = vec![UNSET; f.cost.len()];
            }
            f.ahead[cell as usize] = to;
        }
    }
    // Band 0 rows avoid each other: steering sees only them as bodies (band 1 rows and
    // arrived rows stand aside).
    let kinds: Vec<(f32, f32)> = c.kinds.iter().map(|k| (k.speed, k.radius)).collect();
    let kind = |r: &Row| kinds.get(r.kind as usize).copied().unwrap_or((0.0, 0.0));
    let pace_of = |r: &Row| kind(r).0 * r.pace;
    // Index into `near` of each band 0 row, and back (u32::MAX: band 1).
    let mut body_of = vec![u32::MAX; near.len()];
    let mut zero: Vec<u32> = Vec::new();
    for (k, &i) in near.iter().enumerate() {
        if rt.rows[i as usize].band == 0 {
            body_of[k] = zero.len() as u32;
            zero.push(k as u32);
        }
    }
    let bodies: Vec<steer::Body> = zero
        .iter()
        .map(|&k| {
            let r = &rt.rows[near[k as usize] as usize];
            steer::Body {
                pos: r.pos,
                vel: r.vel,
                up: s.grid.up(r.pos),
                radius: kind(r).1,
                surface: 0,
            }
        })
        .collect();
    let wants: Vec<steer::Want> = zero
        .iter()
        .map(|&k| {
            let a = &aims[k as usize];
            steer::Want {
                target: a.target,
                last: a.last,
                speed: pace_of(&rt.rows[near[k as usize] as usize]),
                accel: 8.0,
            }
        })
        .collect();
    let buckets = steer::Buckets::new(&bodies, NEIGHBOUR_DISTANCE);
    let params = steer::Params {
        neighbour_distance: NEIGHBOUR_DISTANCE,
        horizon: 1.5,
        max_neighbours: 12,
        dt,
    };
    let arrive = c.arrive_distance.max(1e-3);
    let steps: Vec<Step> = {
        let rows = &rt.rows;
        let own_at = &rt.own.at;
        let (near, aims, bodies, wants, buckets, goals, body_of) =
            (&near, &aims, &bodies, &wants, &buckets, &goals, &body_of);
        let pace_of = &pace_of;
        jobs.map_chunks_when(near.len(), 256, near.len() >= PARALLEL_ROWS, |r| {
            r.map(|k| {
                let i = near[k];
                let row = &rows[i as usize];
                let a = &aims[k];
                let mut out = Step {
                    row: i,
                    pos: row.pos,
                    vel: [0.0; 3],
                    status: a.status,
                };
                let Some(t) = a.target else {
                    return out;
                };
                let b = body_of[k];
                let v = if b != u32::MAX {
                    steer::velocity(b as usize, bodies, wants, buckets, &params)
                } else {
                    // Band 1: straight along the field at the row's own speed, no avoidance.
                    let up = s.grid.up(row.pos);
                    let to = sub(t, row.pos);
                    let to = sub(to, scale(up, dot(to, up)));
                    let d = len(to);
                    let speed = pace_of(row);
                    let sp = if a.last { speed.min(d / dt) } else { speed };
                    if d > 1e-5 { scale(to, sp / d) } else { [0.0; 3] }
                };
                let (np, v, _) = slide(s, row.pos, v, dt);
                out.pos = s.on_ground(np, 0.0);
                out.vel = v;
                let g = if row.goal == OWN_GOAL {
                    own_at.get(i as usize).copied().flatten()
                } else {
                    goals.get(row.goal as usize).copied()
                };
                if let Some(g) = g
                    && goal_gap(&s.grid, out.pos, g) <= arrive
                {
                    out.status = RowStatus::Arrived;
                    out.vel = [0.0; 3];
                }
                out
            })
            .collect::<Vec<_>>()
        })
        .into_iter()
        .flatten()
        .collect()
    };
    for st in steps {
        let i = st.row;
        let before = rt.rows[i as usize].status;
        let goal = rt.rows[i as usize].goal;
        {
            let row = &mut rt.rows[i as usize];
            row.pos = st.pos;
            row.vel = st.vel;
            row.status = st.status;
            row.last = tick;
        }
        if st.status != before {
            match st.status {
                RowStatus::Arrived => {
                    rt.arrived += 1;
                    events.push(rt, "crowd_arrived", i, goal);
                }
                RowStatus::Blocked => {
                    rt.blocked += 1;
                    events.push(rt, "crowd_blocked", i, goal);
                }
                _ => {}
            }
        }
    }
}

/// How a row stands and moves, for drawing: its up (zero on flat surfaces: +Y), its speed and
/// the way it goes in radians. On a round surface a row stands on the way out from its centre and
/// walks in that tangent plane; flat ones stand on +Y (decision 0763).
fn facing(s: &Surface, r: &Row) -> (Vec3, f32, f32) {
    let v = qrot(s.rot, r.vel);
    if s.grid.is_flat() {
        let speed = (v[0] * v[0] + v[2] * v[2]).sqrt();
        return (Vec3::default(), speed, v[0].atan2(v[2]));
    }
    let u = qrot(s.rot, r.pos);
    let up = Vec3::new(u[0], u[1], u[2]);
    let [fx, fz] = engine_core::spatial::up_frame(up);
    let (along_x, along_z) = (dot(v, fx), dot(v, fz));
    (
        up,
        (along_x * along_x + along_z * along_z).sqrt(),
        along_x.atan2(along_z),
    )
}

/// Moves on the strides of rows drawn with legs that step (decision 0838). Presentation: reads
/// the rows, writes only their clocks. In parallel for many rows: a row's clock depends on
/// nothing but its own.
fn stride(s: &Surface, rt: &mut CrowdRt, c: &Crowd, gaits: Option<&CrowdGaits>, jobs: &Jobs, dt: f32) {
    let legs: Vec<Option<&CrowdLegs>> = c
        .kinds
        .iter()
        .map(|k| Some(&**gaits?.0.get(&k.draw?.0)?))
        .collect();
    if legs.iter().all(Option::is_none) {
        rt.strides = Vec::new();
        return;
    }
    rt.strides.resize(rt.rows.len(), RowStride::default());
    let (rows, before, bodies) = (&rt.rows, &rt.strides, &rt.bodies);
    let next = |i: usize| {
        let (r, mut w) = (&rows[i], before[i]);
        let drawn = !matches!(r.status, RowStatus::Free | RowStatus::Out);
        let Some(legs) = legs.get(r.kind as usize).copied().flatten().filter(|_| drawn) else {
            w.on = false;
            return w;
        };
        let (_, speed, yaw) = facing(s, r);
        let heading = (speed > 0.1).then_some(yaw);
        if !w.on {
            return RowStride {
                clock: GaitClock {
                    // Rows out of step: the golden ratio spreads them evenly.
                    cycle: (i as f32 * 0.618_034).fract(),
                    speed,
                    turn: 0.0,
                    yaw: heading.unwrap_or(0.0),
                },
                at: r.pos,
                on: true,
            };
        }
        // Rows the tick moves cover what they moved; far ones jump a pass at a time.
        let ground = if r.band <= 1 {
            len(sub(r.pos, w.at))
        } else {
            speed * dt
        };
        w.at = r.pos;
        let body = bodies.get(&(i as u32)).copied().unwrap_or(0);
        w.clock
            .advance(legs.of(body), legs.weight, 1.0, ground, heading, dt);
        w
    };
    let moved = jobs.map_chunks_when(rows.len(), 512, rows.len() >= PARALLEL_ROWS, |r| {
        r.map(next).collect::<Vec<_>>()
    });
    rt.strides.clear();
    rt.strides.extend(moved.into_iter().flatten());
}

/// Adds the rows of every `CrowdSpawn` due this tick.
fn spawn_rows(world: &mut World, nav: &NavWorld, cw: &mut CrowdWorld, tick: u64) {
    let mut spawners: Vec<(Entity, u64, CrowdSpawn)> = world
        .query_filtered::<(Entity, &SceneId, &CrowdSpawn), Without<Off>>()
        .iter(world)
        .filter(|(_, _, s)| s.count > 0 && s.per_tick > 0)
        .map(|(e, id, s)| (e, id.0, *s))
        .collect();
    if spawners.is_empty() {
        return;
    }
    spawners.sort_by_key(|s| s.1);
    let capacities: BTreeMap<u64, (u32, usize, usize)> = world
        .query::<(&SceneId, &Crowd)>()
        .iter(world)
        .map(|(id, c)| (id.0, (c.capacity, c.kinds.len(), c.goals.len())))
        .collect();
    for (e, id, sp) in spawners {
        let Some(&(cap, kinds, goals)) = capacities.get(&sp.crowd.0) else {
            continue;
        };
        let Some(rt) = cw.crowds.get_mut(&sp.crowd.0) else {
            continue;
        };
        let Some(s) = nav.surfaces.get(&rt.surface).filter(|s| !s.pending) else {
            continue;
        };
        if sp.kind as usize >= kinds || sp.goal as usize >= goals {
            continue;
        }
        let n = sp.per_tick.min(sp.count);
        let mut made = 0;
        for k in 0..n {
            let seed = id.wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ u64::from(sp.count - k);
            let at = scatter(seed, [sp.at.x, sp.at.y, sp.at.z], sp.spread);
            if add_row(rt, s, cap, at, sp.goal as u16, sp.kind as u16, sp.tag, tick).is_err() {
                break;
            }
            made += 1;
        }
        if let Some(mut c) = world.get_mut::<CrowdSpawn>(e) {
            // A full crowd ends the spawner (what did not fit is dropped, not retried).
            c.count = if made < n { 0 } else { c.count - made };
        }
    }
}

/// A point in a disc of `spread` metres round `at` on the XZ plane, from a seed (integer
/// hash; the square root keeps the scatter even).
fn scatter(seed: u64, at: [f32; 3], spread: f32) -> [f32; 3] {
    let mut x = seed;
    let mut next = || {
        x ^= x >> 33;
        x = x.wrapping_mul(0xff51_afd7_ed55_8ccd);
        x ^= x >> 33;
        x = x.wrapping_mul(0xc4ce_b9fe_1a85_ec53);
        x ^= x >> 33;
        (x >> 40) as f32 / (1u64 << 24) as f32
    };
    let (a, b) = (next(), next());
    let r = spread.max(0.0) * a.sqrt();
    // A turn as a unit vector from a point on the square's edge (no trigonometry).
    let t = b * 8.0;
    let (ux, uz) = if t < 2.0 {
        (1.0, t - 1.0)
    } else if t < 4.0 {
        (3.0 - t, 1.0)
    } else if t < 6.0 {
        (-1.0, 5.0 - t)
    } else {
        (t - 7.0, -1.0)
    };
    let l = (ux * ux + uz * uz).sqrt();
    [at[0] + r * ux / l, at[1], at[2] + r * uz / l]
}

/// Adds a row at world point `at` (moved to the nearest open cell), in the lowest free slot.
#[allow(clippy::too_many_arguments)]
fn add_row(
    rt: &mut CrowdRt,
    s: &Surface,
    capacity: u32,
    at: [f32; 3],
    goal: u16,
    kind: u16,
    tag: u32,
    tick: u64,
) -> std::result::Result<u32, String> {
    let used = rt.rows.iter().filter(|r| r.status != RowStatus::Free).count();
    if used >= capacity as usize {
        return Err(format!("the crowd is full ({capacity} rows)"));
    }
    let local = s.to_local(at);
    let c = cell_at(s, local);
    let open = search::nearest_open(&s.grid, c, 1024).ok_or("no open cell near that point")?;
    let p = if open == c {
        local
    } else {
        s.grid.centre[open as usize]
    };
    let row = Row {
        pos: s.on_ground(p, 0.0),
        goal,
        kind,
        tag,
        status: RowStatus::Waiting,
        last: tick,
        ..Row::default()
    };
    let slot = rt.rows.iter().position(|r| r.status == RowStatus::Free);
    Ok(match slot {
        Some(i) => {
            rt.rows[i] = row;
            i as u32
        }
        None => {
            rt.rows.push(row);
            (rt.rows.len() - 1) as u32
        }
    })
}

/// Rows taken out whose entity is gone are removed.
fn drop_lost_members(world: &mut World, cw: &mut CrowdWorld) {
    let any_out = cw
        .crowds
        .values()
        .any(|c| c.rows.iter().any(|r| r.status == RowStatus::Out));
    if !any_out {
        return;
    }
    let members: BTreeSet<(u64, u32)> = world
        .query::<&CrowdMember>()
        .iter(world)
        .map(|m| (m.crowd.0, m.row))
        .collect();
    for (id, rt) in cw.crowds.iter_mut() {
        for (i, r) in rt.rows.iter_mut().enumerate() {
            if r.status == RowStatus::Out && !members.contains(&(*id, i as u32)) {
                *r = Row::default();
                rt.own.clear(i as u32);
                rt.looks.remove(&(i as u32));
                rt.bodies.remove(&(i as u32));
                rt.poses.remove(&(i as u32));
                rt.walks.remove(&(i as u32));
            }
        }
    }
}

// ---------------------------------------------------------------------------------------
// Far bands: a slow system (package CORE-10).

fn far_units(world: &World) -> u64 {
    world
        .get_resource::<CrowdWorld>()
        .map_or(0, |c| c.far.len() as u64)
}

/// The far groups of every crowd: walking rows past band 1, by crowd, goal and cell.
fn far_groups(cw: &CrowdWorld, nav: &NavWorld) -> Vec<Group> {
    let mut out = Vec::new();
    for (id, rt) in &cw.crowds {
        let Some(s) = nav.surfaces.get(&rt.surface) else {
            continue;
        };
        let mut by: BTreeMap<(u16, u32), Vec<u32>> = BTreeMap::new();
        for (i, r) in rt.rows.iter().enumerate() {
            if r.status.walking() && r.band > 1 {
                by.entry((r.goal, cell_at(s, r.pos))).or_default().push(i as u32);
            }
        }
        out.extend(by.into_iter().map(|((goal, cell), rows)| Group {
            crowd: *id,
            goal,
            cell,
            rows,
        }));
    }
    out
}

/// Moves far groups `from..to` by the time since each row last moved; the last slice of a
/// pass makes the next pass's groups.
fn far_slice(world: &mut World, from: u64, to: u64) {
    let Some(mut cw) = world.remove_resource::<CrowdWorld>() else {
        return;
    };
    let Some(nav) = world.remove_resource::<NavWorld>() else {
        world.insert_resource(cw);
        return;
    };
    for rt in cw.crowds.values_mut() {
        rt.edits += 1;
    }
    let dt = world.get_resource::<FixedStep>().map_or(DEFAULT_DT, |s| s.dt);
    let tick = world.get_resource::<SimClock>().map_or(0, |c| c.tick);
    let specs: BTreeMap<u64, Crowd> = world
        .query_filtered::<(&SceneId, &Crowd), Without<Off>>()
        .iter(world)
        .map(|(id, c)| (id.0, c.clone()))
        .collect();
    let mut log: Vec<(u64, &'static str, serde_json::Value)> = Vec::new();
    let events_cap = world
        .get_resource::<CrowdSettings>()
        .copied()
        .unwrap_or_default()
        .events_per_tick;
    let end = (to as usize).min(cw.far.len());
    let groups: Vec<Group> = cw
        .far
        .get(from as usize..end)
        .map(<[Group]>::to_vec)
        .unwrap_or_default();
    let mut logged: BTreeMap<u64, u32> = BTreeMap::new();
    for g in &groups {
        let (Some(c), Some(rt)) = (specs.get(&g.crowd), cw.crowds.get_mut(&g.crowd)) else {
            continue;
        };
        let Some(s) = nav.surfaces.get(&rt.surface).filter(|s| !s.pending) else {
            continue;
        };
        let arrive = c.arrive_distance.max(1e-3);
        let goal_local = match c.goals.get(g.goal as usize) {
            Some(goal) => s.to_local([goal.x, goal.y, goal.z]),
            None if g.goal == OWN_GOAL => [0.0; 3],
            None => continue,
        };
        for &i in &g.rows {
            let Some(row) = rt.rows.get(i as usize).copied() else {
                continue;
            };
            // A row that came nearer meanwhile is moved by the tick; one whose goal changed
            // is in another group next pass.
            if !row.status.walking() || row.band <= 1 || row.goal != g.goal {
                continue;
            }
            let speed = c.kinds.get(row.kind as usize).map_or(0.0, |k| k.speed) * row.pace;
            let dist = speed * dt * (tick.saturating_sub(row.last)) as f32;
            let own_at = rt.own.at.get(i as usize).copied().flatten();
            let goal_local = if row.goal == OWN_GOAL {
                match own_at {
                    Some(p) => p,
                    // The tick marks a row whose target is gone.
                    None => continue,
                }
            } else {
                goal_local
            };
            let (pos, vel, status) = if row.goal == OWN_GOAL {
                match rt.own.routes.get_mut(&i) {
                    Some(r) => {
                        let (pos, vel, status, next) =
                            route::far_walk(s, r, row.pos, goal_local, dist, speed);
                        r.next = next;
                        (pos, vel, status)
                    }
                    None => (row.pos, [0.0; 3], RowStatus::Waiting),
                }
            } else {
                match rt.fields.get(&row.goal).filter(|f| !f.cost.is_empty()) {
                    None => (row.pos, [0.0; 3], RowStatus::Waiting),
                    Some(f) => far_walk(s, f, row.pos, goal_local, dist, speed),
                }
            };
            let status = if status == RowStatus::Moving && goal_gap(&s.grid, pos, goal_local) <= arrive {
                RowStatus::Arrived
            } else {
                status
            };
            let r = &mut rt.rows[i as usize];
            r.pos = pos;
            r.vel = if status == RowStatus::Moving {
                vel
            } else {
                [0.0; 3]
            };
            r.last = tick;
            let before = r.status;
            r.status = status;
            if status != before && matches!(status, RowStatus::Arrived | RowStatus::Blocked) {
                let kind = if status == RowStatus::Arrived {
                    rt.arrived += 1;
                    "crowd_arrived"
                } else {
                    rt.blocked += 1;
                    "crowd_blocked"
                };
                let n = logged.entry(g.crowd).or_default();
                if *n < events_cap {
                    *n += 1;
                    log.push((g.crowd, kind, serde_json::json!({ "row": i, "goal": g.goal })));
                } else {
                    rt.dropped_events += 1;
                }
            }
        }
    }
    if end >= cw.far.len() {
        cw.far = far_groups(&cw, &nav);
    }
    if !log.is_empty()
        && let Some(mut el) = world.get_resource_mut::<EventLog>()
    {
        for (crowd, kind, detail) in log {
            el.push(tick, kind, Some(crowd), None, detail);
        }
    }
    world.insert_resource(nav);
    world.insert_resource(cw);
}

/// Walks a far row `dist` metres along the field, cell centre to cell centre (keeping its
/// offset nowhere: far rows are counted per cell, not drawn apart). Returns position,
/// velocity and status.
fn far_walk(
    s: &Surface,
    f: &Field,
    mut pos: [f32; 3],
    goal: [f32; 3],
    mut dist: f32,
    speed: f32,
) -> ([f32; 3], [f32; 3], RowStatus) {
    let g = &s.grid;
    let mut c = cell_at(s, pos);
    let mut dir = [0.0; 3];
    for _ in 0..FAR_STEPS {
        if dist <= 0.0 {
            break;
        }
        let target = if c == f.goal_cell {
            goal
        } else {
            match downhill(g, &f.cost, c) {
                Some(n) => s.on_ground(g.centre[n as usize], 0.0),
                None => return (pos, [0.0; 3], RowStatus::Blocked),
            }
        };
        let up = g.up(pos);
        let to = sub(target, pos);
        let to = sub(to, scale(up, dot(to, up)));
        let d = len(to);
        if d <= 1e-4 {
            if c == f.goal_cell {
                break;
            }
            pos = target;
            c = cell_at(s, pos);
            continue;
        }
        dir = scale(to, 1.0 / d);
        if dist >= d {
            pos = target;
            dist -= d;
            c = cell_at(s, pos);
        } else {
            pos = s.on_ground(add(pos, scale(dir, dist)), 0.0);
            dist = 0.0;
        }
    }
    (pos, scale(dir, speed), RowStatus::Moving)
}

// ---------------------------------------------------------------------------------------
// Rows as scene text.

const B64: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

fn put_num(out: &mut Vec<u8>, mut v: u64) {
    loop {
        let b = (v & 0x7f) as u8;
        v >>= 7;
        if v == 0 {
            out.push(b);
            return;
        }
        out.push(b | 0x80);
    }
}

fn get_num(bytes: &[u8], at: &mut usize) -> std::result::Result<u64, String> {
    let mut v: u64 = 0;
    for shift in (0..64).step_by(7) {
        let b = *bytes.get(*at).ok_or("the text ends inside a number")?;
        *at += 1;
        v |= u64::from(b & 0x7f) << shift;
        if b & 0x80 == 0 {
            return Ok(v);
        }
    }
    Err("a number is too long".into())
}

fn base64(bytes: &[u8]) -> String {
    let mut s = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for c in bytes.chunks(3) {
        let n = (u32::from(c[0]) << 16)
            | (u32::from(c.get(1).copied().unwrap_or(0)) << 8)
            | u32::from(c.get(2).copied().unwrap_or(0));
        for k in 0..=c.len() {
            s.push(B64[(n >> (18 - 6 * k) & 63) as usize] as char);
        }
    }
    s
}

fn unbase64(s: &str) -> std::result::Result<Vec<u8>, String> {
    let mut out = Vec::with_capacity(s.len() * 3 / 4);
    let mut n: u32 = 0;
    let mut bits = 0;
    for ch in s.bytes() {
        let v = B64
            .iter()
            .position(|b| *b == ch)
            .ok_or("a character outside base64")? as u32;
        n = (n << 6) | v;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((n >> bits & 0xff) as u8);
        }
    }
    Ok(out)
}

/// The rows as `"<chunk>:<base64>"` strings, chunks with no row left out. The same rows
/// always give the same text. A row with a target of its own (NAV-8, decision 0822) has
/// [`route::TARGET_FLAG`] in its status number and the target after its fields, and one with a
/// pace of its own (decision 0950) [`PACE_FLAG`] and the pace last; a crowd without either
/// writes what it did before.
fn encode(rows: &[Row], targets: &BTreeMap<u32, CrowdTarget>) -> Vec<String> {
    let mut out = Vec::new();
    for (k, chunk) in rows.chunks(CHUNK_ROWS).enumerate() {
        // Free rows after the chunk's last row are left out (they carry nothing).
        let Some(end) = chunk.iter().rposition(|r| r.status != RowStatus::Free) else {
            continue;
        };
        let mut b = Vec::with_capacity((end + 1) * 40);
        for (j, r) in chunk[..=end].iter().enumerate() {
            let target = if r.status == RowStatus::Free || targets.is_empty() {
                None
            } else {
                targets.get(&((k * CHUNK_ROWS + j) as u32))
            };
            let mut flag = if target.is_some() { route::TARGET_FLAG } else { 0 };
            let paced = r.status != RowStatus::Free && r.pace != 1.0;
            if paced {
                flag |= PACE_FLAG;
            }
            put_num(&mut b, r.status as u64 | flag);
            if r.status == RowStatus::Free {
                continue;
            }
            for v in r.pos.iter().chain(&r.vel).chain(&r.data) {
                put_num(&mut b, u64::from(v.to_bits()));
            }
            put_num(&mut b, u64::from(r.goal));
            put_num(&mut b, u64::from(r.kind));
            put_num(&mut b, u64::from(r.tag));
            put_num(&mut b, u64::from(r.band));
            put_num(&mut b, r.last);
            if let Some(t) = target {
                route::encode_target(&mut b, t, put_num);
            }
            if paced {
                put_num(&mut b, u64::from(r.pace.to_bits()));
            }
        }
        out.push(format!("{k}:{}", base64(&b)));
    }
    out
}

/// Rows and targets of their own from what [`encode`] wrote.
type Decoded = (Vec<Row>, BTreeMap<u32, CrowdTarget>);

fn decode(state: &[String]) -> std::result::Result<Decoded, String> {
    let mut rows: Vec<Row> = Vec::new();
    let mut targets: BTreeMap<u32, CrowdTarget> = BTreeMap::new();
    for s in state {
        let (k, text) = s.split_once(':').ok_or("a state string has no `<chunk>:`")?;
        let k: usize = k.parse().map_err(|_| "a chunk number is not a number")?;
        if k > MAX_CAPACITY as usize / CHUNK_ROWS {
            return Err("a chunk number is past the largest crowd".into());
        }
        let bytes = unbase64(text)?;
        let mut at = 0;
        let start = k * CHUNK_ROWS;
        let mut i = start;
        while at < bytes.len() {
            if i >= start + CHUNK_ROWS {
                return Err("a chunk holds more than 1,024 rows".into());
            }
            let number = get_num(&bytes, &mut at)?;
            let status = RowStatus::from_u8(number & !(route::TARGET_FLAG | PACE_FLAG));
            let mut r = Row {
                status,
                ..Row::default()
            };
            if status != RowStatus::Free {
                let mut f = [0.0f32; 8];
                for v in f.iter_mut() {
                    *v = f32::from_bits(
                        u32::try_from(get_num(&bytes, &mut at)?).map_err(|_| "a float is too large")?,
                    );
                }
                r.pos = [f[0], f[1], f[2]];
                r.vel = [f[3], f[4], f[5]];
                r.data = [f[6], f[7]];
                let small = |v: u64| u16::try_from(v).map_err(|_| "a goal or kind is too large".to_string());
                r.goal = small(get_num(&bytes, &mut at)?)?;
                r.kind = small(get_num(&bytes, &mut at)?)?;
                r.tag = u32::try_from(get_num(&bytes, &mut at)?).map_err(|_| "a tag is too large")?;
                r.band = u8::try_from(get_num(&bytes, &mut at)?).map_err(|_| "a band is too large")?;
                r.last = get_num(&bytes, &mut at)?;
                if number & route::TARGET_FLAG != 0 {
                    targets.insert(i as u32, route::decode_target(&bytes, &mut at, get_num)?);
                }
                if number & PACE_FLAG != 0 {
                    let bits = u32::try_from(get_num(&bytes, &mut at)?).map_err(|_| "a pace is too large")?;
                    r.pace = check_pace(f32::from_bits(bits))?;
                }
            }
            if rows.len() <= i {
                rows.resize(i + 1, Row::default());
            }
            rows[i] = r;
            i += 1;
        }
    }
    // Trailing free slots carry nothing (the lowest free slot is taken first either way).
    while rows.last().is_some_and(|r| r.status == RowStatus::Free) {
        rows.pop();
    }
    Ok((rows, targets))
}

/// Writes every crowd's rows into its `Crowd::state` (before the scene is read).
fn flush(world: &mut World) {
    let Some(cw) = world.remove_resource::<CrowdWorld>() else {
        return;
    };
    let ids: Vec<(Entity, u64)> = world
        .query_filtered::<(Entity, &SceneId), With<Crowd>>()
        .iter(world)
        .map(|(e, id)| (e, id.0))
        .collect();
    for (e, id) in ids {
        let Some(rt) = cw.crowds.get(&id) else {
            continue;
        };
        let text = encode(&rt.rows, &rt.own.targets);
        if let Some(mut c) = world.get_mut::<Crowd>(e)
            && c.state != text
        {
            c.state = text;
        }
    }
    world.insert_resource(cw);
}

// ---------------------------------------------------------------------------------------
// What games, operations and scripts call.

/// The crowd entity's spec and runtime, and its surface, for a read.
fn parts(world: &World, crowd: u64) -> std::result::Result<(Crowd, &CrowdRt, &Surface), String> {
    let c = crowd_spec(world, crowd)?;
    let cw = world
        .get_resource::<CrowdWorld>()
        .ok_or("the scene has no crowd")?;
    let rt = cw
        .crowds
        .get(&crowd)
        .ok_or(format!("entity {crowd} has no Crowd"))?;
    let nav = world
        .get_resource::<NavWorld>()
        .ok_or("the scene has no NavArea or NavSurface")?;
    let s = nav.surfaces.get(&rt.surface).ok_or(format!(
        "the crowd's area {} has no NavArea or NavSurface",
        rt.surface
    ))?;
    Ok((c, rt, s))
}

/// The entity with scene id `id` (a scan: for calls, not per tick).
fn entity_by_id(world: &World, id: u64) -> Option<Entity> {
    let mut q = world.try_query::<(Entity, &SceneId)>()?;
    q.iter(world).find(|(_, s)| s.0 == id).map(|(e, _)| e)
}

fn crowd_spec(world: &World, crowd: u64) -> std::result::Result<Crowd, String> {
    let e = entity_by_id(world, crowd).ok_or(format!("no entity {crowd}"))?;
    world
        .get::<Crowd>(e)
        .cloned()
        .ok_or(format!("entity {crowd} has no Crowd"))
}

/// Runs `f` with the crowd's runtime and surface lent mutably (between ticks or in a script).
fn with_crowd<R>(
    world: &mut World,
    crowd: u64,
    f: impl FnOnce(&mut World, &Crowd, &mut CrowdRt, &Surface) -> std::result::Result<R, String>,
) -> std::result::Result<R, String> {
    let c = crowd_spec(world, crowd)?;
    let mut cw = world
        .remove_resource::<CrowdWorld>()
        .ok_or("the scene has no crowd")?;
    let Some(nav) = world.remove_resource::<NavWorld>() else {
        world.insert_resource(cw);
        return Err("the scene has no NavArea or NavSurface".into());
    };
    let out = match (cw.crowds.get_mut(&crowd), nav.surfaces.get(&c.area.0)) {
        (Some(rt), Some(s)) if !s.pending => {
            rt.edits += 1;
            f(world, &c, rt, s)
        }
        (Some(_), Some(_)) => Err("the crowd's area is baked after the first tick".into()),
        (None, _) => Err(format!("entity {crowd} has no Crowd")),
        (_, None) => Err(format!(
            "the crowd's area {} has no NavArea or NavSurface",
            c.area.0
        )),
    };
    world.insert_resource(nav);
    world.insert_resource(cw);
    out
}

/// Adds `count` rows scattered over a disc of `spread` metres round world point `at`.
/// Returns the rows' indices.
#[allow(clippy::too_many_arguments)]
pub fn add_rows(
    world: &mut World,
    crowd: u64,
    at: [f32; 3],
    spread: f32,
    count: u32,
    goal: u32,
    kind: u32,
    tag: u32,
) -> std::result::Result<Vec<u32>, String> {
    let tick = world.get_resource::<SimClock>().map_or(0, |c| c.tick);
    with_crowd(world, crowd, |_, c, rt, s| {
        if goal as usize >= c.goals.len() {
            return Err(format!("goal {goal} is past the crowd's {} goals", c.goals.len()));
        }
        if kind as usize >= c.kinds.len() {
            return Err(format!("kind {kind} is past the crowd's {} kinds", c.kinds.len()));
        }
        let mut out = Vec::with_capacity(count as usize);
        for k in 0..count {
            let p = if count == 1 && spread <= 0.0 {
                at
            } else {
                scatter(crowd ^ (u64::from(k) << 32) ^ (rt.rows.len() as u64), at, spread)
            };
            out.push(add_row(
                rt,
                s,
                c.capacity,
                p,
                goal as u16,
                kind as u16,
                tag,
                tick,
            )?);
        }
        Ok(out)
    })
}

/// Most rows one call adds or sends (each to its own point).
pub const MANY_ROWS: usize = 10_000;

/// Adds one row at each of `points` (world space, each moved to the nearest open cell),
/// heading for goal index `goal`, of kind `kind` with tag `tag`. Returns the rows in the
/// points' order. All or nothing: refused when a point is not finite, when they do not all
/// fit in the crowd, or past [`MANY_ROWS`].
pub fn add_rows_at(
    world: &mut World,
    crowd: u64,
    points: &[[f32; 3]],
    goal: u32,
    kind: u32,
    tag: u32,
) -> std::result::Result<Vec<u32>, String> {
    if points.len() > MANY_ROWS {
        return Err(format!("at most {MANY_ROWS} rows a call"));
    }
    if points.iter().flatten().any(|v| !v.is_finite()) {
        return Err("every point must be finite".into());
    }
    let tick = world.get_resource::<SimClock>().map_or(0, |c| c.tick);
    with_crowd(world, crowd, |_, c, rt, s| {
        if goal as usize >= c.goals.len() {
            return Err(format!("goal {goal} is past the crowd's {} goals", c.goals.len()));
        }
        if kind as usize >= c.kinds.len() {
            return Err(format!("kind {kind} is past the crowd's {} kinds", c.kinds.len()));
        }
        let used = rt.rows.iter().filter(|r| r.status != RowStatus::Free).count();
        if used + points.len() > c.capacity as usize {
            return Err(format!(
                "{} rows do not fit: the crowd holds {used} of {}",
                points.len(),
                c.capacity
            ));
        }
        let mut out = Vec::with_capacity(points.len());
        for &p in points {
            out.push(add_row(
                rt,
                s,
                c.capacity,
                p,
                goal as u16,
                kind as u16,
                tag,
                tick,
            )?);
        }
        Ok(out)
    })
}

/// Sends each row of `rows` to its own target, the one at the same place in `targets` (a
/// point, a row to follow or an entity), as [`send_row`] does for one. Returns how many were
/// sent. All or nothing: refused when the lists differ in length, past [`MANY_ROWS`], or when
/// any row or target is refused, before any row is sent.
pub fn send_rows_each(
    world: &mut World,
    crowd: u64,
    rows: &[u32],
    targets: &[CrowdTarget],
) -> std::result::Result<u32, String> {
    if rows.len() != targets.len() {
        return Err(format!("{} rows but {} targets", rows.len(), targets.len()));
    }
    if rows.len() > MANY_ROWS {
        return Err(format!("at most {MANY_ROWS} rows a call"));
    }
    for t in targets {
        check_target(world, t)?;
    }
    with_crowd(world, crowd, |_, _, rt, _| {
        for (&i, t) in rows.iter().zip(targets) {
            if rt
                .rows
                .get(i as usize)
                .is_none_or(|r| r.status == RowStatus::Free)
            {
                return Err(format!("crowd {crowd} has no row {i}"));
            }
            match *t {
                CrowdTarget::Row(o) if o == i => return Err(format!("row {i} cannot follow itself")),
                CrowdTarget::Row(o)
                    if rt
                        .rows
                        .get(o as usize)
                        .is_none_or(|r| r.status == RowStatus::Free) =>
                {
                    return Err(format!("there is no row {o} to follow"));
                }
                _ => {}
            }
        }
        for (&i, &t) in rows.iter().zip(targets) {
            send_one(rt, i, t)?;
        }
        Ok(rows.len() as u32)
    })
}

/// Whether a row passes a filter.
fn passes(s: &Surface, r: &Row, f: &CrowdFilter) -> bool {
    if r.status == RowStatus::Free {
        return false;
    }
    if f.goal.is_some_and(|g| u32::from(r.goal) != g)
        || f.kind.is_some_and(|k| u32::from(r.kind) != k)
        || f.tag.is_some_and(|t| r.tag != t)
    {
        return false;
    }
    match f.near {
        Some([x, y, z, radius]) => {
            let p = s.to_world(r.pos);
            let d = sub(p, [x, y, z]);
            dot(d, d) <= radius * radius
        }
        None => true,
    }
}

/// Removes rows: those listed, or every row that passes `filter`. Rows taken out stay.
/// Returns how many went.
pub fn remove_rows(
    world: &mut World,
    crowd: u64,
    rows: &[u32],
    filter: &CrowdFilter,
) -> std::result::Result<u32, String> {
    with_crowd(world, crowd, |_, _, rt, s| {
        let mut n = 0;
        let listed: BTreeSet<u32> = rows.iter().copied().collect();
        for (i, r) in rt.rows.iter_mut().enumerate() {
            let hit = if listed.is_empty() {
                passes(s, r, filter)
            } else {
                listed.contains(&(i as u32)) && r.status != RowStatus::Free
            };
            if hit && r.status != RowStatus::Out {
                *r = Row::default();
                rt.own.clear(i as u32);
                rt.looks.remove(&(i as u32));
                rt.bodies.remove(&(i as u32));
                rt.poses.remove(&(i as u32));
                rt.walks.remove(&(i as u32));
                n += 1;
            }
        }
        Ok(n)
    })
}

/// Sends every row that passes `filter` (or the rows listed) to `goal`. Returns how many.
pub fn set_goal(
    world: &mut World,
    crowd: u64,
    rows: &[u32],
    filter: &CrowdFilter,
    goal: u32,
) -> std::result::Result<u32, String> {
    with_crowd(world, crowd, |_, c, rt, s| {
        if goal as usize >= c.goals.len() {
            return Err(format!("goal {goal} is past the crowd's {} goals", c.goals.len()));
        }
        let listed: BTreeSet<u32> = rows.iter().copied().collect();
        let mut n = 0;
        for (i, r) in rt.rows.iter_mut().enumerate() {
            let hit = if listed.is_empty() {
                passes(s, r, filter)
            } else {
                listed.contains(&(i as u32)) && r.status != RowStatus::Free
            };
            if !hit {
                continue;
            }
            r.goal = goal as u16;
            rt.own.clear(i as u32);
            if r.status != RowStatus::Out {
                r.status = RowStatus::Waiting;
                r.vel = [0.0; 3];
            }
            n += 1;
        }
        Ok(n)
    })
}

/// Sends one row to `goal` (the same change as [`set_goal`], by index, without a scan).
pub fn set_row_goal(world: &mut World, crowd: u64, row: u32, goal: u32) -> std::result::Result<(), String> {
    with_crowd(world, crowd, |_, c, rt, _| {
        if goal as usize >= c.goals.len() {
            return Err(format!("goal {goal} is past the crowd's {} goals", c.goals.len()));
        }
        let r = rt
            .rows
            .get_mut(row as usize)
            .filter(|r| r.status != RowStatus::Free)
            .ok_or(format!("crowd {crowd} has no row {row}"))?;
        // A row already on its goal keeps walking, arrived or not.
        if u32::from(r.goal) != goal {
            r.goal = goal as u16;
            if r.status != RowStatus::Out {
                r.status = RowStatus::Waiting;
                r.vel = [0.0; 3];
            }
            rt.own.clear(row);
        }
        Ok(())
    })
}

/// Sends every row listed (or, with no list, every row that passes `filter`) to a target of
/// its own (package NAV-8, decision 0821): it waits for its route in the crowd's queue, then
/// walks it. Returns how many rows were sent. A shared goal set again ends the target.
pub fn send_rows(
    world: &mut World,
    crowd: u64,
    rows: &[u32],
    filter: &CrowdFilter,
    target: CrowdTarget,
) -> std::result::Result<u32, String> {
    check_target(world, &target)?;
    with_crowd(world, crowd, |_, _, rt, s| {
        let listed: BTreeSet<u32> = rows.iter().copied().collect();
        let hits: Vec<u32> = rt
            .rows
            .iter()
            .enumerate()
            .filter(|(i, r)| {
                if listed.is_empty() {
                    passes(s, r, filter)
                } else {
                    listed.contains(&(*i as u32)) && r.status != RowStatus::Free
                }
            })
            .map(|(i, _)| i as u32)
            .collect();
        for &i in &hits {
            send_one(rt, i, target)?;
        }
        Ok(hits.len() as u32)
    })
}

/// Sends one row to a target of its own (the same as [`send_rows`] for one row, without a
/// scan).
pub fn send_row(
    world: &mut World,
    crowd: u64,
    row: u32,
    target: CrowdTarget,
) -> std::result::Result<(), String> {
    check_target(world, &target)?;
    // Called once per row from scripts (thousands a tick), so it reads the crowd's area from
    // its runtime (the area the crowd step uses) instead of searching the entities for the
    // `Crowd`.
    let area = world
        .get_resource::<CrowdWorld>()
        .and_then(|cw| cw.crowds.get(&crowd))
        .map(|rt| rt.surface)
        .ok_or(format!("entity {crowd} has no Crowd"))?;
    if world
        .get_resource::<NavWorld>()
        .and_then(|nav| nav.surfaces.get(&area))
        .is_none_or(|s| s.pending)
    {
        return Err(format!("the crowd's area {area} is not baked yet"));
    }
    let mut cw = world
        .get_resource_mut::<CrowdWorld>()
        .ok_or("the scene has no crowd")?;
    let rt = cw
        .crowds
        .get_mut(&crowd)
        .ok_or(format!("entity {crowd} has no Crowd"))?;
    if rt
        .rows
        .get(row as usize)
        .is_none_or(|r| r.status == RowStatus::Free)
    {
        return Err(format!("crowd {crowd} has no row {row}"));
    }
    send_one(rt, row, target)
}

/// The target of a row of its own, if it has one.
pub fn row_target(world: &World, crowd: u64, row: u32) -> Option<CrowdTarget> {
    let cw = world.get_resource::<CrowdWorld>()?;
    cw.crowds.get(&crowd)?.own.targets.get(&row).copied()
}

/// Gives row `row` the look `look` (package ANI-12, decision 0824); the default look takes
/// its own away. Drawing reads it each frame; the simulation never does.
pub fn set_row_look(
    world: &mut World,
    crowd: u64,
    row: u32,
    look: CrowdRowLook,
) -> std::result::Result<(), String> {
    if look.second.iter().chain([&look.fade]).any(|v| !v.is_finite()) {
        return Err("look values must be finite numbers".into());
    }
    if look.patch > 255 || look.patch_place > 255 {
        return Err("patch and patch_place are at most 255".into());
    }
    let mut cw = world
        .get_resource_mut::<CrowdWorld>()
        .ok_or("the scene has no crowd")?;
    let rt = cw
        .crowds
        .get_mut(&crowd)
        .ok_or(format!("entity {crowd} has no Crowd"))?;
    if rt
        .rows
        .get(row as usize)
        .is_none_or(|r| r.status == RowStatus::Free)
    {
        return Err(format!("crowd {crowd} has no row {row}"));
    }
    let l = RowLook::of(&look);
    if l.is_plain() {
        rt.looks.remove(&row);
    } else {
        rt.looks.insert(row, l);
    }
    Ok(())
}

/// Draws row `row` with body `body` of the `BodyTable` (package ANI-13, decision 0832); 0
/// takes its body away. Drawing reads it each frame; the simulation never does.
pub fn set_row_body(world: &mut World, crowd: u64, row: u32, body: u32) -> std::result::Result<(), String> {
    let mut cw = world
        .get_resource_mut::<CrowdWorld>()
        .ok_or("the scene has no crowd")?;
    let rt = cw
        .crowds
        .get_mut(&crowd)
        .ok_or(format!("entity {crowd} has no Crowd"))?;
    if rt
        .rows
        .get(row as usize)
        .is_none_or(|r| r.status == RowStatus::Free)
    {
        return Err(format!("crowd {crowd} has no row {row}"));
    }
    if body == 0 {
        rt.bodies.remove(&row);
    } else {
        rt.bodies.insert(row, body);
    }
    Ok(())
}

/// Row `row`'s body, if it has one.
pub fn row_body(world: &World, crowd: u64, row: u32) -> Option<u32> {
    let cw = world.get_resource::<CrowdWorld>()?;
    cw.crowds.get(&crowd)?.bodies.get(&row).copied()
}

/// Draws row `row` in a pose (decision 0953): one clip of its draw entity's bake and a facing,
/// such as lying asleep, whether the row stands or walks; `None` takes it away. Drawing reads it
/// each frame; the simulation never does, so other rows still step round it as round anyone.
pub fn set_row_pose(
    world: &mut World,
    crowd: u64,
    row: u32,
    pose: Option<CrowdRowPose>,
) -> std::result::Result<(), String> {
    if pose.is_some_and(|p| !p.yaw_degrees.is_finite()) {
        return Err("yaw_degrees must be a finite number".into());
    }
    let mut cw = world
        .get_resource_mut::<CrowdWorld>()
        .ok_or("the scene has no crowd")?;
    let rt = cw
        .crowds
        .get_mut(&crowd)
        .ok_or(format!("entity {crowd} has no Crowd"))?;
    if rt
        .rows
        .get(row as usize)
        .is_none_or(|r| r.status == RowStatus::Free)
    {
        return Err(format!("crowd {crowd} has no row {row}"));
    }
    match pose {
        Some(p) => {
            rt.poses.insert(
                row,
                RowPose {
                    clip: p.clip,
                    yaw_degrees: p.yaw_degrees,
                },
            );
        }
        None => {
            rt.poses.remove(&row);
        }
    }
    Ok(())
}

/// Says how row `row` is drawn while its legs step (decision 0838): the clip on the rest of it,
/// whether its arms follow that clip, and the slope it stands on; `None` takes it back. Drawing
/// reads it each frame, the simulation never does; not saved.
pub fn set_row_walk(
    world: &mut World,
    crowd: u64,
    row: u32,
    walk: Option<CrowdRowWalk>,
) -> std::result::Result<(), String> {
    if walk.is_some_and(|w| !(0.0..=1.0).contains(&w.arms)) {
        return Err("arms must be 0 to 1".into());
    }
    let mut cw = world
        .get_resource_mut::<CrowdWorld>()
        .ok_or("the scene has no crowd")?;
    let rt = cw
        .crowds
        .get_mut(&crowd)
        .ok_or(format!("entity {crowd} has no Crowd"))?;
    if rt
        .rows
        .get(row as usize)
        .is_none_or(|r| r.status == RowStatus::Free)
    {
        return Err(format!("crowd {crowd} has no row {row}"));
    }
    match walk {
        Some(w) => rt.walks.insert(row, w),
        None => rt.walks.remove(&row),
    };
    Ok(())
}

/// Row `row`'s pose, if it holds one.
pub fn row_pose(world: &World, crowd: u64, row: u32) -> Option<RowPose> {
    let cw = world.get_resource::<CrowdWorld>()?;
    cw.crowds.get(&crowd)?.poses.get(&row).copied()
}

/// Row `row`'s look, if it has one of its own.
pub fn row_look(world: &World, crowd: u64, row: u32) -> Option<RowLook> {
    let cw = world.get_resource::<CrowdWorld>()?;
    cw.crowds.get(&crowd)?.looks.get(&row).copied()
}

/// Who stands near whom (package NAV-9, decision 0823): for each row in `rows`, up to `max`
/// rows of the same crowd within `radius` metres of it (straight through space), nearest
/// first, the lower row first at equal distance. A free or taken-out row, asked or found,
/// is left out (an asked one gets an empty list). The crowd's lookup is built when asked, at
/// most once between two changes of its rows.
pub fn near_rows(
    world: &mut World,
    crowd: u64,
    rows: &[u32],
    radius: f32,
    max: u32,
) -> std::result::Result<Vec<Vec<u32>>, String> {
    if rows.len() > near::MAX_ASKED {
        return Err(format!("at most {} rows a call", near::MAX_ASKED));
    }
    if !radius.is_finite() || radius < 0.0 {
        return Err("radius must be a finite number of metres, 0 or more".into());
    }
    let max = max.min(near::MAX_NEAR);
    let area = world
        .try_query::<(&SceneId, &Crowd)>()
        .and_then(|mut q| q.iter(world).find(|(id, _)| id.0 == crowd).map(|(_, c)| c.area.0))
        .ok_or(format!("entity {crowd} has no Crowd"))?;
    // `resource_scope` panics on a missing resource: refuse first.
    if !world.contains_resource::<CrowdWorld>() {
        return Err("the scene has no crowd".into());
    }
    world.resource_scope(|world, mut cw: Mut<CrowdWorld>| {
        let nav = world
            .get_resource::<NavWorld>()
            .ok_or("the scene has no NavArea or NavSurface")?;
        let s = nav
            .surfaces
            .get(&area)
            .filter(|s| !s.pending)
            .ok_or(format!("the crowd's area {area} is not baked yet"))?;
        let rt = cw
            .crowds
            .get_mut(&crowd)
            .ok_or(format!("entity {crowd} has no Crowd"))?;
        let stamp = rt.edits;
        rt.near.refresh(&rt.rows, s, stamp);
        // Each question reads the lookup only, so chunks of them run on the pool; answers come
        // back in chunk order, the same on any thread count.
        let jobs = world.get_resource::<Jobs>().cloned().unwrap_or_default();
        let index = &rt.near;
        let parts = jobs.map_chunks_heavy(rows.len(), near::CHUNK, |r| {
            let mut scratch = Vec::new();
            rows[r]
                .iter()
                .map(|&i| index.near(i, radius, max, &mut scratch))
                .collect::<Vec<_>>()
        });
        Ok(parts.into_iter().flatten().collect())
    })
}

/// A target that can be followed: a finite point, or an entity that exists.
fn check_target(world: &World, target: &CrowdTarget) -> std::result::Result<(), String> {
    match target {
        CrowdTarget::Point(p) if p.iter().any(|v| !v.is_finite()) => {
            Err("a target point must be finite".into())
        }
        CrowdTarget::Entity(e) if entity_by_id(world, *e).is_none() => Err(format!("no entity {e}")),
        _ => Ok(()),
    }
}

fn send_one(rt: &mut CrowdRt, i: u32, target: CrowdTarget) -> std::result::Result<(), String> {
    if let CrowdTarget::Row(o) = target {
        if o == i {
            return Err(format!("row {i} cannot follow itself"));
        }
        if rt
            .rows
            .get(o as usize)
            .is_none_or(|r| r.status == RowStatus::Free)
        {
            return Err(format!("there is no row {o} to follow"));
        }
    }
    let r = &mut rt.rows[i as usize];
    r.goal = OWN_GOAL;
    if r.status != RowStatus::Out {
        r.status = RowStatus::Waiting;
        r.vel = [0.0; 3];
    }
    // A new place: the old route leads elsewhere, so the row stands until its search.
    if rt.own.targets.get(&i) != Some(&target)
        && let Some(route) = rt.own.routes.get_mut(&i)
    {
        route.corners.clear();
    }
    rt.own.set(i, target);
    Ok(())
}

/// Rows that pass `filter`.
pub fn count(world: &World, crowd: u64, filter: &CrowdFilter) -> std::result::Result<u64, String> {
    let (_, rt, s) = parts(world, crowd)?;
    Ok(rt.rows.iter().filter(|r| passes(s, r, filter)).count() as u64)
}

/// One row as games see it (world space).
pub fn row_view(world: &World, crowd: u64, row: u32) -> std::result::Result<CrowdRowView, String> {
    let (_, rt, s) = parts(world, crowd)?;
    let r = rt
        .rows
        .get(row as usize)
        .filter(|r| r.status != RowStatus::Free)
        .ok_or(format!("crowd {crowd} has no row {row}"))?;
    Ok(CrowdRowView {
        position: s.to_world(r.pos),
        velocity: qrot(s.rot, r.vel),
        status: r.status.name(),
        goal: u32::from(r.goal),
        kind: u32::from(r.kind),
        tag: r.tag,
        data: r.data,
        band: u32::from(r.band),
        pace: r.pace,
    })
}

/// Sets a row's tag and numbers (the game's own).
pub fn set_row_data(
    world: &mut World,
    crowd: u64,
    row: u32,
    tag: u32,
    data: [f32; 2],
) -> std::result::Result<(), String> {
    with_crowd(world, crowd, |_, _, rt, _| {
        let r = rt
            .rows
            .get_mut(row as usize)
            .filter(|r| r.status != RowStatus::Free)
            .ok_or(format!("crowd {crowd} has no row {row}"))?;
        r.tag = tag;
        r.data = data;
        Ok(())
    })
}

fn check_pace(pace: f32) -> std::result::Result<f32, String> {
    // NaN is in no range.
    if (0.0..=MAX_PACE).contains(&pace) {
        Ok(pace)
    } else {
        Err(format!("a pace is 0 to {MAX_PACE}, not {pace}"))
    }
}

/// Sets how fast a row walks, as times its kind's speed (decision 0950): 1 as its kind, 1.5 on
/// a road, 0 stands still. It keeps the pace until it is set again or the row is removed, also
/// while it is out as an entity. Its walk clip plays that much faster or slower.
///
/// Made to be called for many rows a tick: it reads the crowd's runtime alone, no entity.
pub fn set_row_pace(world: &mut World, crowd: u64, row: u32, pace: f32) -> std::result::Result<(), String> {
    let pace = check_pace(pace)?;
    let mut cw = world
        .get_resource_mut::<CrowdWorld>()
        .ok_or("the scene has no crowd")?;
    let r = cw
        .crowds
        .get_mut(&crowd)
        .ok_or_else(|| format!("entity {crowd} has no Crowd"))?
        .rows
        .get_mut(row as usize)
        .filter(|r| r.status != RowStatus::Free)
        .ok_or_else(|| format!("crowd {crowd} has no row {row}"))?;
    r.pace = pace;
    Ok(())
}

/// Takes a row out as a real entity (named `crowd <id> row <n>`, with a `Transform` where
/// the row stands, facing its way, and a [`CrowdMember`]). Returns the entity's id.
pub fn take(world: &mut World, crowd: u64, row: u32) -> std::result::Result<u64, String> {
    with_crowd(world, crowd, |world, _, rt, s| {
        let r = rt
            .rows
            .get_mut(row as usize)
            .filter(|r| r.status != RowStatus::Free)
            .ok_or(format!("crowd {crowd} has no row {row}"))?;
        if r.status == RowStatus::Out {
            return Err(format!("row {row} is already out"));
        }
        r.status = RowStatus::Out;
        let at = s.to_world(r.pos);
        let up = s.grid.up(r.pos);
        let turn = if len(r.vel) > 1e-3 {
            basis(up, r.vel).map(|q| qmul(s.rot, q)).unwrap_or(s.rot)
        } else {
            s.rot
        };
        r.vel = [0.0; 3];
        let (e, id) = engine_core::copy::spawn_scene_entity(world, Some(&format!("crowd {crowd} row {row}")));
        world.entity_mut(e).insert((
            Transform {
                translation: Vec3::new(at[0], at[1], at[2]),
                rotation: Quat {
                    x: turn[0],
                    y: turn[1],
                    z: turn[2],
                    w: turn[3],
                },
                ..Transform::default()
            },
            CrowdMember {
                crowd: SceneRef(crowd),
                row,
            },
        ));
        Ok(id.0)
    })
}

/// Puts the row an entity stands for back where the entity is (on the ground), heading for
/// its goal again, and removes the entity. Returns the row.
pub fn put(world: &mut World, entity: u64) -> std::result::Result<u32, String> {
    let e = entity_by_id(world, entity).ok_or(format!("no entity {entity}"))?;
    let m = *world
        .get::<CrowdMember>(e)
        .ok_or(format!("entity {entity} is not a row taken out of a crowd"))?;
    let t = world.get::<Transform>(e).copied().unwrap_or_default().translation;
    with_crowd(world, m.crowd.0, |world, _, rt, s| {
        let r = rt
            .rows
            .get_mut(m.row as usize)
            .filter(|r| r.status == RowStatus::Out)
            .ok_or(format!("row {} is not out", m.row))?;
        let local = s.to_local([t.x, t.y, t.z]);
        let c = cell_at(s, local);
        let p = match search::nearest_open(&s.grid, c, 1024) {
            Some(o) if o != c => s.grid.centre[o as usize],
            _ => local,
        };
        r.pos = s.on_ground(p, 0.0);
        r.status = RowStatus::Waiting;
        world.despawn(e);
        Ok(m.row)
    })
}

/// A crowd in numbers, for operations.
#[derive(Debug, Clone, Default, Serialize)]
pub struct CrowdSummary {
    pub rows: u64,
    pub capacity: u32,
    /// Rows by status name.
    pub status: BTreeMap<&'static str, u64>,
    /// Walking and arrived rows by band.
    pub bands: BTreeMap<u32, u64>,
    /// Rows by goal.
    pub goals: BTreeMap<u32, u64>,
    /// Arrivals and blocks so far, and events not logged for the cap.
    pub arrived_total: u64,
    pub blocked_total: u64,
    pub events_dropped: u64,
    /// Fields by goal: builds completed, and whether one is under way.
    pub fields: Vec<FieldSummary>,
    /// The busiest cells: centre in world space and rows per goal.
    pub cells: Vec<CellCount>,
    /// Cells with rows not listed in `cells`.
    pub more_cells: usize,
}

#[derive(Debug, Clone, Serialize)]
pub struct FieldSummary {
    pub goal: u32,
    pub builds: u32,
    pub building: bool,
    /// Share of the area's cells the build under way has reached (0 to 1).
    pub progress: f32,
}

#[derive(Debug, Clone, Serialize)]
pub struct CellCount {
    pub cell: u32,
    pub centre: [f32; 3],
    pub rows: u64,
    /// Goal index -> rows heading there.
    pub goals: BTreeMap<u32, u64>,
}

/// Counts of a crowd per status, band, goal and the `cells` busiest cells (rows that pass
/// `filter` only).
pub fn summary(
    world: &World,
    crowd: u64,
    filter: &CrowdFilter,
    cells: usize,
) -> std::result::Result<CrowdSummary, String> {
    let (c, rt, s) = parts(world, crowd)?;
    let mut out = CrowdSummary {
        capacity: c.capacity,
        arrived_total: rt.arrived,
        blocked_total: rt.blocked,
        events_dropped: rt.dropped_events,
        ..CrowdSummary::default()
    };
    // Cell -> (rows, rows per goal).
    type PerCell = (u64, BTreeMap<u32, u64>);
    let mut per: BTreeMap<u32, PerCell> = BTreeMap::new();
    for r in rt.rows.iter().filter(|r| passes(s, r, filter)) {
        out.rows += 1;
        *out.status.entry(r.status.name()).or_default() += 1;
        *out.goals.entry(u32::from(r.goal)).or_default() += 1;
        if r.status != RowStatus::Out {
            *out.bands.entry(u32::from(r.band)).or_default() += 1;
            let e = per.entry(cell_at(s, r.pos)).or_default();
            e.0 += 1;
            *e.1.entry(u32::from(r.goal)).or_default() += 1;
        }
    }
    out.fields = rt
        .fields
        .iter()
        .map(|(g, f)| FieldSummary {
            goal: u32::from(*g),
            builds: f.version,
            building: f.build.is_some(),
            progress: f.build.as_ref().map_or(1.0, |b| {
                let reached = b.cost.iter().filter(|v| **v != UNSET).count();
                reached as f32 / b.cost.len().max(1) as f32
            }),
        })
        .collect();
    let mut busiest: Vec<(u32, PerCell)> = per.into_iter().collect();
    busiest.sort_by_key(|(cell, (n, _))| (Reverse(*n), *cell));
    out.more_cells = busiest.len().saturating_sub(cells);
    busiest.truncate(cells);
    out.cells = busiest
        .into_iter()
        .map(|(cell, (rows, goals))| CellCount {
            cell,
            centre: s.to_world(s.on_ground(s.grid.centre[cell as usize], 0.0)),
            rows,
            goals,
        })
        .collect();
    Ok(out)
}

// `CrowdAccess` for scripts (engine core), as plain function pointers.

fn access_add(
    world: &mut World,
    crowd: u64,
    at: [f32; 3],
    goal: u32,
    kind: u32,
    tag: u32,
) -> std::result::Result<u32, String> {
    add_rows(world, crowd, at, 0.0, 1, goal, kind, tag)?
        .first()
        .copied()
        .ok_or_else(|| "no row was added".to_string())
}

fn access_remove(world: &mut World, crowd: u64, row: u32) -> std::result::Result<u32, String> {
    remove_rows(world, crowd, &[row], &CrowdFilter::default())
}

fn access_goal(
    world: &mut World,
    crowd: u64,
    filter: CrowdFilter,
    goal: u32,
) -> std::result::Result<u32, String> {
    set_goal(world, crowd, &[], &filter, goal)
}

fn access_goal_row(world: &mut World, crowd: u64, row: u32, goal: u32) -> std::result::Result<(), String> {
    set_row_goal(world, crowd, row, goal)
}

fn access_set_data(
    world: &mut World,
    crowd: u64,
    row: u32,
    tag: u32,
    data: [f32; 2],
) -> std::result::Result<(), String> {
    set_row_data(world, crowd, row, tag, data)
}

fn access_send(
    world: &mut World,
    crowd: u64,
    row: u32,
    target: CrowdTarget,
) -> std::result::Result<(), String> {
    send_row(world, crowd, row, target)
}

fn access_look(
    world: &mut World,
    crowd: u64,
    row: u32,
    look: CrowdRowLook,
) -> std::result::Result<(), String> {
    set_row_look(world, crowd, row, look)
}

fn access_near(
    world: &mut World,
    crowd: u64,
    rows: &[u32],
    radius: f32,
    max: u32,
) -> std::result::Result<Vec<Vec<u32>>, String> {
    near_rows(world, crowd, rows, radius, max)
}

fn access_count(world: &World, crowd: u64, filter: CrowdFilter) -> std::result::Result<u64, String> {
    count(world, crowd, &filter)
}

fn access_row(world: &World, crowd: u64, row: u32) -> Option<CrowdRowView> {
    row_view(world, crowd, row).ok()
}

fn access_take(world: &mut World, crowd: u64, row: u32) -> std::result::Result<u64, String> {
    take(world, crowd, row)
}

fn access_put(world: &mut World, entity: u64) -> std::result::Result<u32, String> {
    put(world, entity)
}

// ---------------------------------------------------------------------------------------
// Drawing (package ANI-8): presentation only.

/// Adds a `CrowdDraw` copy for every row of a kind that names a draw entity.
fn draw(world: &World, _ctx: &BulkDrawContext, out: &mut Vec<CrowdCopies>) {
    let (Some(cw), Some(nav)) = (
        world.get_resource::<CrowdWorld>(),
        world.get_resource::<NavWorld>(),
    ) else {
        return;
    };
    let Some(mut q) = world.try_query::<(&SceneId, &Crowd)>() else {
        return;
    };
    let gaits = world.get_resource::<CrowdGaits>();
    for (id, c) in q.iter(world) {
        let (Some(rt), Some(s)) = (cw.crowds.get(&id.0), nav.surfaces.get(&c.area.0)) else {
            continue;
        };
        let mut by_draw: BTreeMap<u64, Vec<CrowdCopy>> = BTreeMap::new();
        for (i, r) in rt.rows.iter().enumerate() {
            if matches!(r.status, RowStatus::Free | RowStatus::Out) {
                continue;
            }
            let Some((k, draw)) = c
                .kinds
                .get(r.kind as usize)
                .and_then(|k| k.draw.map(|d| (k, d.0)))
            else {
                continue;
            };
            let p = s.to_world(r.pos);
            let (up, speed, yaw) = facing(s, r);
            let walking = speed > 0.1;
            let look = rt.looks.get(&(i as u32));
            let body = rt.bodies.get(&(i as u32)).copied().unwrap_or(0);
            let pose = rt.poses.get(&(i as u32));
            // Legs that step by themselves, where the draw entity's bake has them.
            let walk = gaits
                .and_then(|g| g.0.get(&draw))
                .zip(rt.strides.get(i).filter(|w| w.on && pose.is_none()));
            let told = rt
                .walks
                .get(&(i as u32))
                .copied()
                .unwrap_or_else(|| CrowdRowWalk {
                    arms: walk.map_or(0.0, |(legs, _)| legs.arms_at(legs.of(body).stance)),
                    ..CrowdRowWalk::default()
                });
            // A posed row shows its clip at the clip's own speed, whatever its feet do.
            let (clip, yaw_degrees, rate) = match pose {
                Some(p) => (p.clip, p.yaw_degrees, 1.0),
                None if walk.is_some() => (
                    told.clip.unwrap_or(k.idle_clip),
                    walk.map_or(0.0, |w| w.1.clock.yaw.to_degrees()),
                    1.0,
                ),
                None if walking && k.speed > 0.0 => (k.walk_clip, yaw.to_degrees(), speed / k.speed),
                None if walking => (k.walk_clip, yaw.to_degrees(), 1.0),
                None => (k.idle_clip, 0.0, 1.0),
            };
            let unit = |v: u8| f32::from(v) / 255.0;
            by_draw.entry(draw).or_default().push(CrowdCopy {
                position: Vec3::new(p[0], p[1], p[2]),
                up,
                yaw_degrees,
                clip,
                // Rows out of step: the golden ratio spreads phases evenly.
                phase: (i as f32 * 0.618_034).fract(),
                speed: rate,
                second: look.map_or(engine_core::spatial::NO_SECOND_COLOR, |l| {
                    let [r, g, b, a] = l.second.map(unit);
                    engine_core::spatial::Color { r, g, b, a }
                }),
                faded: look.map_or(0.0, |l| 1.0 - unit(l.fade)),
                patch: look.map_or(0, |l| u32::from(l.patch)),
                patch_place: look.map_or(0, |l| u32::from(l.place)),
                hide: look.map_or(0, |l| l.hide),
                body,
                walk: walk.map(|(legs, w)| engine_core::spatial::CrowdWalk {
                    ground: told.ground,
                    ..w.clock.walk(legs.of(body), legs.weight, 1.0, told.arms)
                }),
                ..CrowdCopy::default()
            });
        }
        out.extend(
            by_draw
                .into_iter()
                .map(|(entity, copies)| CrowdCopies { entity, copies }),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rows_round_trip_through_text() {
        let mut rows = vec![Row::default(); 2100];
        rows[3] = Row {
            pos: [1.5, -2.0, 3.25],
            vel: [0.1, 0.0, -0.2],
            goal: 3,
            kind: 1,
            tag: 77,
            data: [4.5, -1.0],
            pace: 1.25,
            status: RowStatus::Moving,
            band: 2,
            last: 123_456,
        };
        rows[2050] = Row {
            status: RowStatus::Out,
            ..rows[3]
        };
        let none = BTreeMap::new();
        let text = encode(&rows, &none);
        assert_eq!(text.len(), 2, "the empty middle chunk is left out");
        let (back, targets) = decode(&text).unwrap();
        assert_eq!(back.len(), 2051);
        assert_eq!(back[3], rows[3]);
        assert_eq!(back[2050], rows[2050]);
        assert!(targets.is_empty());
        assert_eq!(encode(&back, &none), text);
        assert!(decode(&["0:%%".to_string()]).is_err());
        // Targets of their own ride after their rows' fields; the other rows read as before.
        let targets = BTreeMap::from([
            (3, CrowdTarget::Point([1.0, 2.0, 3.0])),
            (2050, CrowdTarget::Entity(9)),
        ]);
        let with = encode(&rows, &targets);
        assert_ne!(with, text);
        let (back, t) = decode(&with).unwrap();
        assert_eq!((back[3], back[2050]), (rows[3], rows[2050]));
        assert_eq!(t, targets);
        assert_eq!(encode(&back, &t), with);
    }

    #[test]
    fn base64_matches_the_standard_alphabet() {
        assert_eq!(base64(b"Man"), "TWFu");
        assert_eq!(base64(b"Ma"), "TWE");
        assert_eq!(unbase64("TWE").unwrap(), b"Ma");
    }

    #[test]
    fn a_field_leads_downhill_round_a_wall() {
        let mut g = Grid::flat(16, 16, 1.0, 0.5);
        // A wall across x = 8 with a gap at the top row.
        for j in 0..15 {
            g.base[(j * 16 + 8) as usize] = 0;
        }
        let goal = 5 * 16 + 12;
        let mut b = new_build(g.cells(), goal);
        let mut ticks = 0;
        while !step_build(&g, &mut b, 40) {
            ticks += 1;
            assert!(ticks < 100);
        }
        assert!(ticks > 1, "built over several slices");
        let mut c = 5 * 16 + 2;
        let mut steps = 0;
        while c != goal {
            c = downhill(&g, &b.cost, c).unwrap();
            assert_ne!(g.base[c as usize], 0);
            steps += 1;
            assert!(steps < 64);
        }
        // Through the gap in row 15 and back: longer than the straight 10 cells.
        assert!(steps > 14, "{steps} steps");
    }
}
