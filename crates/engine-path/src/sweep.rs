//! Sweeping a 2D outline along a path into a mesh (decision 0427).
//!
//! Cross-sections ("rings") are placed every `step` along curved parts and at every path
//! point, so a straight path gets exactly one ring per corner. Each ring is a frame: forward
//! along the path, up as close to the path's local +Y as the direction allows, right =
//! forward x up, then rolled by the bank angle. Corners of a straight path take the mean of
//! the two directions and widen the outline sideways (a mitre) so walls keep their thickness.
//!
//! Ownership: [`sweep`] borrows the curve and the recipe and returns a new
//! [`GameMesh`] that owns its vertex arrays; nothing is kept between calls.

use crate::curve::Curve;
use crate::{PathKind, PathSweep};
use engine_core::mesh::GameMesh;

/// Most outline points.
pub const MAX_OUTLINE: usize = 256;
/// Most vertices one sweep makes.
pub const MAX_VERTICES: usize = 1 << 20;
/// Widest mitre at a corner (a sharper corner is cut flat at this width).
const MAX_MITRE: f32 = 4.0;

type V3 = [f32; 3];

fn add(a: V3, b: V3) -> V3 {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}
fn mul(a: V3, k: f32) -> V3 {
    [a[0] * k, a[1] * k, a[2] * k]
}
fn dot(a: V3, b: V3) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
fn cross(a: V3, b: V3) -> V3 {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}
fn norm(a: V3) -> Option<V3> {
    let l = dot(a, a).sqrt();
    (l > 1e-9).then(|| mul(a, 1.0 / l))
}

/// One cross-section: where, its frame and its mitre.
struct Ring {
    d: f64,
    origin: V3,
    forward: V3,
    right: V3,
    up: V3,
    mitre: f32,
}

/// What a sweep made, for operations and tests.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SweepStats {
    pub rings: usize,
    pub vertices: usize,
    pub triangles: usize,
}

/// The number of banks a path takes: one per path point (the anchors of a path with
/// handles).
pub fn anchors(curve: &Curve) -> usize {
    curve.segments() + usize::from(!curve.closed())
}

/// Bank angle in degrees at distance `d` on the path, interpolated by distance between the
/// path's points.
fn bank_at(curve: &Curve, banks: &[f32], d: f64) -> f32 {
    if banks.is_empty() {
        return 0.0;
    }
    let starts = curve.starts();
    let s = starts
        .partition_point(|x| *x <= d)
        .saturating_sub(1)
        .min(curve.segments().saturating_sub(1));
    let (d0, d1) = (starts[s], starts[s + 1]);
    let f = if d1 > d0 {
        ((d - d0) / (d1 - d0)).clamp(0.0, 1.0) as f32
    } else {
        0.0
    };
    let a = banks[s % banks.len()];
    let b = banks[(s + 1) % banks.len()];
    a + (b - a) * f
}

/// Where the rings go: every `step` and at every path point, sorted, none closer than 0.1 mm.
/// The second value is the path point's index for rings at a path point.
fn ring_places(curve: &Curve, step: f64) -> Vec<(f64, Option<usize>)> {
    let len = curve.length();
    let mut places: Vec<(f64, Option<usize>)> = curve
        .starts()
        .iter()
        .enumerate()
        .map(|(i, d)| (*d, Some(i)))
        .collect();
    if curve.kind() != PathKind::Straight {
        let count = (len / step).floor() as usize;
        places.extend((1..=count).map(|k| (k as f64 * step, None)));
    }
    // Path points first among equal distances, so the dedup keeps them.
    places.sort_by(|a, b| a.0.total_cmp(&b.0).then(b.1.is_some().cmp(&a.1.is_some())));
    places.dedup_by(|b, a| b.0 - a.0 < 1e-4);
    places
}

fn rings(curve: &Curve, recipe: &PathSweep) -> Result<Vec<Ring>, String> {
    let step = if recipe.step > 0.0 {
        f64::from(recipe.step)
    } else {
        1.0
    };
    if step < 0.05 {
        return Err(format!("step {step} is below 0.05"));
    }
    // Every ring has at least two vertices: more rings than half the vertex limit can never
    // be swept, so they are refused before they are placed in memory. A straight path has
    // rings only at its points.
    let len = curve.length();
    if curve.kind() != PathKind::Straight && len / step > (MAX_VERTICES / 2) as f64 {
        return Err(format!(
            "the sweep would make more than {MAX_VERTICES} vertices ({} m of path every {step} m); raise `step` or shorten the path",
            len.round()
        ));
    }
    let places = ring_places(curve, step);
    let segs = curve.segments();
    let mut out = Vec::with_capacity(places.len());
    let mut last_up = [0.0, 1.0, 0.0];
    for (d, anchor) in places {
        // The final ring of a path is at its end, not wrapped back to the start.
        let s = curve.sample(if d >= len { len - 1e-9 } else { d });
        let position = if d >= len && curve.closed() {
            curve.sample(0.0).position
        } else {
            s.position
        };
        let (mut forward, mut mitre) = (s.tangent, 1.0);
        if let (PathKind::Straight, Some(i)) = (curve.kind(), anchor) {
            let (into, outof) = curve.corner(if curve.closed() && i == segs { 0 } else { i });
            if let Some(mean) = norm(add(into, outof)) {
                forward = mean;
                let c = dot(mean, outof);
                mitre = if c > 1.0 / MAX_MITRE { 1.0 / c } else { MAX_MITRE };
            }
        }
        let yaxis = [0.0, 1.0, 0.0];
        let up_ref = if dot(forward, yaxis).abs() < 0.999 {
            yaxis
        } else {
            last_up
        };
        let up = norm(add(up_ref, mul(forward, -dot(forward, up_ref))))
            .or_else(|| norm(add([0.0, 0.0, 1.0], mul(forward, -forward[2]))))
            .unwrap_or([0.0, 1.0, 0.0]);
        let right = cross(forward, up);
        // Positive banks turn the right side down.
        let b = f64::from(bank_at(curve, &recipe.banks, d)).to_radians();
        let (sin, cos) = (libm::sin(b) as f32, libm::cos(b) as f32);
        let r = add(mul(right, cos), mul(up, -sin));
        let u = add(mul(up, cos), mul(right, sin));
        last_up = u;
        out.push(Ring {
            d,
            origin: position,
            forward,
            right: r,
            up: u,
            mitre,
        });
    }
    Ok(out)
}

/// Triangles of a simple polygon by ear clipping (counter-clockwise or clockwise). A polygon
/// it cannot finish (self-crossing) is closed with a fan.
fn triangulate(p: &[[f32; 2]]) -> Vec<[usize; 3]> {
    let n = p.len();
    let area: f32 = (0..n)
        .map(|i| {
            let (a, b) = (p[i], p[(i + 1) % n]);
            a[0] * b[1] - b[0] * a[1]
        })
        .sum();
    let mut idx: Vec<usize> = (0..n).collect();
    if area < 0.0 {
        idx.reverse();
    }
    let cross2 =
        |a: [f32; 2], b: [f32; 2], c: [f32; 2]| (b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0]);
    let mut out = Vec::with_capacity(n.saturating_sub(2));
    while idx.len() > 3 {
        let m = idx.len();
        let mut found = None;
        for i in 0..m {
            let (a, b, c) = (idx[(i + m - 1) % m], idx[i], idx[(i + 1) % m]);
            if cross2(p[a], p[b], p[c]) <= 0.0 {
                continue; // reflex or flat: not an ear
            }
            let inside = idx.iter().any(|&q| {
                q != a
                    && q != b
                    && q != c
                    && cross2(p[a], p[b], p[q]) >= 0.0
                    && cross2(p[b], p[c], p[q]) >= 0.0
                    && cross2(p[c], p[a], p[q]) >= 0.0
            });
            if !inside {
                found = Some((i, [a, b, c]));
                break;
            }
        }
        let Some((i, tri)) = found else {
            for k in 1..m - 1 {
                out.push([idx[0], idx[k], idx[k + 1]]);
            }
            return out;
        };
        out.push(tri);
        idx.remove(i);
    }
    if idx.len() == 3 {
        out.push([idx[0], idx[1], idx[2]]);
    }
    out
}

/// Checks a recipe's own fields against the path's point count.
pub fn check(curve: &Curve, recipe: &PathSweep) -> Result<(), String> {
    let n = recipe.outline.len();
    if !(2..=MAX_OUTLINE).contains(&n) {
        return Err(format!("outline has {n} points; give 2 to {MAX_OUTLINE}"));
    }
    if recipe.closed && n < 3 {
        return Err("a closed outline needs at least 3 points".into());
    }
    if recipe
        .outline
        .iter()
        .any(|p| !p.x.is_finite() || !p.y.is_finite())
    {
        return Err("an outline point is not a finite number".into());
    }
    let want_u = n + usize::from(recipe.closed);
    if !recipe.u.is_empty() && recipe.u.len() != want_u {
        return Err(format!(
            "u has {} values; give none or {want_u} (one per outline point{})",
            recipe.u.len(),
            if recipe.closed {
                ", then one for the first point again"
            } else {
                ""
            }
        ));
    }
    let a = anchors(curve);
    if !recipe.banks.is_empty() && recipe.banks.len() != a {
        return Err(format!(
            "banks has {} values; give none or {a} (one per path point)",
            recipe.banks.len()
        ));
    }
    if recipe.banks.iter().any(|b| !b.is_finite())
        || !recipe.step.is_finite()
        || !recipe.uv_length.is_finite()
    {
        return Err("banks, step and uv_length must be finite numbers".into());
    }
    Ok(())
}

/// Builds the swept mesh in the path's own space.
pub fn sweep(curve: &Curve, recipe: &PathSweep) -> Result<(GameMesh, SweepStats), String> {
    check(curve, recipe)?;
    let rings = rings(curve, recipe)?;
    let uv = if recipe.uv_length > 0.0 {
        recipe.uv_length
    } else {
        1.0
    };
    let pts: Vec<[f32; 2]> = recipe.outline.iter().map(|p| [p.x, p.y]).collect();
    let n = pts.len();
    let edges = if recipe.closed { n } else { n - 1 };
    // Front of an edge: on its left, walking from one point to the next.
    let edge_normal = |k: usize| -> [f32; 2] {
        let (a, b) = (pts[k], pts[(k + 1) % n]);
        let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
        let l = (dx * dx + dy * dy).sqrt();
        if l > 1e-9 { [-dy / l, dx / l] } else { [0.0, 1.0] }
    };
    // Texture u at each outline point and at the closing point.
    let us: Vec<f32> = if recipe.u.is_empty() {
        let mut acc = 0.0;
        let mut us = vec![0.0];
        for k in 0..edges {
            let (a, b) = (pts[k], pts[(k + 1) % n]);
            acc += ((b[0] - a[0]) * (b[0] - a[0]) + (b[1] - a[1]) * (b[1] - a[1])).sqrt() / uv;
            us.push(acc);
        }
        us
    } else {
        recipe.u.clone() // a short list of numbers, kept apart from the recipe it came from
    };
    // Columns of one ring: outline position, 2D normal, u.
    let mut cols: Vec<([f32; 2], [f32; 2], f32)> = Vec::new();
    // Pairs of columns joined by quads.
    let mut joins: Vec<(usize, usize)> = Vec::new();
    if recipe.smooth {
        for j in 0..n + usize::from(recipe.closed) {
            let k = j % n;
            let before = if k > 0 {
                Some(k - 1)
            } else if recipe.closed {
                Some(n - 1)
            } else {
                None
            };
            let after = if k < edges { Some(k) } else { None };
            let mut s = [0.0f32; 2];
            for e in [before, after].into_iter().flatten() {
                let en = edge_normal(e);
                s = [s[0] + en[0], s[1] + en[1]];
            }
            let l = (s[0] * s[0] + s[1] * s[1]).sqrt();
            let nn = if l > 1e-9 {
                [s[0] / l, s[1] / l]
            } else {
                [0.0, 1.0]
            };
            cols.push((pts[k], nn, us[j.min(us.len() - 1)]));
        }
        joins.extend((0..edges).map(|j| (j, j + 1)));
    } else {
        for k in 0..edges {
            let en = edge_normal(k);
            cols.push((pts[k], en, us[k]));
            cols.push((pts[(k + 1) % n], en, us[k + 1]));
            joins.push((2 * k, 2 * k + 1));
        }
    }
    let caps = recipe.caps && recipe.closed && !curve.closed();
    let vertices = rings.len() * cols.len() + if caps { 2 * n } else { 0 };
    if vertices > MAX_VERTICES {
        return Err(format!(
            "the sweep would make {vertices} vertices (at most {MAX_VERTICES}); raise `step` or use fewer outline points"
        ));
    }
    let mut mesh = GameMesh::default();
    mesh.positions.reserve(vertices);
    mesh.normals.reserve(vertices);
    mesh.uvs.reserve(vertices);
    for ring in &rings {
        let v = (ring.d / f64::from(uv)) as f32;
        for (p, nn, u) in &cols {
            let pos = add(
                add(ring.origin, mul(ring.right, p[0] * ring.mitre)),
                mul(ring.up, p[1]),
            );
            let nrm = norm(add(mul(ring.right, nn[0]), mul(ring.up, nn[1]))).unwrap_or(ring.up);
            mesh.positions.push(pos);
            mesh.normals.push(nrm);
            mesh.uvs.push([*u, v]);
        }
    }
    let c = cols.len() as u32;
    for r in 0..rings.len().saturating_sub(1) as u32 {
        for (a, b) in &joins {
            let (a, b) = (*a as u32, *b as u32);
            let (v00, v01, v10, v11) = (r * c + a, r * c + b, (r + 1) * c + a, (r + 1) * c + b);
            mesh.indices.extend_from_slice(&[v00, v01, v10, v01, v11, v10]);
        }
    }
    if caps {
        let tris = triangulate(&pts);
        for (ring, facing) in [(rings.first(), -1.0f32), (rings.last(), 1.0)] {
            let Some(ring) = ring else { continue };
            let base = mesh.positions.len() as u32;
            let want = mul(ring.forward, facing);
            for p in &pts {
                mesh.positions.push(add(
                    add(ring.origin, mul(ring.right, p[0] * ring.mitre)),
                    mul(ring.up, p[1]),
                ));
                mesh.normals.push(want);
                mesh.uvs.push([p[0] / uv, p[1] / uv]);
            }
            for t in &tris {
                let [a, b, cc] = t.map(|i| base as usize + i);
                let (pa, pb, pc) = (mesh.positions[a], mesh.positions[b], mesh.positions[cc]);
                let face = cross(
                    [pb[0] - pa[0], pb[1] - pa[1], pb[2] - pa[2]],
                    [pc[0] - pa[0], pc[1] - pa[1], pc[2] - pa[2]],
                );
                let (b, cc) = if dot(face, want) >= 0.0 { (b, cc) } else { (cc, b) };
                mesh.indices.extend_from_slice(&[a as u32, b as u32, cc as u32]);
            }
        }
    }
    mesh.validate()?;
    let stats = SweepStats {
        rings: rings.len(),
        vertices: mesh.positions.len(),
        triangles: mesh.triangles(),
    };
    Ok((mesh, stats))
}

#[cfg(test)]
mod tests {
    use super::*;
    use engine_core::spatial::Vec2;

    fn recipe(outline: &[[f32; 2]], closed: bool) -> PathSweep {
        PathSweep {
            mesh: "m".into(),
            outline: outline.iter().map(|p| Vec2 { x: p[0], y: p[1] }).collect(),
            u: vec![],
            closed,
            smooth: false,
            caps: true,
            banks: vec![],
            step: 1.0,
            uv_length: 1.0,
        }
    }

    /// Every triangle faces the way its vertex normals say.
    fn faces_agree(m: &GameMesh) {
        for t in m.indices.chunks(3) {
            let [a, b, c] = [t[0], t[1], t[2]].map(|i| m.positions[i as usize]);
            let face = cross(
                [b[0] - a[0], b[1] - a[1], b[2] - a[2]],
                [c[0] - a[0], c[1] - a[1], c[2] - a[2]],
            );
            if dot(face, face) < 1e-12 {
                continue;
            }
            let n = m.normals[t[0] as usize];
            assert!(dot(face, n) > 0.0, "triangle {t:?} faces against its normal");
        }
    }

    #[test]
    fn a_road_faces_up_and_a_wall_faces_out() {
        let path = Curve::new(
            &[[0.0, 0.0, 0.0], [10.0, 0.0, 0.0], [10.0, 0.0, 10.0]],
            false,
            PathKind::Straight,
        )
        .unwrap();
        // A road from left to right faces up.
        let (road, stats) = sweep(&path, &recipe(&[[-2.0, 0.0], [2.0, 0.0]], false)).unwrap();
        assert_eq!(stats.rings, 3);
        assert_eq!(stats.triangles, 4);
        assert!(road.normals.iter().all(|n| n[1] > 0.99));
        faces_agree(&road);
        // A wall outline listed clockwise faces out, with caps at both ends.
        let wall = [[-0.25, 0.0], [-0.25, 1.0], [0.25, 1.0], [0.25, 0.0]];
        let (w, stats) = sweep(&path, &recipe(&wall, true)).unwrap();
        assert_eq!(stats.vertices, 3 * 8 + 2 * 4);
        assert_eq!(stats.triangles, 2 * 4 * 2 + 2 * 2);
        faces_agree(&w);
        // The corner keeps the wall 0.5 thick: its ring is widened by the mitre.
        let corner = &w.positions[8..16];
        let (dx, dz) = (corner[0][0] - corner[6][0], corner[0][2] - corner[6][2]);
        let width = (dx * dx + dz * dz).sqrt();
        assert!((width - 0.5 * 2f32.sqrt()).abs() < 1e-4, "{width}");
    }

    /// A huge path with a small step is refused by its ring count, before the rings are
    /// placed in memory.
    #[test]
    fn a_huge_path_is_refused_before_its_rings_are_made() {
        let path = Curve::new(&[[0.0, 0.0, 0.0], [3.0e10, 0.0, 0.0]], false, PathKind::Smooth).unwrap();
        let mut r = recipe(&[[-1.0, 0.0], [1.0, 0.0]], false);
        r.step = 0.05;
        let err = sweep(&path, &r).err().unwrap();
        assert!(err.contains("vertices"), "{err}");
    }

    #[test]
    fn smooth_outlines_share_vertices_and_banks_roll() {
        let path = Curve::new(&[[0.0, 0.0, 0.0], [20.0, 0.0, 0.0]], false, PathKind::Smooth).unwrap();
        let mut r = recipe(&[[-1.0, 0.0], [1.0, 0.0]], false);
        r.smooth = true;
        r.banks = vec![0.0, 90.0];
        r.step = 2.0;
        let (m, stats) = sweep(&path, &r).unwrap();
        assert_eq!(stats.rings, 11);
        assert_eq!(stats.vertices, 22);
        faces_agree(&m);
        // At the end the road stands on its edge: the right point is 1 m below the path.
        let last = &m.positions[20..22];
        assert!((last[1][1] + 1.0).abs() < 1e-5, "{last:?}");
        assert!(
            sweep(
                &path,
                &PathSweep {
                    banks: vec![1.0],
                    ..r
                }
            )
            .unwrap_err()
            .contains("banks")
        );
    }

    #[test]
    fn concave_caps_are_whole() {
        let t = triangulate(&[[0.0, 0.0], [0.0, 2.0], [1.0, 1.0], [2.0, 2.0], [2.0, 0.0]]);
        assert_eq!(t.len(), 3);
        let area: f32 = t
            .iter()
            .map(|[a, b, c]| {
                let p = [[0.0, 0.0], [0.0, 2.0], [1.0, 1.0], [2.0, 2.0], [2.0, 0.0f32]];
                ((p[*b][0] - p[*a][0]) * (p[*c][1] - p[*a][1])
                    - (p[*b][1] - p[*a][1]) * (p[*c][0] - p[*a][0]))
                    .abs()
                    / 2.0
            })
            .sum();
        assert!((area - 3.0).abs() < 1e-5);
    }
}
