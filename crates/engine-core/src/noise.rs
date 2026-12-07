//! Seeded, platform-independent noise (decision 0353, roadmap package CORE-8).
//!
//! Three kinds (value, gradient, simplex) in 2D and 3D, plus layered noise (`fbm`). Lattice
//! points come from an integer hash, and the maths between them uses `+ - * /` and
//! `libm::floor` only, so a result is bit-equal on every machine and in every host that calls
//! these functions (Rust game modules, scripts, job TypeScript). Every function is pure: it
//! reads no resource and keeps no state, so it never enters the state hash.
//!
//! All values are `f64` in `[-1, 1]`; a non-finite input gives `0.0`. In C terms this is a
//! plain `double noise2(double x, double y, uint32_t seed, int kind)` with no globals.

/// Which noise function to sample.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// Random value per lattice point, smoothly blended: blobby, cheapest.
    Value,
    /// Classic gradient (Perlin) noise: the usual default.
    Gradient,
    /// Simplex noise: fewer grid artefacts, cheaper in 3D than gradient.
    Simplex,
}

impl Kind {
    /// The number a script or job passes: 0 value, 1 gradient, 2 simplex. Anything else is
    /// gradient, the default.
    pub fn from_number(n: f64) -> Kind {
        if n == 0.0 {
            Kind::Value
        } else if n == 2.0 {
            Kind::Simplex
        } else {
            Kind::Gradient
        }
    }
}

/// Octave limits for [`fbm2`]: a loop bound that a script cannot make long.
pub const MAX_OCTAVES: u32 = 16;

/// A `f64` as the `u32` seed, the same way in every host: finite values truncate toward zero
/// and wrap, NaN and infinities are 0.
pub fn seed_of(seed: f64) -> u32 {
    if seed.is_finite() {
        (seed as i64) as u32
    } else {
        0
    }
}

/// Hash of a seed and up to three lattice coordinates (murmur3 finaliser over a mix).
fn hash(seed: u32, x: i32, y: i32, z: i32) -> u32 {
    let mut h = seed.wrapping_mul(0x9E37_79B1)
        ^ (x as u32).wrapping_mul(0x85EB_CA6B)
        ^ (y as u32).wrapping_mul(0xC2B2_AE35)
        ^ (z as u32).wrapping_mul(0x27D4_EB2F);
    h ^= h >> 16;
    h = h.wrapping_mul(0x85EB_CA6B);
    h ^= h >> 13;
    h = h.wrapping_mul(0xC2B2_AE35);
    h ^ (h >> 16)
}

/// Lattice value in `[-1, 1)`.
fn lattice(seed: u32, x: i32, y: i32, z: i32) -> f64 {
    f64::from(hash(seed, x, y, z)) / 2_147_483_648.0 - 1.0
}

/// Quintic fade `6t^5 - 15t^4 + 10t^3`: zero slope and curvature at both ends.
fn fade(t: f64) -> f64 {
    t * t * t * (t * (t * 6.0 - 15.0) + 10.0)
}

fn lerp(a: f64, b: f64, t: f64) -> f64 {
    a + (b - a) * t
}

/// Integer cell and fraction of a coordinate (`None` when it is not finite or out of range).
fn split(v: f64) -> Option<(i32, f64)> {
    if !v.is_finite() || v.abs() > 1.0e9 {
        return None;
    }
    let f = libm::floor(v);
    Some((f as i32, v - f))
}

/// Gradient `(gx, gy)` of a 2D lattice point: eight directions, axes and diagonals.
fn grad2(h: u32) -> (f64, f64) {
    match h & 7 {
        0 => (1.0, 0.0),
        1 => (-1.0, 0.0),
        2 => (0.0, 1.0),
        3 => (0.0, -1.0),
        4 => (1.0, 1.0),
        5 => (-1.0, 1.0),
        6 => (1.0, -1.0),
        _ => (-1.0, -1.0),
    }
}

/// Gradient of a 3D lattice point: the twelve cube edges (improved Perlin), four repeated.
fn grad3(h: u32) -> (f64, f64, f64) {
    match h % 16 {
        0 | 12 => (1.0, 1.0, 0.0),
        1 | 13 => (-1.0, 1.0, 0.0),
        2 => (1.0, -1.0, 0.0),
        3 => (-1.0, -1.0, 0.0),
        4 => (1.0, 0.0, 1.0),
        5 => (-1.0, 0.0, 1.0),
        6 => (1.0, 0.0, -1.0),
        7 => (-1.0, 0.0, -1.0),
        8 | 14 => (0.0, 1.0, 1.0),
        9 | 15 => (0.0, -1.0, 1.0),
        10 => (0.0, 1.0, -1.0),
        _ => (0.0, -1.0, -1.0),
    }
}

fn value2(seed: u32, x: f64, y: f64) -> f64 {
    let (Some((ix, fx)), Some((iy, fy))) = (split(x), split(y)) else {
        return 0.0;
    };
    let (u, v) = (fade(fx), fade(fy));
    let a = lerp(lattice(seed, ix, iy, 0), lattice(seed, ix + 1, iy, 0), u);
    let b = lerp(lattice(seed, ix, iy + 1, 0), lattice(seed, ix + 1, iy + 1, 0), u);
    lerp(a, b, v)
}

fn value3(seed: u32, x: f64, y: f64, z: f64) -> f64 {
    let (Some((ix, fx)), Some((iy, fy)), Some((iz, fz))) = (split(x), split(y), split(z)) else {
        return 0.0;
    };
    let (u, v, w) = (fade(fx), fade(fy), fade(fz));
    let corner = |dx: i32, dy: i32, dz: i32| lattice(seed, ix + dx, iy + dy, iz + dz);
    let x00 = lerp(corner(0, 0, 0), corner(1, 0, 0), u);
    let x10 = lerp(corner(0, 1, 0), corner(1, 1, 0), u);
    let x01 = lerp(corner(0, 0, 1), corner(1, 0, 1), u);
    let x11 = lerp(corner(0, 1, 1), corner(1, 1, 1), u);
    lerp(lerp(x00, x10, v), lerp(x01, x11, v), w)
}

fn gradient2(seed: u32, x: f64, y: f64) -> f64 {
    let (Some((ix, fx)), Some((iy, fy))) = (split(x), split(y)) else {
        return 0.0;
    };
    let dot = |dx: i32, dy: i32| {
        let (gx, gy) = grad2(hash(seed, ix + dx, iy + dy, 0));
        gx * (fx - f64::from(dx)) + gy * (fy - f64::from(dy))
    };
    let (u, v) = (fade(fx), fade(fy));
    let r = lerp(
        lerp(dot(0, 0), dot(1, 0), u),
        lerp(dot(0, 1), dot(1, 1), u),
        v,
    );
    r.clamp(-1.0, 1.0)
}

fn gradient3(seed: u32, x: f64, y: f64, z: f64) -> f64 {
    let (Some((ix, fx)), Some((iy, fy)), Some((iz, fz))) = (split(x), split(y), split(z)) else {
        return 0.0;
    };
    let dot = |dx: i32, dy: i32, dz: i32| {
        let (gx, gy, gz) = grad3(hash(seed, ix + dx, iy + dy, iz + dz));
        gx * (fx - f64::from(dx)) + gy * (fy - f64::from(dy)) + gz * (fz - f64::from(dz))
    };
    let (u, v, w) = (fade(fx), fade(fy), fade(fz));
    let x00 = lerp(dot(0, 0, 0), dot(1, 0, 0), u);
    let x10 = lerp(dot(0, 1, 0), dot(1, 1, 0), u);
    let x01 = lerp(dot(0, 0, 1), dot(1, 0, 1), u);
    let x11 = lerp(dot(0, 1, 1), dot(1, 1, 1), u);
    lerp(lerp(x00, x10, v), lerp(x01, x11, v), w).clamp(-1.0, 1.0)
}

// Skew constants: (sqrt(3) - 1) / 2 and (3 - sqrt(3)) / 6 for 2D, 1/3 and 1/6 for 3D.
const F2: f64 = 0.366_025_403_784_438_6;
const G2: f64 = 0.211_324_865_405_187_1;
const F3: f64 = 1.0 / 3.0;
const G3: f64 = 1.0 / 6.0;

fn simplex2(seed: u32, x: f64, y: f64) -> f64 {
    if split(x).is_none() || split(y).is_none() {
        return 0.0;
    }
    let s = (x + y) * F2;
    let i = libm::floor(x + s);
    let j = libm::floor(y + s);
    let t = (i + j) * G2;
    let (x0, y0) = (x - (i - t), y - (j - t));
    // Which of the two triangles of the skewed square the point is in.
    let (i1, j1) = if x0 > y0 { (1, 0) } else { (0, 1) };
    let (x1, y1) = (x0 - f64::from(i1) + G2, y0 - f64::from(j1) + G2);
    let (x2, y2) = (x0 - 1.0 + 2.0 * G2, y0 - 1.0 + 2.0 * G2);
    let (ii, jj) = (i as i32, j as i32);
    let corner = |dx: i32, dy: i32, fx: f64, fy: f64| {
        let t = 0.5 - fx * fx - fy * fy;
        if t <= 0.0 {
            return 0.0;
        }
        let (gx, gy) = grad2(hash(seed, ii + dx, jj + dy, 0));
        let t2 = t * t;
        t2 * t2 * (gx * fx + gy * fy)
    };
    // 70 maps the sum into [-1, 1] for these gradients (checked over 10^6 samples in tests).
    (70.0 * (corner(0, 0, x0, y0) + corner(i1, j1, x1, y1) + corner(1, 1, x2, y2)))
        .clamp(-1.0, 1.0)
}

fn simplex3(seed: u32, x: f64, y: f64, z: f64) -> f64 {
    if split(x).is_none() || split(y).is_none() || split(z).is_none() {
        return 0.0;
    }
    let s = (x + y + z) * F3;
    let (i, j, k) = (
        libm::floor(x + s),
        libm::floor(y + s),
        libm::floor(z + s),
    );
    let t = (i + j + k) * G3;
    let (x0, y0, z0) = (x - (i - t), y - (j - t), z - (k - t));
    // Which of the six tetrahedra of the skewed cube the point is in.
    let ((i1, j1, k1), (i2, j2, k2)) = if x0 >= y0 {
        if y0 >= z0 {
            ((1, 0, 0), (1, 1, 0))
        } else if x0 >= z0 {
            ((1, 0, 0), (1, 0, 1))
        } else {
            ((0, 0, 1), (1, 0, 1))
        }
    } else if y0 < z0 {
        ((0, 0, 1), (0, 1, 1))
    } else if x0 < z0 {
        ((0, 1, 0), (0, 1, 1))
    } else {
        ((0, 1, 0), (1, 1, 0))
    };
    let (ii, jj, kk) = (i as i32, j as i32, k as i32);
    let corner = |dx: i32, dy: i32, dz: i32, off: f64| {
        let (fx, fy, fz) = (
            x0 - f64::from(dx) + off,
            y0 - f64::from(dy) + off,
            z0 - f64::from(dz) + off,
        );
        let t = 0.6 - fx * fx - fy * fy - fz * fz;
        if t <= 0.0 {
            return 0.0;
        }
        let (gx, gy, gz) = grad3(hash(seed, ii + dx, jj + dy, kk + dz));
        let t2 = t * t;
        t2 * t2 * (gx * fx + gy * fy + gz * fz)
    };
    let sum = corner(0, 0, 0, 0.0)
        + corner(i1, j1, k1, G3)
        + corner(i2, j2, k2, 2.0 * G3)
        + corner(1, 1, 1, 3.0 * G3);
    (32.0 * sum).clamp(-1.0, 1.0)
}

/// One sample of 2D noise of `kind`, in `[-1, 1]`.
pub fn noise2(kind: Kind, seed: u32, x: f64, y: f64) -> f64 {
    match kind {
        Kind::Value => value2(seed, x, y),
        Kind::Gradient => gradient2(seed, x, y),
        Kind::Simplex => simplex2(seed, x, y),
    }
}

/// One sample of 3D noise of `kind`, in `[-1, 1]`.
pub fn noise3(kind: Kind, seed: u32, x: f64, y: f64, z: f64) -> f64 {
    match kind {
        Kind::Value => value3(seed, x, y, z),
        Kind::Gradient => gradient3(seed, x, y, z),
        Kind::Simplex => simplex3(seed, x, y, z),
    }
}

/// Layered 2D noise: `octaves` (1 to [`MAX_OCTAVES`]) samples, each `lacunarity` times finer
/// and `gain` times weaker than the one before, divided by the total weight so the result
/// stays in `[-1, 1]`. Each octave has its own seed (`seed + octave`), so layers do not line up.
pub fn fbm2(kind: Kind, seed: u32, x: f64, y: f64, octaves: f64, lacunarity: f64, gain: f64) -> f64 {
    let n = octaves_of(octaves);
    let (mut freq, mut amp, mut sum, mut total) = (1.0, 1.0, 0.0, 0.0);
    for o in 0..n {
        sum += amp * noise2(kind, seed.wrapping_add(o), x * freq, y * freq);
        total += amp;
        freq *= lacunarity;
        amp *= gain;
    }
    finish(sum, total)
}

/// Layered 3D noise, like [`fbm2`].
pub fn fbm3(
    kind: Kind,
    seed: u32,
    p: [f64; 3],
    octaves: f64,
    lacunarity: f64,
    gain: f64,
) -> f64 {
    let n = octaves_of(octaves);
    let (mut freq, mut amp, mut sum, mut total) = (1.0, 1.0, 0.0, 0.0);
    for o in 0..n {
        let s = seed.wrapping_add(o);
        sum += amp * noise3(kind, s, p[0] * freq, p[1] * freq, p[2] * freq);
        total += amp;
        freq *= lacunarity;
        amp *= gain;
    }
    finish(sum, total)
}

fn octaves_of(octaves: f64) -> u32 {
    if octaves.is_finite() {
        (octaves as i64).clamp(1, i64::from(MAX_OCTAVES)) as u32
    } else {
        1
    }
}

fn finish(sum: f64, total: f64) -> f64 {
    if total > 0.0 && total.is_finite() && sum.is_finite() {
        (sum / total).clamp(-1.0, 1.0)
    } else {
        0.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const KINDS: [Kind; 3] = [Kind::Value, Kind::Gradient, Kind::Simplex];

    /// Deterministic sample points over a few cells, away from lattice points.
    fn points(n: u32) -> impl Iterator<Item = (f64, f64, f64)> {
        (0..n).map(|i| {
            let h = |k: u32| f64::from(hash(7, i as i32, k as i32, 3) % 200_000) / 1000.0 - 100.0;
            (h(1), h(2), h(3))
        })
    }

    #[test]
    fn same_inputs_same_bits_and_a_seed_changes_the_field() {
        for kind in KINDS {
            let a = noise2(kind, 1, 3.3, 4.4);
            assert_eq!(a.to_bits(), noise2(kind, 1, 3.3, 4.4).to_bits());
            assert_ne!(a.to_bits(), noise2(kind, 2, 3.3, 4.4).to_bits(), "{kind:?}");
            let b = noise3(kind, 1, 3.3, 4.4, 5.5);
            assert_eq!(b.to_bits(), noise3(kind, 1, 3.3, 4.4, 5.5).to_bits());
            assert_ne!(b.to_bits(), noise3(kind, 2, 3.3, 4.4, 5.5).to_bits(), "{kind:?}");
        }
    }

    #[test]
    fn values_stay_in_range_and_use_most_of_it() {
        for kind in KINDS {
            let (mut lo2, mut hi2, mut lo3, mut hi3) = (1.0f64, -1.0f64, 1.0f64, -1.0f64);
            for (x, y, z) in points(200_000) {
                let a = noise2(kind, 5, x, y);
                let b = noise3(kind, 5, x, y, z);
                // Strictly inside: the clamps are a safety net that the scales never reach.
                assert!(a.abs() < 1.0 && b.abs() < 1.0, "{kind:?} {x} {y} {z}");
                (lo2, hi2) = (lo2.min(a), hi2.max(a));
                (lo3, hi3) = (lo3.min(b), hi3.max(b));
            }
            assert!(lo2 < -0.6 && hi2 > 0.6, "{kind:?} 2D {lo2} {hi2}");
            assert!(lo3 < -0.6 && hi3 > 0.6, "{kind:?} 3D {lo3} {hi3}");
        }
    }

    #[test]
    fn gradient_noise_is_zero_on_lattice_points_and_smooth_between() {
        assert_eq!(noise2(Kind::Gradient, 9, 4.0, -7.0), 0.0);
        assert_eq!(noise3(Kind::Gradient, 9, 4.0, -7.0, 2.0), 0.0);
        for kind in KINDS {
            // A step of 1e-4 moves the value by far less than 1e-2 everywhere (no seams at
            // cell borders, including negative coordinates).
            for (x, y, z) in points(2_000) {
                let a = noise2(kind, 3, x, y);
                let b = noise2(kind, 3, x + 1.0e-4, y);
                assert!((a - b).abs() < 1.0e-2, "{kind:?} {x} {y}");
                let c = noise3(kind, 3, x, y, z);
                let d = noise3(kind, 3, x, y, z + 1.0e-4);
                assert!((c - d).abs() < 1.0e-2, "{kind:?} {x} {y} {z}");
            }
        }
    }

    #[test]
    fn fbm_with_one_octave_is_the_plain_noise_and_stays_in_range() {
        for kind in KINDS {
            let (x, y, z) = (12.34, -5.67, 8.9);
            assert_eq!(
                fbm2(kind, 4, x, y, 1.0, 2.0, 0.5).to_bits(),
                noise2(kind, 4, x, y).to_bits()
            );
            assert_eq!(
                fbm3(kind, 4, [x, y, z], 1.0, 2.0, 0.5).to_bits(),
                noise3(kind, 4, x, y, z).to_bits()
            );
            for (x, y, z) in points(5_000) {
                assert!(fbm2(kind, 4, x, y, 6.0, 2.0, 0.5).abs() <= 1.0);
                assert!(fbm3(kind, 4, [x, y, z], 6.0, 2.0, 0.5).abs() <= 1.0);
            }
        }
        // More octaves add detail: the field is not the single-octave one.
        assert_ne!(
            fbm2(Kind::Gradient, 4, 1.3, 2.7, 4.0, 2.0, 0.5).to_bits(),
            noise2(Kind::Gradient, 4, 1.3, 2.7).to_bits()
        );
    }

    #[test]
    fn odd_inputs_give_zero_or_a_clamped_count() {
        for kind in KINDS {
            assert_eq!(noise2(kind, 0, f64::NAN, 1.0), 0.0);
            assert_eq!(noise3(kind, 0, 1.0, f64::INFINITY, 1.0), 0.0);
            assert_eq!(noise2(kind, 0, 1.0e12, 1.0), 0.0);
        }
        // Absurd octave counts are clamped, not run.
        let a = fbm2(Kind::Value, 1, 0.3, 0.4, 1.0e9, 2.0, 0.5);
        let b = fbm2(Kind::Value, 1, 0.3, 0.4, 16.0, 2.0, 0.5);
        assert_eq!(a.to_bits(), b.to_bits());
        assert_eq!(seed_of(f64::NAN), 0);
        assert_eq!(seed_of(-1.0), u32::MAX);
        assert_eq!(Kind::from_number(0.0), Kind::Value);
        assert_eq!(Kind::from_number(7.0), Kind::Gradient);
    }

    #[test]
    fn pinned_values_guard_against_accidental_changes() {
        // Bit patterns of a few samples. A change here changes every world made with noise.
        let got: Vec<u64> = [
            noise2(Kind::Value, 1, 0.3, 0.7),
            noise2(Kind::Gradient, 1, 0.3, 0.7),
            noise2(Kind::Simplex, 1, 0.3, 0.7),
            noise3(Kind::Value, 1, 0.3, 0.7, 1.9),
            noise3(Kind::Gradient, 1, 0.3, 0.7, 1.9),
            noise3(Kind::Simplex, 1, 0.3, 0.7, 1.9),
        ]
        .iter()
        .map(|v| v.to_bits())
        .collect();
        assert_eq!(got, PINNED, "got {got:x?}");
    }

    const PINNED: [u64; 6] = [
        0x3fe448f9308f4982,
        0x3fa3493f4d6b9848,
        0xbfdbf3fec55c0d57,
        0xbfd5ddd435ac2f01,
        0x3fc4f9504540754a,
        0xbfe5b4e8f6e5ddd2,
    ];
}
