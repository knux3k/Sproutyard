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
}

/// The counted stores and their books. Scene data, saved and hashed; the text is written when
/// the world is read as a scene.
#[derive(Resource, Reflect, Debug, Clone, PartialEq, Default)]
pub struct WeatherWaterState {
    /// Vapour per cell, cm3, one string per 16 rows ([`codec::encode_u64`]); empty: start
    /// from the cells' humidity.
    pub vapour: Vec<String>,
    /// Cloud water per cell, cm3, as `vapour`.
    pub cloud: Vec<String>,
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

/// Runtime stores. Built from [`WeatherWaterState`] at load; not simulation state itself.
#[derive(Debug, Clone, Default)]
pub struct Counted {
    field: Option<u64>,
    kind: String,
    pub vapour: Vec<u64>,
    pub cloud: Vec<u64>,
    pub books: Books,
    // Scratch reused every pass, so a pass allocates nothing after the first.
    cap: Vec<u64>,
    take: Vec<u64>,
    give: Vec<u64>,
    delta: Vec<[i64; 2]>,
    qx: Vec<i64>,
    qz: Vec<i64>,
    read: Vec<[u64; 3]>,
    moved: Vec<[u64; 2]>,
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
    let state = world
        .get_resource::<WeatherWaterState>()
        .cloned()
        .unwrap_or_default();
    let n = grid.nx * grid.nz;
    let mut c = Counted {
        field: (w.field != 0).then_some(w.field),
        kind: w.kind,
        vapour: vec![0; n],
        cloud: vec![0; n],
        ..Counted::default()
    };
    capacities(grid, &grid.cur, &mut c.cap);
    if state.vapour.is_empty() && state.cloud.is_empty() {
        for i in 0..n {
            let h = f64::from(grid.cur[i][HUMID].clamp(0, 1000)) / 1000.0;
            c.vapour[i] = part(c.cap[i] as f64 * h, u64::MAX);
        }
        c.books.started = c.vapour.iter().sum();
    } else {
        let want = codec::blocks(grid.nz);
        if state.vapour.len() != want || state.cloud.len() != want {
            return Err(format!("the stores need {want} row blocks each"));
        }
        for t in &state.vapour {
            codec::decode_u64(&mut c.vapour, grid.nx, t)?;
        }
        for t in &state.cloud {
            codec::decode_u64(&mut c.cloud, grid.nx, t)?;
        }
        c.books = Books {
            started: state.started_cm3,
            evaporated: state.evaporated_cm3,
            rained: state.rained_cm3,
            last_evaporated: state.last_evaporated_cm3,
            last_rained: state.last_rained_cm3,
            sub_steps: state.sub_steps,
        };
    }
    if !world.contains_resource::<WeatherWaterState>() {
        world.insert_resource(WeatherWaterState::default());
    }
    grid.water = Some(c);
    Ok(())
}

/// Vapour each cell can hold at its warmth, cm3: `sat * air_depth * area / 1000`.
fn capacities(grid: &WeatherGrid, cells: &[crate::Cell], cap: &mut Vec<u64>) {
    let area = f64::from(grid.cell_m) * f64::from(grid.cell_m);
    let k = grid.recipe.air_depth_m * area / 1000.0;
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
    let n = nx * nz;
    let r = &grid.recipe;
    let cell_m = f64::from(grid.cell_m);
    let area = cell_m * cell_m;
    let dt = grid.dt;
    // 1. Carry with this pass's wind.
    let sub = faces(grid, &mut c.qx, &mut c.qz);
    c.books.sub_steps = sub;
    for _ in 0..sub {
        carry(&mut c.vapour, &mut c.cloud, &c.qx, &c.qz, nx, nz, &mut c.delta);
    }
    // 2. Phase changes at this pass's warmth and pressure.
    capacities(grid, &grid.next, &mut c.cap);
    let frac = |rate: f64| (rate * dt).min(1.0);
    let (cond, drain, clear) = (frac(r.condense_rate), frac(r.drain_rate), frac(r.clear_rate));
    let full = (r.cloud_full_mm * area * 1000.0).max(1.0);
    let rain_at = r.rain_at / 1000.0 * full;
    let airs = Airs::new(r, &state.centres);
    c.take.clear();
    c.give.clear();
    c.take.resize(n, 0);
    c.give.resize(n, 0);
    for z in 0..nz {
        let cz = grid.origin[1] as f64 + (z as f64 + 0.5) * cell_m;
        for x in 0..nx {
            let i = z * nx + x;
            let cx = grid.origin[0] as f64 + (x as f64 + 0.5) * cell_m;
            let (p, _) = airs.at(cx, cz);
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
                c.give[i] = part((cl - rain_at) * drain, c.cloud[i]);
            } else if (c.vapour[i] as f64) < thr {
                let room = thr - c.vapour[i] as f64;
                let m = part((cl * clear).min(room), c.cloud[i]);
                c.cloud[i] -= m;
                c.vapour[i] += m;
            }
        }
    }
    // 3. Evaporation, from what lies under each cell.
    let bulk = world.get_resource::<FluidBulk>().copied();
    let g = BulkGrid {
        origin: grid.origin,
        cell_m: grid.cell_m,
        n: [nx as u32, nz as u32],
    };
    let mut traded = false;
    if let Some(b) = bulk
        && (b.read)(world, c.field, &c.kind, &g, &mut c.read).is_ok()
        && c.read.len() == n
    {
        let base = r.evaporate_mm_day / 86_400.0 * 1000.0 * dt / 1e4 / sat_mg(20.0);
        for i in 0..n {
            let [wet, _, vol] = c.read[i];
            let cap = c.cap[i];
            if wet == 0 || vol == 0 || c.vapour[i] >= cap {
                continue;
            }
            let dry = 1.0 - c.vapour[i] as f64 / cap as f64;
            let cell = &grid.next[i];
            let (wx, wz) = (f64::from(cell[WX]) / 1000.0, f64::from(cell[WZ]) / 1000.0);
            let wind = 1.0 + r.evaporate_wind * (wx * wx + wz * wz).sqrt();
            let warm = sat_mg(f64::from(cell[TEMP]) / 100.0);
            let want = base * dry * wind * warm * wet as f64;
            c.take[i] = part(want, (cap - c.vapour[i]).min(vol));
        }
        traded = (b.trade)(world, c.field, &c.kind, &g, &c.take, &c.give, &mut c.moved).is_ok()
            && c.moved.len() == n;
    }
    // 4. Books and derived values.
    let (mut up, mut down) = (0u64, 0u64);
    for i in 0..n {
        let [taken, given] = if traded { c.moved[i] } else { [0, 0] };
        c.vapour[i] += taken;
        c.cloud[i] -= given.min(c.cloud[i]);
        up += taken;
        down += given;
        let cell = &mut grid.next[i];
        cell[HUMID] = (c.vapour[i].saturating_mul(1000) / c.cap[i]).min(1000) as i32;
        cell[CLOUD] = step::round(c.cloud[i] as f64 * 1000.0 / full).clamp(0, 1000);
        cell[RAIN] = step::round(given as f64 * 1000.0 / (area * dt.max(1e-9)));
    }
    c.books.evaporated += up;
    c.books.rained += down;
    c.books.last_evaporated = up;
    c.books.last_rained = down;
    grid.water = Some(c);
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
    let blocks = codec::blocks(grid.nz);
    let vapour: Vec<String> = (0..blocks)
        .map(|b| codec::encode_u64(&c.vapour, grid.nx, b))
        .collect();
    let cloud: Vec<String> = (0..blocks)
        .map(|b| codec::encode_u64(&c.cloud, grid.nx, b))
        .collect();
    let b = c.books;
    if let Some(mut s) = world.get_resource_mut::<WeatherWaterState>() {
        let next = WeatherWaterState {
            vapour,
            cloud,
            started_cm3: b.started,
            evaporated_cm3: b.evaporated,
            rained_cm3: b.rained,
            last_evaporated_cm3: b.last_evaporated,
            last_rained_cm3: b.last_rained,
            sub_steps: b.sub_steps,
        };
        // Only a real change marks the resource changed.
        if *s != next {
            *s = next;
        }
    }
}

/// The counted totals of the flat weather: `[vapour, cloud, started, evaporated, rained]` in
/// cm3, or `None` without counting.
pub fn totals(world: &World) -> Option<[u64; 5]> {
    let c = world.get_resource::<WeatherGrid>()?.water.as_ref()?;
    Some([
        c.vapour.iter().sum(),
        c.cloud.iter().sum(),
        c.books.started,
        c.books.evaporated,
        c.books.rained,
    ])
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
