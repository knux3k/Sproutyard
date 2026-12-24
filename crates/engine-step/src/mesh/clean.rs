//! Removes what the face meshes leave where a solid is thinner than the mesh can see.
//!
//! Each face is meshed on its own and joined to its neighbours through the shared edge
//! polylines, so the mesh is closed by vertex index. Two places still put distinct vertices at
//! one point: a B-spline patch whose control points collapse inside its domain (several
//! refinement points land on one spot) and two faces that lie on each other (a solid pinched
//! to no thickness, common in bent sheets). The triangles there have no area, face any way,
//! and give edges shared by more than two triangles once the points are seen as one.
//!
//! [`clean`] joins points that coincide, then drops what has no area: triangles that lost a
//! corner to the join, and pairs of triangles on the same three points facing opposite ways
//! (a fin of no thickness). Both keep every other edge paired, so the mesh stays closed.

use std::collections::BTreeMap;

use crate::fxhash::FxMap;
use crate::model::{P3, add, cross, dot, sub};

/// Points closer than this (millimetres, per coordinate on a grid) are one point: far below
/// any chord tolerance, far above the rounding of the surface evaluations that put them there.
const JOIN_MM: f64 = 1.0e-4;

/// Joins coinciding points and removes triangles without area; returns the kept triangles
/// with the index of each in the input (its corner normals go with it).
pub(crate) fn clean(positions: &[P3], tris: &[[u32; 3]]) -> Vec<([u32; 3], usize)> {
    let mut first: FxMap<[i64; 3], u32> = FxMap::default();
    let join: Vec<u32> = positions
        .iter()
        .enumerate()
        .map(|(i, p)| {
            *first
                .entry(p.map(|c| (c / JOIN_MM).round() as i64))
                .or_insert(i as u32)
        })
        .collect();
    let mut kept: Vec<Option<([u32; 3], usize)>> = tris
        .iter()
        .enumerate()
        .map(|(k, t)| {
            let t = t.map(|i| join[i as usize]);
            (t[0] != t[1] && t[1] != t[2] && t[0] != t[2]).then_some((t, k))
        })
        .collect();
    // Triangles on the same three points, by orientation: rotate so the smallest index leads.
    // A BTreeMap keeps the pairing in index order, the same on every run.
    let mut by_points: BTreeMap<[u32; 3], Vec<usize>> = BTreeMap::new();
    for (slot, t) in kept.iter().enumerate() {
        if let Some((t, _)) = t {
            let r = lead(*t);
            by_points.entry(sorted(r)).or_default().push(slot);
        }
    }
    for slots in by_points.values().filter(|s| s.len() > 1) {
        let mut forward: Vec<usize> = Vec::new();
        let mut backward: Vec<usize> = Vec::new();
        let reference = kept[slots[0]].map(|(t, _)| lead(t));
        for &s in slots {
            let Some((t, _)) = kept[s] else { continue };
            if Some(lead(t)) == reference {
                forward.push(s);
            } else {
                backward.push(s);
            }
        }
        for (a, b) in forward.iter().zip(&backward) {
            kept[*a] = None;
            kept[*b] = None;
        }
    }
    kept.into_iter().flatten().collect()
}

/// Passes over the mesh in [`unfold`]: each flip can make a neighbour flippable.
const UNFOLD_PASSES: usize = 4;

/// Turns over thin triangles that face against the surface they sample. Where a solid is
/// thinner than the chord tolerance (a sheet bent to a knife edge), a chord of one side can
/// pass the other side, and the triangle on it faces backwards: from outside it is culled, a
/// pin-hole, and its shading is wrong. Flipping the triangle's longest edge with the
/// neighbour across it (the two triangles become the other two of their four corners) is
/// kept when both new triangles face with the surface; the mesh stays closed, since a flip
/// only changes which diagonal the four corners share. `normals` are the true surface
/// normals at each corner (NaN where a planar face has none). Runs in triangle order, so it
/// gives the same mesh every time.
pub(crate) fn unfold(positions: &[P3], tris: &mut [[u32; 3]], normals: &mut [[P3; 3]]) {
    let flat = |t: [u32; 3]| {
        let [a, b, c] = t.map(|i| positions[i as usize]);
        cross(sub(b, a), sub(c, a))
    };
    let surface = |n: [P3; 3]| add(add(n[0], n[1]), n[2]);
    let against = |t: [u32; 3], n: [P3; 3]| !n[0][0].is_nan() && dot(flat(t), surface(n)) <= 0.0;
    let mut by_edge: FxMap<(u32, u32), usize> = FxMap::default();
    for (k, t) in tris.iter().enumerate() {
        for e in 0..3 {
            by_edge.insert((t[e], t[(e + 1) % 3]), k);
        }
    }
    let len2 = |a: u32, b: u32| {
        let d = sub(positions[a as usize], positions[b as usize]);
        dot(d, d)
    };
    for _ in 0..UNFOLD_PASSES {
        let mut flipped = false;
        for k in 0..tris.len() {
            if !against(tris[k], normals[k]) {
                continue;
            }
            // Edges of this triangle, longest first.
            let t = tris[k];
            let mut order = [0usize, 1, 2];
            order.sort_by(|&x, &y| {
                len2(t[(y) % 3], t[(y + 1) % 3]).total_cmp(&len2(t[x % 3], t[(x + 1) % 3]))
            });
            for e in order {
                // This triangle is (a, b, c) with the edge a→b; its neighbour is (b, a, d).
                let (a, b, c) = (t[e], t[(e + 1) % 3], t[(e + 2) % 3]);
                let Some(&u) = by_edge.get(&(b, a)) else { continue };
                let tu = tris[u];
                let Some(f) = (0..3).find(|&f| tu[f] == b && tu[(f + 1) % 3] == a) else {
                    continue;
                };
                let d = tu[(f + 2) % 3];
                if d == c || by_edge.contains_key(&(c, d)) || by_edge.contains_key(&(d, c)) {
                    continue;
                }
                let normal_of = |v: u32| {
                    let from = |tri: [u32; 3], n: [P3; 3]| (0..3).find(|&i| tri[i] == v).map(|i| n[i]);
                    from(t, normals[k])
                        .or_else(|| from(tu, normals[u]))
                        .unwrap_or([f64::NAN; 3])
                };
                let new_t = [c, a, d];
                let new_u = [d, b, c];
                let nt = new_t.map(normal_of);
                let nu = new_u.map(normal_of);
                if against(new_t, nt) || against(new_u, nu) || nt[0][0].is_nan() || nu[0][0].is_nan() {
                    continue;
                }
                for (x, y) in [(a, b), (b, c), (c, a)] {
                    by_edge.remove(&(x, y));
                }
                for (x, y) in [(b, a), (a, d), (d, b)] {
                    by_edge.remove(&(x, y));
                }
                tris[k] = new_t;
                normals[k] = nt;
                tris[u] = new_u;
                normals[u] = nu;
                for (tri, slot) in [(new_t, k), (new_u, u)] {
                    for e in 0..3 {
                        by_edge.insert((tri[e], tri[(e + 1) % 3]), slot);
                    }
                }
                flipped = true;
                break;
            }
        }
        if !flipped {
            break;
        }
    }
}

/// The triangle rotated so its smallest index comes first (orientation kept).
fn lead(t: [u32; 3]) -> [u32; 3] {
    let m = (0..3).min_by_key(|&k| t[k]).unwrap_or(0);
    [t[m], t[(m + 1) % 3], t[(m + 2) % 3]]
}

fn sorted(mut t: [u32; 3]) -> [u32; 3] {
    t.sort_unstable();
    t
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A tetrahedron with a fin of no thickness glued to one face, its tip doubled: the fin
    /// and the doubled point go, the tetrahedron stays closed.
    #[test]
    fn a_fin_and_a_doubled_point_go() {
        let p = vec![
            [0.0, 0.0, 0.0],
            [1.0, 0.0, 0.0],
            [0.0, 1.0, 0.0],
            [0.0, 0.0, 1.0],
            [0.0, 0.0, 1.0 + 1.0e-6], // the tip again
        ];
        let tet = [[0, 2, 1], [0, 1, 3], [1, 2, 3], [2, 0, 4]];
        let mut tris = tet.to_vec();
        tris.push([0, 1, 2]); // the fin: face 0 again, facing the other way
        tris.push([0, 2, 1]);
        tris.push([3, 4, 1]); // lost a corner to the join
        let out = clean(&p, &tris);
        let kept: Vec<usize> = out.iter().map(|o| o.1).collect();
        // One of the two opposite pairs on points 0, 1, 2 goes; the other pair remains.
        assert_eq!(out.len(), 4, "{kept:?}");
        assert!(crate::mesh::check::closed_oriented(
            &out.iter().map(|o| o.0).collect::<Vec<_>>()
        ));
    }

    /// A quad of two triangles on the plane z = 0 whose diagonal makes one of them face down
    /// (its fourth corner pushed past the diagonal): the flip turns the diagonal and both face
    /// up again.
    #[test]
    fn a_backward_triangle_is_flipped() {
        // Corner 2 lies on the same side of the edge 0-1 as corner 3, so (0, 1, 2) faces down
        // while (1, 0, 3) faces up.
        let p = vec![
            [0.0, 0.0, 0.0],
            [2.0, 0.0, 0.0],
            [1.0, -0.1, 0.0],
            [1.0, -1.0, 0.0],
        ];
        let mut tris = vec![[0, 1, 2], [1, 0, 3]];
        let up = [[0.0, 0.0, 1.0]; 3];
        let mut normals = vec![up, up];
        let flat = |t: [u32; 3]| {
            let [a, b, c] = t.map(|i| p[i as usize]);
            cross(sub(b, a), sub(c, a))[2]
        };
        assert!(flat(tris[0]) < 0.0 && flat(tris[1]) > 0.0);
        unfold(&p, &mut tris, &mut normals);
        assert!(tris.iter().all(|&t| flat(t) > 0.0), "{tris:?}");
    }
}
