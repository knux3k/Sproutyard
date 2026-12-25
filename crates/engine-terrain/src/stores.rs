//! Ground stores (package WLD-16, decisions 0579 and 0580): named amounts in the ground, such
//! as ore under a field, water in the soil or snow depth.
//!
//! - [`GroundStores`] sits beside `Terrain` or `TerrainTiles`: up to eight stores, each a grid
//!   of whole numbers per ground cell (`u16` cells when the cap fits, else `u32`). A plain
//!   terrain is one tile, `(0, 0)`.
//! - Every change is exact: give, take, move between stores and the fluid exchange return
//!   what really moved, and each store's ledger keeps `started + given - taken == total`.
//! - Spreading evens a store out toward its neighbours as a slow system ([`SLOW_NAME`]), one
//!   sixteenth of the rows per tick, in a pinned order on one thread, so the thread count never
//!   changes the result.
//! - The amounts are scene data: each made tile has an entry in `GroundStores.tiles`, its
//!   strings rewritten only for tiles that changed, when the world is read as a scene and when
//!   the tile unloads. Save parts `ground_stores` hold one tile each.
//!
//! Ownership: the component owns the saved text and the ledgers; the module's [`StoreWorld`]
//! owns one array per loaded tile and store, built from that text (or the start recipe) when
//! the tile loads and dropped when it unloads. Functions borrow the world; the resource is
//! taken out of the world while a function works on it, so the fluid calls of a soak or a
//! spring can borrow the world mutably meanwhile.

use crate::codec::{base64, get, put, unbase64, unzigzag, zigzag};
use crate::grid::Grid;
use crate::{GroundShape, TerrainWorld, codes};
use bevy_ecs::change_detection::Tick;
use bevy_ecs::prelude::*;
use bevy_reflect::Reflect;
use engine_core::Diagnostic;
use engine_core::ground::{GroundRead, GroundRect, GroundStoreAccess, StoreEdit, StoreEditMode, to_mm};
use engine_core::module::{EventLog, FluidAccess};
use engine_core::parts::{Part, PartFns, PartMigrate};
use engine_core::scene::{Scene, SceneId};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};

/// Most stores on one ground.
pub const MAX_STORES: usize = 8;
/// Most thresholds per store.
pub const MAX_THRESHOLDS: usize = 8;
/// Most store cells along one side of a tile.
pub const MAX_SIDE_CELLS: i64 = 1024;
/// Ticks one spreading pass takes.
pub const SPREAD_PERIOD: u64 = 16;
/// The slow system's name (its cursor is saved under it).
pub const SLOW_NAME: &str = "terrain.stores";
/// Most `ground_store_crossed` events per tick; the rest are counted in [`StoreWorld`].
pub const MAX_EVENTS: usize = 32;

/// Named amounts in the ground beside a `Terrain` or `TerrainTiles` on the same entity.
#[derive(Component, Reflect, Debug, Clone, PartialEq, Default, serde::Serialize)]
pub struct GroundStores {
    /// Up to eight stores.
    pub stores: Vec<GroundStore>,
    /// Written by the module: every tile made so far, with the amounts that differ from the
    /// start, one string per store. Leave it empty.
    pub tiles: Vec<StoreTile>,
    /// Written by the module: one per store, in the order of `stores`.
    pub ledgers: Vec<StoreLedger>,
}

/// One store. Operations read it with every field optional but `name`.
#[derive(Reflect, Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct GroundStore {
    /// 1 to 32 of `a-z 0-9 _ -`, unique on the ground.
    pub name: String,
    /// What one unit is, for the game and for agents; never read by the engine.
    pub unit: String,
    /// Cell side in millimetres: a whole multiple of the terrain's cell that divides a tile's
    /// side (8000 is the usual).
    pub cell_mm: u32,
    /// Most units a cell holds (at most 65,535 keeps cells at two bytes).
    pub cap: u32,
    /// 0 off; 1 to 256: the share of the difference with a neighbour (in 512ths) that moves
    /// toward it each spreading pass.
    pub spread: u32,
    /// Cubic centimetres of fluid one unit stands for in a soak or a spring; 0: no exchange.
    pub cm3_per_unit: u32,
    /// Amounts whose crossing raises a `ground_store_crossed` event (up to eight).
    pub thresholds: Vec<u32>,
    /// What a tile holds when it is first made.
    pub start: StoreStart,
}

impl Default for GroundStore {
    fn default() -> Self {
        GroundStore {
            name: String::new(),
            unit: String::new(),
            cell_mm: 8000,
            cap: 65535,
            spread: 0,
            cm3_per_unit: 0,
            thresholds: Vec::new(),
            start: StoreStart::default(),
        }
    }
}

/// A store's start: `amount` everywhere (times layered noise when `wavelength_m` is above 0)
/// where the ground passes the mask, read from the ground's source (not its edits).
#[derive(Reflect, Debug, Clone, Copy, PartialEq, Default, serde::Serialize, serde::Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct StoreStart {
    pub amount: u32,
    /// Noise kind: 0 value, 1 gradient, 2 simplex.
    pub noise: u32,
    pub seed: u32,
    /// Size of the largest patches in metres; 0: no noise.
    pub wavelength_m: f32,
    pub octaves: u32,
    /// Ground heights kept, in world metres; used when `high_m` is above `low_m`.
    pub low_m: f32,
    pub high_m: f32,
    /// Steepest ground kept, in degrees; 0: any.
    pub max_slope_deg: f32,
    /// 0 any; 1 to 4: keep only where that layer's weight is at least `min_weight`.
    pub layer: u32,
    pub min_weight: u32,
}

/// One made tile's amounts.
#[derive(Reflect, Debug, Clone, PartialEq, Default, serde::Serialize)]
pub struct StoreTile {
    pub x: u32,
    pub z: u32,
    /// `<store>:<base64>` per store that differs from its start.
    pub amounts: Vec<String>,
}

/// What a store started with, was given and gave up, in units. The amount held over every
/// made tile is `started + given - taken`.
#[derive(Reflect, Debug, Clone, PartialEq, Default, serde::Serialize)]
pub struct StoreLedger {
    pub store: String,
    pub started: u64,
    pub given: u64,
    pub taken: u64,
}

/// One store's cells in one tile: two bytes when the cap allows, else four (a tagged union).
#[derive(Debug, Clone, PartialEq)]
enum Cells {
    Small(Vec<u16>),
    Wide(Vec<u32>),
}

impl Cells {
    fn new(wide: bool, n: usize) -> Cells {
        if wide {
            Cells::Wide(vec![0; n])
        } else {
            Cells::Small(vec![0; n])
        }
    }

    #[inline]
    fn get(&self, i: usize) -> u32 {
        match self {
            Cells::Small(v) => u32::from(v[i]),
            Cells::Wide(v) => v[i],
        }
    }

    /// `v` is at most the store's cap, which fits the variant.
    #[inline]
    fn set(&mut self, i: usize, v: u32) {
        match self {
            Cells::Small(c) => c[i] = v.min(u32::from(u16::MAX)) as u16,
            Cells::Wide(c) => c[i] = v,
        }
    }

    fn len(&self) -> usize {
        match self {
            Cells::Small(v) => v.len(),
            Cells::Wide(v) => v.len(),
        }
    }

    fn sum(&self) -> u64 {
        match self {
            Cells::Small(v) => v.iter().map(|&x| u64::from(x)).sum(),
            Cells::Wide(v) => v.iter().map(|&x| u64::from(x)).sum(),
        }
    }

    fn bytes(&self) -> usize {
        match self {
            Cells::Small(v) => v.len() * 2,
            Cells::Wide(v) => v.len() * 4,
        }
    }
}

/// A store's definition, checked.
struct Def {
    name: String,
    cap: u32,
    wide: bool,
    cell_mm: i64,
    /// Store cells per tile along X and Z.
    n: [usize; 2],
    spread: u32,
    cm3: u32,
    thresholds: Vec<u32>,
    start: StoreStart,
}

impl Def {
    fn cells(&self) -> usize {
        self.n[0] * self.n[1]
    }
}

/// One loaded tile's stores.
struct TileRt {
    /// Per store.
    cells: Vec<Cells>,
    /// The start per store; `None` for a store that starts empty.
    base: Vec<Option<Cells>>,
    /// Per store: changes since the tile loaded (the seam's version).
    versions: Vec<u64>,
    /// Per store: cells changed since the end of the last tick, as `[x0, z0, x1, z1]`.
    changed: Vec<Option<[usize; 4]>>,
    /// The strings must be written again.
    dirty: bool,
}

/// Running totals of a store.
#[derive(Clone, Copy, Default)]
struct Ledger {
    started: u64,
    given: u64,
    taken: u64,
}

/// What the module built for one ground with stores.
struct Entry {
    entity: Entity,
    look: u64,
    shape: GroundShape,
    defs: Vec<Def>,
    tiles: BTreeMap<(u32, u32), TileRt>,
    ledgers: Vec<Ledger>,
    /// Tiles made so far (each has an entry in the component's `tiles`).
    made: BTreeSet<(u32, u32)>,
}

/// One crossing waiting for the event log.
struct Crossed {
    entity: u64,
    store: usize,
    at: [f64; 2],
    threshold: u32,
    up: bool,
}

/// The stores' working arrays. Not simulation state: rebuilt from the components at load
/// and after a restore.
#[derive(Resource, Default)]
pub struct StoreWorld {
    entries: BTreeMap<u64, Entry>,
    crossed: Vec<Crossed>,
    /// Crossings this tick, and those over [`MAX_EVENTS`] left out since the scene loaded.
    events_tick: usize,
    pub dropped_events: u64,
    errors: Vec<Diagnostic>,
    last: Option<Tick>,
}

/// Installs the stores when `GroundStores` was added to a running world that had none
/// (operations on a live session), then brings them up to date.
pub fn ensure(world: &mut World) {
    if !world.contains_resource::<StoreWorld>() {
        install(world);
    }
    sync(world);
}

/// Inserts the stores' resource, seam and hooks when a scene has `GroundStores`.
pub(crate) fn install(world: &mut World) {
    let any = world
        .try_query::<&GroundStores>()
        .is_some_and(|mut q| q.iter(world).next().is_some());
    if !any {
        world.remove_resource::<StoreWorld>();
        world.remove_resource::<GroundStoreAccess>();
        return;
    }
    world.insert_resource(StoreWorld::default());
    world.insert_resource(GroundStoreAccess {
        read: seam_read,
        version: seam_version,
        changed: seam_changed,
        edit: seam_edit,
    });
    engine_core::module::BeforeExtract::add(world, "ground_stores", flush);
    let slow = engine_core::slow::SlowSystem {
        name: SLOW_NAME,
        period: SPREAD_PERIOD,
        units: spread_units,
        run: spread_slice,
    };
    if let Err(m) = engine_core::slow::SlowRegistry::add(world, slow)
        && let Some(mut sw) = world.get_resource_mut::<StoreWorld>()
    {
        sw.errors.push(Diagnostic::error(codes::STORE, m));
    }
}

/// FNV-1a of the store definitions: a change rebuilds the stores.
fn look_hash(g: &GroundStores, shape: &GroundShape) -> u64 {
    let text = format!(
        "{:?}{:?}{:?}{:?}{:?}",
        g.stores, shape.origin_mm, shape.cell_mm, shape.tile_mm, shape.tiles
    );
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in text.bytes() {
        h ^= u64::from(b);
        h = h.wrapping_mul(0x0000_0100_0000_01b3);
    }
    h | 1
}

fn valid_name(s: &str) -> bool {
    engine_core::parts::valid_name(s, 32)
}

/// Checks the definitions against the ground's shape.
fn defs_of(g: &GroundStores, shape: &GroundShape) -> Result<Vec<Def>, String> {
    if g.stores.len() > MAX_STORES {
        return Err(format!("{} stores; a ground has at most 8", g.stores.len()));
    }
    let mut out: Vec<Def> = Vec::with_capacity(g.stores.len());
    for s in &g.stores {
        if !valid_name(&s.name) {
            return Err(format!(
                "store name `{}` is not 1 to 32 of a-z, 0-9, `_`, `-`",
                s.name
            ));
        }
        if out.iter().any(|d| d.name == s.name) {
            return Err(format!("two stores are named `{}`", s.name));
        }
        let c = i64::from(s.cell_mm);
        if c == 0 || c % shape.cell_mm != 0 {
            return Err(format!(
                "store `{}`: cell_mm {} is not a whole multiple of the terrain's cell ({} mm)",
                s.name, s.cell_mm, shape.cell_mm
            ));
        }
        let tiled = shape.tiles != [1, 1] || shape.face_tiles.is_some();
        if tiled && shape.tile_mm[0] % c != 0 {
            return Err(format!(
                "store `{}`: cell_mm {} does not divide a tile's side ({} mm)",
                s.name, s.cell_mm, shape.tile_mm[0]
            ));
        }
        let n = [(shape.tile_mm[0] + c - 1) / c, (shape.tile_mm[1] + c - 1) / c];
        if n[0] > MAX_SIDE_CELLS || n[1] > MAX_SIDE_CELLS {
            return Err(format!(
                "store `{}`: {} x {} cells per tile; at most 1024 a side (use a larger cell_mm)",
                s.name, n[0], n[1]
            ));
        }
        if s.cap == 0 {
            return Err(format!("store `{}`: cap must be at least 1", s.name));
        }
        if s.spread > 256 {
            return Err(format!("store `{}`: spread is {}; at most 256", s.name, s.spread));
        }
        if s.thresholds.len() > MAX_THRESHOLDS {
            return Err(format!("store `{}`: at most 8 thresholds", s.name));
        }
        if s.start.layer > 4 || s.start.octaves > engine_core::noise::MAX_OCTAVES {
            return Err(format!(
                "store `{}`: start layer is 0 to 4 and octaves 0 to 16",
                s.name
            ));
        }
        out.push(Def {
            name: s.name.clone(), // the module keeps its own copy of the checked definition
            cap: s.cap,
            wide: s.cap > u32::from(u16::MAX),
            cell_mm: c,
            n: [n[0] as usize, n[1] as usize],
            spread: s.spread,
            cm3: s.cm3_per_unit,
            thresholds: s.thresholds.clone(), // likewise
            start: s.start,
        });
    }
    Ok(out)
}

/// Brings the stores up to date with the components and the loaded tiles: a ground whose
/// definitions changed is built again; tiles load and unload with the ground's. Cheap when
/// nothing changed. Runs every tick after the terrain's own refresh, and before an edit.
pub(crate) fn sync(world: &mut World) {
    let Some(mut sw) = world.remove_resource::<StoreWorld>() else {
        return;
    };
    sync_in(world, &mut sw);
    log(world, &mut sw);
    world.insert_resource(sw);
}

fn sync_in(world: &mut World, sw: &mut StoreWorld) {
    let this_run = world.read_change_tick();
    let mut q = world.query::<(Entity, &SceneId, &GroundStores)>();
    let mut list: Vec<(Entity, u64, bool)> = q.iter(world).map(|(e, id, _)| (e, id.0, false)).collect();
    list.sort_by_key(|t| t.1);
    for t in &mut list {
        t.2 = match sw.last {
            None => true,
            Some(last) => world
                .entity(t.0)
                .get_change_ticks::<GroundStores>()
                .is_none_or(|c| c.is_changed(last, this_run)),
        };
    }
    let gone: Vec<u64> = sw
        .entries
        .keys()
        .filter(|id| !list.iter().any(|t| t.1 == **id))
        .copied()
        .collect();
    for id in gone {
        sw.entries.remove(&id);
    }
    let mut loaded = Vec::new();
    for (e, id, changed) in list {
        let shape = match world
            .get_resource::<TerrainWorld>()
            .and_then(|tw| crate::ground_shape(tw, id))
        {
            Some(s) => s,
            None => {
                sw.entries.remove(&id);
                continue;
            }
        };
        if changed || !sw.entries.contains_key(&id) {
            let Some(g) = world.get::<GroundStores>(e) else {
                continue;
            };
            let look = look_hash(g, &shape);
            let same = sw.entries.get(&id).is_some_and(|en| en.look == look);
            if !same {
                // Keep what the old arrays held before they go.
                if let Some(mut old) = sw.entries.remove(&id) {
                    write_entry(world, &mut old, true);
                }
                match new_entry(world, e, look, shape) {
                    Ok(en) => {
                        sw.entries.insert(id, en);
                    }
                    Err(m) => {
                        sw.errors.push(
                            Diagnostic::error(codes::STORE, m)
                                .entity(id)
                                .component("GroundStores")
                                .fix(
                                    "`terrain_store_info` shows the stores; fix the field the message names",
                                ),
                        );
                        continue;
                    }
                }
            }
        }
        let Some(en) = sw.entries.get_mut(&id) else {
            continue;
        };
        en.entity = e;
        en.shape = shape;
        loaded.clear();
        if let Some(tw) = world.get_resource::<TerrainWorld>() {
            crate::ground_loaded(tw, id, &mut loaded);
        }
        let going: Vec<(u32, u32)> = en.tiles.keys().filter(|k| !loaded.contains(k)).copied().collect();
        for k in going {
            write_tile(world, en, k);
            en.tiles.remove(&k);
        }
        for &k in &loaded {
            if en.tiles.contains_key(&k) {
                continue;
            }
            if let Err(m) = load_tile(world, id, en, k) {
                sw.errors.push(
                    Diagnostic::error(codes::STORE_AMOUNTS, format!("tile {} {}: {m}", k.0, k.1))
                        .entity(id)
                        .component("GroundStores"),
                );
            }
        }
    }
    sw.last = Some(world.increment_change_tick());
}

fn new_entry(world: &World, e: Entity, look: u64, shape: GroundShape) -> Result<Entry, String> {
    let g = world
        .get::<GroundStores>(e)
        .ok_or("the entity has no GroundStores")?;
    let defs = defs_of(g, &shape)?;
    let ledgers = defs
        .iter()
        .map(|d| {
            g.ledgers
                .iter()
                .find(|l| l.store == d.name)
                .map_or(Ledger::default(), |l| Ledger {
                    started: l.started,
                    given: l.given,
                    taken: l.taken,
                })
        })
        .collect();
    Ok(Entry {
        entity: e,
        look,
        shape,
        defs,
        tiles: BTreeMap::new(),
        ledgers,
        made: g.tiles.iter().map(|t| (t.x, t.z)).collect(),
    })
}

/// Makes a tile's arrays: the start from the recipe, then the saved differences.
fn load_tile(world: &mut World, id: u64, en: &mut Entry, k: (u32, u32)) -> Result<(), String> {
    let mut rt = {
        let tw = world.get_resource::<TerrainWorld>().ok_or("no terrain")?;
        let grid = crate::ground_grid(tw, id, k).ok_or("the tile is not loaded")?;
        let mut rt = TileRt {
            cells: Vec::with_capacity(en.defs.len()),
            base: Vec::with_capacity(en.defs.len()),
            versions: vec![0; en.defs.len()],
            changed: vec![None; en.defs.len()],
            dirty: false,
        };
        let recipe = crate::tiles::recipe_view(tw, id);
        for d in &en.defs {
            let base = match &recipe {
                Some(r) if r.prepared.store_rule(&d.name).is_some() => recipe_cells(d, r, grid, k),
                _ => start_cells(d, &en.shape, grid, k),
            };
            rt.cells
                .push(base.clone().unwrap_or_else(|| Cells::new(d.wide, d.cells())));
            rt.base.push(base);
        }
        rt
    };
    if en.made.contains(&k) {
        let g = world
            .get::<GroundStores>(en.entity)
            .ok_or("the entity has no GroundStores")?;
        if let Some(t) = g.tiles.iter().find(|t| (t.x, t.z) == k) {
            for text in &t.amounts {
                decode(&en.defs, &mut rt, text)?;
            }
        }
    } else {
        for (s, b) in rt.base.iter().enumerate() {
            if let Some(b) = b {
                en.ledgers[s].started += b.sum();
            }
        }
        en.made.insert(k);
        let mut g = world
            .get_mut::<GroundStores>(en.entity)
            .ok_or("the entity has no GroundStores")?;
        let at = g.tiles.partition_point(|t| (t.x, t.z) < k);
        g.tiles.insert(
            at,
            StoreTile {
                x: k.0,
                z: k.1,
                amounts: Vec::new(),
            },
        );
        write_ledgers(&mut g, en);
    }
    en.tiles.insert(k, rt);
    Ok(())
}

/// The start of store `d` in tile `k`, or `None` when it starts empty. Each cell is a pure
/// function of its place and the ground's source heights and weights.
fn start_cells(d: &Def, shape: &GroundShape, grid: &Grid, k: (u32, u32)) -> Option<Cells> {
    let st = d.start;
    if st.amount == 0 {
        return None;
    }
    let amount = st.amount.min(d.cap);
    let mut out = Cells::new(d.wide, d.cells());
    let c = d.cell_mm;
    let gc = grid.cell_mm;
    let kind = engine_core::noise::Kind::from_number(f64::from(st.noise));
    let wave = f64::from(st.wavelength_m);
    let slope_limit = (st.max_slope_deg > 0.0)
        .then(|| libm::tan(f64::from(st.max_slope_deg).to_radians()) * 2.0 * gc as f64);
    let heights_on = st.high_m > st.low_m;
    let (low, high) = (to_mm(f64::from(st.low_m)), to_mm(f64::from(st.high_m)));
    let vx = grid.vx();
    for j in 0..d.n[1] {
        for i in 0..d.n[0] {
            // The cell's centre in the tile, held inside it (a plain terrain's last cell may
            // be cut by its edge).
            let lx = (i as i64 * c + c / 2).min(grid.columns as i64 * gc);
            let lz = (j as i64 * c + c / 2).min(grid.rows as i64 * gc);
            let x = ((lx + gc / 2) / gc) as usize;
            let z = ((lz + gc / 2) / gc) as usize;
            let (x, z) = (x.min(grid.columns), z.min(grid.rows));
            let h = |x: usize, z: usize| i64::from(grid.base_heights[z * vx + x]) * grid.step_mm;
            if heights_on {
                let y = h(x, z) + shape.origin_mm[1];
                if y < low || y > high {
                    continue;
                }
            }
            if let Some(limit) = slope_limit {
                let dx = h((x + 1).min(grid.columns), z) - h(x.saturating_sub(1), z);
                let dz = h(x, (z + 1).min(grid.rows)) - h(x, z.saturating_sub(1));
                let rise = ((dx * dx + dz * dz) as f64).sqrt();
                if rise > limit {
                    continue;
                }
            }
            if st.layer > 0 {
                let w = grid.base_weights[z * vx + x][st.layer as usize - 1];
                if u32::from(w) < st.min_weight {
                    continue;
                }
            }
            let v = if wave > 0.0 {
                let wx = (i64::from(k.0) * shape.tile_mm[0] + lx) as f64 / 1000.0;
                let wz = (i64::from(k.1) * shape.tile_mm[1] + lz) as f64 / 1000.0;
                let n = engine_core::noise::fbm2(
                    kind,
                    st.seed,
                    wx / wave,
                    wz / wave,
                    f64::from(st.octaves.max(1)),
                    2.0,
                    0.5,
                );
                libm::round((n + 1.0) * 0.5 * f64::from(amount)).clamp(0.0, f64::from(amount)) as u32
            } else {
                amount
            };
            out.set(j * d.n[0] + i, v);
        }
    }
    Some(out)
}

/// The start of store `d` in tile `k` from the ground's world recipe (WLD-18), which replaces
/// the store's own `start` when the recipe has a rule of the store's name. Each cell is a pure
/// function of the place of the vertex nearest its centre.
fn recipe_cells(d: &Def, r: &crate::tiles::RecipeView, grid: &Grid, k: (u32, u32)) -> Option<Cells> {
    let rule = r.prepared.store_rule(&d.name)?;
    let mut out = Cells::new(d.wide, d.cells());
    let c = d.cell_mm;
    let gc = grid.cell_mm;
    let mut any = false;
    for j in 0..d.n[1] {
        for i in 0..d.n[0] {
            let lx = (i as i64 * c + c / 2).min(grid.columns as i64 * gc);
            let lz = (j as i64 * c + c / 2).min(grid.rows as i64 * gc);
            let x = (((lx + gc / 2) / gc) as usize).min(grid.columns);
            let z = (((lz + gc / 2) / gc) as usize).min(grid.rows);
            let p = r.place(k, x, z);
            let s = r.prepared.sample(p, r.cell_m);
            let v = r.prepared.store_amount(rule, &s, p, d.cap);
            if v > 0 {
                any = true;
                out.set(j * d.n[0] + i, v);
            }
        }
    }
    any.then_some(out)
}

/// One store's string for a tile: skip/difference pairs from the start, or `None` when the
/// store equals its start there.
fn encode(d: &Def, cells: &Cells, base: Option<&Cells>) -> Option<String> {
    let mut bytes = Vec::new();
    let mut skip = 0u64;
    let mut any = false;
    for i in 0..cells.len() {
        let diff = i64::from(cells.get(i)) - base.map_or(0, |b| i64::from(b.get(i)));
        if diff == 0 {
            skip += 1;
            continue;
        }
        any = true;
        put(&mut bytes, skip);
        put(&mut bytes, zigzag(diff));
        skip = 0;
    }
    put(&mut bytes, skip);
    any.then(|| format!("{}:{}", d.name, base64(&bytes)))
}

fn decode(defs: &[Def], rt: &mut TileRt, text: &str) -> Result<(), String> {
    let (name, data) = text
        .split_once(':')
        .ok_or_else(|| format!("`{text:.40}` is not `<store>:<base64>`"))?;
    let s = defs
        .iter()
        .position(|d| d.name == name)
        .ok_or_else(|| format!("the amounts name store `{name}`, which the ground does not have"))?;
    let bytes = unbase64(data)?;
    let cap = defs[s].cap;
    let n = rt.cells[s].len();
    let mut at = 0;
    let mut i = 0usize;
    loop {
        let skip = get(&bytes, &mut at)? as usize;
        i = i.saturating_add(skip);
        if at == bytes.len() {
            break;
        }
        if i >= n {
            return Err(format!("store `{name}`: the amounts run past the tile"));
        }
        let d = unzigzag(get(&bytes, &mut at)?);
        let b = rt.base[s].as_ref().map_or(0, |b| i64::from(b.get(i)));
        let v = b + d;
        if v < 0 || v > i64::from(cap) {
            return Err(format!("store `{name}`: an amount is outside 0 to the cap"));
        }
        rt.cells[s].set(i, v as u32);
        i += 1;
    }
    if i != n {
        return Err(format!(
            "store `{name}`: the amounts do not end at the tile's end"
        ));
    }
    Ok(())
}

/// Writes tile `k`'s strings into the component when they changed.
fn write_tile(world: &mut World, en: &mut Entry, k: (u32, u32)) {
    let Some(rt) = en.tiles.get_mut(&k) else {
        return;
    };
    if !rt.dirty {
        return;
    }
    rt.dirty = false;
    let amounts: Vec<String> = en
        .defs
        .iter()
        .enumerate()
        .filter_map(|(s, d)| encode(d, &rt.cells[s], rt.base[s].as_ref()))
        .collect();
    let Some(mut g) = world.get_mut::<GroundStores>(en.entity) else {
        return;
    };
    let at = g.tiles.partition_point(|t| (t.x, t.z) < k);
    match g.tiles.get_mut(at) {
        Some(t) if (t.x, t.z) == k => t.amounts = amounts,
        _ => g.tiles.insert(
            at,
            StoreTile {
                x: k.0,
                z: k.1,
                amounts,
            },
        ),
    }
}

fn write_ledgers(g: &mut GroundStores, en: &Entry) {
    let want: Vec<StoreLedger> = en
        .defs
        .iter()
        .zip(&en.ledgers)
        .map(|(d, l)| StoreLedger {
            store: d.name.clone(), // the component owns its text
            started: l.started,
            given: l.given,
            taken: l.taken,
        })
        .collect();
    if g.ledgers != want {
        g.ledgers = want;
    }
}

/// Writes every changed tile and the ledgers of one ground into its component.
fn write_entry(world: &mut World, en: &mut Entry, all: bool) {
    let keys: Vec<(u32, u32)> = en
        .tiles
        .iter()
        .filter(|(_, t)| all || t.dirty)
        .map(|(k, _)| *k)
        .collect();
    for k in keys {
        write_tile(world, en, k);
    }
    let differs = world.get::<GroundStores>(en.entity).is_some_and(|g| {
        g.ledgers.len() != en.ledgers.len()
            || g.ledgers
                .iter()
                .zip(&en.ledgers)
                .any(|(a, b)| a.started != b.started || a.given != b.given || a.taken != b.taken)
    });
    if differs && let Some(mut g) = world.get_mut::<GroundStores>(en.entity) {
        write_ledgers(&mut g, en);
    }
}

/// Writes every changed tile's strings and the ledgers into the components (run before the
/// world is read as a scene: snapshots, saves, the state hash).
pub fn flush(world: &mut World) {
    let Some(mut sw) = world.remove_resource::<StoreWorld>() else {
        return;
    };
    for en in sw.entries.values_mut() {
        write_entry(world, en, false);
    }
    world.insert_resource(sw);
}

/// Clears this tick's changed rectangles and event count (end of every tick).
pub(crate) fn end(world: &mut World) {
    let Some(mut sw) = world.get_resource_mut::<StoreWorld>() else {
        return;
    };
    sw.events_tick = 0;
    for en in sw.entries.values_mut() {
        for t in en.tiles.values_mut() {
            t.changed.iter_mut().for_each(|c| *c = None);
        }
    }
}

/// Moves crossings and errors into the event log.
fn log(world: &mut World, sw: &mut StoreWorld) {
    if sw.crossed.is_empty() && sw.errors.is_empty() {
        return;
    }
    let tick = world
        .get_resource::<engine_core::builtin::SimClock>()
        .map_or(0, |c| c.tick);
    let Some(mut log) = world.get_resource_mut::<EventLog>() else {
        sw.crossed.clear();
        sw.errors.clear();
        return;
    };
    for c in sw.crossed.drain(..) {
        let name = sw
            .entries
            .get(&c.entity)
            .and_then(|e| e.defs.get(c.store))
            .map_or("", |d| d.name.as_str());
        log.push(
            tick,
            "ground_store_crossed",
            Some(c.entity),
            None,
            serde_json::json!({
                "store": name,
                "x": c.at[0],
                "z": c.at[1],
                "threshold": c.threshold,
                "up": c.up,
            }),
        );
    }
    for d in sw.errors.drain(..) {
        log.push(
            tick,
            "terrain_error",
            d.entity,
            None,
            serde_json::json!({ "code": d.code, "message": d.message }),
        );
    }
}

/// A store cell by its place: tile, index in the tile.
#[derive(Clone, Copy)]
struct At {
    tile: (u32, u32),
    i: usize,
    /// Global cell column and row.
    g: [i64; 2],
}

/// The store cell that holds world point `(x_mm, z_mm)`, if its tile is loaded.
fn cell_at(en: &Entry, d: &Def, x_mm: i64, z_mm: i64) -> Option<At> {
    let px = x_mm - en.shape.origin_mm[0];
    let pz = z_mm - en.shape.origin_mm[2];
    let (w, dd) = (en.shape.tile_mm[0], en.shape.tile_mm[1]);
    let (tx_n, tz_n) = (i64::from(en.shape.tiles[0]), i64::from(en.shape.tiles[1]));
    if px < 0 || pz < 0 || px > w * tx_n || pz > dd * tz_n {
        return None;
    }
    let tx = (px / w).min(tx_n - 1);
    let tz = (pz / dd).min(tz_n - 1);
    let i = ((px - tx * w) / d.cell_mm).min(d.n[0] as i64 - 1);
    let j = ((pz - tz * dd) / d.cell_mm).min(d.n[1] as i64 - 1);
    let tile = (tx as u32, tz as u32);
    en.tiles.contains_key(&tile).then_some(At {
        tile,
        i: j as usize * d.n[0] + i as usize,
        g: [tx * d.n[0] as i64 + i, tz * d.n[1] as i64 + j],
    })
}

/// World metres of a store cell's centre.
fn centre(en: &Entry, d: &Def, a: &At) -> [f64; 2] {
    let t = [i64::from(a.tile.0), i64::from(a.tile.1)];
    let (i, j) = ((a.i % d.n[0]) as i64, (a.i / d.n[0]) as i64);
    let x = en.shape.origin_mm[0] + t[0] * en.shape.tile_mm[0] + i * d.cell_mm + d.cell_mm / 2;
    let z = en.shape.origin_mm[2] + t[1] * en.shape.tile_mm[1] + j * d.cell_mm + d.cell_mm / 2;
    [x as f64 / 1000.0, z as f64 / 1000.0]
}

/// The cells of an edit's circle, in row order: those whose centre lies within the radius,
/// or the one under the point for radius 0. Cells of unloaded tiles are left out; `missing`
/// counts them.
fn shape_cells(en: &Entry, d: &Def, e: &StoreEdit, missing: &mut usize) -> Vec<At> {
    let (x, z, r) = (to_mm(e.x), to_mm(e.z), to_mm(e.radius).max(0));
    if r == 0 {
        return match cell_at(en, d, x, z) {
            Some(a) => vec![a],
            None => {
                *missing += 1;
                Vec::new()
            }
        };
    }
    let c = d.cell_mm;
    let (ox, oz) = (en.shape.origin_mm[0], en.shape.origin_mm[2]);
    // The circle's square clipped to the ground's cells: a cell past the ground is neither
    // moved nor counted, and a huge radius from a script then costs only the ground.
    let last = [
        d.n[0] as i64 * i64::from(en.shape.tiles[0]) - 1,
        d.n[1] as i64 * i64::from(en.shape.tiles[1]) - 1,
    ];
    let g0 = [
        x.saturating_sub(r).saturating_sub(ox).div_euclid(c).max(0),
        z.saturating_sub(r).saturating_sub(oz).div_euclid(c).max(0),
    ];
    let g1 = [
        x.saturating_add(r).saturating_sub(ox).div_euclid(c).min(last[0]),
        z.saturating_add(r).saturating_sub(oz).div_euclid(c).min(last[1]),
    ];
    let mut out = Vec::new();
    for gz in g0[1]..=g1[1] {
        for gx in g0[0]..=g1[0] {
            let (cx, cz) = (ox + gx * c + c / 2, oz + gz * c + c / 2);
            let (dx, dz) = (i128::from(cx) - i128::from(x), i128::from(cz) - i128::from(z));
            if dx * dx + dz * dz > i128::from(r) * i128::from(r) {
                continue;
            }
            match cell_at(en, d, cx, cz) {
                Some(a) if a.g == [gx, gz] => out.push(a),
                Some(_) => {}
                None => {
                    let inside = gx >= 0
                        && gz >= 0
                        && gx < d.n[0] as i64 * i64::from(en.shape.tiles[0])
                        && gz < d.n[1] as i64 * i64::from(en.shape.tiles[1]);
                    if inside {
                        *missing += 1;
                    }
                }
            }
        }
    }
    out
}

/// Sets one cell, keeping the version, the changed rectangle and the crossings.
fn set_cell(sw_crossed: &mut Crossings, id: u64, en: &mut Entry, s: usize, a: &At, v: u32) {
    let d = &en.defs[s];
    let Some(rt) = en.tiles.get_mut(&a.tile) else {
        return;
    };
    let old = rt.cells[s].get(a.i);
    if old == v {
        return;
    }
    rt.cells[s].set(a.i, v);
    rt.versions[s] += 1;
    rt.dirty = true;
    let (i, j) = (a.i % d.n[0], a.i / d.n[0]);
    rt.changed[s] = Some(match rt.changed[s] {
        None => [i, j, i, j],
        Some(r) => [r[0].min(i), r[1].min(j), r[2].max(i), r[3].max(j)],
    });
    for &t in &d.thresholds {
        if (old < t) != (v < t) {
            sw_crossed.push(id, s, centre(en, &en.defs[s], a), t, v >= t);
        }
    }
}

/// Crossings found while the resource is out of the world.
struct Crossings<'a> {
    list: &'a mut Vec<Crossed>,
    tick: &'a mut usize,
    dropped: &'a mut u64,
}

impl Crossings<'_> {
    fn push(&mut self, entity: u64, store: usize, at: [f64; 2], threshold: u32, up: bool) {
        if *self.tick >= MAX_EVENTS {
            *self.dropped += 1;
            return;
        }
        *self.tick += 1;
        self.list.push(Crossed {
            entity,
            store,
            at,
            threshold,
            up,
        });
    }
}

/// The ground that holds a world point and has store `name`: `entity` when given, else the
/// first by scene id.
fn pick(
    sw: &StoreWorld,
    entity: Option<u64>,
    name: &str,
    x_mm: i64,
    z_mm: i64,
) -> Result<(u64, usize), String> {
    for (id, en) in &sw.entries {
        if entity.is_some_and(|e| e != *id) || en.shape.off {
            continue;
        }
        let Some(s) = en.defs.iter().position(|d| d.name == name) else {
            if entity.is_some() {
                return Err(format!("entity {id} has no store `{name}`"));
            }
            continue;
        };
        let (px, pz) = (x_mm - en.shape.origin_mm[0], z_mm - en.shape.origin_mm[2]);
        let inside = px >= 0
            && pz >= 0
            && px <= en.shape.tile_mm[0] * i64::from(en.shape.tiles[0])
            && pz <= en.shape.tile_mm[1] * i64::from(en.shape.tiles[1]);
        if inside || entity.is_some() {
            return Ok((*id, s));
        }
    }
    Err(match entity {
        Some(e) => format!("entity {e} has no ground stores"),
        None => format!("no ground with store `{name}` under that point"),
    })
}

/// Applies one edit; returns the units moved. `entity` picks the ground (scene id), else the
/// first ground under the centre that has the store.
pub fn edit(world: &mut World, entity: Option<u64>, e: &StoreEdit) -> Result<u64, String> {
    if !(e.x.is_finite() && e.z.is_finite() && e.radius.is_finite()) {
        return Err("the position and radius must be finite numbers".into());
    }
    let mut sw = world
        .remove_resource::<StoreWorld>()
        .ok_or("the scene has no GroundStores")?;
    sync_in(world, &mut sw);
    let r = edit_in(world, &mut sw, entity, e);
    log(world, &mut sw);
    world.insert_resource(sw);
    r
}

fn edit_in(
    world: &mut World,
    sw: &mut StoreWorld,
    entity: Option<u64>,
    e: &StoreEdit,
) -> Result<u64, String> {
    let (id, s) = pick(sw, entity, &e.store, to_mm(e.x), to_mm(e.z))?;
    let StoreWorld {
        entries,
        crossed,
        events_tick,
        dropped_events,
        ..
    } = sw;
    let mut cr = Crossings {
        list: crossed,
        tick: events_tick,
        dropped: dropped_events,
    };
    let en = entries
        .get_mut(&id)
        .ok_or("the ground's stores could not be built")?;
    let to = match e.mode {
        StoreEditMode::Move => Some(
            en.defs
                .iter()
                .position(|d| d.name == e.to)
                .ok_or_else(|| format!("entity {id} has no store `{}` to move to", e.to))?,
        ),
        _ => None,
    };
    if to == Some(s) {
        return Err("a move needs two different stores".into());
    }
    if let Some(t) = to
        && (en.defs[t].cell_mm != en.defs[s].cell_mm)
    {
        return Err(format!(
            "stores `{}` and `{}` have different cells; a move needs the same cell_mm",
            e.store, e.to
        ));
    }
    let fluid = matches!(e.mode, StoreEditMode::Soak | StoreEditMode::Spring);
    let k = u64::from(en.defs[s].cm3);
    let access = if fluid {
        if k == 0 {
            return Err(format!(
                "store `{}` has cm3_per_unit 0; give it one to exchange with fluids",
                e.store
            ));
        }
        Some(
            world
                .get_resource::<FluidAccess>()
                .copied()
                .ok_or("a soak or a spring needs the fluid module and a FluidField")?,
        )
    } else {
        None
    };
    let kind = if e.kind.is_empty() {
        "water"
    } else {
        e.kind.as_str()
    };
    let mut missing = 0;
    let cells = shape_cells(en, &en.defs[s], e, &mut missing);
    if cells.is_empty() {
        return Err(if missing > 0 {
            unloaded_message()
        } else {
            "the shape holds no store cell".into()
        });
    }
    let cap = en.defs[s].cap;
    let half = (en.defs[s].cell_mm as f64 / 2000.0) as f32;
    let mut moved = 0u64;
    for a in &cells {
        let v = en.tiles.get(&a.tile).map_or(0, |t| t.cells[s].get(a.i));
        let want = e.amount;
        match e.mode {
            StoreEditMode::Give => {
                let m = want.min(u64::from(cap - v)) as u32;
                set_cell(&mut cr, id, en, s, a, v + m);
                en.ledgers[s].given += u64::from(m);
                moved += u64::from(m);
            }
            StoreEditMode::Take => {
                let m = want.min(u64::from(v)) as u32;
                set_cell(&mut cr, id, en, s, a, v - m);
                en.ledgers[s].taken += u64::from(m);
                moved += u64::from(m);
            }
            StoreEditMode::Move => {
                let t = to.unwrap_or(s);
                let tv = en.tiles.get(&a.tile).map_or(0, |x| x.cells[t].get(a.i));
                let room = en.defs[t].cap - tv;
                let m = want.min(u64::from(v)).min(u64::from(room)) as u32;
                set_cell(&mut cr, id, en, s, a, v - m);
                set_cell(&mut cr, id, en, t, a, tv + m);
                en.ledgers[s].taken += u64::from(m);
                en.ledgers[t].given += u64::from(m);
                moved += u64::from(m);
            }
            StoreEditMode::Soak => {
                let Some(fa) = access else { break };
                let units = want.min(u64::from(cap - v));
                if units == 0 {
                    continue;
                }
                let c = centre(en, &en.defs[s], a);
                let at = [c[0] as f32, c[1] as f32, half];
                let got = (fa.remove_cm3)(world, kind, at, units * k)?;
                let (u, rest) = (got / k, got % k);
                if rest > 0 {
                    // Less than a unit's worth goes back where it came from.
                    let back = (fa.add_cm3)(world, kind, at, rest)?;
                    if back != rest {
                        return Err(format!("{} cm3 of fluid could not be put back", rest - back));
                    }
                }
                set_cell(&mut cr, id, en, s, a, v + u as u32);
                en.ledgers[s].given += u;
                moved += u;
            }
            StoreEditMode::Spring => {
                let Some(fa) = access else { break };
                let units = want.min(u64::from(v));
                if units == 0 {
                    continue;
                }
                let c = centre(en, &en.defs[s], a);
                let at = [c[0] as f32, c[1] as f32, half];
                let put = (fa.add_cm3)(world, kind, at, units * k)?;
                let (u, rest) = (put / k, put % k);
                if rest > 0 {
                    // A part of a unit that fitted is taken back out, so only whole units move.
                    let back = (fa.remove_cm3)(world, kind, at, rest)?;
                    if back != rest {
                        return Err(format!("{} cm3 of fluid could not be taken back", rest - back));
                    }
                }
                set_cell(&mut cr, id, en, s, a, v - u as u32);
                en.ledgers[s].taken += u;
                moved += u;
            }
        }
    }
    Ok(moved)
}

fn unloaded_message() -> String {
    format!(
        "{}: the shape's tiles are not loaded; nothing changed",
        codes::TILE_UNLOADED
    )
}

/// The spreading units: one row of one spreading store in one loaded tile.
fn spread_units(world: &World) -> u64 {
    let Some(sw) = world.get_resource::<StoreWorld>() else {
        return 0;
    };
    sw.entries
        .values()
        .map(|en| {
            let rows: usize = en.defs.iter().filter(|d| d.spread > 0).map(|d| d.n[1]).sum();
            rows as u64 * en.tiles.len() as u64
        })
        .sum()
}

/// Spreads rows `from..to` of the pinned order: grounds by id, tiles by key, stores in order,
/// rows top to bottom.
fn spread_slice(world: &mut World, from: u64, to: u64) {
    let Some(mut sw) = world.remove_resource::<StoreWorld>() else {
        return;
    };
    let mut unit = 0u64;
    let ids: Vec<u64> = sw.entries.keys().copied().collect();
    let StoreWorld {
        entries,
        crossed,
        events_tick,
        dropped_events,
        ..
    } = &mut sw;
    let mut cr = Crossings {
        list: crossed,
        tick: events_tick,
        dropped: dropped_events,
    };
    'all: for id in ids {
        let Some(en) = entries.get_mut(&id) else {
            continue;
        };
        let keys: Vec<(u32, u32)> = en.tiles.keys().copied().collect();
        for k in keys {
            for s in 0..en.defs.len() {
                if en.defs[s].spread == 0 {
                    continue;
                }
                let rows = en.defs[s].n[1] as u64;
                if unit + rows <= from {
                    unit += rows;
                    continue;
                }
                for j in 0..rows {
                    if unit >= to {
                        break 'all;
                    }
                    if unit >= from {
                        spread_row(&mut cr, id, en, k, s, j as usize);
                    }
                    unit += 1;
                }
            }
        }
    }
    log(world, &mut sw);
    world.insert_resource(sw);
}

/// The neighbour tile across an edge, if loaded and on the same face of a round world.
fn neighbour(en: &Entry, k: (u32, u32), dx: u32, dz: u32) -> Option<(u32, u32)> {
    let n = (k.0 + dx, k.1 + dz);
    if n.0 >= en.shape.tiles[0] || n.1 >= en.shape.tiles[1] {
        return None;
    }
    if let Some(f) = en.shape.face_tiles
        && f > 0
        && n.0 / f != k.0 / f
    {
        return None;
    }
    en.tiles.contains_key(&n).then_some(n)
}

/// Evens row `j` of store `s` in tile `k` with its right and lower neighbours, pair by pair
/// in order: a share of the difference moves to the lower cell, at most what it has room for.
/// Pairs inside the tile work on its array directly; the few across a tile edge go through
/// [`even`].
fn spread_row(cr: &mut Crossings, id: u64, en: &mut Entry, k: (u32, u32), s: usize, j: usize) {
    let (nx, nz) = (en.defs[s].n[0], en.defs[s].n[1]);
    let (spread, cap) = (u64::from(en.defs[s].spread), en.defs[s].cap);
    let watch = !en.defs[s].thresholds.is_empty();
    let right_tile = neighbour(en, k, 1, 0);
    let down_tile = neighbour(en, k, 0, 1);
    // Cells whose old and new amounts must be checked against the thresholds.
    let mut seen: Vec<(usize, u32, u32)> = Vec::new();
    let mut any = false;
    if let Some(rt) = en.tiles.get_mut(&k) {
        let cells = &mut rt.cells[s];
        let mut pair = |a: usize, b: usize, seen: &mut Vec<(usize, u32, u32)>| {
            let (va, vb) = (cells.get(a), cells.get(b));
            if va == vb {
                return false;
            }
            let (hi, lo, vh, vl) = if va > vb { (a, b, va, vb) } else { (b, a, vb, va) };
            let m = (u64::from(vh - vl) * spread / 512).min(u64::from(cap - vl)) as u32;
            if m == 0 {
                return false;
            }
            cells.set(hi, vh - m);
            cells.set(lo, vl + m);
            if watch {
                seen.push((hi, vh, vh - m));
                seen.push((lo, vl, vl + m));
            }
            true
        };
        for i in 0..nx {
            let a = j * nx + i;
            if i + 1 < nx {
                any |= pair(a, a + 1, &mut seen);
            }
            if j + 1 < nz {
                any |= pair(a, a + nx, &mut seen);
            }
        }
        if any {
            rt.versions[s] += 1;
            rt.dirty = true;
            let r = [0, j, nx - 1, (j + 1).min(nz - 1)];
            rt.changed[s] = Some(match rt.changed[s] {
                None => r,
                Some(c) => [0, c[1].min(r[1]), nx - 1, c[3].max(r[3])],
            });
        }
    }
    for (i, old, new) in seen {
        let a = At {
            tile: k,
            i,
            g: [0, 0],
        };
        for t in en.defs[s].thresholds.iter().copied() {
            if (old < t) != (new < t) {
                cr.push(id, s, centre(en, &en.defs[s], &a), t, new >= t);
            }
        }
    }
    // Pairs across the tile's right and lower edges.
    if let Some(t) = right_tile {
        let a = At {
            tile: k,
            i: j * nx + nx - 1,
            g: [0, 0],
        };
        even(
            cr,
            id,
            en,
            s,
            &a,
            &At {
                tile: t,
                i: j * nx,
                g: [0, 0],
            },
        );
    }
    if j + 1 == nz
        && let Some(t) = down_tile
    {
        for i in 0..nx {
            let a = At {
                tile: k,
                i: j * nx + i,
                g: [0, 0],
            };
            even(
                cr,
                id,
                en,
                s,
                &a,
                &At {
                    tile: t,
                    i,
                    g: [0, 0],
                },
            );
        }
    }
}

fn even(cr: &mut Crossings, id: u64, en: &mut Entry, s: usize, a: &At, b: &At) {
    let get = |en: &Entry, x: &At| en.tiles.get(&x.tile).map_or(0, |t| t.cells[s].get(x.i));
    let (va, vb) = (get(en, a), get(en, b));
    if va == vb {
        return;
    }
    let (hi, lo, vh, vl) = if va > vb { (a, b, va, vb) } else { (b, a, vb, va) };
    let d = &en.defs[s];
    let share = u64::from(vh - vl) * u64::from(d.spread) / 512;
    let m = share.min(u64::from(d.cap - vl)) as u32;
    if m == 0 {
        return;
    }
    set_cell(cr, id, en, s, hi, vh - m);
    set_cell(cr, id, en, s, lo, vl + m);
}

/// Counts for operations and tests.
#[derive(Debug, Clone, Default, PartialEq, serde::Serialize)]
pub struct StoresInfo {
    pub stores: Vec<StoreInfo>,
    pub tiles_loaded: usize,
    pub tiles_made: usize,
    /// Bytes of the loaded arrays.
    pub bytes: usize,
    pub dropped_events: u64,
}

#[derive(Debug, Clone, Default, PartialEq, serde::Serialize)]
pub struct StoreInfo {
    pub name: String,
    pub cap: u32,
    pub cell_m: f64,
    pub cells_per_tile: [usize; 2],
    pub spread: u32,
    pub started: u64,
    pub given: u64,
    pub taken: u64,
    /// `started + given - taken`: every made tile's amounts.
    pub total: u64,
    /// The amounts of the loaded tiles (equal to `total` when every made tile is loaded).
    pub loaded_sum: u64,
}

/// What the stores of ground `id` hold; `None` before they are built.
pub fn info(world: &mut World, id: u64) -> Option<StoresInfo> {
    sync(world);
    let sw = world.get_resource::<StoreWorld>()?;
    let en = sw.entries.get(&id)?;
    let stores = en
        .defs
        .iter()
        .enumerate()
        .map(|(s, d)| {
            let l = en.ledgers[s];
            StoreInfo {
                name: d.name.clone(), // the report owns its text
                cap: d.cap,
                cell_m: d.cell_mm as f64 / 1000.0,
                cells_per_tile: d.n,
                spread: d.spread,
                started: l.started,
                given: l.given,
                taken: l.taken,
                total: (l.started + l.given).saturating_sub(l.taken),
                loaded_sum: en.tiles.values().map(|t| t.cells[s].sum()).sum(),
            }
        })
        .collect();
    Some(StoresInfo {
        stores,
        tiles_loaded: en.tiles.len(),
        tiles_made: en.made.len(),
        bytes: en
            .tiles
            .values()
            .map(|t| {
                t.cells.iter().map(Cells::bytes).sum::<usize>()
                    + t.base.iter().flatten().map(Cells::bytes).sum::<usize>()
            })
            .sum(),
        dropped_events: sw.dropped_events,
    })
}

/// Reads store `name` over a rectangle into `out` (see [`engine_core::ground::StoreReadFn`]);
/// `entity` picks the ground, else the first with the store.
pub fn read(world: &World, entity: Option<u64>, name: &str, r: &GroundRead, out: &mut [u64]) -> usize {
    let n = r.len().min(out.len());
    out[..n].fill(0);
    let Some(sw) = world.get_resource::<StoreWorld>() else {
        return 0;
    };
    let mut on = 0;
    let c = r.cell_mm.max(1);
    for (id, en) in &sw.entries {
        if entity.is_some_and(|e| e != *id) {
            continue;
        }
        let Some(s) = en.defs.iter().position(|d| d.name == name) else {
            continue;
        };
        for j in 0..r.rows {
            for i in 0..r.columns {
                let at = j * r.columns + i;
                if at >= n || out[at] != 0 {
                    continue;
                }
                let x = r.x_mm + i as i64 * c + c / 2;
                let z = r.z_mm + j as i64 * c + c / 2;
                if let Some(a) = cell_at(en, &en.defs[s], x, z)
                    && let Some(t) = en.tiles.get(&a.tile)
                {
                    out[at] = u64::from(t.cells[s].get(a.i));
                    on += 1;
                }
            }
        }
    }
    on
}

/// The version of store `name`'s tile at a point (0 off the stores).
pub fn version(world: &World, name: &str, x_mm: i64, z_mm: i64) -> u64 {
    let Some(sw) = world.get_resource::<StoreWorld>() else {
        return 0;
    };
    for en in sw.entries.values() {
        let Some(s) = en.defs.iter().position(|d| d.name == name) else {
            continue;
        };
        if let Some(a) = cell_at(en, &en.defs[s], x_mm, z_mm)
            && let Some(t) = en.tiles.get(&a.tile)
        {
            return t.versions[s];
        }
    }
    0
}

/// Appends store `name`'s changed rectangles of this tick.
pub fn changed(world: &World, name: &str, out: &mut Vec<GroundRect>) {
    let Some(sw) = world.get_resource::<StoreWorld>() else {
        return;
    };
    for en in sw.entries.values() {
        let Some(s) = en.defs.iter().position(|d| d.name == name) else {
            continue;
        };
        let c = en.defs[s].cell_mm;
        for (k, t) in &en.tiles {
            if let Some(r) = t.changed[s] {
                let x = en.shape.origin_mm[0] + i64::from(k.0) * en.shape.tile_mm[0] + r[0] as i64 * c;
                let z = en.shape.origin_mm[2] + i64::from(k.1) * en.shape.tile_mm[1] + r[1] as i64 * c;
                out.push(GroundRect {
                    x_mm: x,
                    z_mm: z,
                    width_mm: (r[2] - r[0] + 1) as i64 * c,
                    depth_mm: (r[3] - r[1] + 1) as i64 * c,
                });
            }
        }
    }
}

fn seam_read(world: &World, name: &str, r: &GroundRead, out: &mut [u64]) -> usize {
    read(world, None, name, r, out)
}

fn seam_version(world: &World, name: &str, x: i64, z: i64) -> u64 {
    version(world, name, x, z)
}

fn seam_changed(world: &World, name: &str, out: &mut Vec<GroundRect>) {
    changed(world, name, out);
}

fn seam_edit(world: &mut World, e: &StoreEdit) -> Result<u64, String> {
    edit(world, None, e)
}

/// The stores' part functions: each made tile's strings are the part `<entity>_<x>_<z>`,
/// so a save after a change in ten tiles writes ten parts (decision 0579).
pub const PARTS: PartFns = PartFns {
    name: "ground_stores",
    split,
    join,
};

fn part_key(id: u64, tile: &Value) -> Option<String> {
    let x = tile.get("x")?.as_u64()?;
    let z = tile.get("z")?.as_u64()?;
    Some(format!("{id}_{x}_{z}"))
}

fn tile_lists(scene: &mut Scene) -> impl Iterator<Item = (u64, &mut Vec<Value>)> {
    scene.entities.iter_mut().filter_map(|e| {
        let list = e
            .components
            .get_mut("GroundStores")?
            .get_mut("tiles")?
            .as_array_mut()?;
        Some((e.id, list))
    })
}

/// Moves each tile's strings into a part, leaving an empty list in the scene.
fn split(scene: &mut Scene, out: &mut Vec<Part>) {
    for (id, list) in tile_lists(scene) {
        for tile in list.iter_mut() {
            let Some(key) = part_key(id, tile) else {
                continue;
            };
            let Some(Value::Array(amounts)) = tile.get_mut("amounts") else {
                continue;
            };
            if amounts.is_empty() {
                continue;
            }
            let mut bytes = Vec::new();
            for a in amounts.iter() {
                if let Some(s) = a.as_str() {
                    if !bytes.is_empty() {
                        bytes.push(b'\n');
                    }
                    bytes.extend_from_slice(s.as_bytes());
                }
            }
            amounts.clear();
            out.push(Part {
                key,
                version: 0,
                bytes,
            });
        }
    }
}

/// Puts each part's strings back into its tile; the strings are the same at every save
/// version.
fn join(scene: &mut Scene, parts: Vec<Part>, _migrate: &PartMigrate) -> engine_core::Result<()> {
    // The map's key is a copy of the part's short key; the bytes move, never copied.
    let mut by_key: BTreeMap<String, Part> = parts.into_iter().map(|p| (p.key.clone(), p)).collect();
    for (id, list) in tile_lists(scene) {
        for tile in list.iter_mut() {
            let Some(k) = part_key(id, tile) else {
                continue;
            };
            let Some(part) = by_key.remove(&k) else {
                continue;
            };
            let text = String::from_utf8(part.bytes).map_err(|_| {
                Diagnostic::error(codes::PART, format!("ground store part `{k}` is not UTF-8"))
            })?;
            let amounts: Vec<Value> = text.split('\n').map(|s| Value::String(s.to_owned())).collect();
            if let Some(slot) = tile.get_mut("amounts") {
                *slot = Value::Array(amounts);
            }
        }
    }
    if let Some(k) = by_key.keys().next() {
        return Err(Diagnostic::error(
            codes::PART,
            format!("ground store part `{k}` names no tile in the save"),
        )
        .fix("the save is damaged; load its backup or another slot")
        .into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn def(cap: u32) -> Def {
        Def {
            name: "ore".into(),
            cap,
            wide: cap > 65535,
            cell_mm: 8000,
            n: [4, 3],
            spread: 0,
            cm3: 0,
            thresholds: Vec::new(),
            start: StoreStart::default(),
        }
    }

    #[test]
    fn amounts_round_trip_as_strings_and_equal_starts_write_nothing() {
        for cap in [100, 1_000_000] {
            let d = def(cap);
            let mut cells = Cells::new(d.wide, 12);
            assert_eq!(encode(&d, &cells, None), None);
            cells.set(0, 7);
            cells.set(11, cap);
            let text = encode(&d, &cells, None).unwrap();
            assert!(text.starts_with("ore:"));
            let mut rt = TileRt {
                cells: vec![Cells::new(d.wide, 12)],
                base: vec![None],
                versions: vec![0],
                changed: vec![None],
                dirty: false,
            };
            let defs = vec![d];
            decode(&defs, &mut rt, &text).unwrap();
            assert_eq!(rt.cells[0], cells);
            assert!(decode(&defs, &mut rt, "gold:AA").is_err());
            assert!(decode(&defs, &mut rt, "ore").is_err());
        }
    }

    #[test]
    fn small_caps_use_two_bytes_a_cell() {
        assert_eq!(Cells::new(false, 128 * 128).bytes(), 32 * 1024);
        assert_eq!(Cells::new(true, 4).bytes(), 16);
    }
}
