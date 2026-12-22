//! Placement (decision 0431): which copies a scatter puts in one cell, as a pure function of
//! the component, its centre, the seed and the surface under each candidate.
//!
//! Candidates sit on a jittered grid. Every number a candidate needs (its jitter, item, turn,
//! scale and draw rank) comes from one integer hash of `(seed, column, row)`, and the maths is
//! `+ - * /` and `libm` in f64, so the same input gives the same bytes on every machine.
//!
//! Ownership: [`Layout`] is a small `Copy` value; [`place_cell`] borrows the component and
//! writes into the caller's vectors, so a rebuild reuses their memory.

use crate::Scatter;

/// The grid of one scatter: candidate step, jitter, how many candidates and cells there are.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Layout {
    /// Corner of the area (smallest x and z), metres.
    pub x0: f64,
    pub z0: f64,
    /// Grid step in metres and the jitter span (0 to `step`).
    pub step: f64,
    pub jitter: f64,
    /// Candidates along x and z.
    pub nx: u32,
    pub nz: u32,
    /// Candidates per cell side, and cells along x and z.
    pub per_cell: u32,
    pub cells_x: u32,
    pub cells_z: u32,
}

impl Layout {
    /// The grid of `s` centred on `centre` (x, z). Assumes `s` passed `check_scatter`.
    pub fn of(s: &Scatter, centre: [f64; 2]) -> Layout {
        let density = f64::from(s.density).max(1e-6);
        let spacing = f64::from(s.spacing).max(0.0);
        let step = (1.0 / libm::sqrt(density)).max(spacing).max(MIN_STEP);
        let jitter = (step - spacing).max(0.0);
        let (sx, sz) = (f64::from(s.size_x), f64::from(s.size_z));
        let nx = libm::floor(sx / step).clamp(0.0, f64::from(u32::MAX)) as u32;
        let nz = libm::floor(sz / step).clamp(0.0, f64::from(u32::MAX)) as u32;
        let per_cell = libm::round(f64::from(s.cell_m) / step).clamp(1.0, 65_536.0) as u32;
        Layout {
            // The grid is centred, so the area's unused rim is split between both sides.
            x0: centre[0] - f64::from(nx) * step * 0.5,
            z0: centre[1] - f64::from(nz) * step * 0.5,
            step,
            jitter,
            nx,
            nz,
            per_cell,
            cells_x: nx.div_ceil(per_cell),
            cells_z: nz.div_ceil(per_cell),
        }
    }

    pub fn candidates(&self) -> u64 {
        u64::from(self.nx) * u64::from(self.nz)
    }

    pub fn cells(&self) -> u64 {
        u64::from(self.cells_x) * u64::from(self.cells_z)
    }

    /// Side of a cell in metres.
    pub fn cell_side(&self) -> f64 {
        f64::from(self.per_cell) * self.step
    }

    /// Cell index of `(cx, cz)`, row after row along +Z.
    pub fn cell_index(&self, cx: u32, cz: u32) -> u32 {
        cz * self.cells_x + cx
    }
}

/// Smallest grid step, 5 cm: a bound on candidates per square metre (400).
pub const MIN_STEP: f64 = 0.05;

/// One placed copy. `rank` orders the copies of a cell for thinning (decision 0432).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Placed {
    pub pos: [f64; 3],
    pub yaw: f64,
    /// `[sin, cos]` of `yaw`, worked out once where the copy is placed: a stage change
    /// rebuilds a cell's matrices from its kept placement, and the two calls were most of it.
    pub turn: [f64; 2],
    pub scale: f64,
    pub item: u16,
    pub rank: u32,
    /// The candidate's grid index, `iz * nx + ix`: the copy's row id in a `ScatterState`
    /// (package WLD-17), stable while the grid stays the same.
    pub id: u32,
}

/// Why candidates were dropped, for `scatter_preview`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, serde::Serialize)]
pub struct Dropped {
    pub no_surface: u64,
    pub height: u64,
    pub slope: u64,
    pub mask: u64,
    /// Refused by the world recipe's scatter rule (WLD-18); left out of answers while 0.
    #[serde(skip_serializing_if = "is_zero")]
    pub climate: u64,
}

fn is_zero(v: &u64) -> bool {
    *v == 0
}

impl Dropped {
    pub fn add(&mut self, o: &Dropped) {
        self.no_surface += o.no_surface;
        self.height += o.height;
        self.slope += o.slope;
        self.mask += o.mask;
        self.climate += o.climate;
    }
}

/// What a surface answers for a point: height in metres and the unit normal.
pub type Surface<'a> = &'a mut dyn FnMut(f64, f64) -> Option<(f64, [f64; 3])>;

/// Whether a copy may stand at a world point, after every other test (a world recipe's
/// scatter rule).
pub type Keep<'a> = &'a mut dyn FnMut(f64, f64, f64) -> bool;

/// 64-bit mix (splitmix64 finaliser) of the seed and a candidate's grid coordinates.
pub fn hash(seed: u32, ix: u32, iz: u32) -> u64 {
    let mut h = u64::from(seed)
        .wrapping_mul(0x9E37_79B9_7F4A_7C15)
        .wrapping_add(u64::from(ix).wrapping_mul(0xBF58_476D_1CE4_E5B9))
        .wrapping_add(u64::from(iz).wrapping_mul(0x94D0_49BB_1331_11EB))
        .wrapping_add(0x2545_F491_4F6C_DD1D);
    h ^= h >> 30;
    h = h.wrapping_mul(0xBF58_476D_1CE4_E5B9);
    h ^= h >> 27;
    h = h.wrapping_mul(0x94D0_49BB_1331_11EB);
    h ^ (h >> 31)
}

/// A share in `[0, 1)` from 16 bits of `h` starting at `shift`.
fn unit(h: u64, shift: u32) -> f64 {
    f64::from(((h >> shift) & 0xFFFF) as u32) / 65_536.0
}

/// Places the copies of cell `(cx, cz)` into `out` (cleared first), sorted by rank, and counts
/// dropped candidates into `dropped`.
#[allow(clippy::too_many_arguments)]
pub fn place_cell(
    s: &Scatter,
    lay: &Layout,
    cx: u32,
    cz: u32,
    surface: Surface<'_>,
    mut keep: Option<Keep<'_>>,
    out: &mut Vec<Placed>,
    dropped: &mut Dropped,
) {
    out.clear();
    // At most 16 items: a running sum on the stack, no allocation.
    let mut cumulative = [0.0f64; crate::MAX_ITEMS];
    let mut sum = 0.0;
    for (c, item) in cumulative.iter_mut().zip(&s.items) {
        sum += f64::from(item.weight.max(0.0));
        *c = sum;
    }
    let cumulative = &cumulative[..s.items.len().min(crate::MAX_ITEMS)];
    let total = cumulative.last().copied().unwrap_or(0.0);
    if total <= 0.0 {
        return;
    }
    let ix0 = cx * lay.per_cell;
    let iz0 = cz * lay.per_cell;
    let ix1 = (ix0 + lay.per_cell).min(lay.nx);
    let iz1 = (iz0 + lay.per_cell).min(lay.nz);
    let slope_cos = libm::cos(f64::from(s.max_slope_degrees.clamp(0.0, 90.0)).to_radians());
    let mask_seed = s.seed ^ 0x5CA7_7E12;
    let (lo, hi) = (f64::from(s.min_height), f64::from(s.max_height));
    let (smin, smax) = (f64::from(s.scale_min), f64::from(s.scale_max));
    let turn = f64::from(s.turn_degrees.clamp(0.0, 360.0)).to_radians();
    for iz in iz0..iz1 {
        for ix in ix0..ix1 {
            let h = hash(s.seed, ix, iz);
            let x = lay.x0 + (f64::from(ix) + 0.5) * lay.step + (unit(h, 0) - 0.5) * lay.jitter;
            let z = lay.z0 + (f64::from(iz) + 0.5) * lay.step + (unit(h, 16) - 0.5) * lay.jitter;
            if s.mask_m > 0.0 {
                let m = f64::from(s.mask_m);
                let n = engine_core::noise::fbm2(
                    engine_core::noise::Kind::Gradient,
                    mask_seed,
                    x / m,
                    z / m,
                    3.0,
                    2.0,
                    0.5,
                );
                if n < f64::from(s.mask_cut) {
                    dropped.mask += 1;
                    continue;
                }
            }
            let Some((y, n)) = surface(x, z) else {
                dropped.no_surface += 1;
                continue;
            };
            if y < lo || y > hi {
                dropped.height += 1;
                continue;
            }
            if n[1] < slope_cos - 1e-9 {
                dropped.slope += 1;
                continue;
            }
            if let Some(k) = keep.as_mut()
                && !k(x, y, z)
            {
                dropped.climate += 1;
                continue;
            }
            let h2 = hash(s.seed ^ 0xA5A5_A5A5, ix, iz);
            let pick = unit(h2, 0) * total;
            let item = cumulative
                .iter()
                .position(|c| pick < *c)
                .unwrap_or(cumulative.len() - 1);
            let yaw = unit(h2, 16) * turn;
            out.push(Placed {
                pos: [x, y, z],
                yaw,
                turn: turn_of(yaw),
                scale: smin + (smax - smin) * unit(h2, 32),
                item: item as u16,
                rank: (h >> 32) as u32,
                id: iz * lay.nx + ix,
            });
        }
    }
    // Rank, then grid order on a tie: a total order, so the sort is the same everywhere.
    out.sort_by_key(|p| p.rank);
}

/// `[sin, cos]` of a turn: [`Placed::turn`].
pub fn turn_of(yaw: f64) -> [f64; 2] {
    [libm::sin(yaw), libm::cos(yaw)]
}

/// The first three rows of a copy's column-major world matrix (`BulkDraw::transforms`): a turn
/// of `yaw` about +Y, a uniform `scale`, at `pos`.
pub fn transform(p: &Placed) -> [f32; 12] {
    let [sin, cos] = p.turn;
    let s = p.scale;
    [
        (cos * s) as f32,
        0.0,
        (-sin * s) as f32,
        0.0,
        s as f32,
        0.0,
        (sin * s) as f32,
        0.0,
        (cos * s) as f32,
        p.pos[0] as f32,
        p.pos[1] as f32,
        p.pos[2] as f32,
    ]
}
