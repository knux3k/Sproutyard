//! One pass of the field (decision 0423): each new cell from the finished grid, the pressure
//! centres and the recipe. A pure function of those, so the rows of a pass can be done in any
//! slices, on any number of threads, and done again after a load, with the same bits.
//!
//! Maths is `+ - * /` on `f64` and [`round`], which is exact and the same on every machine;
//! no `sin`, `exp` or `sqrt`.
//!
//! Ownership: [`Pass`] borrows the finished grid, the background and the centres read-only
//! for the length of one slice; the slice writes only the rows of the next grid it is lent.

use crate::recipe::Recipe;
use crate::{CLOUD, Cell, HUMID, TEMP, WeatherCentre};

/// Rounds half away from zero to a whole `i32`, saturating. Exact for every `f64`.
pub fn round(v: f64) -> i32 {
    if v.is_nan() {
        return 0;
    }
    let t = v as i64; // toward zero, saturating
    let frac = v - t as f64;
    let r = if frac >= 0.5 {
        t.saturating_add(1)
    } else if frac <= -0.5 {
        t.saturating_sub(1)
    } else {
        t
    };
    r.clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32
}

/// Largest whole number not above `v` (for indices; `v` within `i64`).
fn floor(v: f64) -> i64 {
    let t = v as i64;
    if (t as f64) > v { t - 1 } else { t }
}

/// Rounds half away from zero to a whole `i64`, saturating.
pub fn round64(v: f64) -> i64 {
    if v.is_nan() {
        return 0;
    }
    let t = v as i64;
    let frac = v - t as f64;
    if frac >= 0.5 {
        t.saturating_add(1)
    } else if frac <= -0.5 {
        t.saturating_sub(1)
    } else {
        t
    }
}

/// A centre's share of its strength at `age_ms`: rising over the first tenth of its life,
/// falling over the last, 0 past it.
pub fn strength(recipe: &Recipe, age_ms: u64) -> f64 {
    let life = recipe.centre_life_s * 1000.0;
    let ramp = life / 10.0;
    let age = age_ms as f64;
    (age / ramp).min((life - age) / ramp).clamp(0.0, 1.0)
}

/// Most pressure centres a field holds.
pub const MAX_CENTRES: usize = 64;

/// A centre made ready for many cells: position (m), radius squared, strength now (hPa) and
/// the factor of its turn. Plain numbers on the stack; made once per slice.
#[derive(Debug, Clone, Copy, Default)]
pub struct Air {
    x: f64,
    z: f64,
    r2: f64,
    hpa: f64,
    k: f64,
}

/// Up to [`MAX_CENTRES`] centres made ready, and the prevailing wind.
#[derive(Debug, Clone, Copy)]
pub struct Airs {
    list: [Air; MAX_CENTRES],
    n: usize,
    wind: [f64; 2],
}

impl Airs {
    pub fn new(recipe: &Recipe, centres: &[WeatherCentre]) -> Airs {
        let mut a = Airs {
            list: [Air::default(); MAX_CENTRES],
            n: 0,
            wind: recipe.wind,
        };
        for c in centres.iter().take(MAX_CENTRES) {
            let r = f64::from(c.radius_m.max(1));
            let hpa = f64::from(c.hpa_c) / 100.0 * strength(recipe, c.age_ms);
            a.list[a.n] = Air {
                x: c.x_mm as f64 / 1000.0,
                z: c.z_mm as f64 / 1000.0,
                r2: r * r,
                hpa,
                // The turn: tangent to the circle round the centre, `2 r d / (r^2 + d^2)` at
                // distance d (1 at the radius), lows one way, highs the other. With
                // `q = r^2 / (r^2 + d^2)` that is `2 q d / r` along the unit tangent.
                k: -recipe.turn * hpa * 2.0 / r,
            };
            a.n += 1;
        }
        a
    }

    /// Pressure (hPa from normal) and wind (m/s) at a point.
    pub fn at(&self, x: f64, z: f64) -> (f64, [f64; 2]) {
        let mut p = 0.0;
        let mut w = self.wind;
        for c in &self.list[..self.n] {
            let (dx, dz) = (x - c.x, z - c.z);
            let q = c.r2 / (c.r2 + dx * dx + dz * dz);
            p += c.hpa * q;
            let kq = c.k * q;
            w[0] -= kq * dz;
            w[1] += kq * dx;
        }
        (p, w)
    }
}

/// Pressure and wind at a point from the recipe and the centres (one point; a pass makes
/// [`Airs`] once).
pub fn air_at(recipe: &Recipe, centres: &[WeatherCentre], x: f64, z: f64) -> (f64, [f64; 2]) {
    Airs::new(recipe, centres).at(x, z)
}

/// What a pass reads. Positions are world metres; `x0`, `z0` the grid's corner.
pub struct Pass<'a> {
    pub cur: &'a [Cell],
    /// Background humidity per cell, thousandths (from seeded noise, made at load).
    pub bg: &'a [i32],
    /// Warmth per cell above the recipe's, hundredths of a degree C (empty: none).
    pub warm: &'a [i32],
    /// Warmth the game holds (WLD-22); off: nothing added.
    pub held: &'a crate::warmth::Held,
    pub airs: Airs,
    pub recipe: &'a Recipe,
    pub nx: usize,
    pub nz: usize,
    pub cell_m: f64,
    pub x0: f64,
    pub z0: f64,
    /// Weather seconds one pass covers.
    pub dt: f64,
    /// Day warmth to add, degrees C (0 without `TimeOfDay`).
    pub day: f64,
}

/// The three carried quantities: humidity, cloud, warmth.
const CARRIED: [usize; 3] = [HUMID, CLOUD, TEMP];

/// Blends four corners (x0z0, x1z0, x0z1, x1z1) of three quantities.
fn lerp2(v: &[[f64; 3]; 4], tx: f64, tz: f64) -> [f64; 3] {
    let mut out = [0.0; 3];
    for j in 0..3 {
        let a = v[0][j] + (v[1][j] - v[0][j]) * tx;
        let b = v[2][j] + (v[3][j] - v[2][j]) * tx;
        out[j] = a + (b - a) * tz;
    }
    out
}

impl Pass<'_> {
    /// Humidity, cloud and warmth of the finished grid at a fractional cell position (cell
    /// centres at whole numbers), blended between the four nearest; outside the grid each is
    /// its `edge` value.
    fn blend(&self, fx: f64, fz: f64, edge: [f64; 3]) -> [f64; 3] {
        let ix = floor(fx);
        let iz = floor(fz);
        let (tx, tz) = (fx - ix as f64, fz - iz as f64);
        let (nx, nz) = (self.nx as i64, self.nz as i64);
        let mut v = [[0.0; 3]; 4];
        if ix >= 0 && iz >= 0 && ix + 1 < nx && iz + 1 < nz {
            // Inside: the four cells are two pairs of neighbours in two rows.
            let i = iz as usize * self.nx + ix as usize;
            let (lo, hi) = (&self.cur[i..i + 2], &self.cur[i + self.nx..i + self.nx + 2]);
            for (k, c) in [&lo[0], &lo[1], &hi[0], &hi[1]].into_iter().enumerate() {
                v[k] = [f64::from(c[HUMID]), f64::from(c[CLOUD]), f64::from(c[TEMP])];
            }
            return lerp2(&v, tx, tz);
        }
        for (k, (ox, oz)) in [(0, 0), (1, 0), (0, 1), (1, 1)].into_iter().enumerate() {
            let (x, z) = (ix + ox, iz + oz);
            if x < 0 || z < 0 || x >= nx || z >= nz {
                v[k] = edge;
            } else {
                let c = &self.cur[z as usize * self.nx + x as usize];
                for (j, q) in CARRIED.into_iter().enumerate() {
                    v[k][j] = f64::from(c[q]);
                }
            }
        }
        lerp2(&v, tx, tz)
    }

    /// Row `z` of the next grid into `out` (`nx` cells).
    pub fn row(&self, z: usize, out: &mut [Cell]) {
        let r = self.recipe;
        let k = Rates::new(r, self.dt, self.day);
        let base = r.temperature * 100.0;
        let cz = self.z0 + (z as f64 + 0.5) * self.cell_m;
        let per_cell = self.dt / self.cell_m;
        for (x, cell) in out.iter_mut().enumerate() {
            let cx = self.x0 + (x as f64 + 0.5) * self.cell_m;
            let (p, w) = self.airs.at(cx, cz);
            let bg = f64::from(self.bg[z * self.nx + x]);
            // A world recipe's climate moves the warmth of this cell (none: as before).
            // And what the game holds (WLD-22) on top of it.
            let i = z * self.nx + x;
            let lift = self.held.lift(self.warm.get(i).copied(), i);
            let base = lift.map_or(base, |l| base + l);
            // Carried by the wind: the value that was upwind one pass ago.
            let carried = self.blend(
                x as f64 - w[0] * per_cell,
                z as f64 - w[1] * per_cell,
                [bg, 0.0, base],
            );
            *cell = local(r, &k, self.day, (p, w), (bg, lift), carried);
        }
    }
}

/// The fractions of a pass that each rate moves, and cloud's shade, worked out once a row.
pub struct Rates {
    wet: f64,
    warm: f64,
    cond: f64,
    drain: f64,
    clear: f64,
    shade: f64,
}

impl Rates {
    pub fn new(r: &Recipe, dt: f64, day: f64) -> Rates {
        let frac = |rate: f64| (rate * dt).min(1.0);
        Rates {
            wet: frac(r.wet_rate),
            warm: frac(r.warm_rate),
            cond: frac(r.condense_rate),
            drain: frac(r.drain_rate),
            clear: frac(r.clear_rate),
            shade: r.cloud_shade * day_part(day, r) / 1000.0,
        }
    }
}

/// One cell after its values were carried in (`[humidity, cloud, warmth]`): wetting toward
/// its background `bg`, cloud forming where the air is low (`p`, hPa from normal), rain and
/// clearing, warmth toward the day's under the cloud's shade, moved by a world recipe's
/// `lift` (hundredths of a degree, with what a game holds, WLD-22). `w` is the wind it
/// stores (m/s along the grid's two axes). The same on flat and round grids.
pub fn local(
    r: &Recipe,
    k: &Rates,
    day: f64,
    (p, w): (f64, [f64; 2]),
    (bg, lift): (f64, Option<f64>),
    carried: [f64; 3],
) -> Cell {
    let [mut hum, mut cloud, mut temp] = carried;
    hum += (bg - hum) * k.wet;
    let threshold = r.condense - r.lift * (-p).max(0.0);
    if hum > threshold {
        let c = (hum - threshold) * k.cond;
        hum -= c;
        cloud += c;
    }
    let mut rain = 0.0;
    if cloud > r.rain_at {
        let over = cloud - r.rain_at;
        rain = over * r.rain_rate;
        cloud -= over * k.drain;
    } else {
        let c = cloud * k.clear;
        cloud -= c;
        hum += c;
    }
    cloud = cloud.clamp(0.0, 1000.0);
    hum = hum.clamp(0.0, 1000.0);
    let mut target = (r.temperature + day - k.shade * cloud) * 100.0;
    if let Some(l) = lift {
        target += l;
    }
    temp += (target - temp) * k.warm;
    [
        round(w[0] * 1000.0),
        round(w[1] * 1000.0),
        round(cloud),
        round(rain),
        round(temp),
        round(hum),
    ]
}

/// How much of the day's sun cloud can shade, 0 at night to 1 at the warmest hour.
fn day_part(day: f64, r: &Recipe) -> f64 {
    if r.day_swing <= 0.0 {
        return 1.0;
    }
    (day / (r.day_swing / 2.0) * 0.5 + 0.5).clamp(0.0, 1.0)
}

/// Day warmth in degrees C at `hours`: `+swing/2` at 14:00, `-swing/2` at 02:00, a straight
/// line between.
pub fn day_warmth(hours: f64, swing: f64) -> f64 {
    let h = hours - 24.0 * floor(hours / 24.0) as f64;
    // Hours from 14:00, folded to 0..12.
    let mut d = (h - 14.0).abs();
    if d > 12.0 {
        d = 24.0 - d;
    }
    swing / 2.0 - swing * d / 12.0
}

/// The cell value with nothing carried in: background humidity, no cloud or rain, base
/// warmth, wind from the centres.
pub fn calm(recipe: &Recipe, airs: &Airs, bg: i32, x: f64, z: f64) -> Cell {
    let (_, w) = airs.at(x, z);
    [
        round(w[0] * 1000.0),
        round(w[1] * 1000.0),
        0,
        0,
        round(recipe.temperature * 100.0),
        bg,
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rounding_is_half_away_from_zero_and_saturates() {
        assert_eq!(round(2.5), 3);
        assert_eq!(round(-2.5), -3);
        assert_eq!(round(2.49), 2);
        assert_eq!(round(-0.2), 0);
        assert_eq!(round(1e30), i32::MAX);
        assert_eq!(round(f64::NAN), 0);
        assert_eq!(floor(-0.5), -1);
        assert_eq!(floor(3.0), 3);
    }

    #[test]
    fn the_day_peaks_at_two_in_the_afternoon() {
        assert_eq!(day_warmth(14.0, 8.0), 4.0);
        assert_eq!(day_warmth(2.0, 8.0), -4.0);
        assert_eq!(day_warmth(26.0, 8.0), -4.0);
        assert_eq!(day_warmth(8.0, 8.0), 0.0);
    }

    #[test]
    fn a_low_turns_the_wind_round_it() {
        let r = Recipe {
            wind: [0.0, 0.0],
            ..Recipe::default()
        };
        let low = WeatherCentre {
            x_mm: 0,
            z_mm: 0,
            hpa_c: -1000,
            radius_m: 1000,
            age_ms: (r.centre_life_s * 500.0) as u64,
        };
        let (p, east) = air_at(&r, &[low], 1000.0, 0.0);
        let (_, west) = air_at(&r, &[low], -1000.0, 0.0);
        assert!(p < 0.0);
        assert_eq!(east[0], 0.0);
        assert!(east[1] != 0.0);
        assert_eq!(east[1], -west[1]);
    }
}
