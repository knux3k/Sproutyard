//! Fluids (decision 0719, package PHY-5): water, lava, oil or any type a file defines, as
//! integer height-field columns that flow over the ground in the fixed step.
//!
//! - [`FluidField`] on an entity is a grid of square cells in the XZ plane from the entity's
//!   position (rotation and scale are not used). Each cell holds up to `layers` fluid types,
//!   densest lowest, as whole cubic centimetres. The step ([`grid`]) moves volume between
//!   neighbouring cells with integer arithmetic only, so a run gives the same bytes on every
//!   machine and thread count, and no volume is ever made or lost except by the explicit
//!   edits below and open edges.
//! - Types come from a small JSON file the field names ([`types`]); "" is built-in water.
//! - [`FluidSource`] and [`FluidSink`] add and take fluid each step; the operations and
//!   [`add`], [`remove`], [`fill_level`] edit it at once. [`FluidLedger`] keeps per field and
//!   type what was added and removed, so `stored == added - removed` can be checked any time.
//! - The state is scene data: the field's `chunks` hold it as text ([`codec`]), written again
//!   only for chunks that changed, so saves, snapshots and the state hash need nothing else.
//! - Games read it with [`sample`], [`volume`] and [`summary`], scripts through
//!   `FluidAccess` (engine core), agents through the `fluid_*` operations.
//!
//! A scene without a `FluidField` gets no resource and no step: nothing changes for it.
//!
//! Ownership: the component owns the saved text; the module's [`FluidWorld`] resource owns
//! each field's working arrays ([`grid::Grid`]), built from that text at load and written
//! back to it after every step or edit. Functions take the world by reference and lend the
//! arrays to the step; nothing is shared between threads but read-only slices.
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
#![deny(clippy::clone_on_ref_ptr)]

pub mod air;
pub mod bodies;
pub mod calm;
pub mod codec;
pub mod draw;
pub mod fine;
pub mod grid;
pub mod types;

use bevy_ecs::prelude::*;
use bevy_reflect::Reflect;
use engine_core::active::Off;
use engine_core::builtin::{FixedStep, SimClock};
use engine_core::mesh::{GameMesh, GameMeshes};
use engine_core::module::{BeforeExtract, FluidAccess, SceneDir, Stage};
use engine_core::scene::SceneId;
use engine_core::shader::GameShaders;
use engine_core::shared_text::SharedText;
use engine_core::spatial::{BulkDraw, BulkDrawContext, BulkDrawHooks, Hidden, Transform, Vec3};
use engine_core::{Diagnostic, Errors, Module, Registry, Result};
use engine_jobs::Jobs;
use grid::{EMPTY, Grid, OUT_SHIFT};
use std::collections::BTreeMap;
use types::{Consts, Types};

/// Stable error codes.
pub mod codes {
    /// A field's fields are out of range (size, cell size, layers, steps).
    pub const FIELD: &str = "fluid.field";
    /// The types file cannot be read or is malformed.
    pub const TYPES: &str = "fluid.types";
    /// The ground image cannot be read.
    pub const GROUND: &str = "fluid.ground";
    /// A chunk string of the saved state cannot be read.
    pub const STATE: &str = "fluid.state";
}

/// Most cells a field may have (4096 x 4096).
pub const MAX_CELLS: u64 = 1 << 24;
/// Most meetings that begin reported per field and step, the first by cell order.
pub const MAX_MEETS: usize = 32;

/// A fluid grid. Cell (0, 0) has its corner at the entity's position; columns run along +X,
/// rows along +Z, each `cell_mm` millimetres wide.
#[derive(Component, Reflect, Debug, Clone, PartialEq)]
pub struct FluidField {
    /// Types file (relative to the scene), or "" for built-in `water`.
    pub types: String,
    /// Cells along X and Z.
    pub cells: FluidCells,
    /// Cell width in millimetres (10 to 100000).
    pub cell_mm: u32,
    /// Fluid types one cell can hold at once, 1 to 4.
    pub layers: u32,
    /// The floor the fluid lies on, relative to the entity's height.
    pub ground: FluidGround,
    /// What the field's edges do.
    pub edges: FluidEdges,
    /// Ticks per step (1 = every tick). A larger grid can step less often.
    pub every: u32,
    /// The state, one string per chunk of 32 x 32 cells that holds fluid. Written by the
    /// module; leave it empty when making a field and add fluid with operations.
    pub chunks: Vec<SharedText>,
}

/// On a `FluidField` entity: the coarse step is cut into `every` bands of chunk rows, and one
/// band steps each tick, so a large moving field costs about the same every tick instead of
/// all of it one tick in `every` (decision 0863). Each band still steps once every `every`
/// ticks with the same step length. Water is counted exactly: across the edge between two
/// bands only the band that steps sends, and the other side takes it. The water moves band by
/// band, so results differ from a field without it.
#[derive(Component, Reflect, Debug, Clone, Copy, PartialEq, Default)]
pub struct FluidBands;

#[derive(Reflect, Debug, Clone, Copy, PartialEq)]
pub struct FluidCells {
    pub x: u32,
    pub z: u32,
}

/// The floor under a field.
#[derive(Reflect, Debug, Clone, PartialEq)]
pub enum FluidGround {
    /// Level ground `height` metres above the entity.
    Flat { height: f32 },
    /// Heights from an image's red channel stretched over the field (nearest pixel per cell
    /// centre): 0 is `low` metres, 255 is `high`.
    Image { image: String, low: f32, high: f32 },
    /// The world's ground module (a `Terrain`, through the core ground seam), read at load
    /// and again where it changes, so a dug hole fills and raised ground lifts the fluid.
    /// `detail` samples a side per cell (1 to 8): with more than one, a cell whose ground
    /// is uneven inside keeps a volume-to-level table and fills from its lowest part.
    Ground { detail: u32 },
}

/// On a field's entity: the field rests (decision 0894). Its coarse grid, its fine tiles,
/// its gases, sources and sinks do not step, and tiles do not follow their foci; its
/// surface is still drawn and `sample`, `add`, `remove` and `fill_level` work as ever. What
/// changed while it rested (edits, ground read again) stays marked awake and steps once the
/// marker is taken off. Unlike `Inactive`, the water stays in view: for a game that changes
/// much at once (a skipped day) and wants the step held for a while.
#[derive(Component, Reflect, Debug, Clone, Copy, PartialEq, Default)]
pub struct FluidRest;

/// On a field's entity: the wind never pushes this field's water or wakes it (PHY-14 off).
/// Its gases still blow.
#[derive(Component, Reflect, Debug, Clone, Copy, PartialEq, Default)]
pub struct FluidNoWind;

/// On a field's entity: water at rest stays asleep in a steady wind. The wind on the water
/// is held in steps of `step_mps` along each axis, and a wind under `calm_mps` leaves the
/// water alone. A wind that drifts within a step then pushes the same, and a sleeping chunk
/// wakes only where its held wind changed. Trickles too weak to move a cubic centimetre in
/// 64 steps stop, so tilted water comes to rest (its tilt a little short of the textbook's).
/// Without it, every wet chunk steps every coarse step while any wind blows.
#[derive(Component, Reflect, Debug, Clone, Copy, PartialEq)]
pub struct FluidWindRest {
    pub calm_mps: f32,
    pub step_mps: f32,
}

impl Default for FluidWindRest {
    fn default() -> Self {
        FluidWindRest {
            calm_mps: 3.0,
            step_mps: 1.0,
        }
    }
}

impl FluidWindRest {
    /// The wind the water takes for wind `w` (m/s along X and Z).
    pub fn hold(&self, w: [f32; 2]) -> [f32; 2] {
        if w[0].hypot(w[1]) < self.calm_mps {
            return [0.0; 2];
        }
        let step = self.step_mps.max(0.01);
        [(w[0] / step).round() * step, (w[1] / step).round() * step]
    }
}

/// On a field's entity, with `FluidWindRest` (decision 0878): the water takes the tilt of a
/// changed held wind at once instead of sloshing into it, and the held wind is read again
/// only once every `hold_ticks` ticks (0 or 1: at every step). On a wide sea a change of
/// wind otherwise starts a slow swing across the whole sea that keeps it awake for minutes,
/// and a gusty wind starts the next before it ends. The coarse water takes one wind for the
/// whole field, the mean over it: gusts that vary every few tens of metres would drive
/// currents that never rest. Fine tiles still take the wind where they are, every tick.
/// Waves already on the water travel on; volumes stay exact. `held` is the held wind, kept
/// by the engine with the scene so a loaded scene holds the same wind: "" in a new scene.
#[derive(Component, Reflect, Debug, Clone, PartialEq, Default)]
pub struct FluidWindSettle {
    pub hold_ticks: u32,
    pub held: String,
}

/// The held wind of a field with [`FluidWindSettle`]: per cell, the wind (m/s along X and
/// Z, after [`FluidWindRest::hold`]) the water stands tilted for, and the tick it was read.
#[derive(Default)]
struct Settle {
    hold_ticks: u64,
    read_at: Option<u64>,
    air: Vec<[f32; 2]>,
    /// `held` needs writing back to the component.
    dirty: bool,
}

impl Settle {
    /// `held` text: `t<tick>` then runs `;<count>*<x bits>,<z bits>` (hex f32 bits) of the
    /// per-cell held wind. "" for never read.
    fn encode(&self) -> String {
        let Some(t) = self.read_at else {
            return String::new();
        };
        // Read at every step, the tick does not matter: left out, so a scene reloaded from
        // text (whose clock starts again) writes the same text.
        let mut out = if self.hold_ticks > 1 {
            format!("t{t}")
        } else {
            "t".to_string()
        };
        let mut i = 0;
        while i < self.air.len() {
            let w = self.air[i];
            let run = self.air[i..]
                .iter()
                .take_while(|v| v[0].to_bits() == w[0].to_bits() && v[1].to_bits() == w[1].to_bits())
                .count();
            out.push_str(&format!(";{run}*{:x},{:x}", w[0].to_bits(), w[1].to_bits()));
            i += run;
        }
        out
    }

    /// Reads [`Settle::encode`]'s text for a field of `cells` cells; `None` when it is not
    /// such a text or holds another number of cells.
    fn decode(text: &str, cells: usize, hold_ticks: u32) -> Option<Settle> {
        let mut st = Settle {
            hold_ticks: u64::from(hold_ticks.max(1)),
            ..Settle::default()
        };
        if text.is_empty() {
            return Some(st);
        }
        let mut parts = text.split(';');
        let t = parts.next()?.strip_prefix('t')?;
        st.read_at = Some(if t.is_empty() { 0 } else { t.parse().ok()? });
        for run in parts {
            let (n, w) = run.split_once('*')?;
            let (x, z) = w.split_once(',')?;
            let n: usize = n.parse().ok()?;
            let bits = |t: &str| u32::from_str_radix(t, 16).ok().map(f32::from_bits);
            let v = [bits(x)?, bits(z)?];
            if n == 0 || st.air.len() + n > cells || !v[0].is_finite() || !v[1].is_finite() {
                return None;
            }
            st.air.extend(std::iter::repeat_n(v, n));
        }
        (st.air.len() == cells).then_some(st)
    }
}

/// On a field's entity: water that is nearly at rest comes to rest soon. In the coarse grid a
/// flow slower than `speed_mm_s` over a difference in level of at most `level_mm` from one cell
/// to the next fades instead of being pulled on. Such trickles are too small to see, but round
/// stones, digs and fine tiles they went on for minutes and kept the water stepping. Faster or
/// steeper water moves as without it, and the volume stays exact; water at rest may stand up to
/// `level_mm` a cell off level (more beside fine tiles, by their own threshold). Decision 0960.
///
/// A fine tile in which next to nothing flows for two seconds stands still, films left on a
/// slope with it, until water, ground, a block or the wind changes in it or about `level_mm`
/// of water over the tile has crossed its edge. Films under 1 mm do not count toward the level
/// the coarse grid sees in a tile. Decision 0965.
#[derive(Component, Reflect, Debug, Clone, Copy, PartialEq)]
pub struct FluidSettle {
    /// Millimetres from one coarse cell to the next; 0 turns the rule off.
    pub level_mm: f32,
    /// Millimetres a second.
    pub speed_mm_s: f32,
}

impl Default for FluidSettle {
    fn default() -> Self {
        FluidSettle {
            level_mm: 0.1,
            speed_mm_s: 1.0,
        }
    }
}

/// A solid box that fluid flows around and never enters: a house, a wall, a rock. Axis-
/// aligned, `size` metres (full sides) about the entity's translation (its turn is not
/// used). Standing on the ground (its bottom at or below it), it raises the ground under it
/// to its top in every field, at the cells' sample points, so a house smaller than a coarse
/// cell takes its share of that cell and water fills the rest; held above the ground, fluid
/// flows under it. Moving or removing it gives the ground back; fluid volumes never change.
#[derive(Component, Reflect, Debug, Clone, Copy, PartialEq)]
pub struct FluidBlock {
    pub size: Vec3,
}

impl Default for FluidBlock {
    fn default() -> Self {
        FluidBlock {
            size: Vec3 {
                x: 1.0,
                y: 1.0,
                z: 1.0,
            },
        }
    }
}

#[derive(Reflect, Debug, Clone, Copy, PartialEq, Eq)]
pub enum FluidEdges {
    /// Walls: nothing leaves.
    Closed,
    /// Fluid that reaches an edge flows out and is counted as removed.
    Open,
}

/// Adds fluid each step, spread evenly over the cells within `radius` of the entity (radius
/// 0: the one cell under it).
#[derive(Component, Reflect, Debug, Clone, PartialEq)]
pub struct FluidSource {
    /// Scene id of the field.
    pub field: u64,
    /// Type name.
    pub kind: String,
    /// Cubic metres per second.
    pub rate: f32,
    pub radius: f32,
}

/// Takes fluid each step from the cells within `radius` of the entity.
#[derive(Component, Reflect, Debug, Clone, PartialEq)]
pub struct FluidSink {
    pub field: u64,
    /// Type name, or "" for every type.
    pub kind: String,
    /// Cubic metres per second at most; 0 takes everything that is there.
    pub rate: f32,
    pub radius: f32,
}

/// What entered and left each field, per type, in cubic centimetres. Present only in scenes
/// with a field. For each type, the volume stored equals `added - removed`.
#[derive(Resource, Reflect, Debug, Clone, PartialEq, Default)]
pub struct FluidLedger {
    pub fields: Vec<FluidLedgerField>,
}

#[derive(Reflect, Debug, Clone, PartialEq, Default)]
pub struct FluidLedgerField {
    pub field: u64,
    pub types: Vec<FluidLedgerType>,
}

#[derive(Reflect, Debug, Clone, PartialEq, Default)]
pub struct FluidLedgerType {
    pub kind: String,
    pub added: u64,
    pub removed: u64,
}

impl FluidLedger {
    fn entry(&mut self, field: u64, kind: &str) -> &mut FluidLedgerType {
        let fi = match self.fields.iter().position(|f| f.field == field) {
            Some(i) => i,
            None => {
                self.fields.push(FluidLedgerField {
                    field,
                    types: Vec::new(),
                });
                self.fields.sort_by_key(|f| f.field);
                self.fields.iter().position(|f| f.field == field).unwrap_or(0)
            }
        };
        let f = &mut self.fields[fi];
        let ti = match f.types.iter().position(|t| t.kind == kind) {
            Some(i) => i,
            None => {
                f.types.push(FluidLedgerType {
                    kind: kind.to_string(),
                    ..FluidLedgerType::default()
                });
                f.types.len() - 1
            }
        };
        &mut f.types[ti]
    }

    /// Added and removed for a type of a field.
    pub fn get(&self, field: u64, kind: &str) -> (u64, u64) {
        self.fields
            .iter()
            .find(|f| f.field == field)
            .and_then(|f| f.types.iter().find(|t| t.kind == kind))
            .map_or((0, 0), |t| (t.added, t.removed))
    }
}

/// An area of a field, in world metres.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Region {
    All,
    /// Cells whose centre is within `r` of (`x`, `z`); `r` 0 is the cell under the point.
    Circle {
        x: f32,
        z: f32,
        r: f32,
    },
    /// Cells whose centre is inside the rectangle.
    Rect {
        x0: f32,
        z0: f32,
        x1: f32,
        z1: f32,
    },
}

impl Region {
    /// Whether a cell centred at (`x`, `z`) is in the region (`Circle` with `r` 0 holds
    /// nothing here: callers take the cell under the point).
    fn holds(&self, x: f32, z: f32) -> bool {
        match *self {
            Region::All => true,
            Region::Circle { x: cx, z: cz, r } => (x - cx) * (x - cx) + (z - cz) * (z - cz) <= r * r,
            Region::Rect { x0, z0, x1, z1 } => {
                x >= x0.min(x1) && x <= x0.max(x1) && z >= z0.min(z1) && z <= z0.max(z1)
            }
        }
    }
}

/// A cell of a field at either scale: of the coarse grid (`tile` none) or of a fine tile.
#[derive(Clone, Copy, Debug)]
struct At {
    tile: Option<(u32, u32)>,
    cell: usize,
}

/// Working state of every field. Not simulation state: built from the components.
#[derive(Resource, Default)]
pub struct FluidWorld {
    fields: BTreeMap<u64, FieldRt>,
    /// Every `FluidBlock` as last applied, by scene id.
    blocks: Vec<fine::Block>,
    /// The number of the next ground change to read (decision 0897); `None` until the first
    /// read after a build, which starts where the last tick ended.
    ground_seen: Option<u64>,
}

struct FieldRt {
    entity: Entity,
    grid: Grid,
    types: Types,
    consts: Vec<Consts>,
    origin: [f32; 3],
    every: u32,
    /// `FluidBands`: one band of the coarse grid steps each tick.
    bands: bool,
    /// Step length in seconds.
    dt: f32,
    /// Chunk strings as last written to the component.
    encoded: BTreeMap<usize, SharedText>,
    /// Chunks the last step went through.
    stepped: usize,
    /// Meeting rules `(a, b, event)` from the types file.
    meets: Vec<(u8, u8, String)>,
    /// Every `(cell, rule)` meeting after the last step, sorted: a meeting is reported when
    /// it begins. Rebuilt from the state at load, so a loaded run reports what a straight
    /// run does.
    met: Vec<(usize, usize)>,
    /// Fine tiles, when the entity has `FluidFine` (PHY-9).
    fine: Option<fine::Fine>,
    /// Fine cells stepped last tick.
    fine_stepped: usize,
    /// Surface meshes, when the entity has `FluidSurface` (WLD-10). Presentation only.
    draw: draw::FieldDraw,
    /// Samples a side per cell when the ground comes from the world's ground module.
    detail: Option<u32>,
    /// Flat or image ground as made, before blocks raised it; empty until a block is over
    /// the field (seam ground is read again instead).
    base: Vec<i64>,
    /// Gases, when the entity has `FluidAir` (PHY-12), and their constants for a step.
    air: Option<air::Air>,
    air_consts: Vec<air::GasConsts>,
    /// Scratch for the gas step: wind (m/s, X and Z) and height (um) per cell, and what left.
    air_wind: Vec<[f32; 2]>,
    /// Scratch for the water's last push, compared with this step's under `FluidWindRest`.
    last_push: Vec<[i64; 2]>,
    /// The held wind, with `FluidWindSettle` (decision 0878).
    settle: Option<Settle>,
    air_height: Vec<i64>,
    air_left: Vec<u64>,
    /// The sphere, when the field is on a round world's faces (PHY-15, decision 0607).
    round: Option<RoundField>,
    /// Places by cell of the last bulk grid traded with (WLD-23), while it still holds.
    bulk: Option<BulkPlaces>,
    /// The calm bodies last found (WLD-23), brought up to date at each calm trade where the
    /// grid marks chunks touched. Runtime only: a load finds them again from the state.
    calm: Option<calm::Bodies>,
}

/// The places of a [`engine_core::module::BulkGrid`]'s cells (cell `i`'s are
/// `places[start[i]..start[i + 1]]`), kept from one trade to the next read and trade: a
/// weather grid asks every pass, and finding each place's cell was most of a call's cost.
/// Good while the grid and the open fine tiles (which own coarse cells) stay the same.
/// Runtime, never saved: a load builds it again with the same result.
struct BulkPlaces {
    grid: engine_core::module::BulkGrid,
    tiles: Vec<(u32, u32)>,
    places: Vec<At>,
    start: Vec<usize>,
    /// Per bulk cell, the calm pieces its places lie in; empty until a calm trade works it
    /// out, then worked out again only for the cells over chunks searched again.
    split: Vec<CellPieces>,
}

/// A field on a round world (package PHY-15, decision 0607): the `FluidField` sits on the
/// entity that has `RoundWorld`, at the planet's centre, and its cells are the face strip,
/// six faces of `n` by `n` cells side by side along X (`cells.x = 6 * cells.z`), as terrain
/// tiles and world cells are. Down is toward the centre: ground and surface heights are
/// metres above the sphere. The grid joins its faces through the core edge table, so
/// flow, sleep and the ledger hold across an edge and at a corner. Positions in the world
/// (sources, sinks) are carried onto the strip; reads and edits take strip metres, or a face
/// and metres on it (`fluid_read`, `fluid_edit` with `face`). Plain numbers held by value.
#[derive(Debug, Clone, Copy)]
struct RoundField {
    sphere: engine_core::round::Sphere,
    /// Cells along a face side.
    n: usize,
}

impl RoundField {
    /// Strip metres (X along the strip, Z along the face) of a point near the sphere,
    /// metres from the planet's centre.
    fn plane(&self, p: [f32; 3]) -> [f32; 2] {
        let (f, s, t) = self.sphere.locate(p.map(f64::from));
        [(f as f64 * self.sphere.side + s) as f32, t as f32]
    }
}

impl FieldRt {
    /// A world position as the field's plane coordinates: X and Z on a flat field, strip
    /// metres on a round world.
    fn plane(&self, p: [f32; 3]) -> [f32; 2] {
        match &self.round {
            Some(r) => r.plane(p),
            None => [p[0], p[2]],
        }
    }

    /// The face a strip column is on (0 on a flat field).
    fn face_of_column(&self, x: usize) -> usize {
        self.round.map_or(0, |r| x / r.n.max(1))
    }

    fn cell_at(&self, x: f32, z: f32) -> Option<usize> {
        let l = self.grid.cell_mm as f32 / 1000.0;
        // No `floor`: at 0 or more the cast cuts to the same cell, below 0 is refused either
        // way, and without SSE4.1 it is a library call.
        let fx = (x - self.origin[0]) / l;
        let fz = (z - self.origin[2]) / l;
        (fx >= 0.0 && fz >= 0.0 && (fx as usize) < self.grid.nx && (fz as usize) < self.grid.nz)
            .then(|| fz as usize * self.grid.nx + fx as usize)
    }

    /// Coarse cells `[x0, x1, z0, z1]` (ends exclusive) that a world rectangle touches, or
    /// `None` when it misses the field.
    fn cells_of_rect(&self, r: &engine_core::ground::GroundRect) -> Option<[usize; 4]> {
        let cell = i64::from(self.grid.cell_mm);
        let ox = engine_core::ground::to_mm(f64::from(self.origin[0]));
        let oz = engine_core::ground::to_mm(f64::from(self.origin[2]));
        let span = |lo: i64, len: i64, n: usize| -> Option<(usize, usize)> {
            let a = lo.div_euclid(cell).max(0);
            let b = (lo + len.max(1) + cell - 1).div_euclid(cell).min(n as i64);
            (a < b).then_some((a as usize, b as usize))
        };
        let (x0, x1) = span(r.x_mm - ox, r.width_mm, self.grid.nx)?;
        let (z0, z1) = span(r.z_mm - oz, r.depth_mm, self.grid.nz)?;
        Some([x0, x1, z0, z1])
    }

    /// Cells of a region at the finest scale there: coarse cells (in cell order) not under a
    /// tile, then fine cells of open tiles (by tile).
    fn places_in(&self, region: Region) -> Vec<At> {
        let g = &self.grid;
        let owned = |c: usize| !g.owned.is_empty() && g.owned[c];
        if let (Region::Circle { x, z, r }, Some(f)) = (region, self.fine.as_ref())
            && r <= 0.0
            && let Some((key, cell)) = f.key_at(x, z)
        {
            return vec![At {
                tile: Some(key),
                cell,
            }];
        }
        let mut v: Vec<At> = self
            .cells_in(region)
            .into_iter()
            .filter(|c| !owned(*c))
            .map(|cell| At { tile: None, cell })
            .collect();
        if let Some(f) = self.fine.as_ref() {
            // On a round world a circle stays on the face of its centre, as coarse cells do.
            let face = match (region, self.round) {
                (Region::Circle { x, .. }, Some(r)) => {
                    let l = g.cell_mm as f32 / 1000.0;
                    Some(((x - self.origin[0]) / l).max(0.0) as usize / r.n.max(1))
                }
                _ => None,
            };
            let n = self.round.map_or(1, |r| r.n.max(1));
            v.extend(
                f.cells_in(&region)
                    .into_iter()
                    .filter(|(k, _)| face.is_none_or(|fc| k.0 as usize * f.k / n == fc))
                    .map(|(k, cell)| At { tile: Some(k), cell }),
            );
        }
        v
    }

    fn grid_at(&self, at: At) -> &Grid {
        match (at.tile, self.fine.as_ref()) {
            (Some(k), Some(f)) => f.grid(k).unwrap_or(&self.grid),
            _ => &self.grid,
        }
    }

    /// The grid of `at` to change (a tile's is marked to step and to set its shadows).
    fn grid_at_mut(&mut self, at: At) -> &mut Grid {
        match (at.tile, self.fine.as_mut()) {
            (Some(k), Some(f)) => match f.grid_mut(k) {
                Some(g) => g,
                None => &mut self.grid,
            },
            _ => &mut self.grid,
        }
    }

    /// Area of a place in fine cells (1 without tiles).
    fn weight(&self, at: At) -> u64 {
        match (&self.fine, at.tile) {
            (Some(f), None) => f.per_coarse(),
            _ => 1,
        }
    }

    /// After edits that reached fine tiles: their shadows hold their sums again.
    fn sync_fine(&mut self) {
        if let Some(f) = self.fine.as_mut() {
            f.sync_all(&mut self.grid, &self.consts);
        }
    }

    /// Cells of a region, in cell order.
    fn cells_in(&self, region: Region) -> Vec<usize> {
        let g = &self.grid;
        let l = g.cell_mm as f32 / 1000.0;
        let centre = |i: usize, o: f32| o + (i as f32 + 0.5) * l;
        match region {
            Region::All => (0..g.cells()).collect(),
            Region::Circle { x, z, r } if r <= 0.0 => self.cell_at(x, z).into_iter().collect(),
            Region::Circle { x, z, r } => {
                let mut v = Vec::new();
                // On a round world a circle stays on the face of its centre: strip neighbours
                // of other faces are not near it.
                let face = self
                    .round
                    .map(|_| self.face_of_column(((x - self.origin[0]) / l).max(0.0) as usize));
                for cz in 0..g.nz {
                    let dz = centre(cz, self.origin[2]) - z;
                    if dz.abs() > r {
                        continue;
                    }
                    for cx in 0..g.nx {
                        let dx = centre(cx, self.origin[0]) - x;
                        if face.is_some_and(|f| self.face_of_column(cx) != f) {
                            continue;
                        }
                        if dx * dx + dz * dz <= r * r {
                            v.push(cz * g.nx + cx);
                        }
                    }
                }
                v
            }
            Region::Rect { x0, z0, x1, z1 } => {
                let (xa, xb) = (x0.min(x1), x0.max(x1));
                let (za, zb) = (z0.min(z1), z0.max(z1));
                let mut v = Vec::new();
                for cz in 0..g.nz {
                    let cz_m = centre(cz, self.origin[2]);
                    if cz_m < za || cz_m > zb {
                        continue;
                    }
                    for cx in 0..g.nx {
                        let cx_m = centre(cx, self.origin[0]);
                        if cx_m >= xa && cx_m <= xb {
                            v.push(cz * g.nx + cx);
                        }
                    }
                }
                v
            }
        }
    }

    /// Adds `vol` cm3 of `kind` spread evenly by area over `cells` (the remainder to the
    /// first cells); returns what fitted.
    fn spread(&mut self, cells: &[At], kind: u8, vol: u64) -> u64 {
        let put = self.spread_unsynced(cells, kind, vol);
        self.sync_fine();
        put
    }

    /// [`Self::spread`] without setting the tiles' shadows (the caller syncs once after many).
    fn spread_unsynced(&mut self, cells: &[At], kind: u8, vol: u64) -> u64 {
        if cells.is_empty() {
            return 0;
        }
        let n: u64 = cells.iter().map(|c| self.weight(*c)).sum();
        let mut given = 0u64;
        let mut plan: Vec<u64> = cells
            .iter()
            .map(|c| {
                let v = (u128::from(vol) * u128::from(self.weight(*c)) / u128::from(n)) as u64;
                given += v;
                v
            })
            .collect();
        for p in plan.iter_mut().take((vol - given) as usize) {
            *p += 1;
        }
        let mut put = 0;
        for (&c, v) in cells.iter().zip(plan) {
            let consts = std::mem::take(&mut self.consts);
            put += self.grid_at_mut(c).add(c.cell, kind, v, &consts);
            self.consts = consts;
        }
        put
    }

    /// Takes up to `vol` cm3 (`None`: everything) of `kind` (`None`: every type) from
    /// `cells`, in proportion to what each cell holds; returns what was taken per type id.
    fn drain(&mut self, cells: &[At], kind: Option<u8>, vol: Option<u64>) -> Vec<(u8, u64)> {
        let taken = self.drain_unsynced(cells, kind, vol);
        self.sync_fine();
        taken
    }

    /// [`Self::drain`] without setting the tiles' shadows (the caller syncs once after many).
    fn drain_unsynced(&mut self, cells: &[At], kind: Option<u8>, vol: Option<u64>) -> Vec<(u8, u64)> {
        let mut have: Vec<(At, u8, u64)> = Vec::new();
        for &c in cells {
            let g = self.grid_at(c);
            match kind {
                // One type: its own layer and what is dissolved in carriers.
                Some(k) => {
                    let v = g.amount(c.cell, k, &self.consts);
                    if v > 0 {
                        have.push((c, k, v));
                    }
                }
                // Every type: whole layers, whose dissolved types go with them.
                None => {
                    for s in g.cell_slots(c.cell) {
                        if s.kind != EMPTY && s.vol > 0 {
                            have.push((c, s.kind, s.vol));
                        }
                    }
                }
            }
        }
        let total: u128 = have.iter().map(|h| u128::from(h.2)).sum();
        let want = vol.map_or(total, |v| u128::from(v).min(total));
        let mut taken: Vec<(u8, u64)> = Vec::new();
        if want == 0 {
            return taken;
        }
        let mut left = want;
        let mut plan: Vec<u64> = have
            .iter()
            .map(|h| (u128::from(h.2) * want / total) as u64)
            .collect();
        left -= plan.iter().map(|p| u128::from(*p)).sum::<u128>();
        // The few cubic centimetres the floors left, one cell at a time in order.
        for (p, h) in plan.iter_mut().zip(&have) {
            if left == 0 {
                break;
            }
            let room = u128::from(h.2 - *p).min(left);
            *p += room as u64;
            left -= room;
        }
        let mut count = |k: u8, v: u64| match taken.iter_mut().find(|t| t.0 == k) {
            Some(t) => t.1 += v,
            None => taken.push((k, v)),
        };
        let consts = std::mem::take(&mut self.consts);
        for (p, h) in plan.iter().zip(&have) {
            let t = self.grid_at_mut(h.0).take(h.0.cell, h.1, *p, &consts);
            count(h.1, t.got);
            for (k, v) in t.with {
                if v > 0 {
                    count(k, v);
                }
            }
        }
        self.consts = consts;
        taken.sort_unstable();
        taken
    }

    /// Writes changed chunks into `encoded`; returns whether any changed.
    fn encode_dirty(&mut self) -> bool {
        let mut any = false;
        for c in 0..self.grid.dirty.len() {
            if !self.grid.dirty[c] {
                continue;
            }
            self.grid.dirty[c] = false;
            let text = codec::encode(&self.grid, c);
            let old = self.encoded.get(&c);
            if old.map(|t| &**t) != text.as_deref() {
                any = true;
                match text {
                    Some(t) => {
                        self.encoded.insert(c, t.into());
                    }
                    None => {
                        self.encoded.remove(&c);
                    }
                }
            }
        }
        any
    }

    /// Cubic centimetres of a type in the field, in its own layers and dissolved. A coarse
    /// cell under a fine tile counts what the tile holds there, not its shadow.
    /// Every type's name and amount stored: the liquids, then the gases the air holds.
    fn totals(&self) -> Vec<(String, u64)> {
        let mut v: Vec<(String, u64)> = (0..self.types.list.len())
            .map(|k| (self.types.name(k as u8).to_string(), self.stored(k as u8)))
            .collect();
        if let Some(a) = self.air.as_ref() {
            for (g, &k) in a.kinds.iter().enumerate() {
                v.push((self.types.gases[k].name.clone(), a.stored(g)));
            }
        }
        v
    }

    /// The air's columns with their gas names.
    fn gas_names(&self) -> Vec<(usize, String)> {
        self.air.as_ref().map_or(Vec::new(), |a| {
            a.kinds
                .iter()
                .enumerate()
                .map(|(g, &k)| (g, self.types.gases[k].name.clone()))
                .collect()
        })
    }

    /// Fills `air_wind` with the wind over every cell (m/s along X and Z): the weather's own
    /// wind where it covers the point, else the global `Wind` with its gusts. Read once per
    /// block of cells about `WIND_BLOCK_M` wide (at its first cell): gusts and weather cells
    /// are far wider than a cell, and reading the wind at every cell cost more than a gas
    /// step. Returns false, with every cell still, when the world has no wind at all.
    fn read_wind(&mut self, world: &World, rows: [usize; 2], jobs: &Jobs) -> bool {
        let cells = self.grid.cells();
        // Only rows `rows` are read and written; the rest keep what they held.
        if self.air_wind.len() != cells {
            self.air_wind.clear();
            self.air_wind.resize(cells, [0.0; 2]);
        }
        let (nx, nz) = (self.grid.nx, self.grid.nz);
        let [z0, z1] = [rows[0].min(nz), rows[1].min(nz)];
        self.air_wind[z0 * nx..z1 * nx].fill([0.0; 2]);
        // Wind on a round world's water is not built (decision 0607): its weather and the
        // global wind are not in the faces' frames.
        if self.round.is_some() {
            return false;
        }
        let Some(src) = WindSrc::of(world) else {
            return false;
        };
        let b = self.wind_block();
        // Blocks start every `b` rows from row 0 whatever rows are asked for, so a band reads
        // the same values a whole read would. Each row of blocks is read on the job pool (a
        // reading is a pure function of the world at this tick; a gusty wind's noise was a
        // third of a step's time read in one thread), then copied in row order.
        let first = z0 - z0 % b;
        let block_rows: Vec<usize> = (first..z1).step_by(b).collect();
        let me = &*self;
        let read: Vec<Vec<[f32; 2]>> = jobs.map_chunks_heavy(block_rows.len(), 1, |r| {
            let cz = block_rows[r.start];
            (0..nx)
                .step_by(b)
                .map(|cx| me.wind_reading(world, &src, cx, cz))
                .collect()
        });
        let mut any = false;
        for (&cz, row) in block_rows.iter().zip(&read) {
            for (i, &w) in row.iter().enumerate() {
                let cx = i * b;
                any |= w != [0.0; 2];
                // The block's every cell takes its first cell's reading.
                for z in cz.max(z0)..(cz + b).min(z1) {
                    self.air_wind[z * nx + cx..z * nx + (cx + b).min(nx)].fill(w);
                }
            }
        }
        any
    }

    /// Cells along a side of one wind reading's block.
    fn wind_block(&self) -> usize {
        ((WIND_BLOCK_M / (self.grid.cell_mm as f32 / 1000.0)) as usize).clamp(1, 8)
    }

    /// The wind over block-aligned coarse cell (`cx`, `cz`): the weather's where it covers
    /// the point, else the global wind at the ground there.
    fn wind_reading(&self, world: &World, src: &WindSrc, cx: usize, cz: usize) -> [f32; 2] {
        let l = self.grid.cell_mm as f32 / 1000.0;
        let x = self.origin[0] + (cx as f32 + 0.5) * l;
        let z = self.origin[2] + (cz as f32 + 0.5) * l;
        if let Some(w) = src.weather.and_then(|f| f(world, f64::from(x), f64::from(z))) {
            return w;
        }
        match &src.wind {
            Some(g) => {
                let c = cz * self.grid.nx + cx;
                let y = self.origin[1] + self.grid.ground[c].min(grid::WALL_UM - 1) as f32 / 1e6;
                let w = g.at(src.tick, src.dt, [x, y, z]);
                [w[0], w[2]]
            }
            None => [0.0; 2],
        }
    }

    /// Fills `air_wind` over the coarse cells of every open fine tile with this tick's wind
    /// (the same block readings as [`Self::read_wind`]). Returns false in still air.
    fn read_tile_wind(&mut self, world: &World) -> bool {
        let Some(src) = WindSrc::of(world) else {
            return false;
        };
        let Some(f) = self.fine.as_ref() else {
            return false;
        };
        let (nx, nz, b, k) = (self.grid.nx, self.grid.nz, self.wind_block(), f.k);
        self.air_wind.resize(self.grid.cells(), [0.0; 2]);
        let mut any = false;
        for &(tx, tz) in f.tiles.keys() {
            let (x0, z0) = (tx as usize * k, tz as usize * k);
            for cz in z0..(z0 + k).min(nz) {
                for cx in x0..(x0 + k).min(nx) {
                    let w = self.wind_reading(world, &src, cx - cx % b, cz - cz % b);
                    any |= w != [0.0; 2];
                    self.air_wind[cz * nx + cx] = w;
                }
            }
        }
        any
    }

    /// Sets the wind's push on the water of every wet cell from `air_wind` (PHY-14,
    /// decision 0372) and wakes the chunks it blows over; clears it in still air, so a
    /// field without wind steps exactly as before.
    fn set_water_wind(&mut self, windy: bool, rows: [usize; 2], rest: Option<FluidWindRest>) {
        let g = &mut self.grid;
        g.wind_min_pull = if rest.is_some() { grid::WIND_MIN_PULL } else { 0 };
        if !windy {
            g.wind.clear();
            return;
        }
        let [z0, z1] = [rows[0].min(g.nz), rows[1].min(g.nz)];
        let span = z0 * g.nx..z1 * g.nx;
        // Without `FluidWindRest`, or with no push from the last step to compare (the first
        // windy step, or after a load: a load wakes every wet chunk anyway), every wet chunk
        // of the rows steps. In bands the rows are the stepping band's: only they read the
        // wind this tick.
        let fresh = rest.is_none() || g.wind.len() != g.cells();
        if fresh {
            g.wind.resize(g.cells(), [0; 2]);
            fill_push(&mut g.wind[span.clone()], &self.air_wind[span], g.cell_mm, rest);
            g.stir_wet_rows(z0, z1);
            return;
        }
        // Held in steps, the push changes only where the wind crossed a step: those chunks
        // wake, the rest of the water keeps sleeping (stepping it would change nothing, as
        // it rests under the same push). The rows' last push goes to the scratch (no
        // allocation once sized) before this step's is written over it.
        self.last_push.clear();
        self.last_push.extend_from_slice(&g.wind[span.clone()]);
        fill_push(&mut g.wind[span.clone()], &self.air_wind[span], g.cell_mm, rest);
        g.stir_changed_rows(&self.last_push, z0, z1);
    }

    /// The water's wind under `FluidWindSettle` (decision 0878): the held wind is read
    /// again over the whole field once every `hold_ticks` ticks; when it changed, the water
    /// takes the new tilt at once ([`grid::Grid::settle_tilt`]) and the chunks it changed
    /// wake. Between reads the water keeps the push it holds. `windy` and `rows` are this
    /// step's reading of the air (the gases' and, in bands, one band's rows).
    #[allow(clippy::too_many_arguments)]
    fn settle_wind(
        &mut self,
        world: &World,
        no_wind: bool,
        windy: bool,
        rows: [usize; 2],
        rest: Option<FluidWindRest>,
        tick: u64,
        jobs: &Jobs,
    ) {
        let rest = rest.unwrap_or_default();
        self.grid.wind_min_pull = grid::WIND_MIN_PULL;
        let cells = self.grid.cells();
        let Some(st) = self.settle.as_mut() else {
            return;
        };
        let due = st
            .read_at
            .is_none_or(|t| tick / st.hold_ticks != t / st.hold_ticks);
        if due {
            let windy = if no_wind {
                false
            } else if rows == [0, self.grid.nz] {
                windy
            } else {
                self.read_wind(world, [0, self.grid.nz], jobs)
            };
            let Some(st) = self.settle.as_mut() else {
                return;
            };
            // One wind for the whole field: the mean over its cells (summed in cell order, so
            // every machine gets the same), held in steps. Gusts that vary every few tens of
            // metres would drive currents that never rest; the water takes their mean and its
            // changes over time.
            let mean = if windy && cells > 0 {
                let (mut x, mut z) = (0.0f64, 0.0f64);
                for w in &self.air_wind {
                    x += f64::from(w[0]);
                    z += f64::from(w[1]);
                }
                [(x / cells as f64) as f32, (z / cells as f64) as f32]
            } else {
                [0.0; 2]
            };
            let mut held: Vec<[f32; 2]> = vec![rest.hold(mean); cells];
            if st.air.len() != cells {
                st.air = vec![[0.0; 2]; cells];
            }
            if held != st.air {
                // The push the water stood under, then the new one; the water moves to the
                // new tilt and the chunks where the push changed step.
                let mut old = std::mem::take(&mut self.last_push);
                old.clear();
                old.resize(cells, [0; 2]);
                fill_push(&mut old, &st.air, self.grid.cell_mm, None);
                let mut new = vec![[0i64; 2]; cells];
                fill_push(&mut new, &held, self.grid.cell_mm, None);
                self.grid.wind = new;
                self.grid.settle_tilt(&old, &self.consts);
                self.grid.stir_changed_rows(&old, 0, self.grid.nz);
                self.last_push = old;
                std::mem::swap(&mut st.air, &mut held);
            }
            st.read_at = Some(tick);
            st.dirty = true;
        }
        // After a load (or the first step) the push is built from the held wind.
        let Some(st) = self.settle.as_ref() else {
            return;
        };
        if st.air.iter().all(|w| *w == [0.0; 2]) {
            self.grid.wind.clear();
        } else if self.grid.wind.len() != cells {
            self.grid.wind.resize(cells, [0; 2]);
            fill_push(&mut self.grid.wind, &st.air, self.grid.cell_mm, None);
        }
    }

    /// One gas step: the wind and the height under every cell that holds gas, then
    /// [`air::Air::step`]; what leaves at open edges is counted removed.
    fn step_air(&mut self, id: u64, ledger: &mut FluidLedger, jobs: &Jobs) {
        let Some(a) = self.air.as_mut() else {
            return;
        };
        if !a.any() {
            return;
        }
        let cells = a.cells();
        self.air_height.resize(cells, 0);
        let grid = &self.grid;
        jobs.for_each_chunk_mut(&mut self.air_height, 4096, |bi, hs| {
            for (i, h) in hs.iter_mut().enumerate() {
                *h = grid.surface_um(bi * 4096 + i);
            }
        });
        self.air_left.clear();
        self.air_left.resize(a.kinds.len(), 0);
        let open = self.grid.open;
        a.step(
            &self.air_wind,
            &self.air_height,
            &self.air_consts,
            self.dt,
            open,
            &mut self.air_left,
            jobs,
        );
        for (g, &k) in a.kinds.iter().enumerate() {
            if self.air_left[g] > 0 {
                ledger.entry(id, &self.types.gases[k].name).removed += self.air_left[g];
            }
        }
    }

    /// The air's column of gas `kind`, when the field carries it.
    fn gas(&self, kind: &str) -> Option<usize> {
        let a = self.air.as_ref()?;
        a.slot(self.types.gas(kind)?)
    }

    fn stored(&self, kind: u8) -> u64 {
        let g = &self.grid;
        let mut v = self.fine.as_ref().map_or(0, |f| f.stored(kind));
        for (i, (s, d)) in g.slots.iter().zip(&g.dis).enumerate() {
            if !g.owned.is_empty() && g.owned[i / g.layers] {
                continue;
            }
            if s.kind == kind {
                v += s.vol;
            } else if s.kind != EMPTY
                && let Some(p) = self.consts[s.kind as usize].place(kind)
            {
                v += d[p];
            }
        }
        v
    }
}

pub struct FluidModule;

impl Module for FluidModule {
    fn name(&self) -> &'static str {
        "fluid"
    }

    fn register(&self, r: &mut Registry) {
        r.register_component::<FluidField>();
        r.register_component::<FluidBands>();
        r.register_component::<FluidSource>();
        r.register_component::<FluidSink>();
        r.register_component::<fine::FluidFine>();
        r.register_component::<fine::FluidFocus>();
        r.register_component::<fine::FluidFocusKeep>();
        r.register_component::<draw::FluidSurface>();
        r.register_component::<draw::FluidSurfaceHold>();
        r.register_component::<draw::FluidSurfaceEdge>();
        r.register_component::<bodies::FluidIgnore>();
        r.register_component::<bodies::FluidVolume>();
        r.register_component::<FluidBlock>();
        r.register_component::<FluidNoWind>();
        r.register_component::<FluidRest>();
        r.register_component::<FluidWindRest>();
        r.register_component::<FluidWindSettle>();
        r.register_component::<FluidSettle>();
        r.register_component::<air::FluidAir>();
        r.register_component::<bodies::FluidSwim>();
        r.register_resource::<FluidLedger>();
    }

    fn add_systems(&self, schedule: &mut Schedule) {
        // After scripts (their edits count this tick) and before physics.
        // Bodies first: what they push aside counts in this step, and their forces go to
        // this tick's physics step (decision 0483). Swimmers read the stepped fluid.
        schedule.add_systems(
            (bodies::body_tick, fluid_tick, bodies::swim_tick, surface_tick)
                .chain()
                .in_set(Stage::Logic)
                .in_set(engine_core::sets::LogicSet::Fluid),
        );
    }

    /// The working arrays are built from the field at load.
    fn reload_on_edit(&self) -> &'static [&'static str] {
        &["FluidField", "FluidFine", "FluidBands"]
    }

    fn init(&self, world: &mut World) -> Result<()> {
        world.remove_resource::<FluidWorld>();
        world.insert_resource(FluidAccess {
            sample: access_sample,
            depths: access_depths,
            surfaces: access_surfaces,
            volume: access_volume,
            add: access_add,
            remove: access_remove,
            add_cm3: access_add_cm3,
            remove_cm3: access_remove_cm3,
            flow: access_flow,
            ledger: access_ledger,
        });
        world.insert_resource(engine_core::module::FluidBulk {
            read: bulk_read,
            trade: bulk_trade,
        });
        BeforeExtract::add(world, "fluid", flush);
        BulkDrawHooks::add(world, draw_hook);
        GameShaders::set_in(world, draw::SHADER, draw::SHADER_SOURCE);
        GameShaders::set_in(world, draw::SHADER_ROUND, draw::SHADER_ROUND_SOURCE);
        if !any_field(world) {
            return Ok(());
        }
        let errors = build(world);
        if errors.is_empty() {
            Ok(())
        } else {
            Err(Errors(errors))
        }
    }

    // Everything else a field holds is in its components. Only the number of the next ground
    // change to read is not, and it matters only while a change waits (decision 0897): eight
    // bytes, saved then and only then, so other snapshots keep their bytes.
    fn save(&self, world: &World) -> Option<Vec<u8>> {
        let fw = world.get_resource::<FluidWorld>()?;
        engine_core::ground::GroundChanges::owed(world, fw.ground_seen).map(|n| n.to_le_bytes().to_vec())
    }

    fn load(&self, world: &mut World, bytes: &[u8]) -> Result<()> {
        let Ok(b) = <[u8; 8]>::try_from(bytes) else {
            return Err(Errors(vec![Diagnostic::error(
                codes::STATE,
                "the fluid's saved ground position is damaged",
            )]));
        };
        if let Some(mut fw) = world.get_resource_mut::<FluidWorld>() {
            fw.ground_seen = Some(u64::from_le_bytes(b));
        }
        Ok(())
    }
}

fn any_field(world: &mut World) -> bool {
    world
        .try_query::<&FluidField>()
        .is_some_and(|mut q| q.iter(world).next().is_some())
}

/// Builds the working state of every field from its component, and the ledger lines a scene
/// did not carry (what a field holds then counts as added). Returns a diagnostic per field
/// that cannot be built; such a field does not step.
fn build(world: &mut World) -> Vec<Diagnostic> {
    if !world.contains_resource::<Jobs>() {
        world.insert_resource(Jobs::shared());
    }
    let dir = world
        .get_resource::<SceneDir>()
        .map(|d| d.0.clone())
        .unwrap_or_default();
    let tick_dt = world.get_resource::<FixedStep>().map_or(1.0 / 60.0, |f| f.dt);
    let mut q = world.query::<(Entity, &SceneId, &FluidField, Option<&Transform>)>();
    let mut found: Vec<(Entity, u64, FluidField, [f32; 3])> = q
        .iter(world)
        .map(|(e, id, f, t)| {
            let p = t.map_or([0.0; 3], |t| [t.translation.x, t.translation.y, t.translation.z]);
            (e, id.0, f.clone(), p)
        })
        .collect();
    found.sort_by_key(|f| f.1);
    let mut fw = FluidWorld::default();
    let mut bq = world.query_filtered::<(&SceneId, &FluidBlock, &Transform), Without<Off>>();
    read_blocks(world, &mut bq, &mut fw.blocks);
    // Taken out while fields are built and put back at the end.
    let blocks = std::mem::take(&mut fw.blocks);
    let mut errors = Vec::new();
    let mut ledger = world.remove_resource::<FluidLedger>().unwrap_or_default();
    for (entity, id, field, origin) in found {
        match make_field(&field, &dir, tick_dt) {
            Ok((mut grid, types)) => {
                let consts = types.consts(tick_dt * field.every.max(1) as f32);
                let mut encoded = BTreeMap::new();
                let mut bad = None;
                for text in &field.chunks {
                    match codec::decode(&mut grid, text, &consts) {
                        Ok(c) => {
                            encoded.insert(c, text.clone()); // shared
                        }
                        Err(m) => {
                            bad = Some(m);
                            break;
                        }
                    }
                }
                if let Some(m) = bad {
                    errors.push(
                        Diagnostic::error(codes::STATE, format!("the saved state cannot be read: {m}"))
                            .entity(id)
                            .component("FluidField")
                            .fix("set `chunks` to [] (a dry field) and add fluid with `fluid_edit`"),
                    );
                    continue;
                }
                grid.wake_wet();
                let mut rt = FieldRt {
                    entity,
                    grid,
                    consts,
                    origin,
                    every: field.every.max(1),
                    bands: world.get::<FluidBands>(entity).is_some(),
                    dt: tick_dt * field.every.max(1) as f32,
                    encoded,
                    stepped: 0,
                    meets: types.meets(),
                    met: Vec::new(),
                    fine: None,
                    fine_stepped: 0,
                    draw: draw::FieldDraw::default(),
                    base: Vec::new(),
                    air: None,
                    air_consts: Vec::new(),
                    last_push: Vec::new(),
                    settle: None,
                    air_wind: Vec::new(),
                    air_height: Vec::new(),
                    air_left: Vec::new(),
                    round: None,
                    bulk: None,
                    calm: None,
                    detail: match field.ground {
                        FluidGround::Ground { detail } => Some(detail),
                        _ => None,
                    },
                    types,
                };
                if let Some(rw) = world.get::<engine_core::round::RoundWorld>(entity).copied() {
                    let has_air = world.get::<air::FluidAir>(entity).is_some();
                    match round_field(&field, &rw, origin, has_air) {
                        Ok(r) => {
                            rt.grid.round = Some(Box::new(grid::RoundJoin::new(rt.grid.nx, rt.grid.nz)));
                            rt.round = Some(r);
                        }
                        Err(m) => {
                            errors.push(
                                Diagnostic::error(codes::FIELD, format!("on a round world: {m}"))
                                    .entity(id)
                                    .component("FluidField")
                                    .fix("make cells.x six times cells.z, cells.z * cell_mm a quarter of the sphere's circumference, edges Closed, the entity at the origin; no FluidAir"),
                            );
                            continue;
                        }
                    }
                }
                if let Some(ws) = world.get::<FluidWindSettle>(entity) {
                    match Settle::decode(&ws.held, rt.grid.cells(), ws.hold_ticks) {
                        Some(st) => rt.settle = Some(st),
                        None => {
                            errors.push(
                                Diagnostic::error(codes::STATE, "the held wind cannot be read")
                                    .entity(id)
                                    .component("FluidWindSettle")
                                    .fix("set `held` to \"\" (the wind is read again)"),
                            );
                            continue;
                        }
                    }
                }
                if rt.detail.is_some() {
                    let Some(seam) = seam_of(world) else {
                        errors.push(
                            Diagnostic::error(codes::GROUND, "the field's ground is `Ground` but the scene has no ground module")
                                .entity(id)
                                .component("FluidField")
                                .fix("add a `Terrain` (and the `terrain` engine part), or give the field `Flat` or `Image` ground"),
                        );
                        continue;
                    };
                    let all = [0, rt.grid.nx, 0, rt.grid.nz];
                    reground(&mut rt, Some(seam), &blocks, all);
                } else if !blocks.is_empty() && rt.round.is_none() {
                    // Flat or image ground: kept as it was, so a block that moves away gives
                    // it back.
                    rt.base = rt.grid.ground.clone();
                    for b in &blocks {
                        if let Some(cells) = rt.cells_of_rect(&block_rect(b)) {
                            reground(&mut rt, None, &blocks, cells);
                        }
                    }
                }
                if let Some(ff) = world.get::<fine::FluidFine>(entity).cloned() {
                    let seam = rt.detail.and(seam_of(world));
                    let settle = world.get::<FluidSettle>(entity);
                    match make_fine((&ff, settle), &field, &mut rt, &dir, tick_dt, seam, &blocks) {
                        Ok(f) => rt.fine = Some(f),
                        Err(m) => {
                            errors.push(
                                Diagnostic::error(codes::FIELD, format!("fine tiles: {m}"))
                                    .entity(id)
                                    .component("FluidFine"),
                            );
                            continue;
                        }
                    }
                }
                if let Some(fa) = world.get::<air::FluidAir>(entity) {
                    match make_air(fa, &rt) {
                        Ok(a) => {
                            rt.air_consts = air::consts(&rt.types, &a.kinds, rt.dt, a.cell_mm);
                            rt.air = Some(a);
                        }
                        Err(m) => {
                            errors.push(
                                Diagnostic::error(codes::FIELD, format!("air: {m}"))
                                    .entity(id)
                                    .component("FluidAir"),
                            );
                            continue;
                        }
                    }
                }
                rt.met = rt.grid.meets(&rt.meets, &rt.consts, usize::MAX);
                // Cells written by a scene in a non-canonical form are written again.
                rt.grid.dirty.fill(true);
                rt.encode_dirty();
                if let Some(a) = rt.air.as_mut() {
                    a.dirty.fill(true);
                    a.encode_dirty();
                }
                let known = ledger.fields.iter().any(|f| f.field == id);
                for (name, stored) in rt.totals() {
                    let has = ledger
                        .fields
                        .iter()
                        .any(|f| f.field == id && f.types.iter().any(|t| t.kind == name));
                    if !known || !has {
                        ledger.entry(id, &name).added = stored;
                    }
                }
                fw.fields.insert(id, rt);
            }
            Err(d) => errors.push(d.entity(id).component("FluidField")),
        }
    }
    world.insert_resource(ledger);
    write_back(world, &mut fw, true);
    fw.blocks = blocks;
    world.insert_resource(fw);
    errors
}

/// Checks a field and makes its dry grid with its ground, and its types.
// The engine's `Diagnostic` is the error every module returns; it is built once per field
// load, never in the step, so its size costs nothing that matters.
#[allow(clippy::result_large_err)]
fn make_field(
    f: &FluidField,
    dir: &std::path::Path,
    tick_dt: f32,
) -> std::result::Result<(Grid, Types), Diagnostic> {
    let bad = |m: String| Diagnostic::error(codes::FIELD, m);
    let cells = u64::from(f.cells.x) * u64::from(f.cells.z);
    if f.cells.x == 0 || f.cells.z == 0 || cells > MAX_CELLS {
        return Err(bad(format!(
            "{} x {} cells: each side must be at least 1 and the whole at most {MAX_CELLS} cells",
            f.cells.x, f.cells.z
        )));
    }
    if !(10..=100_000).contains(&f.cell_mm) {
        return Err(bad(format!("cell_mm {} must be 10 to 100000", f.cell_mm)));
    }
    if !(1..=grid::MAX_LAYERS as u32).contains(&f.layers) {
        return Err(bad(format!(
            "layers {} must be 1 to {}",
            f.layers,
            grid::MAX_LAYERS
        )));
    }
    if !(1..=600).contains(&f.every) {
        return Err(bad(format!("every {} must be 1 to 600 ticks", f.every)));
    }
    let types = if f.types.is_empty() {
        Types::builtin()
    } else {
        let path = dir.join(&f.types);
        let text = engine_host::files::read_to_string(&path).map_err(|e| {
            Diagnostic::error(codes::TYPES, format!("cannot read types file `{}`: {e}", f.types))
        })?;
        Types::parse(&text).map_err(|m| {
            Diagnostic::error(codes::TYPES, format!("types file `{}`: {m}", f.types))
                .fix("each type has name and density; optional viscosity, rest_depth, color")
        })?
    };
    let dt = tick_dt * f.every as f32;
    let (nx, nz) = (f.cells.x as usize, f.cells.z as usize);
    let mut g = Grid::new(
        nx,
        nz,
        f.layers as usize,
        f.cell_mm,
        dt,
        f.edges == FluidEdges::Open,
    );
    match &f.ground {
        FluidGround::Flat { height } => {
            let h = libm::round(f64::from(*height) * 1e6) as i64;
            g.ground.iter_mut().for_each(|x| *x = h);
        }
        // Read through the seam by `build`, which has the world.
        FluidGround::Ground { detail } => {
            if !(1..=8).contains(detail) || !g.cell_mm.is_multiple_of(*detail) {
                return Err(Diagnostic::error(
                    codes::GROUND,
                    format!(
                        "ground detail {detail} must be 1 to 8 samples a side and divide cell_mm {}",
                        g.cell_mm
                    ),
                ));
            }
        }
        FluidGround::Image { image, low, high } => {
            let img = engine_assets::load_image(image, dir)
                .map_err(|e| Diagnostic::error(codes::GROUND, format!("ground image `{image}`: {e}")))?;
            let (lo, hi) = (
                libm::round(f64::from(*low) * 1e6) as i64,
                libm::round(f64::from(*high) * 1e6) as i64,
            );
            let (w, h) = (img.width as usize, img.height as usize);
            for z in 0..nz {
                for x in 0..nx {
                    // Nearest pixel to the cell centre, in integers.
                    let px = ((2 * x + 1) * w / (2 * nx)).min(w.saturating_sub(1));
                    let pz = ((2 * z + 1) * h / (2 * nz)).min(h.saturating_sub(1));
                    let v = i64::from(*img.rgba.get((pz * w + px) * 4).unwrap_or(&0));
                    g.ground[z * nx + x] = lo + (hi - lo) * v / 255;
                }
            }
        }
    }
    Ok((g, types))
}

/// Checks a field on a round world (decision 0607) and returns its sphere.
fn round_field(
    f: &FluidField,
    rw: &engine_core::round::RoundWorld,
    origin: [f32; 3],
    gases: bool,
) -> std::result::Result<RoundField, String> {
    if origin != [0.0; 3] {
        return Err("the field must be at the origin (the planet's centre)".into());
    }
    if f.cells.x != 6 * f.cells.z {
        return Err(format!(
            "cells.x is six faces of cells.z: {} is not 6 x {}",
            f.cells.x, f.cells.z
        ));
    }
    if f.edges != FluidEdges::Closed {
        return Err("a round world has no edges: `edges` must be Closed".into());
    }
    if gases {
        // Fine tiles are (PHY-18, decision 0599); gases on a round world are not.
        return Err("gases (`FluidAir`) are not built for round worlds".into());
    }
    if !(rw.radius_m.is_finite() && rw.radius_m > 0.0) {
        return Err(format!("RoundWorld.radius_m is {}", rw.radius_m));
    }
    let side = f64::from(f.cells.z) * f64::from(f.cell_mm) / 1000.0;
    let quarter = f64::from(rw.radius_m) * std::f64::consts::FRAC_PI_2;
    if (side / quarter - 1.0).abs() > engine_core::round::SIDE_TOLERANCE {
        return Err(format!(
            "a face of {} cells of {} mm is {side} m; it must be within 2% of a quarter great circle ({quarter:.1} m)",
            f.cells.z, f.cell_mm
        ));
    }
    Ok(RoundField {
        sphere: engine_core::round::Sphere::new(f64::from(rw.radius_m), side),
        n: f.cells.z as usize,
    })
}

/// The gases of a field from its `FluidAir`, the saved columns read in.
fn make_air(fa: &air::FluidAir, rt: &FieldRt) -> std::result::Result<air::Air, String> {
    let kinds: Vec<usize> = if fa.gases.is_empty() {
        (0..rt.types.gases.len()).collect()
    } else {
        let mut v = Vec::with_capacity(fa.gases.len());
        for n in &fa.gases {
            let k = rt
                .types
                .gas(n)
                .ok_or_else(|| format!("no gas `{n}` in the types file (gases have `\"phase\": \"gas\"`)"))?;
            if v.contains(&k) {
                return Err(format!("gas `{n}` is named twice"));
            }
            v.push(k);
        }
        v
    };
    if kinds.is_empty() || kinds.len() > types::MAX_GASES {
        return Err(format!(
            "it carries {} gases; 1 to {} are allowed (gases have `\"phase\": \"gas\"`)",
            kinds.len(),
            types::MAX_GASES
        ));
    }
    let mut a = air::Air::new(rt.grid.nx, rt.grid.nz, rt.grid.cell_mm, kinds);
    a.decode(&fa.chunks)?;
    Ok(a)
}

/// The fine tiles of a field from its `FluidFine`: the ground at fine resolution, the saved
/// tiles read in.
fn make_fine(
    (ff, settle): (&fine::FluidFine, Option<&FluidSettle>),
    field: &FluidField,
    rt: &mut FieldRt,
    dir: &std::path::Path,
    tick_dt: f32,
    seam: fine::Seam,
    blocks: &[fine::Block],
) -> std::result::Result<fine::Fine, String> {
    let ground = match &field.ground {
        FluidGround::Flat { height } => fine::GroundSrc::Flat(libm::round(f64::from(*height) * 1e6) as i64),
        FluidGround::Ground { .. } => fine::GroundSrc::Seam,
        FluidGround::Image { image, low, high } => {
            let img =
                engine_assets::load_image(image, dir).map_err(|e| format!("ground image `{image}`: {e}"))?;
            fine::GroundSrc::Image {
                red: img.rgba.iter().step_by(4).copied().collect(),
                w: img.width as usize,
                h: img.height as usize,
                lo: libm::round(f64::from(*low) * 1e6) as i64,
                hi: libm::round(f64::from(*high) * 1e6) as i64,
            }
        }
    };
    let sphere = rt.round.map(|r| r.sphere);
    let mut f = fine::Fine::new(ff, &rt.grid, rt.origin, rt.types.consts(tick_dt), ground, sphere)?;
    f.blocks.extend_from_slice(blocks);
    f.set_calm(settle, tick_dt);
    f.decode(&ff.tiles, &mut rt.grid, &rt.consts, tick_dt, seam)?;
    Ok(f)
}

/// The world's ground seam, when a ground module put one in.
fn seam_of(world: &World) -> fine::Seam<'_> {
    world
        .get_resource::<engine_core::ground::GroundAccess>()
        .map(|a| (world, *a))
}

/// The push of each cell's wind into `push` (one [`grid::water_push`] per run of equal
/// readings), held by `rest` when given.
fn fill_push(push: &mut [[i64; 2]], wind: &[[f32; 2]], cell_mm: u32, rest: Option<FluidWindRest>) {
    // The wind comes in blocks of equal readings: one push per reading. Dry cells take it
    // too (only a cell's fluid reads it).
    let mut last = ([f32::NAN; 2], [0i64; 2]);
    for (p, w) in push.iter_mut().zip(wind) {
        if *w != last.0 {
            last = (*w, grid::water_push(rest.map_or(*w, |r| r.hold(*w)), cell_mm));
        }
        *p = last.1;
    }
}

/// Whether the field's entity turns the wind off its water, and its rest step if any.
fn wind_mode(world: &World, e: Entity) -> (bool, Option<FluidWindRest>) {
    (
        world.get::<FluidNoWind>(e).is_some(),
        world.get::<FluidWindRest>(e).copied(),
    )
}

/// Where the wind is read, looked up once per field step.
struct WindSrc {
    weather: Option<engine_core::weather::WeatherWindFn>,
    wind: Option<engine_core::wind::Wind>,
    tick: u64,
    dt: f32,
}

impl WindSrc {
    /// `None` when the world has no weather and no global wind that blows.
    fn of(world: &World) -> Option<WindSrc> {
        let weather = world
            .get_resource::<engine_core::weather::WeatherAccess>()
            .map(|w| w.wind);
        let wind = world
            .get_resource::<engine_core::wind::Wind>()
            .copied()
            .filter(|w| w.strength > 0.0);
        if weather.is_none() && wind.is_none() {
            return None;
        }
        Some(WindSrc {
            weather,
            wind,
            tick: world.get_resource::<SimClock>().map_or(0, |c| c.tick),
            dt: world
                .get_resource::<FixedStep>()
                .map_or(engine_core::builtin::DEFAULT_DT, |s| s.dt),
        })
    }
}

/// Metres of field one wind reading serves.
const WIND_BLOCK_M: f32 = 8.0;

/// Ground spread under one coarse cell within which it counts as flat (no table): 2 cm.
const FLAT_UM: i64 = 20_000;
/// Samples a side per cell where a block is over flat or image ground.
const BLOCK_DETAIL: u32 = 4;

/// The world rectangle a block covers.
fn block_rect(b: &fine::Block) -> engine_core::ground::GroundRect {
    engine_core::ground::GroundRect {
        x_mm: b.x0,
        z_mm: b.z0,
        width_mm: b.x1 - b.x0,
        depth_mm: b.z1 - b.z0,
    }
}

/// Every `FluidBlock` into `out` in scene id order, in whole millimetres.
fn read_blocks(
    world: &World,
    q: &mut QueryState<(&SceneId, &FluidBlock, &Transform), Without<Off>>,
    out: &mut Vec<fine::Block>,
) {
    out.clear();
    out.extend(q.iter(world).map(|(id, b, t)| {
        let (p, s) = (t.translation, b.size);
        let h = Vec3 {
            x: s.x * 0.5,
            y: s.y * 0.5,
            z: s.z * 0.5,
        };
        let mm = |m: f32| engine_core::ground::to_mm(f64::from(m));
        fine::Block {
            id: id.0,
            x0: mm(p.x - h.x),
            x1: mm(p.x + h.x),
            z0: mm(p.z - h.z),
            z1: mm(p.z + h.z),
            top_mm: mm(p.y + h.y),
            bottom_mm: mm(p.y - h.y),
        }
    }));
    out.sort_unstable_by_key(|b| b.id);
}

/// Sets the ground of coarse cells `[x0, x1, z0, z1]` (ends exclusive) and of the open fine
/// tiles over them: read through the seam at `detail` samples a side (or the field's own
/// ground as made), raised under `blocks`. Fluid volumes stay as they are, so what is in a
/// cell is exact whatever the ground does: a lowered cell's level drops and its neighbours
/// flow in, a raised one's level rises and flows out. Cells under a tile keep their shadow
/// ground; their own ground is kept for when the tile closes.
fn reground(rt: &mut FieldRt, seam: fine::Seam, blocks: &[fine::Block], cells: [usize; 4]) {
    // On a round world the ground is read a face at a time (a read across a face edge is
    // refused), and blocks stand on flat fields only.
    if let Some(r) = rt.round {
        let [x0, x1, z0, z1] = cells;
        let mut a = x0;
        while a < x1 {
            let b = ((a / r.n + 1) * r.n).min(x1);
            reground_rect(rt, seam, &[], [a, b, z0, z1]);
            a = b;
        }
        return;
    }
    reground_rect(rt, seam, blocks, cells);
}

/// [`reground`] for a rectangle inside one face.
fn reground_rect(rt: &mut FieldRt, seam: fine::Seam, blocks: &[fine::Block], cells: [usize; 4]) {
    let [x0, x1, z0, z1] = cells;
    let d = rt.detail.unwrap_or(BLOCK_DETAIL).max(1) as usize;
    let cell = i64::from(rt.grid.cell_mm);
    let y_um = engine_core::ground::to_mm(f64::from(rt.origin[1])) * 1000;
    let read = engine_core::ground::GroundRead {
        x_mm: engine_core::ground::to_mm(f64::from(rt.origin[0])) + x0 as i64 * cell,
        z_mm: engine_core::ground::to_mm(f64::from(rt.origin[2])) + z0 as i64 * cell,
        cell_mm: (cell / d as i64).max(1),
        columns: (x1 - x0) * d,
        rows: (z1 - z0) * d,
    };
    // One buffer per changed rectangle (ground changes are rare: not a per-tick cost).
    let mut out = vec![0i64; if seam.is_some() { read.len() } else { 0 }];
    // Read as cells of the field's own size (several samples a cell): streamed ground then
    // gives every machine the same samples, whatever it has loaded (decision 0869).
    if let Some((world, access)) = seam {
        (access.coarse_heights)(world, &read, cell, &mut out);
    }
    let mut samples: Vec<i64> = Vec::with_capacity(d * d);
    let g = &mut rt.grid;
    for cz in z0..z1 {
        for cx in x0..x1 {
            let c = cz * g.nx + cx;
            let base = rt.base.get(c).copied().unwrap_or(0);
            samples.clear();
            for j in 0..d {
                let row = ((cz - z0) * d + j) * read.columns;
                for i in 0..d {
                    let um = match seam {
                        Some(_) => match out[row + (cx - x0) * d + i] {
                            engine_core::ground::NO_GROUND => continue,
                            mm => mm * 1000 - y_um,
                        },
                        None => base,
                    };
                    let x = read.x_mm + ((cx - x0) * d + i) as i64 * read.cell_mm + read.cell_mm / 2;
                    let z = read.z_mm + ((cz - z0) * d + j) as i64 * read.cell_mm + read.cell_mm / 2;
                    samples.push(fine::raise(blocks, x, z, um, y_um));
                }
            }
            let owned = !g.owned.is_empty() && g.owned[c];
            let shadow = g.ground[c];
            if samples.is_empty() || (seam.is_none() && base >= grid::WALL_UM) {
                g.ground[c] = if seam.is_none() { base } else { grid::WALL_UM };
            } else {
                g.set_ground_samples(c, &mut samples, FLAT_UM);
            }
            if let Some(f) = rt.fine.as_mut() {
                f.coarse_ground[c] = g.ground[c];
            }
            if owned {
                g.ground[c] = shadow;
            }
            g.wake_cell(c);
        }
    }
    if let Some(f) = rt.fine.as_mut() {
        f.blocks.clear();
        f.blocks.extend_from_slice(blocks);
        let k = f.k;
        let (tx0, tx1) = ((x0 / k) as u32, x1.div_ceil(k) as u32);
        let (tz0, tz1) = ((z0 / k) as u32, z1.div_ceil(k) as u32);
        let keys: Vec<(u32, u32)> = f
            .tiles
            .keys()
            .copied()
            .filter(|&(a, b)| (tx0..tx1).contains(&a) && (tz0..tz1).contains(&b))
            .collect();
        for key in keys {
            // Its ground unloaded: the tile's water goes back to the coarse cells, whose ground
            // is the same whatever is loaded, as when its focus leaves (decision 0962).
            if f.unloaded(key, seam) && f.close(key, &mut rt.grid, &rt.consts) {
                continue;
            }
            // Taken out so `read_tile` can borrow the rest of `f`.
            if let Some(mut tile) = f.tiles.remove(&key) {
                f.read_tile(key, &mut tile.grid, seam);
                tile.grid.wake_all();
                tile.stir();
                f.tiles.insert(key, tile);
            }
        }
    }
}

/// Writes every field's changed chunks into its component (`all`: even unchanged ones).
/// Writes the state strings of changed chunks into the field components: run before the
/// world is read as a scene, not every tick (encoding a moving 256 x 256 field costs about as
/// much as stepping it).
fn flush(world: &mut World) {
    let Some(mut fw) = world.remove_resource::<FluidWorld>() else {
        return;
    };
    write_back(world, &mut fw, false);
    world.insert_resource(fw);
}

fn write_back(world: &mut World, fw: &mut FluidWorld, all: bool) {
    for rt in fw.fields.values_mut() {
        if let Some(f) = rt.fine.as_mut()
            && (f.encode() || all)
            && let Some(mut c) = world.get_mut::<fine::FluidFine>(rt.entity)
            && c.tiles != f.encoded
        {
            c.tiles.clone_from(&f.encoded);
        }
        if let Some(a) = rt.air.as_mut()
            && (a.encode_dirty() || all)
            && let Some(mut c) = world.get_mut::<air::FluidAir>(rt.entity)
        {
            let strings = a.strings();
            if c.chunks != strings {
                c.chunks = strings;
            }
        }
        if let Some(st) = rt.settle.as_mut()
            && (st.dirty || all)
            && let Some(mut c) = world.get_mut::<FluidWindSettle>(rt.entity)
        {
            st.dirty = false;
            let text = st.encode();
            if c.held != text {
                c.held = text;
            }
        }
        let changed = rt.encode_dirty();
        if !changed && !all {
            continue;
        }
        // References: the component, the working copy and a save share each chunk's text.
        let chunks: Vec<SharedText> = rt.encoded.values().cloned().collect();
        if let Some(mut f) = world.get_mut::<FluidField>(rt.entity)
            && f.chunks != chunks
        {
            f.chunks = chunks;
        }
    }
}

struct Flow {
    entity_id: u64,
    field: u64,
    kind: String,
    rate: f32,
    radius: f32,
    /// World position (a field carries it onto its plane with `FieldRt::plane`).
    at3: [f32; 3],
}

fn flows<T: Component>(world: &mut World, get: impl Fn(&T) -> (u64, String, f32, f32)) -> Vec<Flow> {
    let Some(mut q) = world.try_query::<(&SceneId, &T, Option<&Transform>, Has<Off>)>() else {
        return Vec::new();
    };
    let mut v: Vec<Flow> = q
        .iter(world)
        .filter(|(_, _, _, off)| !off)
        .map(|(id, c, t, _)| {
            let (field, kind, rate, radius) = get(c);
            let p = t.map_or([0.0; 3], |t| [t.translation.x, t.translation.y, t.translation.z]);
            Flow {
                entity_id: id.0,
                field,
                kind,
                rate,
                radius,
                at3: p,
            }
        })
        .collect();
    v.sort_by_key(|f| f.entity_id);
    v
}

/// A focus as `fluid_tick` reads it: scene id, field, position, radius, keep margin.
type Focus = (u64, u64, [f32; 3], f32, Option<f32>);

/// `present` is kept by the system between ticks: building a query each tick (as
/// `any_field` does) allocates its archetype lists in every scene, fluid or not.
fn fluid_tick(
    world: &mut World,
    present: &mut QueryState<(), With<FluidField>>,
    focus_q: &mut QueryState<
        (
            &SceneId,
            &fine::FluidFocus,
            &Transform,
            Option<&fine::FluidFocusKeep>,
        ),
        Without<Off>,
    >,
    block_q: &mut QueryState<(&SceneId, &FluidBlock, &Transform), Without<Off>>,
    mut blocks_now: Local<Vec<fine::Block>>,
) {
    if !world.contains_resource::<FluidWorld>() {
        if present.iter(world).next().is_none() {
            return;
        }
        // A field spawned in play.
        let errors = build(world);
        log_errors(world, errors);
    }
    let Some(mut fw) = world.remove_resource::<FluidWorld>() else {
        return;
    };
    let tick = world.get_resource::<SimClock>().map_or(0, |c| c.tick);
    let jobs = world.get_resource::<Jobs>().cloned().unwrap_or_default();
    let sources = flows::<FluidSource>(world, |s| (s.field, s.kind.clone(), s.rate, s.radius));
    let sinks = flows::<FluidSink>(world, |s| (s.field, s.kind.clone(), s.rate, s.radius));
    let mut ledger = world.remove_resource::<FluidLedger>().unwrap_or_default();
    let mut met: Vec<(u64, Meeting)> = Vec::new();
    let tick_dt = world.get_resource::<FixedStep>().map_or(1.0 / 60.0, |f| f.dt);
    // Foci by scene id: tiles open in the same order on every machine.
    let mut foci: Vec<Focus> = focus_q
        .iter(world)
        .map(|(id, f, t, keep)| {
            (
                id.0,
                f.field,
                [t.translation.x, t.translation.y, t.translation.z],
                f.radius,
                keep.map(|k| k.m),
            )
        })
        .collect();
    foci.sort_unstable_by_key(|f| f.0);
    // Ground that changed since last tick (a dug hole, a raised bank): read again first.
    let mut changed: Vec<engine_core::ground::GroundRect> = Vec::new();
    if let Some(a) = world.get_resource::<engine_core::ground::GroundAccess>()
        && fw.fields.values().any(|rt| rt.detail.is_some())
    {
        // Numbered changes, so a dig made after this step in the same tick is read at the
        // next one; ground without numbers gives what changed since the last tick ended.
        match engine_core::ground::GroundChanges::since(world, fw.ground_seen, &mut changed) {
            Some(next) => fw.ground_seen = Some(next),
            None => (a.changed)(world, &mut changed),
        }
    }
    let seam_changed = changed.len();
    // Blocks that appeared, moved or went: the ground under where they were and are.
    read_blocks(world, block_q, &mut blocks_now);
    if *blocks_now != fw.blocks {
        for b in fw.blocks.iter().filter(|b| !blocks_now.contains(b)) {
            changed.push(block_rect(b));
        }
        for b in blocks_now.iter().filter(|b| !fw.blocks.contains(b)) {
            changed.push(block_rect(b));
        }
        std::mem::swap(&mut fw.blocks, &mut *blocks_now);
    }
    let FluidWorld { fields, blocks, .. } = &mut fw;
    for (&id, rt) in fields.iter_mut() {
        rt.stepped = 0;
        rt.fine_stepped = 0;
        let seam = rt.detail.and(seam_of(world));
        // Seam rectangles matter only to seam fields; block rectangles to every field.
        let mine = match (rt.detail, seam) {
            (Some(_), Some(_)) => &changed[..],
            (Some(_), None) => &[][..],
            (None, _) => &changed[seam_changed..],
        };
        if !mine.is_empty() && rt.detail.is_none() && rt.base.is_empty() {
            // The ground as made, before any block: a copy kept so a block that moves
            // away gives it back (cells under tiles hold shadows, so the tiles' copy).
            rt.base = rt
                .fine
                .as_ref()
                .map_or(&rt.grid.ground, |f| &f.coarse_ground)
                .clone();
        }
        for (i, r) in mine.iter().enumerate() {
            // The ground's own changes come first; blocks say exactly where they stand.
            let r = match rt.detail.is_some() && i < seam_changed {
                true => r.for_cells(i64::from(rt.grid.cell_mm)),
                false => *r,
            };
            if let Some(cells) = rt.cells_of_rect(&r) {
                reground(rt, seam, blocks, cells);
            }
        }
        // Ground read again above is kept (its chunks stay awake), and steps once the field
        // steps again.
        if world.get::<Off>(rt.entity).is_some() || world.get::<FluidRest>(rt.entity).is_some() {
            continue;
        }
        // Fine tiles step every tick; the coarse grid every `every` ticks.
        if let Some(f) = rt.fine.as_mut() {
            let here: Vec<([f32; 3], f32, Option<f32>)> = foci
                .iter()
                .filter(|x| x.1 == id)
                .map(|x| (x.2, x.3, x.4))
                .collect();
            f.set_calm(world.get::<FluidSettle>(rt.entity), tick_dt);
            f.place(&here, &mut rt.grid, &rt.consts, tick_dt, seam);
        }
        // The tiles take this tick's wind over their coarse cells (read afresh every tick, so
        // nothing about it has to be saved).
        let (no_wind, rest) = wind_mode(world, rt.entity);
        let windy = !no_wind && rt.fine.is_some() && rt.read_tile_wind(world);
        if let Some(f) = rt.fine.as_mut() {
            f.set_wind(if windy { &rt.air_wind } else { &[] }, rest);
            rt.fine_stepped = f.step(&jobs);
            f.sync_all(&mut rt.grid, &rt.consts);
        }
        // In bands (decision 0863) band `phase` steps this tick; else all of it once in
        // `every` ticks. Sources and sinks keep their tick either way.
        let phase = (tick % u64::from(rt.every)) as usize;
        if phase != 0 && !rt.bands {
            continue;
        }
        for s in sources.iter().filter(|s| s.field == id && phase == 0) {
            let at = rt.plane(s.at3);
            let vol = libm::round(f64::from(s.rate.max(0.0)) * f64::from(rt.dt) * 1e6) as u64;
            if let Some(g) = rt.gas(&s.kind) {
                let cells = rt.cells_in(Region::Circle {
                    x: at[0],
                    z: at[1],
                    r: s.radius,
                });
                if let Some(a) = rt.air.as_mut() {
                    ledger.entry(id, &s.kind).added += a.add(g, &cells, vol);
                }
                continue;
            }
            let Some(kind) = rt.types.id(&s.kind) else {
                continue;
            };
            let cells = rt.places_in(Region::Circle {
                x: at[0],
                z: at[1],
                r: s.radius,
            });
            let put = rt.spread(&cells, kind, vol);
            ledger.entry(id, &s.kind).added += put;
        }
        for s in sinks.iter().filter(|s| s.field == id && phase == 0) {
            let at = rt.plane(s.at3);
            if rt.air.is_some() {
                let vol =
                    (s.rate > 0.0).then(|| libm::round(f64::from(s.rate) * f64::from(rt.dt) * 1e6) as u64);
                let cells = rt.cells_in(Region::Circle {
                    x: at[0],
                    z: at[1],
                    r: s.radius,
                });
                let names: Vec<(usize, String)> = match rt.gas(&s.kind) {
                    Some(g) => vec![(g, s.kind.clone())],
                    None if s.kind.is_empty() => rt.gas_names(),
                    None => Vec::new(),
                };
                if let Some(a) = rt.air.as_mut() {
                    for (g, name) in names {
                        ledger.entry(id, &name).removed += a.take(g, &cells, vol);
                    }
                }
                if rt.gas(&s.kind).is_some() {
                    continue;
                }
            }
            let kind = if s.kind.is_empty() {
                None
            } else {
                match rt.types.id(&s.kind) {
                    Some(k) => Some(k),
                    None => continue,
                }
            };
            let vol = (s.rate > 0.0).then(|| libm::round(f64::from(s.rate) * f64::from(rt.dt) * 1e6) as u64);
            let cells = rt.places_in(Region::Circle {
                x: at[0],
                z: at[1],
                r: s.radius,
            });
            for (k, got) in rt.drain(&cells, kind, vol) {
                let name = rt.types.name(k).to_string();
                ledger.entry(id, &name).removed += got;
            }
        }
        rt.grid.band = rt.bands.then(|| rt.grid.band_cells(rt.every as usize, phase));
        // In bands only the stepping band's rows read the wind (each at this tick, as a whole
        // read would give them), and only its chunks wake: reading and waking the whole field
        // every tick cost as much as the step. Gases step on phase 0 over the whole field, so
        // a field with gases reads it all then.
        let nx = rt.grid.nx.max(1);
        let rows = match rt.grid.band {
            Some(_) if phase == 0 && rt.air.is_some() => [0, rt.grid.nz],
            Some([a, b]) => [a / nx, b / nx],
            None => [0, rt.grid.nz],
        };
        rt.grid.settle = world
            .get::<FluidSettle>(rt.entity)
            .map_or_else(grid::Settle::default, |s| {
                let slack = rt.fine.as_ref().map_or(0, |f| f.slack_um());
                grid::Settle::new(s.level_mm, s.speed_mm_s, rt.grid.cell_mm, rt.dt, slack)
            });
        let windy = !no_wind && rt.read_wind(world, rows, &jobs);
        if rt.settle.is_some() {
            rt.settle_wind(world, no_wind, windy, rows, rest, tick, &jobs);
        } else {
            rt.set_water_wind(windy, rows, rest);
        }
        let report = match rt.fine.as_mut() {
            Some(f) => {
                // The seams of the coarse step go into the tiles' edge cells; what is dissolved
                // in what crossed follows by difference.
                match rt.grid.step_a(&rt.consts, &jobs) {
                    Some(p) => {
                        let flows = f.seam_flows(&rt.grid);
                        let report = rt.grid.step_b(p, &rt.consts, &jobs);
                        refuse(&rt.types, id, f.apply_seams(&flows), &mut ledger);
                        refuse(&rt.types, id, f.reconcile(&rt.grid), &mut ledger);
                        f.sync_all(&mut rt.grid, &rt.consts);
                        report
                    }
                    None => grid::StepReport::default(),
                }
            }
            None => rt.grid.step(&rt.consts, &jobs),
        };
        rt.grid.band = None;
        rt.stepped = report.chunks;
        for (k, got) in report.left {
            let name = rt.types.name(k).to_string();
            ledger.entry(id, &name).removed += got;
        }
        if phase == 0 {
            rt.step_air(id, &mut ledger, &jobs);
        }
        // No chunk stepped: nothing changed, so no meeting began (still fields stay free).
        if !rt.meets.is_empty() && report.chunks > 0 {
            let now = rt.grid.meets(&rt.meets, &rt.consts, usize::MAX);
            let begun: Vec<(usize, usize)> = now
                .iter()
                .filter(|m| rt.met.binary_search(m).is_err())
                .take(MAX_MEETS)
                .copied()
                .collect();
            met.extend(rt.describe(&begun).into_iter().map(|m| (id, m)));
            rt.met = now;
        }
    }
    world.insert_resource(ledger);
    world.insert_resource(fw);
    if !met.is_empty()
        && let Some(mut log) = world.get_resource_mut::<engine_core::EventLog>()
    {
        for (id, m) in met {
            log.push(
                tick,
                "fluid_meet",
                Some(id),
                None,
                serde_json::json!({ "name": m.event, "a": m.a, "b": m.b, "cell": m.cell, "at": m.at }),
            );
        }
    }
}

/// Fluid a fine tile had no room for (every fine cell under its coarse cell holds other
/// types in every layer): it is refused at the seam and counted as removed, so the ledger
/// still balances.
fn refuse(types: &Types, id: u64, refused: Vec<fine::Refused>, ledger: &mut FluidLedger) {
    for r in refused {
        ledger.entry(id, types.name(r.kind)).removed += r.vol;
    }
}

/// Two types of a meeting rule in one cell.
#[derive(Debug, Clone, PartialEq)]
pub struct Meeting {
    /// The rule's event name.
    pub event: String,
    pub a: String,
    pub b: String,
    /// Column and row.
    pub cell: [usize; 2],
    /// World X and Z of the cell's centre.
    pub at: [f32; 2],
}

impl FieldRt {
    /// `(cell, rule)` pairs as meetings.
    fn describe(&self, list: &[(usize, usize)]) -> Vec<Meeting> {
        let g = &self.grid;
        let l = g.cell_mm as f32 / 1000.0;
        list.iter()
            .map(|&(cell, ri)| {
                let (a, b, event) = &self.meets[ri];
                let (x, z) = (cell % g.nx, cell / g.nx);
                Meeting {
                    event: event.clone(),
                    a: self.types.name(*a).to_string(),
                    b: self.types.name(*b).to_string(),
                    cell: [x, z],
                    at: [
                        self.origin[0] + (x as f32 + 0.5) * l,
                        self.origin[2] + (z as f32 + 0.5) * l,
                    ],
                }
            })
            .collect()
    }
}

/// Where the types of a field's meeting rules share a cell now (`None`: the field with the
/// lowest id), at most [`MAX_MEETS`], by cell order. The `fluid_meet` event reports each
/// such cell once, in the step its meeting begins.
pub fn meetings(world: &World, field: Option<u64>) -> Option<Vec<Meeting>> {
    let fw = world.get_resource::<FluidWorld>()?;
    let (_, rt) = pick(fw, field)?;
    Some(rt.describe(&rt.grid.meets(&rt.meets, &rt.consts, MAX_MEETS)))
}

fn log_errors(world: &mut World, errors: Vec<Diagnostic>) {
    if errors.is_empty() {
        return;
    }
    let tick = world.get_resource::<SimClock>().map_or(0, |c| c.tick);
    if let Some(mut log) = world.get_resource_mut::<engine_core::EventLog>() {
        for d in errors {
            log.push(
                tick,
                "fluid_error",
                d.entity,
                None,
                serde_json::json!({ "code": d.code, "message": d.message }),
            );
        }
    }
}

fn pick(fw: &FluidWorld, field: Option<u64>) -> Option<(u64, &FieldRt)> {
    match field {
        Some(id) => fw.fields.get(&id).map(|r| (id, r)),
        None => fw.fields.iter().next().map(|(id, r)| (*id, r)),
    }
}

/// One layer at a point.
#[derive(Debug, Clone, PartialEq)]
pub struct LayerSample {
    pub kind: String,
    /// Metres.
    pub depth: f32,
    /// Types dissolved in it, with their volume as a fraction of the layer's.
    pub dissolved: Vec<(String, f32)>,
}

/// Fluid at a point.
#[derive(Debug, Clone, PartialEq)]
pub struct Sample {
    pub field: u64,
    /// World heights in metres.
    pub ground: f32,
    pub surface: f32,
    /// Total depth in metres.
    pub depth: f32,
    /// Layers, lowest first.
    pub layers: Vec<LayerSample>,
    /// Velocity of the top layer in m/s along X and Z.
    pub flow: [f32; 2],
    /// Gases over the point (PHY-12): cubic metres in the column per square metre.
    pub gases: Vec<(String, f32)>,
}

/// Fluid at world (`x`, `z`) in a field (`None`: the field with the lowest id).
pub fn sample(world: &World, field: Option<u64>, x: f32, z: f32) -> Option<Sample> {
    let fw = world.get_resource::<FluidWorld>()?;
    let (id, rt) = pick(fw, field)?;
    // The finest grid there: a fine tile steps every tick, the coarse grid every `every`.
    let (g, cell, dt) = match rt.fine.as_ref().and_then(|f| f.cell_at(x, z)) {
        Some((g, c)) => (g, c, rt.dt / rt.every as f32),
        None => (&rt.grid, rt.cell_at(x, z)?, rt.dt),
    };
    let um = |v: i64| v as f32 / 1e6;
    let mut layers = Vec::new();
    let mut flow = [0.0f32; 2];
    let l = g.cell_mm as f32 / 1000.0;
    for (si, s) in g.cell_slots(cell).iter().enumerate() {
        if s.kind == EMPTY {
            continue;
        }
        let d = um(g.depth_um(s.vol));
        let ds = g.dis[cell * g.layers + si];
        let dissolved = rt.consts[s.kind as usize]
            .solutes
            .iter()
            .zip(ds)
            .filter(|(k, v)| **k != EMPTY && *v > 0)
            .map(|(k, v)| {
                (
                    rt.types.name(*k).to_string(),
                    (v as f64 / s.vol.max(1) as f64) as f32,
                )
            })
            .collect();
        layers.push(LayerSample {
            kind: rt.types.name(s.kind).to_string(),
            depth: d,
            dissolved,
        });
        // Net flow through the cell, in m3/s over the layer's cross-section.
        let o = g.out[cell * g.layers + si];
        let q = |a: u64, b: u64| (a as f64 - b as f64) / f64::from(1u32 << OUT_SHIFT) * 1e-6 / f64::from(dt);
        if d > 0.0 {
            let area = f64::from(d * l);
            flow = [(q(o[0], o[1]) / area) as f32, (q(o[2], o[3]) / area) as f32];
        }
    }
    // Gases are on the coarse grid only.
    let mut gases = Vec::new();
    if let (Some(a), Some(c)) = (rt.air.as_ref(), rt.cell_at(x, z)) {
        let area = (f64::from(rt.grid.cell_mm) / 1000.0).powi(2);
        for (gi, name) in rt.gas_names() {
            gases.push((name, (a.amt[gi][c] as f64 / 1e6 / area) as f32));
        }
    }
    Some(Sample {
        field: id,
        ground: rt.origin[1] + um(g.ground[cell]),
        surface: rt.origin[1] + um(g.surface_um(cell)),
        depth: layers.iter().map(|l| l.depth).sum(),
        layers,
        flow,
        gases,
    })
}

/// Total depth in metres at each of `points` (`[x, z]`) in a field (`None`: the field with
/// the lowest id): `out[i]` has the same bits as [`sample`]'s `depth` at `points[i]`, `None`
/// outside the field. The field is looked up once and nothing is allocated, where `sample`
/// makes the layers, their names, the flow and the gases of every point (decision 0899).
/// Fills as many as both slices hold; returns how many points lie in the field.
pub fn depths(world: &World, field: Option<u64>, points: &[[f32; 2]], out: &mut [Option<f32>]) -> usize {
    // Summed layer by layer in metres, as `sample` does, so the bits agree.
    at_points(world, field, points, out, |_, g, cell| {
        g.cell_slots(cell)
            .iter()
            .filter(|s| s.kind != EMPTY)
            .map(|s| g.depth_um(s.vol) as f32 / 1e6)
            .sum()
    })
}

/// Height of the surface (world y, the bed's where it is dry) at each of `points`, with the bits of
/// [`sample`]'s `surface`; otherwise as [`depths`] (decision 0951).
pub fn surfaces(world: &World, field: Option<u64>, points: &[[f32; 2]], out: &mut [Option<f32>]) -> usize {
    at_points(world, field, points, out, |rt, g, cell| {
        rt.origin[1] + g.surface_um(cell) as f32 / 1e6
    })
}

/// `read` of the finest cell under each of `points`; `None` outside the field.
fn at_points(
    world: &World,
    field: Option<u64>,
    points: &[[f32; 2]],
    out: &mut [Option<f32>],
    read: impl Fn(&FieldRt, &Grid, usize) -> f32,
) -> usize {
    let rt = world
        .get_resource::<FluidWorld>()
        .and_then(|fw| pick(fw, field))
        .map(|(_, rt)| rt);
    let mut inside = 0;
    for (&[x, z], o) in points.iter().zip(out) {
        // The finest grid there, as `sample` chooses it.
        *o = rt.and_then(|rt| {
            let (g, cell) = match rt.fine.as_ref().and_then(|f| f.cell_at(x, z)) {
                Some(at) => at,
                None => (&rt.grid, rt.cell_at(x, z)?),
            };
            Some(read(rt, g, cell))
        });
        inside += usize::from(o.is_some());
    }
    inside
}

/// Cubic centimetres per type in a region of a field (`kind` `None`: every type that is
/// there), by type name in file order.
pub fn volume(
    world: &World,
    field: Option<u64>,
    region: Region,
    kind: Option<&str>,
) -> Option<Vec<(String, u64)>> {
    let fw = world.get_resource::<FluidWorld>()?;
    let (_, rt) = pick(fw, field)?;
    // Gases: the named one alone, or after the liquids when no type is named.
    let mut gas_sums: Vec<(String, u64)> = Vec::new();
    if let Some(a) = rt.air.as_ref() {
        let cells = rt.cells_in(region);
        for (g, name) in rt.gas_names() {
            if kind.is_none_or(|k| k == name) {
                let v: u64 = cells.iter().map(|c| a.amt[g][*c]).sum();
                if v > 0 || kind.is_some() {
                    gas_sums.push((name, v));
                }
            }
        }
        if kind.is_some() && !gas_sums.is_empty() {
            return Some(gas_sums);
        }
    }
    let want = match kind {
        Some(k) => Some(rt.types.id(k)?),
        None => None,
    };
    let mut sums = vec![0u64; rt.types.list.len()];
    for at in rt.places_in(region) {
        let (g, c) = (rt.grid_at(at), at.cell);
        for (i, s) in g.cell_slots(c).iter().enumerate() {
            if s.kind == EMPTY {
                continue;
            }
            sums[s.kind as usize] += s.vol;
            // Dissolved types count with their own type.
            let places = rt.consts[s.kind as usize].solutes;
            for (p, k) in places.iter().enumerate() {
                if *k != EMPTY {
                    sums[*k as usize] += g.dis[c * g.layers + i][p];
                }
            }
        }
    }
    Some(
        sums.into_iter()
            .enumerate()
            .filter(|(i, v)| want.map_or(*v > 0, |w| w as usize == *i))
            .map(|(i, v)| (rt.types.name(i as u8).to_string(), v))
            .chain(gas_sums)
            .collect(),
    )
}

/// Runs `f` on a field's working state, then writes the state and the ledger back.
fn edit<T>(
    world: &mut World,
    field: Option<u64>,
    f: impl FnOnce(u64, &mut FieldRt, &mut FluidLedger) -> std::result::Result<T, String>,
) -> std::result::Result<T, String> {
    let mut fw = world
        .remove_resource::<FluidWorld>()
        .ok_or("the scene has no fluid field")?;
    let mut ledger = world.remove_resource::<FluidLedger>().unwrap_or_default();
    let id = match field {
        Some(id) => Some(id).filter(|i| fw.fields.contains_key(i)),
        None => fw.fields.keys().next().copied(),
    };
    let out = match id.and_then(|i| fw.fields.get_mut(&i).map(|r| (i, r))) {
        Some((i, rt)) => f(i, rt, &mut ledger),
        None => Err(match field {
            Some(i) => format!("entity {i} has no working fluid field"),
            None => "the scene has no fluid field".to_string(),
        }),
    };
    world.insert_resource(ledger);
    // The state strings are written when the world is next read as a scene (`flush`).
    world.insert_resource(fw);
    out
}

/// Adds `cm3` of type `kind` spread evenly over a region; returns what fitted.
pub fn add(
    world: &mut World,
    field: Option<u64>,
    kind: &str,
    region: Region,
    cm3: u64,
) -> std::result::Result<u64, String> {
    edit(world, field, |id, rt, ledger| {
        if let Some(g) = rt.gas(kind) {
            let cells = rt.cells_in(region);
            if cells.is_empty() {
                return Err("the area holds no cell of the field".into());
            }
            let put = rt.air.as_mut().map_or(0, |a| a.add(g, &cells, cm3));
            ledger.entry(id, kind).added += put;
            return Ok(put);
        }
        let k = rt.types.id(kind).ok_or_else(|| unknown(kind, &rt.types))?;
        let cells = rt.places_in(region);
        if cells.is_empty() {
            return Err("the area holds no cell of the field".into());
        }
        let put = rt.spread(&cells, k, cm3);
        ledger.entry(id, kind).added += put;
        Ok(put)
    })
}

/// Takes up to `cm3` (`None`: all) of `kind` (`None`: every type) from a region, in
/// proportion to what each cell holds; returns what was taken per type.
pub fn remove(
    world: &mut World,
    field: Option<u64>,
    kind: Option<&str>,
    region: Region,
    cm3: Option<u64>,
) -> std::result::Result<Vec<(String, u64)>, String> {
    edit(world, field, |id, rt, ledger| {
        let mut out = Vec::new();
        // Gases: the named one, or every one when no type is named.
        let gases: Vec<(usize, String)> = match kind {
            Some(n) => rt.gas(n).map(|g| (g, n.to_string())).into_iter().collect(),
            None => rt.gas_names(),
        };
        if !gases.is_empty() {
            let cells = rt.cells_in(region);
            if let Some(a) = rt.air.as_mut() {
                for (g, name) in gases {
                    let got = a.take(g, &cells, cm3);
                    ledger.entry(id, &name).removed += got;
                    out.push((name, got));
                }
            }
            if kind.is_some() {
                return Ok(out);
            }
        }
        let k = match kind {
            Some(n) => Some(rt.types.id(n).ok_or_else(|| unknown(n, &rt.types))?),
            None => None,
        };
        let cells = rt.places_in(region);
        for (t, got) in rt.drain(&cells, k, cm3) {
            let name = rt.types.name(t).to_string();
            ledger.entry(id, &name).removed += got;
            out.push((name, got));
        }
        Ok(out)
    })
}

/// Raises every cell of a region whose surface is below world height `level` to it with
/// type `kind`; returns the cubic centimetres added.
pub fn fill_level(
    world: &mut World,
    field: Option<u64>,
    kind: &str,
    region: Region,
    level: f32,
) -> std::result::Result<u64, String> {
    edit(world, field, |id, rt, ledger| {
        let k = rt.types.id(kind).ok_or_else(|| unknown(kind, &rt.types))?;
        let target = libm::round(f64::from(level - rt.origin[1]) * 1e6) as i64;
        let mut put = 0;
        let consts = std::mem::take(&mut rt.consts);
        for at in rt.places_in(region) {
            let g = rt.grid_at_mut(at);
            let v = g.vol_to_reach(at.cell, target);
            if v > 0 {
                put += g.add(at.cell, k, v, &consts);
            }
        }
        rt.consts = consts;
        rt.sync_fine();
        ledger.entry(id, kind).added += put;
        Ok(put)
    })
}

fn unknown(kind: &str, t: &Types) -> String {
    let names: Vec<&str> = t.list.iter().chain(&t.gases).map(|x| x.name.as_str()).collect();
    format!("no fluid type `{kind}` (the field has {})", names.join(", "))
}

/// Totals of one type of a field.
#[derive(Debug, Clone, PartialEq)]
pub struct TypeTotal {
    pub kind: String,
    /// Cubic centimetres now in the field, ever added and ever removed.
    pub stored: u64,
    pub added: u64,
    pub removed: u64,
}

/// A field at a glance.
#[derive(Debug, Clone, PartialEq)]
pub struct Summary {
    pub field: u64,
    pub cells: [usize; 2],
    pub cell_m: f32,
    pub layers: usize,
    pub every: u32,
    /// Cells holding fluid.
    pub wet: usize,
    /// Chunks of 32 x 32 cells: all, awake for the next step, gone through by the last one.
    pub chunks: usize,
    pub awake: usize,
    pub stepped: usize,
    pub types: Vec<TypeTotal>,
    /// For every type, stored equals added minus removed.
    pub conserved: bool,
    /// Open fine tiles (column, row), and fine cells stepped last tick (PHY-9).
    pub tiles: Vec<[u32; 2]>,
    pub fine_stepped: usize,
}

/// A field's size, activity and per-type totals (`None`: the field with the lowest id).
pub fn summary(world: &World, field: Option<u64>) -> Option<Summary> {
    let fw = world.get_resource::<FluidWorld>()?;
    let ledger = world.get_resource::<FluidLedger>();
    let (id, rt) = pick(fw, field)?;
    let g = &rt.grid;
    let types: Vec<TypeTotal> = rt
        .totals()
        .into_iter()
        .map(|(name, stored)| {
            let (added, removed) = ledger.map_or((0, 0), |l| l.get(id, &name));
            TypeTotal {
                stored,
                kind: name,
                added,
                removed,
            }
        })
        .collect();
    Some(Summary {
        field: id,
        cells: [g.nx, g.nz],
        cell_m: g.cell_mm as f32 / 1000.0,
        layers: g.layers,
        every: rt.every,
        wet: (0..g.cells())
            .filter(|c| g.cell_slots(*c).iter().any(|s| s.kind != EMPTY))
            .count(),
        chunks: g.awake.len(),
        awake: g.awake.iter().filter(|a| **a).count(),
        stepped: rt.stepped,
        conserved: types
            .iter()
            .all(|t| u128::from(t.stored) + u128::from(t.removed) == u128::from(t.added)),
        types,
        tiles: rt
            .fine
            .as_ref()
            .map(|f| f.tiles.keys().map(|k| [k.0, k.1]).collect())
            .unwrap_or_default(),
        fine_stepped: rt.fine_stepped,
    })
}

/// Scene ids of the fields that are working, lowest first.
pub fn fields(world: &World) -> Vec<u64> {
    world
        .get_resource::<FluidWorld>()
        .map(|fw| fw.fields.keys().copied().collect())
        .unwrap_or_default()
}

/// Strip metres where face `face` of a round world's field begins (decision 0607): add it
/// to X of a point given on the face. An error on a flat field or past the sixth face.
pub fn face_offset(world: &World, field: Option<u64>, face: u32) -> std::result::Result<f32, String> {
    let fw = world
        .get_resource::<FluidWorld>()
        .ok_or_else(|| "the world has no fluid field".to_string())?;
    let (_, rt) = pick(fw, field).ok_or_else(|| "no such field".to_string())?;
    let r = rt
        .round
        .ok_or_else(|| "the field is not on a round world: leave out `face`".to_string())?;
    if face as usize >= engine_core::round::FACES {
        return Err(format!("face {face}: a round world has faces 0 to 5"));
    }
    Ok((f64::from(face) * r.sphere.side) as f32)
}

impl Region {
    /// The region moved `dx` metres along X (a face's points onto the strip).
    pub fn shifted(self, dx: f32) -> Region {
        match self {
            Region::All => Region::All,
            Region::Circle { x, z, r } => Region::Circle { x: x + dx, z, r },
            Region::Rect { x0, z0, x1, z1 } => Region::Rect {
                x0: x0 + dx,
                z0,
                x1: x1 + dx,
                z1,
            },
        }
    }
}

/// Tests and budgets: step every chunk of every field, asleep or not.
pub fn set_always_awake(world: &mut World, on: bool) {
    if let Some(mut fw) = world.get_resource_mut::<FluidWorld>() {
        for rt in fw.fields.values_mut() {
            rt.grid.always_awake = on;
        }
    }
}

fn m3_to_cm3(m3: f64) -> u64 {
    libm::round(m3.max(0.0) * 1e6) as u64
}

fn area(a: [f32; 3]) -> Region {
    Region::Circle {
        x: a[0],
        z: a[1],
        r: a[2],
    }
}

impl FieldRt {
    /// Calls `f(cell of g, place)` for every place of the field whose centre is inside `g`, at
    /// the finest scale: coarse cells in order, then fine cells by tile. Flat fields only: a
    /// round world's strip is not a plane (its counted weather is a later part of WLD-23).
    fn each_in_grid(
        &self,
        g: &engine_core::module::BulkGrid,
        mut f: impl FnMut(usize, At),
    ) -> std::result::Result<(), String> {
        match (&self.round, g.faces) {
            (Some(_), 0) => {
                return Err("a round world's field trades by a face grid (`faces` above 0)".into());
            }
            (None, f) if f > 0 => return Err("a face grid trades only with a round world's field".into()),
            _ => {}
        }
        let (nx, nz) = (g.n[0] as usize, g.n[1] as usize);
        let wn = g.faces as usize;
        if wn > 0 && (nx != 6 * wn || nz != wn) {
            return Err(format!("a face grid of {wn} cells a side is {} by {wn}", 6 * wn));
        }
        let c = f64::from(g.cell_m.max(1));
        let (ox, oz) = (g.origin[0] as f64, g.origin[1] as f64);
        // On a round world a place belongs by its share of its face: strip metres of this
        // field's own face length (which may differ from the weather's by up to 2 %).
        let side = self.round.map_or(1.0, |r| r.sphere.side);
        let index = |x: f32, z: f32| -> Option<usize> {
            if wn > 0 {
                let x = f64::from(x);
                let face = ((x / side).floor().max(0.0) as usize).min(5);
                let share = |m: f64| ((m / side * wn as f64).floor().max(0.0) as usize).min(wn - 1);
                let (i, j) = (share(x - face as f64 * side), share(f64::from(z)));
                return Some(j * nx + face * wn + i);
            }
            let fx = (f64::from(x) - ox) / c;
            let fz = (f64::from(z) - oz) / c;
            (fx >= 0.0 && fz >= 0.0 && fx < nx as f64 && fz < nz as f64)
                .then(|| fz as usize * nx + fx as usize)
        };
        let grid = &self.grid;
        let l = grid.cell_mm as f32 / 1000.0;
        for cz in 0..grid.nz {
            let z = self.origin[2] + (cz as f32 + 0.5) * l;
            for cx in 0..grid.nx {
                let cell = cz * grid.nx + cx;
                if !grid.owned.is_empty() && grid.owned[cell] {
                    continue;
                }
                let x = self.origin[0] + (cx as f32 + 0.5) * l;
                if let Some(i) = index(x, z) {
                    f(i, At { tile: None, cell });
                }
            }
        }
        if let Some(fine) = self.fine.as_ref() {
            fine.each_cell(|key, cell, x, z| {
                if let Some(i) = index(x, z) {
                    f(
                        i,
                        At {
                            tile: Some(key),
                            cell,
                        },
                    );
                }
            });
        }
        Ok(())
    }

    /// The places of [`Self::each_in_grid`] grouped by cell of `g` in one flat list (a counting
    /// sort): cell `i`'s places are `places[start[i]..start[i + 1]]`, in visiting order, so
    /// every split is pinned.
    fn places_by_cell(&self, g: &engine_core::module::BulkGrid) -> std::result::Result<BulkPlaces, String> {
        let n = g.n[0] as usize * g.n[1] as usize;
        let mut owner: Vec<(usize, At)> = Vec::new();
        self.each_in_grid(g, |i, at| owner.push((i, at)))?;
        let mut start = vec![0usize; n + 1];
        for (i, _) in &owner {
            start[i + 1] += 1;
        }
        for i in 0..n {
            start[i + 1] += start[i];
        }
        let mut fill = start.clone(); // the write cursor of each cell; `start` stays the answer
        let mut places = vec![At { tile: None, cell: 0 }; owner.len()];
        for (i, at) in owner {
            places[fill[i]] = at;
            fill[i] += 1;
        }
        Ok(BulkPlaces {
            grid: *g,
            tiles: self.tile_keys(),
            places,
            start,
            split: Vec::new(),
        })
    }

    /// The open fine tiles, in key order.
    fn tile_keys(&self) -> Vec<(u32, u32)> {
        self.fine
            .as_ref()
            .map_or_else(Vec::new, |f| f.tiles.keys().copied().collect())
    }

    /// Whether kept places `b` (taken out of the field for a trade) still hold for `g`.
    fn bulk_for_kept(&self, b: &BulkPlaces, g: &engine_core::module::BulkGrid) -> bool {
        let same_tiles = match self.fine.as_ref() {
            Some(f) => b.tiles.len() == f.tiles.len() && b.tiles.iter().eq(f.tiles.keys()),
            None => b.tiles.is_empty(),
        };
        b.grid == *g && same_tiles
    }

    /// Area of a place in square centimetres.
    fn area_cm2(&self, at: At) -> u64 {
        let l = u64::from(self.grid.cell_mm) / 10;
        let coarse = l * l;
        match &self.fine {
            Some(f) if at.tile.is_some() => coarse / f.per_coarse().max(1),
            _ => coarse,
        }
    }
}

/// `FluidBulk::read` (WLD-23, decision 0802): per cell of `g` the wet area, the whole area
/// (cm2) and the volume of `kind`, at the finest scale there.
pub fn bulk_read(
    world: &mut World,
    field: Option<u64>,
    kind: &str,
    g: &engine_core::module::BulkGrid,
    cells: std::ops::Range<usize>,
    out: &mut Vec<[u64; 3]>,
) -> std::result::Result<(), String> {
    out.clear();
    let n = g.n[0] as usize * g.n[1] as usize;
    if cells.start > cells.end || cells.end > n {
        return Err(format!("cells {cells:?} are outside the grid's {n}"));
    }
    let name = if kind.is_empty() { "water" } else { kind };
    // A shared handle to the pool (an `Arc` inside), so the edit can borrow the world.
    let jobs = world
        .get_resource::<engine_jobs::Jobs>()
        .cloned()
        .unwrap_or_default();
    edit(world, field, |_, rt, _| {
        let k = rt.types.id(name).ok_or_else(|| unknown(name, &rt.types))?;
        // The places by cell, kept between calls (found again when the grid or the open
        // fine tiles change), so a slice reads only its own cells' places.
        let b = match rt.bulk.take() {
            Some(b) if rt.bulk_for_kept(&b, g) => b,
            _ => rt.places_by_cell(g)?,
        };
        let one = |at: At| {
            let a = rt.area_cm2(at);
            let v = rt.grid_at(at).amount(at.cell, k, &rt.consts);
            [if v > 0 { a } else { 0 }, a, v]
        };
        // Cells in parallel, each reading only its own places: the sums cannot change a bit.
        let len = cells.end - cells.start;
        let piece = len.div_ceil(4 * jobs.threads().max(1)).max(1);
        let parts = jobs.map_chunks_heavy(len, piece, |r| {
            r.map(|j| {
                let i = cells.start + j;
                b.places[b.start[i]..b.start[i + 1]]
                    .iter()
                    .fold([0u64; 3], |s, &at| {
                        let [w, a, v] = one(at);
                        [s[0] + w, s[1] + a, s[2] + v]
                    })
            })
            .collect::<Vec<[u64; 3]>>()
        });
        out.reserve(len);
        for p in parts {
            out.extend(p);
        }
        rt.bulk = Some(b);
        Ok(())
    })
}

/// `FluidBulk::trade` (WLD-23, decision 0802): per cell of `g`, takes then gives in one edit;
/// the ledger books what really moved.
pub fn bulk_trade(
    world: &mut World,
    field: Option<u64>,
    kind: &str,
    g: &engine_core::module::BulkGrid,
    take: &[u64],
    give: &[u64],
    out: &mut Vec<[u64; 2]>,
) -> std::result::Result<(), String> {
    out.clear();
    let n = g.n[0] as usize * g.n[1] as usize;
    if take.len() != n || give.len() != n {
        return Err("one take and one give per grid cell".into());
    }
    let name = if kind.is_empty() { "water" } else { kind };
    // A shared handle to the pool (an `Arc` inside), so the edit can borrow the world.
    let jobs = world
        .get_resource::<engine_jobs::Jobs>()
        .cloned()
        .unwrap_or_default();
    edit(world, field, |id, rt, ledger| {
        let k = rt.types.id(name).ok_or_else(|| unknown(name, &rt.types))?;
        let mut b = match rt.bulk.take() {
            Some(b) if rt.bulk_for_kept(&b, g) => b,
            _ => rt.places_by_cell(g)?,
        };
        let r = if g.calm {
            rt.trade_calm(&mut b, k, take, give, out, &jobs)
        } else {
            rt.trade_places(&b, k, take, give, out);
            Ok(())
        };
        // Tiles' shadows hold their sums again once, after every cell (not after each).
        rt.sync_fine();
        rt.bulk = Some(b);
        r?;
        let e = ledger.entry(id, name);
        e.removed += out.iter().map(|m| m[0]).sum::<u64>();
        e.added += out.iter().map(|m| m[1]).sum::<u64>();
        Ok(())
    })
}

impl FieldRt {
    /// The ordinary trade: per cell of the bulk grid, take in proportion to what its places
    /// hold, then give spread by area.
    fn trade_places(&mut self, b: &BulkPlaces, k: u8, take: &[u64], give: &[u64], out: &mut Vec<[u64; 2]>) {
        for i in 0..take.len() {
            let places = &b.places[b.start[i]..b.start[i + 1]];
            out.push(self.trade_cell(places, k, take[i], give[i]));
        }
    }

    fn trade_cell(&mut self, places: &[At], k: u8, take: u64, give: u64) -> [u64; 2] {
        let taken: u64 = if take > 0 {
            self.drain_unsynced(places, Some(k), Some(take))
                .iter()
                .map(|t| t.1)
                .sum()
        } else {
            0
        };
        let given = if give > 0 {
            self.spread_unsynced(places, k, give)
        } else {
            0
        };
        [taken, given]
    }

    /// The trade with calm bodies ([`calm`]): each cell's take is split by the water its
    /// places hold and its give by their area, between the calm bodies under it and the rest.
    /// Each body's shares are pooled and laid down evenly over the whole body first, without
    /// waking it; the rest trades as [`Self::trade_places`] does. Exact: what a body could
    /// not give back is taken off its cells' reported takes, in cell order.
    fn trade_calm(
        &mut self,
        b: &mut BulkPlaces,
        k: u8,
        take: &[u64],
        give: &[u64],
        out: &mut Vec<[u64; 2]>,
        jobs: &engine_jobs::Jobs,
    ) -> std::result::Result<(), String> {
        let (found, searched) = calm::Bodies::refresh(self.calm.take(), &mut self.grid, k, jobs);
        let n = take.len();
        split_pieces(b, &found, &searched, self.grid.awake.len(), jobs);
        let bodies = found.count();
        // Per body: rain pooled, evaporation pooled; per cell what goes to the rest.
        let mut pool = vec![[0u64; 2]; bodies];
        let mut rest = vec![[0u64; 2]; n];
        // (cell, body, take share), for giving back what a body could not supply.
        let mut shares: Vec<(usize, u32, u64)> = Vec::new();
        let mut parts: Vec<(u32, u64, u64)> = Vec::new();
        for i in 0..n {
            if take[i] == 0 && give[i] == 0 {
                continue;
            }
            // A cell wholly on one body (a sea's) gives and takes it all, with no shares.
            let body = b.split[i].body(&found);
            if body != calm::NONE {
                pool[body as usize][0] += take[i];
                pool[body as usize][1] += give[i];
                if take[i] > 0 {
                    shares.push((i, body, take[i]));
                }
                continue;
            }
            let here = &b.places[b.start[i]..b.start[i + 1]];
            parts.clear();
            let (mut area, mut water) = (0u64, 0u64);
            for &at in here {
                let a = self.area_cm2(at);
                let w = self.grid_at(at).amount(at.cell, k, &self.consts);
                area += a;
                water += w;
                let body = if at.tile.is_none() {
                    found.body_at(at.cell)
                } else {
                    calm::NONE
                };
                if body == calm::NONE {
                    continue;
                }
                match parts.iter_mut().find(|p| p.0 == body) {
                    Some(p) => {
                        p.1 += a;
                        p.2 += w;
                    }
                    None => parts.push((body, a, w)),
                }
            }
            let share = |v: u64, part: u64, whole: u64| {
                if whole == 0 {
                    0
                } else {
                    (u128::from(v) * u128::from(part) / u128::from(whole)) as u64
                }
            };
            let (mut t_left, mut g_left) = (take[i], give[i]);
            for &(body, a, w) in &parts {
                let (t, g) = (share(take[i], w, water), share(give[i], a, area));
                pool[body as usize][0] += t;
                pool[body as usize][1] += g;
                t_left -= t;
                g_left -= g;
                if t > 0 {
                    shares.push((i, body, t));
                }
            }
            rest[i] = [t_left, g_left];
        }
        // Bodies first, before the rest wakes anything: one even change each.
        let nets: Vec<[u64; 2]> = pool
            .iter()
            .map(|&[t, g]| if g > t { [0, g - t] } else { [t - g, 0] })
            .collect();
        let moved = calm::deposit(&mut self.grid, &found, &nets, &self.consts, jobs);
        let mut short = vec![0u64; bodies];
        let mut changed = vec![false; bodies];
        for body in 0..bodies {
            let ([t, g], [mt, mg]) = (nets[body], moved[body]);
            if g > mg {
                // Only a slot past u64::MAX cm3 refuses water.
                return Err(format!("calm body {body} could not hold {} cm3", g - mg));
            }
            short[body] = t - mt;
            changed[body] = t > 0 || g > 0;
        }
        calm::wake_shores(&mut self.grid, &found, &changed);
        // The rest, as an ordinary trade (it wakes what it touches).
        out.clear();
        for i in 0..n {
            let [t, g] = rest[i];
            if t == 0 && g == 0 {
                out.push([take[i] - t, give[i] - g]);
                continue;
            }
            let places: Vec<At> = b.places[b.start[i]..b.start[i + 1]]
                .iter()
                .copied()
                .filter(|at| at.tile.is_some() || found.body_at(at.cell) == calm::NONE)
                .collect();
            let [tt, gg] = self.trade_cell(&places, k, t, g);
            out.push([take[i] - t + tt, give[i] - g + gg]);
        }
        // What a body could not take (it ran dry), off its cells' takes in order.
        for (i, body, t) in shares {
            let s = &mut short[body as usize];
            let cut = (*s).min(t);
            *s -= cut;
            out[i][0] -= cut;
        }
        for (body, s) in short.iter().enumerate() {
            if *s > 0 {
                return Err(format!(
                    "calm body {body} owes {s} cm3 it has no cells to take from"
                ));
            }
        }
        self.calm = Some(found);
        Ok(())
    }
}

/// The calm pieces under one bulk cell, kept between trades: a piece keeps its number
/// until its chunk is searched again, so only cells over such chunks are worked out again.
/// At most [`CellPieces::MAX`] chunks and pieces; a cell over more is worked out each trade.
#[derive(Clone, Copy, Debug)]
struct CellPieces {
    chunks: [u32; CellPieces::MAX],
    pieces: [(u32, u16); CellPieces::MAX],
    /// Chunks listed (`MAX + 1`: too many, work out each trade).
    nc: u8,
    np: u8,
    /// A place in no calm piece or in a fine tile, or too many pieces: not wholly calm.
    open: bool,
}

impl CellPieces {
    const MAX: usize = 4;

    fn of(here: &[At], found: &calm::Bodies) -> Self {
        let mut c = CellPieces {
            chunks: [0; Self::MAX],
            pieces: [(0, 0); Self::MAX],
            nc: 0,
            np: 0,
            open: here.is_empty(),
        };
        for at in here {
            // A tile's place numbers a cell of the tile, not of the coarse grid.
            if at.tile.is_some() {
                c.open = true;
                continue;
            }
            let ch = found.chunk_at(at.cell);
            let nc = usize::from(c.nc);
            if nc <= Self::MAX && !c.chunks[..nc.min(Self::MAX)].contains(&ch) {
                if nc < Self::MAX {
                    c.chunks[nc] = ch;
                }
                c.nc += 1;
            }
            if c.open {
                continue;
            }
            match found.piece_at(at.cell) {
                None => c.open = true,
                Some(p) => {
                    let np = usize::from(c.np);
                    if !c.pieces[..np].contains(&p) {
                        if np == Self::MAX {
                            c.open = true;
                        } else {
                            c.pieces[np] = p;
                            c.np += 1;
                        }
                    }
                }
            }
        }
        c
    }

    /// Whether this must be worked out again after `again` (per chunk: searched again).
    fn stale(&self, again: &[bool]) -> bool {
        usize::from(self.nc) > Self::MAX
            || self.chunks[..usize::from(self.nc)]
                .iter()
                .any(|&ch| again.get(ch as usize).copied().unwrap_or(true))
    }

    /// The calm body every place lies in, or `calm::NONE`.
    fn body(&self, found: &calm::Bodies) -> u32 {
        if self.open || self.np == 0 {
            return calm::NONE;
        }
        let first = found.body_of_piece(self.pieces[0]);
        let same = self.pieces[1..usize::from(self.np)]
            .iter()
            .all(|&p| found.body_of_piece(p) == first);
        if same { first } else { calm::NONE }
    }
}

/// Brings `b.split` up to date with `found`: every cell after a whole search (in parallel
/// ranges joined in cell order), else the cells over the chunks searched again.
fn split_pieces(
    b: &mut BulkPlaces,
    found: &calm::Bodies,
    searched: &calm::Searched,
    chunks: usize,
    jobs: &engine_jobs::Jobs,
) {
    let n = b.start.len().saturating_sub(1);
    let (places, start) = (&b.places, &b.start);
    let one = |i: usize| CellPieces::of(&places[start[i]..start[i + 1]], found);
    match searched {
        calm::Searched::Chunks(list) if b.split.len() == n => {
            if list.is_empty() {
                return;
            }
            let mut again = vec![false; chunks];
            for &ch in list {
                again[ch] = true;
            }
            for (i, c) in b.split.iter_mut().enumerate() {
                if c.stale(&again) {
                    *c = one(i);
                }
            }
        }
        _ => {
            b.split = jobs
                .map_chunks_heavy(n, 256, |r| r.map(one).collect::<Vec<_>>())
                .concat();
        }
    }
}

fn kind_opt(kind: &str) -> Option<&str> {
    (!kind.is_empty()).then_some(kind)
}

fn access_sample(world: &World, x: f32, z: f32) -> Option<[f32; 2]> {
    sample(world, None, x, z).map(|s| [s.depth, s.surface])
}

fn access_depths(world: &World, points: &[[f32; 2]], out: &mut [Option<f32>]) -> usize {
    depths(world, None, points, out)
}

fn access_surfaces(world: &World, points: &[[f32; 2]], out: &mut [Option<f32>]) -> usize {
    surfaces(world, None, points, out)
}

fn access_flow(world: &World, x: f32, z: f32) -> Option<[f32; 2]> {
    sample(world, None, x, z).map(|s| s.flow)
}

fn access_ledger(world: &World, kind: &str) -> Option<[u64; 2]> {
    let (id, _) = pick(world.get_resource::<FluidWorld>()?, None)?;
    let ledger = world.get_resource::<FluidLedger>()?;
    let lines = &ledger.fields.iter().find(|f| f.field == id)?.types;
    Some(
        lines
            .iter()
            .filter(|t| kind.is_empty() || t.kind == kind)
            .fold([0, 0], |sum, t| [sum[0] + t.added, sum[1] + t.removed]),
    )
}

fn access_volume(world: &World, kind: &str, a: [f32; 3]) -> f64 {
    volume(world, None, area(a), kind_opt(kind))
        .map_or(0.0, |v| v.iter().map(|x| x.1 as f64).sum::<f64>() / 1e6)
}

fn access_add(world: &mut World, kind: &str, a: [f32; 3], m3: f64) -> std::result::Result<f64, String> {
    add(world, None, kind, area(a), m3_to_cm3(m3)).map(|v| v as f64 / 1e6)
}

fn access_remove(world: &mut World, kind: &str, a: [f32; 3], m3: f64) -> std::result::Result<f64, String> {
    let want = (m3 > 0.0).then(|| m3_to_cm3(m3));
    remove(world, None, kind_opt(kind), area(a), want)
        .map(|v| v.iter().map(|x| x.1 as f64).sum::<f64>() / 1e6)
}

fn access_add_cm3(world: &mut World, kind: &str, a: [f32; 3], cm3: u64) -> std::result::Result<u64, String> {
    add(world, None, kind, area(a), cm3)
}

fn access_remove_cm3(
    world: &mut World,
    kind: &str,
    a: [f32; 3],
    cm3: u64,
) -> std::result::Result<u64, String> {
    remove(world, None, kind_opt(kind), area(a), Some(cm3)).map(|v| v.iter().map(|x| x.1).sum())
}

/// Rebuilds the surface meshes of fields with `FluidSurface` whose cells changed (WLD-10,
/// decision 0439). Presentation only: it reads the fields and writes `GameMeshes`, never
/// the simulation. Meshes to store or drop are gathered first, then written in one go.
type LookQuery = (
    &'static SceneId,
    &'static draw::FluidSurface,
    Option<&'static draw::FluidSurfaceHold>,
    Option<&'static draw::FluidSurfaceEdge>,
);

fn surface_tick(world: &mut World, looks_q: &mut QueryState<LookQuery>) {
    let Some(mut fw) = world.remove_resource::<FluidWorld>() else {
        return;
    };
    let jobs = world.get_resource::<Jobs>().cloned().unwrap_or_default();
    let mut out: Vec<(String, Option<GameMesh>)> = Vec::new();
    let mut edge_used = false;
    for (&id, rt) in fw.fields.iter_mut() {
        let found = looks_q.iter(world).find(|(s, _, _, _)| s.0 == id);
        let look = found.map(|(_, l, _, _)| l);
        let hold = found.and_then(|(_, _, h, _)| h).map(|h| h.mm.max(0.0) / 1000.0);
        let edge = found.and_then(|(_, _, _, e)| e).copied();
        edge_used |= edge.is_some() && look.is_some();
        surface_field(id, rt, (look, edge), hold, &jobs, &mut out);
    }
    world.insert_resource(fw);
    // The fading shaders are stored only once a field fades: every stored shader is built.
    if edge_used {
        let mut shaders = world.get_resource_or_insert_with(GameShaders::default);
        if shaders.get(draw::SHADER_EDGE).is_none() {
            shaders.set(draw::SHADER_EDGE, &draw::edge_source(draw::SHADER_SOURCE));
            shaders.set(
                draw::SHADER_ROUND_EDGE,
                &draw::edge_source(draw::SHADER_ROUND_SOURCE),
            );
        }
    }
    if out.is_empty() {
        return;
    }
    let mut meshes = world.get_resource_or_insert_with(GameMeshes::default);
    for (name, mesh) in out {
        match mesh {
            // A built mesh always has a triangle and matching arrays, so `set` takes it;
            // a refusal would only leave the old mesh drawn.
            Some(m) => drop(meshes.set(&name, m)),
            None => drop(meshes.remove(&name)),
        }
    }
}

/// One field's part of [`surface_tick`].
fn surface_field(
    id: u64,
    rt: &mut FieldRt,
    (look, edge): (Option<&draw::FluidSurface>, Option<draw::FluidSurfaceEdge>),
    hold: Option<f32>,
    jobs: &Jobs,
    out: &mut Vec<(String, Option<GameMesh>)>,
) {
    // On a round world the meshes are bent onto the sphere (WLD-20, decision 0653).
    let round = rt.round.map(|r| r.sphere);
    let fd = &mut rt.draw;
    fd.built = 0;
    fd.vertices = 0;
    if fd.look.as_ref() != look || fd.edge != edge {
        // Turned on, off or changed: drop every mesh and start again.
        for (c, p) in fd.chunks.iter().enumerate() {
            if p.live {
                out.extend((0..draw::LEVELS).map(|l| (draw::chunk_name(id, c, l), None)));
            }
        }
        for (k, p) in &fd.tiles {
            if p.live {
                out.push((draw::tile_name(id, *k), None));
            }
        }
        *fd = draw::FieldDraw::default();
        let Some(l) = look else {
            return;
        };
        fd.look = Some(l.clone()); // the field keeps its own copy to compare next tick
        fd.edge = edge;
        fd.shader = Some(draw::shader_of(l, round.is_some(), edge, rt.types.glow()));
        fd.chunks = (0..rt.grid.redraw.len())
            .map(|_| draw::Piece::default())
            .collect();
        rt.grid.redraw.fill(true);
    }
    let Some(l) = fd.look.as_ref() else {
        return;
    };
    let min_um = i64::from(l.min_depth_mm) * 1000;
    fd.frame += 1;
    let frame = fd.frame;
    // A round chunk's frames (48 bytes a vertex) are kept only while it moves: a chunk that
    // stood a whole tick unchanged drops them, and makes them again once if it wakes.
    for p in &mut fd.chunks {
        if !p.bends.is_empty() && p.eased_at.is_none_or(|t| t + 1 < frame) {
            p.bends = Vec::new();
        }
    }
    let cell_m = rt.grid.cell_mm as f32 / 1000.0;
    // Chunks that changed, and those built with easing last tick, join the queue.
    for c in 0..rt.grid.redraw.len() {
        let p = &mut fd.chunks[c];
        if rt.grid.redraw[c] && !p.queued {
            p.queued = true;
            fd.queue.push_back(c);
        }
        rt.grid.redraw[c] = false;
    }
    let look_c = draw::Look {
        types: &rt.types,
        consts: &rt.consts,
        min_um,
        fade_m: l.fade_m,
        type_alpha: fd.edge.is_some_and(|e| e.depth_tint),
        glow: rt.types.glow(),
        dt: rt.dt,
    };
    // This tick's chunks, built on the job pool (each a pure function of the grid and its
    // last heights), then stored in queue order.
    let mut take: Vec<usize> = Vec::new();
    let most = (l.chunks_per_tick as usize).saturating_sub(fd.over).max(1);
    while take.len() < most {
        let Some(c) = fd.queue.pop_front() else {
            break;
        };
        // One pulled in by a neighbour since it was queued is done.
        if std::mem::take(&mut fd.chunks[c].queued) {
            take.push(c);
        }
    }
    let grid = &rt.grid;
    let pieces = &fd.chunks;
    let (mut again, mut drawn) = (Vec::new(), Vec::new());
    fd.over = 0;
    let built: Vec<(usize, draw::ChunkBuild)> = if let Some(sphere) = round {
        let made = jobs.map_chunks_heavy(take.len(), 1, |r| {
            let c = take[r.start];
            draw::round_chunk(grid, c, sphere, &look_c, &pieces[c], cell_m, hold)
        });
        take.into_iter().zip(made).collect()
    } else {
        let made = draw::flat_chunks(grid, &take, &look_c, pieces, cell_m, hold, jobs);
        fd.over = made.pulled;
        again = made.again;
        drawn = made.drawn;
        made.built
    };
    // The coarse water beside the tiles is drawn elsewhere than last tick, or no longer.
    let shore = built.iter().any(|(_, b)| !matches!(b, draw::ChunkBuild::Held));
    for (c, b) in built {
        let p = &mut fd.chunks[c];
        p.queued = false;
        let ((heights, eased, meshes, at, bends), key) = match b {
            draw::ChunkBuild::Built(b, key) => (b, key),
            // The mesh drawn last stays, settled: its heights and key stay what it shows.
            draw::ChunkBuild::Held => continue,
            draw::ChunkBuild::Dry => {
                if p.live {
                    out.extend((0..draw::LEVELS).map(|l| (draw::chunk_name(id, c, l), None)));
                }
                p.live = false;
                p.heights.clear();
                p.key.clear();
                p.bends = Vec::new();
                continue;
            }
        };
        for (level, m) in meshes.into_iter().enumerate() {
            fd.vertices += m.as_ref().map_or(0, |m| m.positions.len());
            fd.built += 1;
            out.push((draw::chunk_name(id, c, level), m));
        }
        p.live = true;
        p.eased_at = eased.then_some(fd.frame);
        p.heights = heights;
        p.key = key;
        p.at = at;
        // A round chunk's frames (48 bytes a vertex) are kept only while its levels move: a
        // still chunk drops them, so a world-wide sea holds frames for its moving water alone
        // and a chunk that wakes makes them again once.
        if !eased {
            p.bends = Vec::new();
        } else if !bends.is_empty() {
            p.bends = bends;
        }
    }
    if rt.fine.is_some() {
        for (c, d) in drawn {
            fd.chunks[c].drawn = d;
        }
    }
    for c in again {
        if !fd.chunks[c].queued {
            fd.chunks[c].queued = true;
            fd.queue.push_back(c);
        }
    }
    let Some(f) = rt.fine.as_mut() else {
        return;
    };
    let look_f = draw::Look {
        types: &rt.types,
        consts: &f.consts,
        min_um,
        fade_m: l.fade_m,
        type_alpha: fd.edge.is_some_and(|e| e.depth_tint),
        glow: rt.types.glow(),
        dt: rt.dt / rt.every.max(1) as f32,
    };
    let fine_m = f.cell_mm as f32 / 1000.0;
    // Tiles closed since last tick.
    let had = fd.tiles.len();
    fd.tiles.retain(|k, p| {
        let open = f.tiles.contains_key(k);
        if !open && p.live {
            out.push((draw::tile_name(id, *k), None));
        }
        open
    });
    let t = f.t;
    // Fine cells along a face side (round worlds: a face is whole tiles).
    let n_fine = (rt.grid.nz as u64 * u64::from(rt.grid.cell_mm) / u64::from(f.cell_mm.max(1))) as usize;
    let open: Vec<(u32, u32)> = f.tiles.keys().copied().collect();
    // The open tile `step` away, on the same face of a round world.
    let beside = |k: (u32, u32), (dx, dz): (i64, i64)| -> Option<(u32, u32)> {
        let n = (
            u32::try_from(i64::from(k.0) + dx).ok()?,
            u32::try_from(i64::from(k.1) + dz).ok()?,
        );
        let face = |x: u32| x as usize * t / n_fine.max(1);
        let same = round.is_none() || face(n.0) == face(k.0);
        (same && open.binary_search(&n).is_ok()).then_some(n)
    };
    const SIDES: [(i64, i64); 4] = [(0, -1), (0, 1), (-1, 0), (1, 0)];
    // Tiles to look at: those whose water changed, all of them when the coarse water beside
    // them may be drawn elsewhere, and below any tile that must meet a neighbour.
    let mut look_at: Vec<((u32, u32), bool)> = Vec::new();
    let moved = fd.tiles.len() != had || open.len() != had || shore && round.is_none();
    for (k, tile) in f.tiles.iter_mut() {
        let changed = tile.grid.redraw.iter().any(|r| *r);
        tile.grid.redraw.fill(false);
        fd.tiles.entry(*k).or_default();
        if changed || moved {
            look_at.push((*k, !changed));
        }
    }
    // The corners of the tiles built this tick; `None`: nothing of it is drawn.
    let mut fresh: BTreeMap<(u32, u32), Option<draw::Corners>> = BTreeMap::new();
    let mut n = 0;
    let first = look_at.len();
    while let Some(&(k, rim_only)) = look_at.get(n) {
        n += 1;
        let (Some(tile), Some(p)) = (f.tiles.get(&k), fd.tiles.get(&k)) else {
            continue;
        };
        if fresh.contains_key(&k) {
            continue;
        }
        let rim = if round.is_none() {
            draw::coarse_rim(
                &rt.grid,
                &fd.chunks,
                (k.0 as usize * f.k, k.1 as usize * f.k),
                f.k,
                f.ratio,
            )
        } else {
            Vec::new()
        };
        let sides = SIDES.map(|s| beside(k, s).is_some());
        let same_edge = sides == p.sides && draw::same_rim(&rim, &p.rim);
        if rim_only && same_edge {
            continue;
        }
        let patch = draw::Patch {
            g: &tile.grid,
            x0: 1,
            z0: 1,
            w: t,
            d: t,
            lim: [1, t + 1, 1, t + 1],
            next: draw::AROUND.map(|s| beside(k, s).and_then(|n| f.tiles.get(&n)).map(|t| &t.grid)),
        };
        let mut parted = [true; 4];
        let mut cs = draw::corners(&patch, &look_f);
        if let Some(cs) = cs.as_mut() {
            parted = cs.join(&rim);
            // A held tile also rebuilds when the coarse water beside it is drawn elsewhere or
            // a tile beside it opens or closes (its skirts), and when a neighbour needs it to (`n` past the first ones).
            if let Some(m) = hold
                && n <= first
                && draw::near(&p.heights, &cs.height, m)
                && same_edge
                && parted == p.parted
                && draw::same_look(cs, &p.key)
            {
                continue;
            }
            for step in draw::AROUND {
                if let Some(o) = beside(k, step)
                    && !fresh.contains_key(&o)
                    && let Some(old) = fd.tiles.get(&o).filter(|o| o.live)
                    && cs.parts_from(&old.heights, (t, t), step, hold.unwrap_or(0.0))
                {
                    look_at.push((o, false));
                }
            }
        }
        if let Some(p) = fd.tiles.get_mut(&k) {
            (p.rim, p.sides, p.parted) = (rim, sides, parted);
        }
        fresh.insert(k, cs);
    }
    // What is left stands within the hold: a tile that is built meets it where it is drawn.
    let built: Vec<(u32, u32)> = fresh.keys().copied().collect();
    for &k in &built {
        for step in draw::AROUND {
            if let Some(o) = beside(k, step)
                && !fresh.contains_key(&o)
                && let Some(old) = fd.tiles.get(&o).filter(|o| o.live)
                && let Some(Some(cs)) = fresh.get_mut(&k)
            {
                cs.meet(&old.heights, (t, t), step);
            }
        }
    }
    for (k, cs) in &mut fresh {
        let p = fd.tiles.entry(*k).or_default();
        let made = cs.take().and_then(|cs| {
            // Skirts only toward coarse cells the rim does not meet: two tiles meet at one height.
            let mut skirt = [0, 1, 2, 3].map(|s| {
                if !p.sides[s] && p.parted[s] {
                    cell_m * 0.5
                } else {
                    0.0
                }
            });
            let key = if hold.is_some() {
                draw::look_key(&cs)
            } else {
                Vec::new()
            };
            let prev = (p.heights.len() == cs.height.len()).then_some(p.heights.as_slice());
            p.eased_at = prev.is_some_and(|h| h != cs.height.as_slice()).then_some(frame);
            let on = round.map(|sphere| {
                let (x0, z0) = (k.0 as usize * t, k.1 as usize * t);
                let face = x0 / n_fine.max(1);
                draw::OnSphere {
                    sphere,
                    face,
                    i0: (x0 - face * n_fine) as i64,
                    j0: z0 as i64,
                    n: n_fine as i64,
                }
            });
            if let Some(at) = &on {
                // The strip's neighbour key is not the tile across a face edge: a skirt there.
                let edge = [
                    at.j0 == 0,
                    at.j0 + t as i64 == at.n,
                    at.i0 == 0,
                    at.i0 + t as i64 == at.n,
                ];
                for (s, e) in skirt.iter_mut().zip(edge) {
                    if e && *s == 0.0 {
                        *s = draw::EDGE_SKIRT_M;
                    }
                }
                let anchor = at.anchor();
                // A tile's shape on the sphere, made when it first draws and kept while open.
                if p.bends.is_empty() {
                    p.bends.push(draw::Bend::new(*at, t, t, anchor));
                }
                p.at = anchor.map(|v| v as f32);
            }
            let m = draw::mesh(&cs, 0, fine_m, prev, skirt, p.bends.first())?;
            p.heights = cs.height;
            p.key = key;
            Some(m)
        });
        fd.built += 1;
        match made {
            Some(m) => {
                fd.vertices += m.positions.len();
                p.live = true;
                out.push((draw::tile_name(id, *k), Some(m)));
            }
            None => {
                if p.live {
                    out.push((draw::tile_name(id, *k), None));
                }
                p.live = false;
                p.eased_at = None;
                p.heights.clear();
                p.key.clear();
            }
        }
    }
}

/// The bulk draw hook of fluid surfaces: each live chunk at the level its distance from
/// the eye asks for, and each live tile. The frame's place between ticks goes to the shader
/// as the copy value, for the easing.
fn draw_hook(world: &World, ctx: &BulkDrawContext, out: &mut Vec<BulkDraw>) {
    let Some(fw) = world.get_resource::<FluidWorld>() else {
        return;
    };
    for (&id, rt) in &fw.fields {
        let fd = &rt.draw;
        let Some(shader) = fd.shader.as_ref() else {
            continue;
        };
        if world.get::<Hidden>(rt.entity).is_some() || world.get::<Off>(rt.entity).is_some() {
            continue;
        }
        let cell_m = rt.grid.cell_mm as f32 / 1000.0;
        let side = cell_m * grid::CHUNK as f32;
        let ncx = rt.grid.chunks_x();
        let o = rt.origin;
        // A mesh built on the latest tick eases by the frame's place between ticks; an older
        // one shows where it ended (1: nothing left to ease).
        let ease = |p: &draw::Piece| {
            if p.eased_at == Some(fd.frame) {
                ctx.alpha
            } else {
                1.0
            }
        };
        let mut push = |asset: String, at: [f32; 3], alpha: f32| {
            out.push(BulkDraw {
                asset,
                material: None,
                transforms: vec![[1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, at[0], at[1], at[2]]],
                shader: Some(shader.clone()), // the frame owns its draws
                palettes: Vec::new(),
                values: vec![[alpha, 0.0, 0.0, 0.0]],
                no_shadows: false,
            });
        };
        let round = rt.round.is_some();
        for (c, p) in fd.chunks.iter().enumerate() {
            if !p.live {
                continue;
            }
            if round {
                // Placed at its corner on the sphere; the level from the eye's distance to it.
                let at = [o[0] + p.at[0], o[1] + p.at[1], o[2] + p.at[2]];
                let level = ctx.eye.map_or(0, |e| {
                    let d = [e[0] - at[0], e[1] - at[1], e[2] - at[2]];
                    let far = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt() - side * 0.5;
                    draw::level_for(far.max(0.0), side)
                });
                push(format!("mesh:{}", draw::chunk_name(id, c, level)), at, ease(p));
                continue;
            }
            let at = [
                o[0] + ((c % ncx) * grid::CHUNK) as f32 * cell_m,
                o[1],
                o[2] + ((c / ncx) * grid::CHUNK) as f32 * cell_m,
            ];
            let level = ctx.eye.map_or(0, |e| {
                let (dx, dz) = (e[0] - (at[0] + side * 0.5), e[2] - (at[2] + side * 0.5));
                draw::level_for((dx * dx + dz * dz).sqrt(), side)
            });
            push(format!("mesh:{}", draw::chunk_name(id, c, level)), at, ease(p));
        }
        let Some(f) = rt.fine.as_ref() else {
            continue;
        };
        let tile_m = (f.t as u32 * f.cell_mm) as f32 / 1000.0;
        for (k, p) in &fd.tiles {
            if p.live {
                let at = if round {
                    [o[0] + p.at[0], o[1] + p.at[1], o[2] + p.at[2]]
                } else {
                    [o[0] + k.0 as f32 * tile_m, o[1], o[2] + k.1 as f32 * tile_m]
                };
                push(format!("mesh:{}", draw::tile_name(id, *k)), at, ease(p));
            }
        }
    }
}

/// Surface meshes built last tick and the vertices in them, summed over fields (for cost
/// checks: each vertex is 48 bytes uploaded).
pub fn surface_stats(world: &World) -> (usize, usize) {
    world.get_resource::<FluidWorld>().map_or((0, 0), |fw| {
        fw.fields
            .values()
            .fold((0, 0), |a, rt| (a.0 + rt.draw.built, a.1 + rt.draw.vertices))
    })
}
