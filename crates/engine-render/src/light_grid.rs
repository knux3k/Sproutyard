//! Baked light probe grids (REN-11, decisions 0398 and 0399): where the probes stand, how six
//! captured faces become four numbers per colour, and the bake file.
//!
//! A probe keeps the light arriving at its point as first-order spherical harmonics (L1):
//! per colour a constant and a direction, already convolved with the cosine lobe and divided
//! by PI, so `a + dot(b, n)` is the light a white diffuse surface facing `n` reflects. Four
//! numbers per colour, three 16-bit floats texels per probe: the lit shader reads three
//! trilinear samples per pixel. Second order (nine numbers) would sharpen the direction a
//! little for more than twice the reads; the grid is for soft bounced light, so L1 it is.
//!
//! The file (little-endian): `SYLP`, version `u32`, probes per axis `[u32; 3]`, lowest probe
//! `[f32; 3]`, spacing `f32`, bounces `u32`, the still scene's key `u64` ([`source_key`]: what
//! `light_bake` with `check` compares to tell a bake out of date), then 12 half floats per probe (x fastest, then y,
//! then z), each probe red `[a, bx, by, bz]`, then green, then blue. Every step of the bake
//! sums in a fixed order in `f64`, so the same scene on the same GPU and driver gives the
//! same bytes.

use crate::environment::{HDR_MAX, f16_bits};
use crate::extract::View;
use glam::{DVec3, Vec3};

/// First bytes of a bake file.
pub const MAGIC: [u8; 4] = *b"SYLP";
/// Version of the bake file.
pub const VERSION: u32 = 1;
/// Half floats per probe: four per colour.
pub const VALUES: usize = 12;
/// Texels along a captured face's side (a multiple of 32 so a row of half floats is
/// 256-byte aligned): 6 x 32 x 32 directions per probe is plenty for L1.
pub const FACE: u32 = 32;
/// Bytes before the values.
const HEADER: usize = 4 + 4 + 12 + 12 + 4 + 4 + 8;

/// A grid of light probes as the frame holds it (from `LightProbes`).
#[derive(Debug, Clone, PartialEq)]
pub struct LightGridData {
    /// Scene id of the entity with `LightProbes`.
    pub entity: u64,
    /// The lowest probe (world, the frame's cell).
    pub min: Vec3,
    /// Metres between probes.
    pub spacing: f32,
    /// Probes per axis.
    pub counts: [u32; 3],
    /// The bake, relative to the scene file.
    pub file: String,
    /// Bounces a bake runs.
    pub bounces: u32,
}

impl LightGridData {
    /// A grid of `counts` probes `spacing` apart, centred on `center`.
    pub fn centred(entity: u64, center: Vec3, spacing: f32, counts: [u32; 3]) -> Self {
        let span = Vec3::new(
            (counts[0].max(1) - 1) as f32,
            (counts[1].max(1) - 1) as f32,
            (counts[2].max(1) - 1) as f32,
        ) * spacing;
        Self {
            entity,
            min: center - span * 0.5,
            spacing,
            counts,
            file: String::new(),
            bounces: 1,
        }
    }

    /// Number of probes.
    pub fn len(&self) -> usize {
        self.counts.iter().map(|&c| c as usize).product()
    }

    /// True for a grid of no probes (never made by `extract`).
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Where probe `i` stands (x fastest, then y, then z).
    pub fn position(&self, i: usize) -> Vec3 {
        let [nx, ny, _] = self.counts.map(|c| c.max(1) as usize);
        let (x, y, z) = (i % nx, (i / nx) % ny, i / (nx * ny));
        self.min + Vec3::new(x as f32, y as f32, z as f32) * self.spacing
    }

    /// True when `other` describes the same probes (the file of a bake for this grid).
    pub fn same_probes(&self, other: &Self) -> bool {
        self.counts == other.counts
            && (self.min - other.min).abs().max_element() <= 1e-3
            && (self.spacing - other.spacing).abs() <= 1e-4
    }
}

/// A finished bake: the grid, the key of the still scene it was baked from, and
/// [`VALUES`] half floats per probe.
#[derive(Debug, Clone, PartialEq)]
pub struct Bake {
    pub grid: LightGridData,
    pub source: u64,
    pub values: Vec<u16>,
}

impl Bake {
    /// The bake file's bytes.
    pub fn encode(&self) -> Vec<u8> {
        let grid = &self.grid;
        let mut out = Vec::with_capacity(HEADER + self.values.len() * 2);
        out.extend_from_slice(&MAGIC);
        out.extend_from_slice(&VERSION.to_le_bytes());
        for c in grid.counts {
            out.extend_from_slice(&c.to_le_bytes());
        }
        for v in grid.min.to_array() {
            out.extend_from_slice(&v.to_le_bytes());
        }
        out.extend_from_slice(&grid.spacing.to_le_bytes());
        out.extend_from_slice(&grid.bounces.to_le_bytes());
        out.extend_from_slice(&self.source.to_le_bytes());
        for v in &self.values {
            out.extend_from_slice(&v.to_le_bytes());
        }
        out
    }

    /// A bake read from a file's bytes. Errors name what is wrong.
    pub fn decode(bytes: &[u8]) -> Result<Self, String> {
        if bytes.len() < HEADER || bytes[..4] != MAGIC {
            return Err("not a light probe bake (no SYLP header)".to_string());
        }
        let word = |at: usize| [bytes[at], bytes[at + 1], bytes[at + 2], bytes[at + 3]];
        let version = u32::from_le_bytes(word(4));
        if version != VERSION {
            return Err(format!("bake version {version}, this engine reads {VERSION}"));
        }
        let counts = [8, 12, 16].map(|at| u32::from_le_bytes(word(at)));
        let min = Vec3::from([20, 24, 28].map(|at| f32::from_le_bytes(word(at))));
        let spacing = f32::from_le_bytes(word(32));
        let bounces = u32::from_le_bytes(word(36));
        let mut key = [0u8; 8];
        key.copy_from_slice(&bytes[40..48]);
        let probes = counts.iter().map(|&c| c as usize).product::<usize>();
        if counts.contains(&0)
            || counts
                .iter()
                .any(|&c| c > engine_core::light_probes::MAX_PER_AXIS)
            || bytes.len() != HEADER + probes * VALUES * 2
        {
            return Err(format!(
                "bake of {}x{}x{} probes has {} bytes",
                counts[0],
                counts[1],
                counts[2],
                bytes.len()
            ));
        }
        let values = bytes[HEADER..]
            .as_chunks::<2>()
            .0
            .iter()
            .map(|&b| u16::from_le_bytes(b))
            .collect();
        let grid = LightGridData {
            entity: 0,
            min,
            spacing,
            counts,
            file: String::new(),
            bounces,
        };
        Ok(Self {
            grid,
            source: u64::from_le_bytes(key),
            values,
        })
    }
}

/// A key of what a bake sees in `still` (a frame made by [`still_frame`]): the models with
/// their places and looks, the lights, ambient, environment, sky and fog. FNV-1a over their
/// debug text, which prints every number exactly. Not a cryptographic hash: it only tells
/// an agent that the scene changed since the bake.
pub fn source_key(still: &crate::extract::FrameData) -> u64 {
    let meshes: Vec<_> = still
        .meshes
        .iter()
        .map(|m| {
            (
                m.entity,
                &m.asset,
                m.world,
                &m.material,
                m.emissive,
                m.tint,
                m.surface,
            )
        })
        .collect();
    let text = format!(
        "{:?}|{:?}|{:?}|{:?}|{:?}|{:?}|{:?}|{:?}|{:?}",
        meshes,
        still.lights,
        still.local_lights,
        still.ambient,
        still.environment,
        still.sky,
        still.fog,
        still.surfaces,
        still
            .light_grid
            .as_ref()
            .map(|g| (g.counts, g.spacing, g.min, g.bounces)),
    );
    let mut h = 0xcbf2_9ce4_8422_2325u64;
    for b in text.bytes() {
        h = (h ^ u64::from(b)).wrapping_mul(0x0000_0100_0000_01b3);
    }
    h
}

/// What a bake draws of `frame`: models, shapes, game meshes, decals, water, lights and sky,
/// without what moves (`NotBaked` entities, particles, crowds, bulk copies, sprites, screen
/// UI, rain) and without reflection probes. Keeps `light_grid`, so the bake knows its grid.
pub fn still_frame(frame: &crate::extract::FrameData) -> crate::extract::FrameData {
    let mut still = frame.clone();
    still
        .meshes
        .retain(|m| frame.not_baked.binary_search(&m.entity).is_err());
    still.particles.clear();
    still.crowds.clear();
    still.bulk.clear();
    still.sprites.clear();
    still.sprite_batches.clear();
    still.quads.clear();
    still.ui.clear();
    still.light2d = None;
    still.precipitation = None;
    still.probes.clear();
    still
}

/// Projects six captured faces (row-major RGBA16F, `size` x `size`, seen through `views` as
/// [`crate::probes::face_views`] makes them) onto L1 spherical harmonics, convolved with the
/// cosine lobe and divided by PI: red `[a, bx, by, bz]`, green, blue, as half floats.
///
/// Each face sees a little more than 90 degrees; only texels inside the cube face count, each
/// by the solid angle it covers, and the sum is scaled to the whole sphere. Sums run in a
/// fixed order in `f64`.
pub fn project_faces(faces: &[Vec<u16>], size: u32, views: &[View]) -> [u16; VALUES] {
    let n = size as usize;
    // Half the face's field of view: `face_views` uses 2 * atan(1.02).
    let t = 1.02f64;
    let texel = 2.0 * t / n as f64;
    let mut c = [DVec3::ZERO; 4];
    let mut total = 0.0f64;
    for (face, view) in faces.iter().zip(views) {
        let to_world = view.view.inverse();
        for y in 0..n {
            let b = (1.0 - (y as f64 + 0.5) / n as f64 * 2.0) * t;
            for x in 0..n {
                let a = ((x as f64 + 0.5) / n as f64 * 2.0 - 1.0) * t;
                if a.abs() > 1.0 || b.abs() > 1.0 {
                    continue;
                }
                let d_omega = texel * texel / (1.0 + a * a + b * b).powf(1.5);
                let d = to_world
                    .transform_vector3(Vec3::new(a as f32, b as f32, -1.0))
                    .normalize()
                    .as_dvec3();
                let i = (y * n + x) * 4;
                let l = Vec3::new(
                    crate::probes::f16_to_f32(face[i]),
                    crate::probes::f16_to_f32(face[i + 1]),
                    crate::probes::f16_to_f32(face[i + 2]),
                );
                let l = if l.is_finite() {
                    l.clamp(Vec3::ZERO, Vec3::splat(HDR_MAX)).as_dvec3()
                } else {
                    DVec3::ZERO
                };
                c[0] += l * (0.282_095 * d_omega);
                c[1] += l * (0.488_603 * d.x * d_omega);
                c[2] += l * (0.488_603 * d.y * d_omega);
                c[3] += l * (0.488_603 * d.z * d_omega);
                total += d_omega;
            }
        }
    }
    let scale = if total > 0.0 {
        4.0 * std::f64::consts::PI / total
    } else {
        0.0
    };
    // Basis constant times the cosine lobe's band factor over PI (1 and 2/3).
    let a = c[0] * (scale * 0.282_095);
    let b = [c[1], c[2], c[3]].map(|v| v * (scale * 0.488_603 * 2.0 / 3.0));
    let mut out = [0u16; VALUES];
    for ch in 0..3 {
        let pick = |v: DVec3| [v.x, v.y, v.z][ch] as f32;
        out[ch * 4] = f16_bits(pick(a));
        out[ch * 4 + 1] = f16_bits(pick(b[0]));
        out[ch * 4 + 2] = f16_bits(pick(b[1]));
        out[ch * 4 + 3] = f16_bits(pick(b[2]));
    }
    out
}

/// The light a white diffuse surface facing `n` reflects at probe values `v` (red, green,
/// blue), as the lit shader works it out from one probe.
pub fn evaluate(v: &[u16], n: Vec3) -> Vec3 {
    let f = |i: usize| crate::probes::f16_to_f32(v[i]);
    let ch = |c: usize| (f(c * 4) + f(c * 4 + 1) * n.x + f(c * 4 + 2) * n.y + f(c * 4 + 3) * n.z).max(0.0);
    Vec3::new(ch(0), ch(1), ch(2))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::environment::f16_bits;

    fn faces_of(color: impl Fn(Vec3) -> Vec3, views: &[View]) -> Vec<Vec<u16>> {
        let n = FACE as usize;
        views
            .iter()
            .map(|v| {
                let to_world = v.view.inverse();
                let mut f = Vec::with_capacity(n * n * 4);
                for y in 0..n {
                    for x in 0..n {
                        let a = ((x as f32 + 0.5) / n as f32 * 2.0 - 1.0) * 1.02;
                        let b = (1.0 - (y as f32 + 0.5) / n as f32 * 2.0) * 1.02;
                        let d = to_world.transform_vector3(Vec3::new(a, b, -1.0)).normalize();
                        let c = color(d);
                        f.extend([f16_bits(c.x), f16_bits(c.y), f16_bits(c.z), f16_bits(1.0)]);
                    }
                }
                f
            })
            .collect()
    }

    /// Light of 1 from everywhere lights a white surface to 1 whichever way it faces.
    #[test]
    fn even_light_gives_one_everywhere() {
        let views = crate::probes::face_views(Vec3::new(1.0, 2.0, 3.0), 50.0);
        let v = project_faces(&faces_of(|_| Vec3::ONE, &views), FACE, &views);
        for n in [Vec3::X, Vec3::NEG_Y, Vec3::Z, Vec3::new(0.6, 0.0, -0.8)] {
            let e = evaluate(&v, n);
            assert!((e - Vec3::ONE).abs().max_element() < 0.01, "{n:?}: {e:?}");
        }
    }

    /// Red light from below shows on a surface facing down, not on one facing up.
    #[test]
    fn light_from_one_side_shows_on_that_side() {
        let views = crate::probes::face_views(Vec3::ZERO, 50.0);
        let below = |d: Vec3| if d.y < 0.0 { Vec3::X } else { Vec3::ZERO };
        let v = project_faces(&faces_of(below, &views), FACE, &views);
        let down = evaluate(&v, Vec3::NEG_Y);
        let up = evaluate(&v, Vec3::Y);
        // Exact cosine-weighted answer for a facing hemisphere of radiance 1 is 1; L1 gives
        // 0.5 + 0.5 * 2/3 * 1.5 = 1.0 facing it and 0.0 facing away.
        assert!((down.x - 1.0).abs() < 0.03, "{down:?}");
        assert!(up.x < 0.03 && down.y == 0.0, "{up:?}");
    }

    #[test]
    fn files_round_trip_and_refuse_damage() {
        let mut grid = LightGridData::centred(7, Vec3::new(0.0, 1.0, 0.0), 0.5, [3, 2, 1]);
        grid.bounces = 2;
        let values: Vec<u16> = (0..grid.len() * VALUES).map(|i| i as u16).collect();
        let bake = Bake {
            grid: grid.clone(),
            source: 0x0123_4567_89ab_cdef,
            values: values.clone(),
        };
        let bytes = bake.encode();
        let back = Bake::decode(&bytes).unwrap();
        assert!(back.grid.same_probes(&grid));
        assert_eq!(
            (back.grid.bounces, back.source, back.values),
            (2, bake.source, values)
        );
        assert!(
            Bake::decode(&bytes[..bytes.len() - 2])
                .unwrap_err()
                .contains("bytes")
        );
        assert!(Bake::decode(b"PNG\0").is_err());
        let mut other = bytes.clone();
        other[4] = 9;
        assert!(Bake::decode(&other).unwrap_err().contains("version"));
    }

    #[test]
    fn probes_stand_centred_x_first() {
        let grid = LightGridData::centred(1, Vec3::new(10.0, 0.0, 0.0), 1.0, [3, 2, 2]);
        assert_eq!(grid.position(0), Vec3::new(9.0, -0.5, -0.5));
        assert_eq!(grid.position(1), Vec3::new(10.0, -0.5, -0.5));
        assert_eq!(grid.position(3), Vec3::new(9.0, 0.5, -0.5));
        assert_eq!(grid.position(11), Vec3::new(11.0, 0.5, 0.5));
    }
}
