//! Water in the air as a counted store (package WLD-23, decisions 0802 to 0804): with the
//! resource [`WeatherWater`] beside `Weather`, each weather cell holds vapour and cloud water as
//! whole cubic centimetres, traded with a fluid field in exact amounts, so a world's lakes can
//! come from its weather and go back to it.
//!
//! At the end of every pass, in one visit of the grid ([`finish_flat`]):
//! 1. Vapour and cloud water move with the pass's wind by integer upwind fluxes per face, cut
//!    into sub-steps so no face moves more than a quarter of a cell's store. The grid wraps
//!    (what leaves one edge enters the opposite one), so nothing leaves and a steady wind does
//!    not pile the air's water on one wall; the fluid field under it keeps its walls.
//! 2. Capacity follows warmth through a pinned table ([`SAT_MG`]). Vapour over the recipe's
//!    `condense` share of it (lowered by low pressure, `lift`) becomes cloud at
//!    `condense_rate`; cloud over `rain_at` of a full cloud (`cloud_full_mm`) rains out at
//!    `drain_rate`; cloud under it clears back to vapour at `clear_rate`.
//! 3. Open water under the cell evaporates by its wet area, the air's dryness, warmth and wind
//!    (`evaporate_mm_day`, `evaporate_wind`), never more than the air has room for or the
//!    water there. Rain is given to the fluid under the cell. Both go through one
//!    `FluidBulk::trade` call; what the field could not take stays in the cloud.
//! 4. The cell's humidity, cloud and rain are then derived from the stores, so clouds, rain
//!    drawing, reads and watches keep working.
//!
//! Nothing is traded in the middle of a pass, so a load mid-pass continues exactly. The joint
//! total (vapour + cloud + the field's water) changes only by the field's own sources, sinks
//! and edges: equal, not close ([`totals`]).
//!
//! Ownership in C terms: [`WeatherWater`] and [`WeatherWaterState`] are scene data the ECS
//! world owns; the runtime [`Counted`] (two `Vec<u64>` and scratch arrays) lives inside the
//! weather grid and is borrowed mutably only by the end of a pass, on one thread.

use crate::codec;
use crate::step::{self, Airs};
use crate::{CLOUD, HUMID, RAIN, TEMP, WX, WZ, WeatherGrid, WeatherState};
use bevy_ecs::prelude::*;
use bevy_reflect::Reflect;
use engine_core::module::{BulkGrid, FluidBulk};

/// Saturation vapour density, mg per cubic metre, per whole degree C from -60 to +60 (Magnus
/// over water, worked out once and stored, so no machine computes an `exp`).
pub const SAT_MG: [u32; 121] = [
    19, 22, 25, 28, 31, 35, 39, 44, 49, 55, 62, 69, 77, 86, 95, 106, 117, 130, 144, 159, 176, 195, 215, 236,
    260, 286, 315, 346, 379, 415, 455, 498, 544, 594, 648, 707, 770, 838, 912, 991, 1076, 1168, 1267, 1373,
    1486, 1608, 1739, 1879, 2029, 2190, 2361, 2545, 2741, 2949, 3172, 3410, 3663, 3933, 4219, 4524, 4849,
    5193, 5559, 5947, 6358, 6794, 7256, 7746, 8264, 8812, 9391, 10003, 10650, 11333, 12054, 12814, 13616,
    14461, 15351, 16288, 17274, 18311, 19402, 20549, 21754, 23020, 24348, 25743, 27205, 28739, 30346, 32031,
    33795, 35642, 37575, 39597, 41712, 43923, 46234, 48648, 51169, 53801, 56548, 59414, 62402, 65518, 68766,
    72149, 75674, 79343, 83163, 87138, 91273, 95573, 100044, 104690, 109518, 114533, 119741, 125147, 130758,
];

/// Most sub-steps of the carry in one pass; past it each face moves at most a quarter of a
/// store per sub-step anyway, so the total still holds (the wind just carries less far).
pub const MAX_SUB: u32 = 64;
/// A face's share per sub-step, in 1/65536 (a quarter: four faces can never take more than a
/// cell holds).
const QUARTER: i64 = 1 << 14;

/// Counting is on for the flat weather (`Weather`) and trades with one fluid field.
#[derive(Resource, Reflect, Debug, Clone, PartialEq, Default)]
pub struct WeatherWater {
    /// Scene id of the fluid field it trades with; 0: the field with the lowest id.
    pub field: u64,
    /// Fluid type that evaporates and rains; "": water.
    pub kind: String,
    /// Depth a cell holds back, micrometres over its area: rain that fell and evaporation it
    /// is owed wait in the cell until either reaches this, then go in one trade. 0: every
    /// pass.
    pub hold_um: u32,
    /// Rain onto water at rest and evaporation from it are laid down evenly over each whole
    /// calm lake or sea, which stays asleep (`BulkGrid::calm`); moving water and land trade
    /// as without it. Off: every place trades its own share and wakes.
    pub calm: bool,
}

/// The fields of a counted state, flat ([`WeatherWaterState`], a resource) or round
/// ([`WorldWeatherWaterState`], a component on the world's entity), and the borrowed
/// [`Saved`] view the loader reads either through.
macro_rules! water_state {
    ($(#[$m:meta])* $name:ident, $kind:ident) => {
        $(#[$m])*
        #[derive($kind, Reflect, Debug, Clone, PartialEq, Default)]
        pub struct $name {
            /// Vapour per cell, cm3, one string per 16 rows ([`codec::encode_u64`]); empty:
            /// start from the cells' humidity.
            pub vapour: Vec<String>,
            /// Cloud water per cell, cm3, as `vapour`.
            pub cloud: Vec<String>,
            /// Rain that fell and waits for its trade (`hold_um`), cm3, as `vapour`; empty:
            /// none.
            pub held_rain: Vec<String>,
            /// Evaporation the air is owed and waits for its trade, cm3, as `vapour`; empty:
            /// none. Still in the fluid field until it is taken.
            pub owed_vapour: Vec<String>,
            /// Vapour the air started with, cm3.
            pub started_cm3: u64,
            /// Taken from the field since the start, cm3.
            pub evaporated_cm3: u64,
            /// Given to the field since the start, cm3.
            pub rained_cm3: u64,
            /// The same two for the last pass.
            pub last_evaporated_cm3: u64,
            pub last_rained_cm3: u64,
            /// Sub-steps the last pass's carry took.
            pub sub_steps: u32,
        }

        impl $name {
            fn view(&self) -> Saved<'_> {
                Saved {
                    stores: [&self.vapour, &self.cloud, &self.held_rain, &self.owed_vapour],
                    books: Books {
                        started: self.started_cm3,
                        evaporated: self.evaporated_cm3,
                        rained: self.rained_cm3,
                        last_evaporated: self.last_evaporated_cm3,
                        last_rained: self.last_rained_cm3,
                        sub_steps: self.sub_steps,
                    },
                }
            }

            fn of(c: &Counted, size: [usize; 2]) -> Self {
                let blocks = codec::blocks(size[1]);
                let text = |v: &[u64]| -> Vec<String> {
                    (0..blocks).map(|b| codec::encode_u64(v, size[0], b)).collect()
                };
                // Held rain and owed vapour are left out while there is none (every pass
                // with `hold_um` 0), so such a scene reads as before.
                let sparse = |v: &[u64]| if v.iter().all(|x| *x == 0) { Vec::new() } else { text(v) };
                let b = c.books;
                $name {
                    vapour: text(&c.vapour),
                    cloud: text(&c.cloud),
                    held_rain: sparse(&c.held),
                    owed_vapour: sparse(&c.owed),
                    started_cm3: b.started,
                    evaporated_cm3: b.evaporated,
                    rained_cm3: b.rained,
                    last_evaporated_cm3: b.last_evaporated,
                    last_rained_cm3: b.last_rained,
                    sub_steps: b.sub_steps,
                }
            }
        }
    };
}

water_state!(
    /// The counted stores and their books. Scene data, saved and hashed; the text is written
    /// when the world is read as a scene.
    WeatherWaterState,
    Resource
);

/// Runtime stores. Built from [`WeatherWaterState`] at load; not simulation state itself.
#[derive(Debug, Clone, Default)]
pub struct Counted {
    field: Option<u64>,
    kind: String,
    pub vapour: Vec<u64>,
    pub cloud: Vec<u64>,
    /// Rain that fell and waits for the cell's trade, cm3 (part of the air's water).
    pub held: Vec<u64>,
    /// Evaporation owed to the cell, cm3 (still in the fluid field).
    pub owed: Vec<u64>,
    /// `hold_um` as cm3 per cell (micrometres times square metres); 0: trade every pass.
    hold_cm3: u64,
    /// Trade over calm bodies evenly (`calm`).
    pub(crate) calm: bool,
    pub books: Books,
    // Scratch reused every pass, so a pass allocates nothing after the first.
    cap: Vec<u64>,
    take: Vec<u64>,
    give: Vec<u64>,
    rain: Vec<u64>,
    delta: Vec<[i64; 2]>,
    qx: Vec<i64>,
    qz: Vec<i64>,
    read: Vec<[u64; 3]>,
    cap_part: Vec<u64>,
    moved: Vec<[u64; 2]>,
    /// A round world's faces between cells, listed once at load; empty on a flat grid.
    pairs: Vec<Pair>,
    /// Each pair's share per sub-step (1/65536, sign: from `a` to `b`), from the winds of the
    /// pass being worked out, which the carry follows while the next one is.
    q: Vec<i64>,
    /// Sub-steps of `q` this pass, and how many are done: a round world's carry is spread
    /// over the pass's slices (both follow from the saved grid and row, so nothing is saved).
    sub: u32,
    carried: u32,
}

/// The face between strip cells `a < b` of a round world: `da` is the step from `a` that
/// reaches `b`, `db` the step from `b` back (`engine_core::round::STEPS` order: +s, -s, +t,
/// -t). Across an edge of the cube the two cells' axes differ, so each reads its own wind
/// along its own step.
#[derive(Debug, Clone, Copy)]
struct Pair {
    a: u32,
    b: u32,
    da: u8,
    db: u8,
}

/// The ledger numbers of [`WeatherWaterState`].
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Books {
    pub started: u64,
    pub evaporated: u64,
    pub rained: u64,
    pub last_evaporated: u64,
    pub last_rained: u64,
    pub sub_steps: u32,
}

/// Saturation vapour density at `t_c` degrees C, mg/m3, blended between whole degrees.
pub fn sat_mg(t_c: f64) -> f64 {
    let t = t_c.clamp(-60.0, 60.0) + 60.0;
    let i = (t as usize).min(119);
    let f = t - i as f64;
    let (a, b) = (f64::from(SAT_MG[i]), f64::from(SAT_MG[i + 1]));
    a + (b - a) * f
}

/// Whole cm3, at least 0 and at most `most`.
fn part(v: f64, most: u64) -> u64 {
    (step::round64(v).max(0) as u64).min(most)
}

/// Builds the stores at load, when the scene has [`WeatherWater`]. Empty saved stores start
/// from each cell's humidity at its warmth.
pub fn load_flat(world: &mut World, grid: &mut WeatherGrid) -> Result<(), String> {
    let Some(w) = world.get_resource::<WeatherWater>().cloned() else {
        grid.water = None;
        return Ok(());
    };
    let area = f64::from(grid.cell_m) * f64::from(grid.cell_m);
    let c = {
        let state = world
            .get_resource::<WeatherWaterState>()
            .map(WeatherWaterState::view);
        let field = (w.field != 0).then_some(w.field);
        let mut c = build(
            field,
            w.kind,
            &grid.cur,
            [grid.nx, grid.nz],
            area,
            grid.recipe.air_depth_m,
            state,
        )?;
        c.hold_cm3 = hold_cm3(w.hold_um, area);
        c.calm = w.calm;
        c
    };
    if !world.contains_resource::<WeatherWaterState>() {
        world.insert_resource(WeatherWaterState::default());
    }
    let mut c = c;
    let g = BulkGrid {
        origin: grid.origin,
        cell_m: grid.cell_m,
        n: [grid.nx as u32, grid.nz as u32],
        faces: 0,
        calm: c.calm,
    };
    prepare(world, &mut c, &g);
    grid.water = Some(c);
    Ok(())
}

/// With `calm`, a trade of nothing at load, so the fluid finds its calm bodies and the
/// grid's places then, while the scene loads, and not on the first pass's last tick. It
/// moves no water; without a fluid field yet it does nothing (the first trade finds them).
pub fn prepare(world: &mut World, c: &mut Counted, g: &BulkGrid) {
    if !c.calm {
        return;
    }
    let Some(b) = world.get_resource::<FluidBulk>().copied() else {
        return;
    };
    let n = g.n[0] as usize * g.n[1] as usize;
    c.take.clear();
    c.take.resize(n, 0);
    c.give.clear();
    c.give.resize(n, 0);
    // Nothing moves either way, so a refusal (no field yet) changes nothing.
    let _ = (b.trade)(world, c.field, &c.kind, g, &c.take, &c.give, &mut c.moved);
}

/// Saved stores as the scene holds them (borrowed from the resource or the component):
/// vapour, cloud, held rain, owed vapour.
struct Saved<'a> {
    stores: [&'a [String]; 4],
    books: Books,
}

/// `hold_um` over a cell of `area` square metres, cm3.
fn hold_cm3(hold_um: u32, area: f64) -> u64 {
    part(f64::from(hold_um) * area, u64::MAX)
}

/// The stores of a grid `size[0]` cells wide and `size[1]` rows deep, from the saved state,
/// or from the cells' humidity when the state is absent or empty.
fn build(
    field: Option<u64>,
    kind: String,
    cells: &[crate::Cell],
    size: [usize; 2],
    area: f64,
    depth: f64,
    state: Option<Saved>,
) -> Result<Counted, String> {
    let n = cells.len();
    let mut c = Counted {
        field,
        kind,
        vapour: vec![0; n],
        cloud: vec![0; n],
        held: vec![0; n],
        owed: vec![0; n],
        ..Counted::default()
    };
    capacities(cells, area, depth, &mut c.cap);
    match state {
        Some(s) if !(s.stores[0].is_empty() && s.stores[1].is_empty()) => {
            let want = codec::blocks(size[1]);
            let [v, cl, h, o] = s.stores;
            if v.len() != want || cl.len() != want {
                return Err(format!("vapour and cloud need {want} row blocks each"));
            }
            // Held rain and owed vapour are left out when there is none.
            for (texts, to) in [
                (v, &mut c.vapour),
                (cl, &mut c.cloud),
                (h, &mut c.held),
                (o, &mut c.owed),
            ] {
                if !texts.is_empty() && texts.len() != want {
                    return Err(format!("the stores need {want} row blocks each"));
                }
                for t in texts {
                    codec::decode_u64(to, size[0], t)?;
                }
            }
            c.books = s.books;
        }
        _ => {
            for (i, cell) in cells.iter().enumerate() {
                let h = f64::from(cell[HUMID].clamp(0, 1000)) / 1000.0;
                c.vapour[i] = part(c.cap[i] as f64 * h, u64::MAX);
            }
            c.books.started = c.vapour.iter().sum();
        }
    }
    Ok(c)
}

/// Vapour each cell can hold at its warmth, cm3: `sat * air_depth * area / 1000`.
fn capacities(cells: &[crate::Cell], area: f64, depth: f64, cap: &mut Vec<u64>) {
    let k = depth * area / 1000.0;
    cap.clear();
    cap.extend(
        cells
            .iter()
            .map(|c| part(sat_mg(f64::from(c[TEMP]) / 100.0) * k, u64::MAX).max(1)),
    );
}

/// The end of a pass in counted mode, on the new grid `grid.next` before it becomes the
/// finished one: carry, phase changes, the trade with the fluid field, derived values.
pub fn finish_flat(world: &mut World, grid: &mut WeatherGrid, state: &WeatherState) {
    let Some(mut c) = grid.water.take() else {
        return;
    };
    let (nx, nz) = (grid.nx, grid.nz);
    let cell_m = f64::from(grid.cell_m);
    // 1. Carry with this pass's wind.
    let sub = faces(grid, &mut c.qx, &mut c.qz);
    c.books.sub_steps = sub;
    for _ in 0..sub {
        carry(&mut c.vapour, &mut c.cloud, &c.qx, &c.qz, nx, nz, &mut c.delta);
    }
    let airs = Airs::new(&grid.recipe, &state.centres);
    let (ox, oz) = (grid.origin[0] as f64, grid.origin[1] as f64);
    let pressure = |i: usize| {
        let (x, z) = ((i % nx) as f64, (i / nx) as f64);
        airs.at(ox + (x + 0.5) * cell_m, oz + (z + 0.5) * cell_m).0
    };
    let g = BulkGrid {
        origin: grid.origin,
        cell_m: grid.cell_m,
        n: [nx as u32, nz as u32],
        faces: 0,
        calm: c.calm,
    };
    let at = Pass {
        recipe: &grid.recipe,
        dt: grid.dt,
        area: cell_m * cell_m,
        grid: g,
    };
    settle(world, &mut c, &mut grid.next, &at, pressure, true);
    grid.water = Some(c);
}

/// What the steps after the carry need to know about a pass.
struct Pass<'a> {
    recipe: &'a crate::recipe::Recipe,
    /// Weather seconds of the pass.
    dt: f64,
    /// A cell's area, m2 (nominal on a round world: every cell counts as `cell_m` squared).
    area: f64,
    grid: BulkGrid,
}

/// Steps 2 to 4 of a pass on carried stores, flat or round alike: phase changes at the new
/// cells' warmth and `pressure` (hPa from the mean, per cell), the one trade with the fluid
/// field, the books, and the cells' humidity, cloud and rain from the stores.
///
/// Rain leaves the cloud as it falls and waits in `held`; evaporation the dry air would take
/// is added to `owed`. A cell trades (gives what it holds, takes what it is owed) once
/// either reaches `hold_cm3`, so water at rest under it is left asleep between trades; with
/// `hold_cm3` 0 every cell trades every pass. What the field could not give or take is
/// dropped from `owed` and kept in `held`.
/// Adds the evaporation the air would take from what lies under grid cells `from..` (`cells`
/// is that run of the grid being worked out: its warmth and wind) to what they are owed.
/// Returns whether the field could be read.
fn owe(world: &mut World, c: &mut Counted, cells: &[crate::Cell], from: usize, at: &Pass) -> bool {
    let Some(b) = world.get_resource::<FluidBulk>().copied() else {
        return false;
    };
    let to = from + cells.len();
    let r = at.recipe;
    if (b.read)(world, c.field, &c.kind, &at.grid, from..to, &mut c.read).is_err()
        || c.read.len() != cells.len()
    {
        return false;
    }
    capacities(cells, at.area, r.air_depth_m, &mut c.cap_part);
    let base = r.evaporate_mm_day / 86_400.0 * 1000.0 * at.dt / 1e4 / sat_mg(20.0);
    for (j, cell) in cells.iter().enumerate() {
        let i = from + j;
        let [wet, _, vol] = c.read[j];
        let cap = c.cap_part[j];
        let air = c.vapour[i] + c.owed[i];
        if wet > 0 && vol > c.owed[i] && air < cap {
            let dry = 1.0 - air as f64 / cap as f64;
            let (wx, wz) = (f64::from(cell[WX]) / 1000.0, f64::from(cell[WZ]) / 1000.0);
            let wind = 1.0 + r.evaporate_wind * (wx * wx + wz * wz).sqrt();
            let warm = sat_mg(f64::from(cell[TEMP]) / 100.0);
            let want = base * dry * wind * warm * wet as f64;
            c.owed[i] += part(want, (cap - air).min(vol - c.owed[i]));
        }
    }
    true
}

fn settle(
    world: &mut World,
    c: &mut Counted,
    cells: &mut [crate::Cell],
    at: &Pass,
    pressure: impl Fn(usize) -> f64,
    owe_now: bool,
) {
    let n = cells.len();
    let r = at.recipe;
    let (dt, area) = (at.dt, at.area);
    // 2. Phase changes at this pass's warmth and pressure.
    capacities(cells, area, r.air_depth_m, &mut c.cap);
    let frac = |rate: f64| (rate * dt).min(1.0);
    let (cond, drain, clear) = (frac(r.condense_rate), frac(r.drain_rate), frac(r.clear_rate));
    let full = (r.cloud_full_mm * area * 1000.0).max(1.0);
    let rain_at = r.rain_at / 1000.0 * full;
    // `rain` is this pass's fall (for the cells' rain rate); `take` and `give` the trade.
    for v in [&mut c.rain, &mut c.take, &mut c.give] {
        v.clear();
        v.resize(n, 0);
    }
    for i in 0..n {
        let p = pressure(i);
        let cap = c.cap[i] as f64;
        let thr = ((r.condense - r.lift * (-p).max(0.0)) / 1000.0).max(0.0) * cap;
        let v = c.vapour[i] as f64;
        if v > thr {
            let m = part((v - thr) * cond, c.vapour[i]);
            c.vapour[i] -= m;
            c.cloud[i] += m;
        }
        let cl = c.cloud[i] as f64;
        if cl > rain_at {
            let m = part((cl - rain_at) * drain, c.cloud[i]);
            c.cloud[i] -= m;
            c.held[i] += m;
            c.rain[i] = m;
        } else if (c.vapour[i] as f64) < thr {
            let room = thr - c.vapour[i] as f64;
            let m = part((cl * clear).min(room), c.cloud[i]);
            c.cloud[i] -= m;
            c.vapour[i] += m;
        }
    }
    // 3. Evaporation owed, from what lies under each cell (a round world owes in the pass's
    // slices, `owe_round`); the cells that are due trade (the rest pass 0 and 0, which the
    // field skips).
    let read = !owe_now || owe(world, c, cells, 0, at);
    let bulk = world.get_resource::<FluidBulk>().copied();
    let g = &at.grid;
    let mut traded = false;
    if read && let Some(b) = bulk {
        let hold = c.hold_cm3.max(1);
        for i in 0..n {
            if c.held[i].max(c.owed[i]) >= hold {
                c.take[i] = c.owed[i];
                c.give[i] = c.held[i];
            }
        }
        traded = (b.trade)(world, c.field, &c.kind, g, &c.take, &c.give, &mut c.moved).is_ok()
            && c.moved.len() == n;
    }
    // 4. Books and derived values.
    let (mut up, mut down) = (0u64, 0u64);
    for (i, cell) in cells.iter_mut().enumerate() {
        if traded && (c.take[i] > 0 || c.give[i] > 0) {
            let [taken, given] = c.moved[i];
            c.vapour[i] += taken;
            c.owed[i] = 0;
            c.held[i] -= given.min(c.held[i]);
            up += taken;
            down += given;
        }
        cell[HUMID] = (c.vapour[i].saturating_mul(1000) / c.cap[i]).min(1000) as i32;
        cell[CLOUD] = step::round(c.cloud[i] as f64 * 1000.0 / full).clamp(0, 1000);
        cell[RAIN] = step::round(c.rain[i] as f64 * 1000.0 / (area * dt.max(1e-9)));
    }
    c.books.evaporated += up;
    c.books.rained += down;
    c.books.last_evaporated = up;
    c.books.last_rained = down;
}

/// Each face's share per sub-step (1/65536, sign: toward +X or +Z) from the mean wind of its
/// two cells in the new grid; returns the sub-steps the fastest face needs (1 to [`MAX_SUB`]).
/// The grid wraps: face `x` of a row joins cell `x` to cell `x + 1`, the last to the first, so
/// a steady wind over a flat map carries water round instead of piling it on one edge, and
/// nothing leaves.
fn faces(grid: &WeatherGrid, qx: &mut Vec<i64>, qz: &mut Vec<i64>) -> u32 {
    let (nx, nz) = (grid.nx, grid.nz);
    let k = grid.dt / f64::from(grid.cell_m) / 2000.0;
    let cells = &grid.next;
    let share_x = |z: usize, x: usize| {
        let (a, b) = (z * nx + x, z * nx + (x + 1) % nx);
        f64::from(cells[a][WX] + cells[b][WX]) * k
    };
    let share_z = |z: usize, x: usize| {
        let (a, b) = (z * nx + x, ((z + 1) % nz) * nx + x);
        f64::from(cells[a][WZ] + cells[b][WZ]) * k
    };
    let mut most = 0.0f64;
    for z in 0..nz {
        for x in 0..nx {
            most = most.max(share_x(z, x).abs()).max(share_z(z, x).abs());
        }
    }
    let quarters = most * 4.0;
    let mut sub = quarters as u32;
    if f64::from(sub) < quarters {
        sub += 1;
    }
    let sub = sub.clamp(1, MAX_SUB);
    let to_q = |s: f64| i64::from(step::round(s / f64::from(sub) * 65536.0)).clamp(-QUARTER, QUARTER);
    qx.clear();
    qz.clear();
    for z in 0..nz {
        for x in 0..nx {
            // A single column or row has no face to cross.
            qx.push(if nx > 1 { to_q(share_x(z, x)) } else { 0 });
            qz.push(if nz > 1 { to_q(share_z(z, x)) } else { 0 });
        }
    }
    sub
}

/// One sub-step of the carry for both stores: every face's flux from the store upwind of it,
/// worked out from the stores as they stood, then applied. Each cell gives at most a quarter
/// through each of its four faces, so no store goes below 0 and the sums are unchanged.
fn carry(
    a: &mut [u64],
    b: &mut [u64],
    qx: &[i64],
    qz: &[i64],
    nx: usize,
    nz: usize,
    delta: &mut Vec<[i64; 2]>,
) {
    delta.clear();
    delta.resize(a.len(), [0; 2]);
    // Shares are at most 2^14, so `v * q` fits in 128 bits and the flux, at most v / 4, in 64.
    let share = |v: u64, q: u64| ((u128::from(v) * u128::from(q)) >> 16) as i64;
    let mut flow = |from: usize, to: usize, q: i64| {
        let q = q.unsigned_abs();
        let (fa, fb) = (share(a[from], q), share(b[from], q));
        delta[from][0] -= fa;
        delta[from][1] -= fb;
        delta[to][0] += fa;
        delta[to][1] += fb;
    };
    for z in 0..nz {
        let north_row = ((z + 1) % nz) * nx;
        for x in 0..nx {
            let i = z * nx + x;
            let east = if x + 1 == nx { z * nx } else { i + 1 };
            let north = north_row + x;
            match qx[i].signum() {
                1 => flow(i, east, qx[i]),
                -1 => flow(east, i, qx[i]),
                _ => {}
            }
            match qz[i].signum() {
                1 => flow(i, north, qz[i]),
                -1 => flow(north, i, qz[i]),
                _ => {}
            }
        }
    }
    for ((va, vb), d) in a.iter_mut().zip(b.iter_mut()).zip(delta.iter()) {
        *va = va.wrapping_add_signed(d[0]);
        *vb = vb.wrapping_add_signed(d[1]);
    }
}

/// Writes the stores' text and books into [`WeatherWaterState`] (when the world is read as a
/// scene).
pub fn flush_flat(world: &mut World) {
    let Some(grid) = world.get_resource::<WeatherGrid>() else {
        return;
    };
    let Some(c) = grid.water.as_ref() else {
        return;
    };
    let next = WeatherWaterState::of(c, [grid.nx, grid.nz]);
    if let Some(mut s) = world.get_resource_mut::<WeatherWaterState>() {
        // Only a real change marks the resource changed.
        if *s != next {
            *s = next;
        }
    }
}

/// The counted totals of the flat weather: `[vapour, cloud, started, evaporated, rained,
/// held rain]` in cm3, or `None` without counting. The air's water is vapour, cloud and
/// held rain.
pub fn totals(world: &World) -> Option<[u64; 6]> {
    world
        .get_resource::<WeatherGrid>()?
        .water
        .as_ref()
        .map(Counted::totals)
}

impl Counted {
    /// Marks the carry done up to `row` of `n` without running it: after a load, whose saved
    /// stores already hold those sub-steps.
    pub fn skip_to(&mut self, row: usize, n: usize) {
        self.carried = (self.sub as usize * row.min(n) / n.max(1)) as u32;
    }

    /// As [`totals`].
    pub fn totals(&self) -> [u64; 6] {
        [
            self.vapour.iter().sum(),
            self.cloud.iter().sum(),
            self.books.started,
            self.books.evaporated,
            self.books.rained,
            self.held.iter().sum(),
        ]
    }
}

// ---- Round worlds -------------------------------------------------------------------------

/// Counting is on for a round world's weather (`WorldWeather`, on the entity with
/// `RoundWorld`) and trades with one fluid field over the same faces.
#[derive(Component, Reflect, Debug, Clone, PartialEq, Default)]
pub struct WorldWeatherWater {
    /// Scene id of the fluid field it trades with; 0: the field on this world's own entity.
    pub field: u64,
    /// Fluid type that evaporates and rains; "": water.
    pub kind: String,
    /// As [`WeatherWater::hold_um`].
    pub hold_um: u32,
    /// As [`WeatherWater::calm`].
    pub calm: bool,
}

water_state!(
    /// A round world's counted stores and books, as [`WeatherWaterState`] (one string per 16
    /// strip rows of `6 * cells` cells). Scene data on the world's entity, saved and hashed.
    WorldWeatherWaterState,
    Component
);

/// The stores of a round world at load (`None` without [`WorldWeatherWater`] on `entity`),
/// with its faces between cells listed once: each cell's four steps through the core edge
/// table, kept from the lower-numbered cell, so a face across a cube edge or at a corner is
/// one face like any other. `id` is the world entity's scene id (the default field).
pub fn load_round(world: &World, g: &crate::globe::Globe, id: u64) -> Result<Option<Counted>, String> {
    // The carry is planned (`plan_round`) and caught up (`carry_round_to`) by the caller once
    // the stores are in the grid.
    let Some(w) = world.get::<WorldWeatherWater>(g.entity) else {
        return Ok(None);
    };
    let saved = world
        .get::<WorldWeatherWaterState>(g.entity)
        .map(WorldWeatherWaterState::view);
    let field = Some(if w.field != 0 { w.field } else { id });
    let c_m = g.cell_m();
    let n = g.n;
    let mut c = build(
        field,
        w.kind.clone(),
        &g.cur,
        [g.strip(), n],
        c_m * c_m,
        g.recipe.air_depth_m,
        saved,
    )?;
    c.hold_cm3 = hold_cm3(w.hold_um, c_m * c_m);
    c.calm = w.calm;
    pairs_of(n, &mut c.pairs);
    Ok(Some(c))
}

/// The faces between the cells of a strip of six faces of `n` by `n` cells, each once.
fn pairs_of(n: usize, out: &mut Vec<Pair>) {
    let table = engine_core::round::EdgeTable::new(n as i64);
    let w = 6 * n;
    out.clear();
    for a in 0..w * n {
        let (j, x) = (a / w, a % w);
        let (f, i) = (x / n, x % n);
        for d in 0..4 {
            let (gf, gi, gj, back) = table.step(f, i as i64, j as i64, d);
            let b = gj as usize * w + gf * n + gi as usize;
            if a < b {
                out.push(Pair {
                    a: a as u32,
                    b: b as u32,
                    da: d as u8,
                    db: back as u8,
                });
            }
        }
    }
}

/// The wind of `cell` out through its step `d` (+s, -s, +t, -t), mm/s along its own axes.
fn out_along(cell: &crate::Cell, d: u8) -> i32 {
    match d {
        0 => cell[WX],
        1 => -cell[WX],
        2 => cell[WZ],
        _ => -cell[WZ],
    }
}

/// [`finish_flat`] for a round world, on `g.next` before it becomes the finished grid:
/// carry over the faces (the same quarter rule, each face's share from the two cells' winds
/// out through it), then the same phase changes and trade. `pressure` gives hPa per strip
/// cell from the world's centres.
pub fn finish_round(world: &mut World, g: &mut crate::globe::Globe, pressure: &[f64]) {
    let Some(mut c) = g.water.take() else {
        return;
    };
    // 1. The rest of this pass's carry (most of it ran in the pass's slices).
    for _ in c.carried..c.sub {
        carry_pairs(&mut c.vapour, &mut c.cloud, &c.pairs, &c.q, &mut c.delta);
    }
    c.carried = c.sub;
    c.books.sub_steps = c.sub;
    let n = g.n as u32;
    let cell_m = g.cell_m();
    let at = Pass {
        recipe: &g.recipe,
        dt: g.dt,
        area: cell_m * cell_m,
        grid: BulkGrid {
            origin: [0, 0],
            cell_m: 0,
            n: [6 * n, n],
            faces: n,
            calm: c.calm,
        },
    };
    settle(
        world,
        &mut c,
        &mut g.next,
        &at,
        |i| pressure.get(i).copied().unwrap_or(0.0),
        false,
    );
    g.water = Some(c);
}

/// Owes rows `from..to` of a round world's grid being worked out their evaporation, in the
/// slice that worked them out (so the pass's fluid reads go over its slices). Returns whether
/// the stores changed.
pub fn owe_round(world: &mut World, g: &mut crate::globe::Globe, from: usize, to: usize) -> bool {
    let Some(mut c) = g.water.take() else {
        return false;
    };
    let w = g.strip();
    let n = g.n as u32;
    let cell_m = g.cell_m();
    let at = Pass {
        recipe: &g.recipe,
        dt: g.dt,
        area: cell_m * cell_m,
        grid: BulkGrid {
            origin: [0, 0],
            cell_m: 0,
            n: [6 * n, n],
            faces: n,
            calm: c.calm,
        },
    };
    let ok = from < to && owe(world, &mut c, &g.next[from * w..to * w], from * w, &at);
    g.water = Some(c);
    ok
}

/// Plans the carry of the pass that starts now, from the winds of the grid just finished
/// (`g.cur`, after any painted changes): each face's share, the mean wind from `a` to `b`,
/// and the sub-steps the fastest needs. Called when a pass ends and at load, so a run and
/// the same run loaded mid-pass plan the same.
pub fn plan_round(g: &mut crate::globe::Globe) {
    let k = g.dt / g.cell_m() / 2000.0;
    let Some(c) = g.water.as_mut() else {
        return;
    };
    let mut most = 0.0f64;
    for p in &c.pairs {
        let (ca, cb) = (&g.cur[p.a as usize], &g.cur[p.b as usize]);
        let s = f64::from(out_along(ca, p.da) - out_along(cb, p.db)) * k;
        most = most.max(s.abs());
    }
    let quarters = most * 4.0;
    let mut sub = quarters as u32;
    if f64::from(sub) < quarters {
        sub += 1;
    }
    let sub = sub.clamp(1, MAX_SUB);
    c.q.clear();
    for p in &c.pairs {
        let (ca, cb) = (&g.cur[p.a as usize], &g.cur[p.b as usize]);
        let s = f64::from(out_along(ca, p.da) - out_along(cb, p.db)) * k;
        c.q.push(i64::from(step::round(s / f64::from(sub) * 65536.0)).clamp(-QUARTER, QUARTER));
    }
    c.sub = sub;
    c.carried = 0;
}

/// Carries a round world's water on to where `row` of `n` rows of this pass stands: the
/// pass's sub-steps go evenly over its slices instead of all at its end. Returns whether any
/// ran (the stores changed).
pub fn carry_round_to(g: &mut crate::globe::Globe, row: usize) -> bool {
    let n = g.n.max(1);
    let Some(c) = g.water.as_mut() else {
        return false;
    };
    let target = (c.sub as usize * row.min(n) / n) as u32;
    let ran = c.carried < target;
    while c.carried < target {
        carry_pairs(&mut c.vapour, &mut c.cloud, &c.pairs, &c.q, &mut c.delta);
        c.carried += 1;
    }
    ran
}

/// [`carry`] over a list of faces: every face's flux from the store upwind of it, worked out
/// from the stores as they stood, then applied. Every cell has four faces and gives at most a
/// quarter through each, so no store goes below 0 and the sums are unchanged.
fn carry_pairs(a: &mut [u64], b: &mut [u64], pairs: &[Pair], q: &[i64], delta: &mut Vec<[i64; 2]>) {
    delta.clear();
    delta.resize(a.len(), [0; 2]);
    let share = |v: u64, q: u64| ((u128::from(v) * u128::from(q)) >> 16) as i64;
    for (p, &q) in pairs.iter().zip(q) {
        let (from, to) = match q.signum() {
            1 => (p.a as usize, p.b as usize),
            -1 => (p.b as usize, p.a as usize),
            _ => continue,
        };
        let q = q.unsigned_abs();
        let (fa, fb) = (share(a[from], q), share(b[from], q));
        delta[from][0] -= fa;
        delta[from][1] -= fb;
        delta[to][0] += fa;
        delta[to][1] += fb;
    }
    for ((va, vb), d) in a.iter_mut().zip(b.iter_mut()).zip(delta.iter()) {
        *va = va.wrapping_add_signed(d[0]);
        *vb = vb.wrapping_add_signed(d[1]);
    }
}

/// The saved form of a round world's stores (written when the world is read as a scene).
pub fn saved_round(g: &crate::globe::Globe) -> Option<WorldWeatherWaterState> {
    g.water
        .as_ref()
        .map(|c| WorldWeatherWaterState::of(c, [g.strip(), g.n]))
}

/// The counted totals of a round world's weather, as [`totals`], and the rain given to the
/// field in the last pass; `None` without counting there.
pub fn totals_round(g: &crate::globe::Globe) -> Option<([u64; 6], u64)> {
    g.water.as_ref().map(|c| (c.totals(), c.books.last_rained))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_table_rises_about_seven_percent_a_degree() {
        for t in [-40, -10, 0, 10, 20, 30] {
            let (a, b) = (sat_mg(f64::from(t)), sat_mg(f64::from(t + 1)));
            let up = b / a;
            assert!((1.05..1.12).contains(&up), "{t}: {up}");
        }
        assert_eq!(sat_mg(20.0), 17274.0);
        assert_eq!(sat_mg(20.5), (17274.0 + 18311.0) / 2.0);
        assert_eq!(sat_mg(-100.0), 19.0);
    }

    /// Cell `i` of the test's grid at the start.
    fn a_last(nx: usize) -> u64 {
        nx as u64 * 1_000_003
    }

    fn a_north(nx: usize) -> u64 {
        (nx as u64 + 1) * 1_000_003
    }

    #[test]
    fn every_round_cell_has_four_faces_and_the_round_carry_keeps_the_sum() {
        for n in [1, 2, 5, 8] {
            let mut pairs = Vec::new();
            pairs_of(n, &mut pairs);
            let cells = 6 * n * n;
            assert_eq!(pairs.len(), 2 * cells, "n {n}");
            let mut seen = vec![0; cells];
            for p in &pairs {
                assert!(p.a < p.b);
                seen[p.a as usize] += 1;
                seen[p.b as usize] += 1;
            }
            assert!(seen.iter().all(|&k| k == 4), "n {n}: {seen:?}");
            let mut a: Vec<u64> = (0..cells).map(|i| (i as u64 * 7_919) % 1_000_003 + 17).collect();
            let mut b = a.clone();
            let before: u64 = a.iter().sum();
            let q: Vec<i64> = (0..pairs.len())
                .map(|k| [QUARTER, -QUARTER, QUARTER / 3][k % 3])
                .collect();
            let mut d = Vec::new();
            for _ in 0..300 {
                carry_pairs(&mut a, &mut b, &pairs, &q, &mut d);
            }
            assert_eq!(a.iter().sum::<u64>(), before);
            assert_eq!(a, b);
        }
    }

    #[test]
    fn a_wind_along_a_face_carries_water_onto_the_next_face() {
        // Every cell blows +s and each face moves a sixteenth of its upwind store: water in
        // face 0's last column must reach the face beyond its +s edge.
        let n = 4;
        let mut pairs = Vec::new();
        pairs_of(n, &mut pairs);
        let w = 6 * n;
        let mut a = vec![0u64; w * n];
        a[n - 1] = 1 << 40; // face 0, cell (n - 1, 0)
        let mut b = a.clone();
        let cell = [1000, 0, 0, 0, 0, 0];
        let q: Vec<i64> = pairs
            .iter()
            .map(|p| i64::from(out_along(&cell, p.da) - out_along(&cell, p.db)).signum() * QUARTER / 4)
            .collect();
        let mut d = Vec::new();
        carry_pairs(&mut a, &mut b, &pairs, &q, &mut d);
        let (g, i, j, _) = engine_core::round::EdgeTable::new(n as i64).step(0, n as i64 - 1, 0, 0);
        assert_ne!(g, 0);
        let beyond = j as usize * w + g * n + i as usize;
        assert_eq!(a[beyond], (1u64 << 40) / 16, "a sixteenth went over the edge");
        assert_eq!(a.iter().sum::<u64>(), 1 << 40);
    }

    #[test]
    fn the_carry_keeps_every_cubic_centimetre_and_stays_inside() {
        let (nx, nz) = (5, 4);
        let mut a: Vec<u64> = (0..nx * nz).map(|i| (i as u64 + 1) * 1_000_003).collect();
        let before: u64 = a.iter().sum();
        let qx = vec![QUARTER; nx * nz];
        let qz = vec![-QUARTER / 3; nx * nz];
        let mut d = Vec::new();
        let first = a[0];
        let mut b = a.clone();
        carry(&mut a, &mut b, &qx, &qz, nx, nz, &mut d);
        assert_eq!(a, b, "both stores move alike");
        assert_eq!(a.iter().sum::<u64>(), before);
        // Cell 0 gave a quarter east and a third of that toward -Z (round to the last row), and
        // took the same shares of the last cell of its row and of the cell north of it.
        let f = |v: u64, q: i64| ((u128::from(v) * q as u128) >> 16) as u64;
        let third = QUARTER / 3;
        let want =
            first - f(first, QUARTER) - f(first, third) + f(a_last(nx), QUARTER) + f(a_north(nx), third);
        assert_eq!(a[0], want);
        for _ in 0..200 {
            carry(&mut a, &mut b, &qx, &qz, nx, nz, &mut d);
        }
        assert_eq!(a.iter().sum::<u64>(), before);
    }
}
