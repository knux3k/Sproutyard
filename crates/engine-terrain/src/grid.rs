//! The terrain's vertex grid in integers: heights in whole steps, four layer weights per
//! vertex, the source they started from, and the edits (decision 0428).
//!
//! Ownership: a [`Grid`] owns four flat arrays of `(columns + 1) * (rows + 1)` entries, row
//! after row along +Z. Readers borrow it; edits take it mutably and report which vertex
//! rectangle they touched, so the caller rebuilds only those chunks.

use engine_core::ground::{GroundEdit, GroundEditMode};

/// Cells per chunk side: the unit of meshes, colliders and versions.
pub const CHUNK: usize = 64;
/// Vertices per edit block side: the unit of stored edits.
pub const BLOCK: usize = 64;
/// Most vertices a terrain may have (4097 x 4097).
pub const MAX_VERTICES: u64 = 4097 * 4097;
/// The largest stroke radius in mm (100 km): the falloff `amount * (R^2 - d^2)^2 / R^4` stays
/// inside i128 up to it for every amount a stroke takes.
pub const MAX_RADIUS_MM: i64 = 100_000_000;

/// Vertex rectangle, inclusive: columns `x0..=x1`, rows `z0..=z1`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Touched {
    pub x0: usize,
    pub z0: usize,
    pub x1: usize,
    pub z1: usize,
}

pub struct Grid {
    /// Cells along X and Z.
    pub columns: usize,
    pub rows: usize,
    pub cell_mm: i64,
    pub step_mm: i64,
    /// Current heights and weights.
    pub heights: Vec<u16>,
    pub weights: Vec<[u8; 4]>,
    /// What the scene data alone gives (image, noise, splat): edits are stored against it.
    pub base_heights: Vec<u16>,
    pub base_weights: Vec<[u8; 4]>,
}

impl Grid {
    /// Vertices along X.
    pub fn vx(&self) -> usize {
        self.columns + 1
    }

    pub fn vz(&self) -> usize {
        self.rows + 1
    }

    pub fn chunks_x(&self) -> usize {
        self.columns.div_ceil(CHUNK)
    }

    pub fn chunks_z(&self) -> usize {
        self.rows.div_ceil(CHUNK)
    }

    pub fn blocks_x(&self) -> usize {
        self.vx().div_ceil(BLOCK)
    }

    pub fn blocks_z(&self) -> usize {
        self.vz().div_ceil(BLOCK)
    }

    /// Height in mm of vertex `(x, z)` (inside the grid).
    #[inline]
    pub fn mm(&self, x: usize, z: usize) -> i64 {
        i64::from(self.heights[z * self.vx() + x]) * self.step_mm
    }

    /// Height in mm at a point `(px, pz)` mm from the terrain's corner, on the triangles the
    /// mesh and the collider use (diagonal from the cell's low corner to its high corner).
    /// `None` outside the terrain.
    pub fn mm_at(&self, px: i64, pz: i64) -> Option<i64> {
        let c = self.cell_mm;
        let (w, d) = (self.columns as i64 * c, self.rows as i64 * c);
        if px < 0 || pz < 0 || px > w || pz > d {
            return None;
        }
        let i = (px / c).min(self.columns as i64 - 1) as usize;
        let j = (pz / c).min(self.rows as i64 - 1) as usize;
        let (fx, fz) = (px - i as i64 * c, pz - j as i64 * c);
        let h00 = self.mm(i, j);
        let h10 = self.mm(i + 1, j);
        let h01 = self.mm(i, j + 1);
        let h11 = self.mm(i + 1, j + 1);
        // Floor division keeps negative slopes exact the same way on every machine.
        let num = if fx >= fz {
            fx * (h10 - h00) + fz * (h11 - h10)
        } else {
            fz * (h01 - h00) + fx * (h11 - h01)
        };
        Some(h00 + num.div_euclid(c))
    }

    /// Height in metres and unit normal at a point in metres from the corner (floats, for
    /// placing things; the integer seam is [`Grid::mm_at`]).
    pub fn at(&self, px: f64, pz: f64) -> Option<(f64, [f64; 3])> {
        let c = self.cell_mm as f64 / 1000.0;
        let (w, d) = (self.columns as f64 * c, self.rows as f64 * c);
        if !(px >= 0.0 && pz >= 0.0 && px <= w && pz <= d) {
            return None;
        }
        let i = ((px / c) as usize).min(self.columns - 1);
        let j = ((pz / c) as usize).min(self.rows - 1);
        let (fx, fz) = (px / c - i as f64, pz / c - j as f64);
        let m = |x, z| self.mm(x, z) as f64 / 1000.0;
        let (h00, h10, h01, h11) = (m(i, j), m(i + 1, j), m(i, j + 1), m(i + 1, j + 1));
        // Slopes along X and Z of the triangle the point is on.
        let (sx, sz) = if fx >= fz {
            ((h10 - h00) / c, (h11 - h10) / c)
        } else {
            ((h11 - h01) / c, (h01 - h00) / c)
        };
        let h = if fx >= fz {
            h00 + fx * (h10 - h00) + fz * (h11 - h10)
        } else {
            h00 + fz * (h01 - h00) + fx * (h11 - h01)
        };
        let n = [-sx, 1.0, -sz];
        let len = (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt();
        Some((h, [n[0] / len, n[1] / len, n[2] / len]))
    }

    /// Weights at the vertex nearest a point in mm from the corner.
    pub fn weights_at(&self, px: i64, pz: i64) -> Option<[u8; 4]> {
        let c = self.cell_mm;
        if px < 0 || pz < 0 || px > self.columns as i64 * c || pz > self.rows as i64 * c {
            return None;
        }
        let x = ((px + c / 2) / c) as usize;
        let z = ((pz + c / 2) / c) as usize;
        Some(self.weights[z.min(self.rows) * self.vx() + x.min(self.columns)])
    }

    /// FNV-1a over the heights and weights of chunk `(cx, cz)` (its vertices, borders
    /// included): the chunk's version.
    pub fn chunk_version(&self, cx: usize, cz: usize) -> u64 {
        let mut h: u64 = 0xcbf2_9ce4_8422_2325;
        let (x0, z0) = (cx * CHUNK, cz * CHUNK);
        let (x1, z1) = ((x0 + CHUNK).min(self.columns), (z0 + CHUNK).min(self.rows));
        for z in z0..=z1 {
            for x in x0..=x1 {
                let i = z * self.vx() + x;
                let [a, b] = self.heights[i].to_le_bytes();
                for byte in [
                    a,
                    b,
                    self.weights[i][0],
                    self.weights[i][1],
                    self.weights[i][2],
                    self.weights[i][3],
                ] {
                    h ^= u64::from(byte);
                    h = h.wrapping_mul(0x0000_0100_0000_01b3);
                }
            }
        }
        h | 1
    }

    /// Applies one stroke. `cx`, `cz` and `radius` are mm from the terrain's corner. Returns
    /// the vertices changed and the rectangle that may have changed (`None`: nothing).
    pub fn edit(
        &mut self,
        e: &GroundEdit,
        cx: i64,
        cz: i64,
        radius: i64,
    ) -> Result<(usize, Option<Touched>), String> {
        if radius < 1 {
            return Err("the radius must be at least 1 mm".into());
        }
        if radius > MAX_RADIUS_MM {
            return Err(format!(
                "the radius must be at most {} km",
                MAX_RADIUS_MM / 1_000_000
            ));
        }
        match e.mode {
            GroundEditMode::Smooth if !(0..=100).contains(&e.amount) => {
                return Err(format!(
                    "smooth takes an amount from 0 to 100 (percent), not {}",
                    e.amount
                ));
            }
            GroundEditMode::Paint if !(1..=255).contains(&e.amount) || e.layer > 3 => {
                return Err(format!(
                    "paint takes an amount from 1 to 255 and a layer from 0 to 3, not {} and {}",
                    e.amount, e.layer
                ));
            }
            GroundEditMode::Raise | GroundEditMode::Lower | GroundEditMode::Flatten
                if !(0..=65535).contains(&e.amount) =>
            {
                return Err(format!("the amount is in steps, 0 to 65535, not {}", e.amount));
            }
            _ => {}
        }
        let c = self.cell_mm;
        let lo = |v: i64| (v - radius).div_euclid(c).max(0);
        let hi = |v: i64, n: usize| (v + radius).div_euclid(c).min(n as i64);
        let (x0, x1) = (lo(cx), hi(cx, self.columns));
        let (z0, z1) = (lo(cz), hi(cz, self.rows));
        if x0 > x1 || z0 > z1 {
            return Ok((0, None));
        }
        let (x0, x1, z0, z1) = (x0 as usize, x1 as usize, z0 as usize, z1 as usize);
        let r2 = i128::from(radius) * i128::from(radius);
        let vx = self.vx();
        // Smoothing reads the heights as they were before this stroke.
        let before: Vec<u16> = if e.mode == GroundEditMode::Smooth {
            let (sx0, sz0) = (x0.saturating_sub(1), z0.saturating_sub(1));
            let (sx1, sz1) = ((x1 + 1).min(self.columns), (z1 + 1).min(self.rows));
            let mut v = Vec::with_capacity((sx1 - sx0 + 1) * (sz1 - sz0 + 1));
            for z in sz0..=sz1 {
                v.extend_from_slice(&self.heights[z * vx + sx0..=z * vx + sx1]);
            }
            v
        } else {
            Vec::new()
        };
        let (sx0, sz0) = (x0.saturating_sub(1), z0.saturating_sub(1));
        let sw = (x1 + 1).min(self.columns) - sx0 + 1;
        let mut changed = 0;
        for z in z0..=z1 {
            for x in x0..=x1 {
                let dx = i128::from(x as i64 * c - cx);
                let dz = i128::from(z as i64 * c - cz);
                let d2 = dx * dx + dz * dz;
                if d2 >= r2 {
                    continue;
                }
                // ((R^2 - d^2) / R^2)^2 times the amount, in integers.
                let f = (r2 - d2) * (r2 - d2);
                let scaled = |amount: i64| (i128::from(amount) * f / (r2 * r2)) as i64;
                let i = z * vx + x;
                match e.mode {
                    GroundEditMode::Raise
                    | GroundEditMode::Lower
                    | GroundEditMode::Flatten
                    | GroundEditMode::Smooth => {
                        let h = i64::from(self.heights[i]);
                        let target = match e.mode {
                            GroundEditMode::Raise => h + scaled(e.amount),
                            GroundEditMode::Lower => h - scaled(e.amount),
                            GroundEditMode::Flatten => {
                                let step = scaled(e.amount);
                                h + (e.height - h).clamp(-step, step)
                            }
                            _ => {
                                let at =
                                    |xx: usize, zz: usize| i64::from(before[(zz - sz0) * sw + (xx - sx0)]);
                                let (mut sum, mut n) = (0i64, 0i64);
                                for (ox, oz) in [
                                    (-1i64, -1i64),
                                    (0, -1),
                                    (1, -1),
                                    (-1, 0),
                                    (1, 0),
                                    (-1, 1),
                                    (0, 1),
                                    (1, 1),
                                ] {
                                    let (xx, zz) = (x as i64 + ox, z as i64 + oz);
                                    if xx >= 0
                                        && zz >= 0
                                        && xx <= self.columns as i64
                                        && zz <= self.rows as i64
                                    {
                                        sum += at(xx as usize, zz as usize);
                                        n += 1;
                                    }
                                }
                                let mean = sum.div_euclid(n.max(1));
                                let own = at(x, z);
                                own + ((mean - own) * scaled(e.amount)).div_euclid(100)
                            }
                        };
                        let v = target.clamp(0, 65535) as u16;
                        if v != self.heights[i] {
                            self.heights[i] = v;
                            changed += 1;
                        }
                    }
                    GroundEditMode::Paint => {
                        let w = self.weights[i];
                        let add = scaled(e.amount);
                        if add == 0 {
                            continue;
                        }
                        let new = paint(w, e.layer, add);
                        if new != w {
                            self.weights[i] = new;
                            changed += 1;
                        }
                    }
                }
            }
        }
        Ok((changed, Some(Touched { x0, z0, x1, z1 })))
    }
}

/// Raises `layer` by `add` (to at most 255) and scales the other layers so the four sum to
/// 255; any remainder of the integer split goes to `layer`.
pub fn paint(w: [u8; 4], layer: usize, add: i64) -> [u8; 4] {
    let t = (i64::from(w[layer]) + add).min(255);
    let others: i64 = (0..4).filter(|&k| k != layer).map(|k| i64::from(w[k])).sum();
    let room = 255 - t;
    let mut out = [0u8; 4];
    let mut used = 0;
    for k in 0..4 {
        if k == layer {
            continue;
        }
        let v = if others > 0 {
            i64::from(w[k]) * room / others
        } else {
            0
        };
        out[k] = v as u8;
        used += v;
    }
    out[layer] = (255 - used) as u8;
    out
}

/// Four weights from an RGBA pixel, made to sum to 255 (all zero: layer 0).
pub fn normalise(p: [u8; 4]) -> [u8; 4] {
    let sum: u32 = p.iter().map(|&v| u32::from(v)).sum();
    if sum == 0 {
        return [255, 0, 0, 0];
    }
    let mut out = [0u8; 4];
    let mut used = 0u32;
    for k in 1..4 {
        let v = u32::from(p[k]) * 255 / sum;
        out[k] = v as u8;
        used += v;
    }
    out[0] = (255 - used) as u8;
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn flat(columns: usize, rows: usize, h: u16) -> Grid {
        let n = (columns + 1) * (rows + 1);
        Grid {
            columns,
            rows,
            cell_mm: 1000,
            step_mm: 10,
            heights: vec![h; n],
            weights: vec![[255, 0, 0, 0]; n],
            base_heights: vec![h; n],
            base_weights: vec![[255, 0, 0, 0]; n],
        }
    }

    fn stroke(mode: GroundEditMode, amount: i64) -> GroundEdit {
        GroundEdit {
            mode,
            x: 0.0,
            z: 0.0,
            radius: 0.0,
            amount,
            layer: 1,
            height: 0,
        }
    }

    #[test]
    fn heights_between_vertices_follow_the_triangles() {
        let mut g = flat(2, 2, 0);
        // A ramp along X: 0, 100, 200 steps (0, 1, 2 m).
        for z in 0..3 {
            for x in 0..3 {
                g.heights[z * 3 + x] = (x * 100) as u16;
            }
        }
        assert_eq!(g.mm_at(500, 500), Some(500));
        assert_eq!(g.mm_at(1500, 250), Some(1500));
        assert_eq!(g.mm_at(-1, 0), None);
        let (h, n) = g.at(1.5, 0.25).unwrap();
        assert!((h - 1.5).abs() < 1e-9);
        assert!((n[0] + std::f64::consts::FRAC_1_SQRT_2).abs() < 1e-9);
    }

    #[test]
    fn raise_is_exact_and_falls_off() {
        let mut g = flat(10, 10, 100);
        let (n, t) = g
            .edit(&stroke(GroundEditMode::Raise, 50), 5000, 5000, 3000)
            .unwrap();
        assert!(n > 0);
        assert_eq!(g.heights[5 * 11 + 5], 150);
        assert!(g.heights[5 * 11 + 7] > 100 && g.heights[5 * 11 + 7] < 150);
        assert_eq!(g.heights[5 * 11 + 8], 100);
        assert_eq!(
            t,
            Some(Touched {
                x0: 2,
                z0: 2,
                x1: 8,
                z1: 8
            })
        );
        // Lower by the same amount undoes it exactly (same falloff, same integers).
        g.edit(&stroke(GroundEditMode::Lower, 50), 5000, 5000, 3000)
            .unwrap();
        assert!(g.heights.iter().all(|&h| h == 100));
    }

    #[test]
    fn smooth_flatten_and_paint() {
        let mut g = flat(4, 4, 0);
        g.heights[2 * 5 + 2] = 800;
        g.edit(&stroke(GroundEditMode::Smooth, 100), 2000, 2000, 1500)
            .unwrap();
        assert_eq!(g.heights[2 * 5 + 2], 0);
        let mut f = stroke(GroundEditMode::Flatten, 30);
        f.height = 100;
        g.edit(&f, 2000, 2000, 1500).unwrap();
        assert_eq!(g.heights[2 * 5 + 2], 30);
        g.edit(&stroke(GroundEditMode::Paint, 255), 2000, 2000, 1500)
            .unwrap();
        assert_eq!(g.weights[2 * 5 + 2], [0, 255, 0, 0]);
        assert_eq!(paint([100, 100, 55, 0], 2, 100), [50, 50, 155, 0]);
        assert_eq!(normalise([0, 0, 0, 0]), [255, 0, 0, 0]);
        assert_eq!(
            normalise([1, 1, 1, 1]).iter().map(|&v| u32::from(v)).sum::<u32>(),
            255
        );
        assert!(g.edit(&stroke(GroundEditMode::Smooth, 101), 0, 0, 10).is_err());
    }

    /// The falloff is exact in i128 only up to a radius: past it a stroke is refused, not
    /// wrapped (2^32 mm divided by zero; 1,000 km turned a raise into a lowering).
    #[test]
    fn a_radius_past_the_falloffs_range_is_refused() {
        let mut g = flat(4, 4, 100);
        for r in [1_i64 << 32, 1_000_000_000] {
            assert!(
                g.edit(&stroke(GroundEditMode::Raise, 1000), 2000, 2000, r)
                    .is_err()
            );
        }
        assert!(g.heights.iter().all(|&h| h == 100));
        g.edit(&stroke(GroundEditMode::Raise, 1000), 2000, 2000, MAX_RADIUS_MM)
            .unwrap();
        assert!(g.heights.iter().all(|&h| h > 100));
    }
}
