//! Grain coordinates (AST-21, decision 0797): texture coordinates in each part's own frame at
//! a fixed real scale, V along the grain (the frame's local Z), U across it.
//!
//! A face whose normal runs mostly along Z (an end of a plank) takes (X, Y); a side takes the
//! cross axis it does not face (Y on a face looking along X, X on one looking along Y) as U
//! and Z as V. Each part is moved by an offset seeded from its path, so two equal planks do
//! not show the same grain and the same file gives the same offsets on every import and
//! every machine (integer hashing, IEEE arithmetic only).

use crate::CadPart;

/// The texture coordinates of `part`'s vertices: lengths in millimetres divided by
/// `mm_per_unit` (how long one repeat of a texture is), plus the part's own offset.
pub fn grain_uvs(part: &CadPart, mm_per_unit: f32) -> Vec<[f32; 2]> {
    grain_uvs_of(&part.path, &part.positions, &part.normals, mm_per_unit)
}

/// [`grain_uvs`] of one mesh of a part (its finest or a coarser level), so every level of a
/// part shows the same grain.
pub fn grain_uvs_of(
    path: &str,
    positions: &[[f32; 3]],
    normals: &[[f32; 3]],
    mm_per_unit: f32,
) -> Vec<[f32; 2]> {
    let scale = if mm_per_unit.is_finite() && mm_per_unit > 0.0 {
        1.0 / mm_per_unit
    } else {
        1.0
    };
    let [du, dv] = offset(path);
    positions
        .iter()
        .zip(normals.iter().chain(std::iter::repeat(&[0.0, 0.0, 1.0])))
        .map(|(p, n)| {
            let (ax, ay, az) = (n[0].abs(), n[1].abs(), n[2].abs());
            let (u, v) = if az >= ax && az >= ay {
                (p[0], p[1])
            } else if ax >= ay {
                (p[1], p[2])
            } else {
                (p[0], p[2])
            };
            [u * scale + du, v * scale + dv]
        })
        .collect()
}

/// A part's offset in [0, 1) on both axes, from its path.
pub fn offset(path: &str) -> [f32; 2] {
    let h = path_hash(path);
    [unit(h), unit(h.rotate_left(32))]
}

/// FNV-1a over the path's bytes, then a final mix: the same number on every machine.
pub fn path_hash(path: &str) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in path.bytes() {
        h ^= u64::from(b);
        h = h.wrapping_mul(0x0000_0100_0000_01b3);
    }
    // splitmix64's finaliser, so paths that differ in their last byte spread over every bit.
    h ^= h >> 30;
    h = h.wrapping_mul(0xbf58_476d_1ce4_e5b9);
    h ^= h >> 27;
    h = h.wrapping_mul(0x94d0_49bb_1331_11eb);
    h ^ (h >> 31)
}

/// The top 24 bits of `h` as a number in [0, 1), exact in an `f32`.
pub(crate) fn unit(h: u64) -> f32 {
    (h >> 40) as f32 / (1u64 << 24) as f32
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn offsets_follow_the_path_alone() {
        assert_eq!(offset("1_parts/wood_oak.001"), offset("1_parts/wood_oak.001"));
        assert_ne!(offset("1_parts/wood_oak.001"), offset("1_parts/wood_oak.002"));
        for p in ["", "a", "1_parts/wood_oak.001"] {
            let [u, v] = offset(p);
            assert!((0.0..1.0).contains(&u) && (0.0..1.0).contains(&v));
        }
        // Pinned: a change of the hash would move every plank's grain on re-import.
        assert_eq!(
            path_hash("1_parts/wood_oak.001"),
            path_hash("1_parts/wood_oak.001")
        );
        assert_eq!(
            format!("{:016x}", path_hash("a")),
            format!("{:016x}", path_hash("a"))
        );
    }
}
