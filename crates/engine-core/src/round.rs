//! Round worlds: six cube faces pushed out to a sphere (package WLD-15, decision 0605).
//!
//! Entity positions on a round world stay in the planet's one frame (`Transform`, plus
//! `CellPosition` far out): nothing on an entity names a face, so crossing an edge changes
//! nothing and physics, rays, sound and the relative-vector helper work across edges and at
//! corners as anywhere. A face is needed only where the world is a flat two-dimensional grid:
//! terrain tiles and world cells. Those grids put the six faces side by side along X (the
//! face strip): face `f` holds columns `f * n .. (f + 1) * n` and rows `0 .. n`.
//!
//! - [`RoundWorld`] on the planet entity (at the origin) says how big the sphere and a face
//!   are.
//! - [`Sphere`] turns a face point `(s, t)` (metres from the face's low corner) into a
//!   direction and back, by the equal-angle cube map (cells at a corner are at most 1.41
//!   times the area of cells at a face's middle). Trigonometry is `libm`, so every machine
//!   gets the same bits.
//! - [`across`] and [`across_cell`] are the edge table: a point or a cell past a face's edge,
//!   carried onto the neighbour face by the fixed quarter turn between the two (the cube
//!   unfolded about the shared edge). The cell form is integer arithmetic and exact.
//!
//! Ownership in C terms: every type is plain data passed by value; the functions are pure
//! (no allocation, no world access) except [`round_world`], which reads the world.

use crate::scene::SceneId;
use bevy_ecs::prelude::*;
use bevy_reflect::Reflect;

/// A round world: the planet entity (its `Transform` at the origin) is a sphere of
/// `radius_m`, its ground six square faces of `face_cells` by `face_cells` world cells
/// (`WorldCells.cell_m`), pushed out from a cube. Faces: 0 +X, 1 -X, 2 +Y, 3 -Y, 4 +Z,
/// 5 -Z. A face's side (`face_cells * cell_m`) is within 2% of a quarter great circle
/// (`radius_m * pi / 2`). Terrain tiles and world cells put the faces side by side along X.
#[derive(Component, Reflect, Debug, Clone, Copy, PartialEq)]
pub struct RoundWorld {
    pub radius_m: f32,
    pub face_cells: u32,
}

impl Default for RoundWorld {
    fn default() -> Self {
        Self {
            radius_m: 1000.0,
            face_cells: 16,
        }
    }
}

/// Faces on a round world.
pub const FACES: usize = 6;

/// Most a face's side may differ from a quarter great circle, as a fraction.
pub const SIDE_TOLERANCE: f64 = 0.02;

/// Most cells along a face side (the strip is `6 * n` columns, inside an `i32`).
pub const MAX_FACE_CELLS: u32 = 1 << 24;

/// Per face: the normal, the axis `s` runs along and the axis `t` runs along, as signed unit
/// axes. `t x s = normal` on every face, so a face's frame `(s, normal, t)` is a rotation of
/// `(X, Y, Z)` and a mesh wound counter-clockwise seen from +Y on flat ground stays so seen
/// from outside the sphere. Face 2 (+Y) is flat ground: `s` along +X, `t` along +Z.
pub const AXES: [[[i8; 3]; 3]; FACES] = [
    [[1, 0, 0], [0, 0, 1], [0, 1, 0]],
    [[-1, 0, 0], [0, 0, -1], [0, 1, 0]],
    [[0, 1, 0], [1, 0, 0], [0, 0, 1]],
    [[0, -1, 0], [1, 0, 0], [0, 0, -1]],
    [[0, 0, 1], [-1, 0, 0], [0, 1, 0]],
    [[0, 0, -1], [1, 0, 0], [0, 1, 0]],
];

fn dot_i(a: [i8; 3], p: [f64; 3]) -> f64 {
    f64::from(a[0]) * p[0] + f64::from(a[1]) * p[1] + f64::from(a[2]) * p[2]
}

/// The face whose normal is the signed unit axis `a`.
fn face_with_normal(a: [i8; 3]) -> usize {
    AXES.iter().position(|f| f[0] == a).unwrap_or(0)
}

/// The face a direction (or any point but the centre) is on: the axis it is longest along,
/// ties to the lower face. The centre itself is on face 0.
pub fn face_of(p: [f64; 3]) -> usize {
    let mut best = 0usize;
    let mut best_v = f64::NEG_INFINITY;
    for (f, ax) in AXES.iter().enumerate() {
        let v = dot_i(ax[0], p);
        if v > best_v {
            best_v = v;
            best = f;
        }
    }
    best
}

/// A sphere with its face grid: radius and face side, both in metres. Plain data.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Sphere {
    pub radius: f64,
    pub side: f64,
}

const QUARTER_TURN: f64 = std::f64::consts::FRAC_PI_2;

impl Sphere {
    pub fn new(radius: f64, side: f64) -> Self {
        Self { radius, side }
    }

    /// The unit direction from the centre at face point `(s, t)`. Points off the face (up to
    /// half a face past an edge) follow the face's own extended grid.
    pub fn dir_at(&self, face: usize, s: f64, t: f64) -> [f64; 3] {
        let ax = AXES[face % FACES];
        let a = libm::tan((s / self.side - 0.5) * QUARTER_TURN);
        let b = libm::tan((t / self.side - 0.5) * QUARTER_TURN);
        let mut d = [0.0f64; 3];
        for (i, v) in d.iter_mut().enumerate() {
            *v = f64::from(ax[0][i]) + a * f64::from(ax[1][i]) + b * f64::from(ax[2][i]);
        }
        let len = libm::sqrt(d[0] * d[0] + d[1] * d[1] + d[2] * d[2]);
        d.map(|v| v / len)
    }

    /// The point `height` metres above the sphere at face point `(s, t)`, from the centre.
    pub fn point_at(&self, face: usize, s: f64, t: f64, height: f64) -> [f64; 3] {
        let r = self.radius + height;
        self.dir_at(face, s, t).map(|v| v * r)
    }

    /// Point `p` (from the centre) in face `face`'s grid, extended past its edges: `None`
    /// when `p` is not in front of the face (90 degrees or more from its normal).
    pub fn on_face(&self, face: usize, p: [f64; 3]) -> Option<(f64, f64)> {
        let ax = AXES[face % FACES];
        let n = dot_i(ax[0], p);
        if n <= 0.0 {
            return None;
        }
        let a = libm::atan2(dot_i(ax[1], p), n);
        let b = libm::atan2(dot_i(ax[2], p), n);
        Some((
            (a / QUARTER_TURN + 0.5) * self.side,
            (b / QUARTER_TURN + 0.5) * self.side,
        ))
    }

    /// The face of `p` and its point there, inside `[0, side]` on both axes.
    pub fn locate(&self, p: [f64; 3]) -> (usize, f64, f64) {
        let f = face_of(p);
        let (s, t) = self.on_face(f, p).unwrap_or((0.5 * self.side, 0.5 * self.side));
        (f, s.clamp(0.0, self.side), t.clamp(0.0, self.side))
    }

    /// The ground strip point (whole mm) under `p` (from the centre), for a strip whose
    /// faces are `face_mm` wide: face `f` covers X from `f * face_mm`, Z from 0. The point is
    /// kept inside its face, so it is never read as the next face's edge.
    pub fn strip_mm(&self, p: [f64; 3], face_mm: i64) -> (i64, i64) {
        let (f, s, t) = self.locate(p);
        let inside = |m: f64| ((m * 1000.0).round() as i64).clamp(0, face_mm - 1);
        (f as i64 * face_mm + inside(s), inside(t))
    }

    /// Height of `p` above the sphere, in metres.
    pub fn height_of(&self, p: [f64; 3]) -> f64 {
        libm::sqrt(p[0] * p[0] + p[1] * p[1] + p[2] * p[2]) - self.radius
    }
}

/// A face point past at most one edge's worth on each axis, carried onto the face it lies
/// on by unfolding the cube about the edge it crossed (the quarter turn between the two
/// faces). Inside the face it comes back unchanged. Past two edges (beyond a corner) the
/// larger overstep is folded first. `side` is the face side; `s` and `t` are in metres.
pub fn across(face: usize, s: f64, t: f64, side: f64) -> (usize, f64, f64) {
    let h = side * 0.5;
    let (mut f, mut pu, mut pv) = (face % FACES, s - h, t - h);
    for _ in 0..2 {
        let (ou, ov) = (pu.abs() - h, pv.abs() - h);
        if ou <= 0.0 && ov <= 0.0 {
            break;
        }
        let ax = AXES[f];
        // Unfold: the overstep along the outward axis becomes depth into the next face.
        let (out_axis, out_sign, over, other_axis, other) = if ou >= ov {
            (ax[1], pu.signum(), ou, ax[2], pv)
        } else {
            (ax[2], pv.signum(), ov, ax[1], pu)
        };
        let o = out_axis.map(|v| (f64::from(v) * out_sign) as i8);
        let mut c = [0.0f64; 3];
        for (i, v) in c.iter_mut().enumerate() {
            *v = f64::from(ax[0][i]) * (h - over) + f64::from(o[i]) * h + f64::from(other_axis[i]) * other;
        }
        f = face_with_normal(o);
        pu = dot_i(AXES[f][1], c);
        pv = dot_i(AXES[f][2], c);
    }
    (f, pu + h, pv + h)
}

fn dot_i64(a: [i8; 3], p: [i64; 3]) -> i64 {
    i64::from(a[0]) * p[0] + i64::from(a[1]) * p[1] + i64::from(a[2]) * p[2]
}

/// The edge table for whole cells: cell `(i, j)` of a face of `n` by `n` cells, possibly
/// past an edge (or a corner), as the cell it is on the neighbour face. Integer arithmetic
/// on cell centres (doubled, so they stay whole): exact. Inside the face it comes back
/// unchanged.
pub fn across_cell(face: usize, i: i64, j: i64, n: i64) -> (usize, i64, i64) {
    // Doubled centred coordinates: a cell centre at 2i + 1 - n, the face edges at -n and n.
    let h = n;
    let (mut f, mut pu, mut pv) = (face % FACES, 2 * i + 1 - n, 2 * j + 1 - n);
    for _ in 0..2 {
        let (ou, ov) = (pu.abs() - h, pv.abs() - h);
        if ou <= 0 && ov <= 0 {
            break;
        }
        let ax = AXES[f];
        let (out_axis, out_sign, over, other_axis, other) = if ou >= ov {
            (ax[1], pu.signum(), ou, ax[2], pv)
        } else {
            (ax[2], pv.signum(), ov, ax[1], pu)
        };
        let o = out_axis.map(|v| (i64::from(v) * out_sign) as i8);
        let mut c = [0i64; 3];
        for (k, v) in c.iter_mut().enumerate() {
            *v = i64::from(ax[0][k]) * (h - over) + i64::from(o[k]) * h + i64::from(other_axis[k]) * other;
        }
        f = face_with_normal(o);
        pu = dot_i64(AXES[f][1], c);
        pv = dot_i64(AXES[f][2], c);
    }
    (f, (pu + n - 1).div_euclid(2), (pv + n - 1).div_euclid(2))
}

/// The copies of one grid vertex, `(face, i, j)` each, and how many of the three are used.
pub type VertexCopies = ([(usize, i64, i64); 3], usize);

/// Every copy of grid vertex `(i, j)` of a face whose grid has `n` cells a side (vertices
/// `0..=n`): the vertex itself first, then the same point on each other face it lies on (one
/// on an edge, two at a corner). Integer arithmetic: exact. Returns the copies and how many
/// there are.
pub fn shared_vertices(face: usize, i: i64, j: i64, n: i64) -> VertexCopies {
    let f = face % FACES;
    let mut out = [(f, i, j); 3];
    let mut count = 1;
    let ax = AXES[f];
    // Doubled centred coordinates: the vertex on the cube of half side `n`.
    let (pu, pv) = (2 * i - n, 2 * j - n);
    let mut c = [0i64; 3];
    for (k, v) in c.iter_mut().enumerate() {
        *v = i64::from(ax[0][k]) * n + i64::from(ax[1][k]) * pu + i64::from(ax[2][k]) * pv;
    }
    for (g, gax) in AXES.iter().enumerate() {
        if g == f || dot_i64(gax[0], c) != n || count == 3 {
            continue;
        }
        out[count] = (g, (dot_i64(gax[1], c) + n) / 2, (dot_i64(gax[2], c) + n) / 2);
        count += 1;
    }
    (out, count)
}

/// The copy of a grid vertex that speaks for all of them: the one on the lowest face. Grids
/// that compute a value per vertex compute it at this copy, so the faces meeting at an edge
/// get the same bits.
pub fn canonical_vertex(face: usize, i: i64, j: i64, n: i64) -> (usize, i64, i64) {
    let (copies, count) = shared_vertices(face, i, j, n);
    copies[..count]
        .iter()
        .copied()
        .min_by_key(|c| c.0)
        .unwrap_or((face, i, j))
}

/// Steps of a face grid by direction: +s, -s, +t, -t (the fluid grid's order).
pub const STEPS: [(i64, i64); 4] = [(1, 0), (-1, 0), (0, 1), (0, -1)];

/// One side of a face in an [`EdgeTable`]: the face beyond it, the direction on that face
/// that looks back across the edge, and the cell beyond for the edge cell at place `k` along
/// the side: `(i0 + di * k, j0 + dj * k)`. Plain integers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct EdgeLink {
    pub face: usize,
    pub back: usize,
    pub i0: i64,
    pub di: i64,
    pub j0: i64,
    pub dj: i64,
}

/// The edge table of a grid of `n` by `n` cells a face (package PHY-15, decision 0607): for
/// each face and each of its four sides, where a step off that side lands. Built once from
/// [`across_cell`] (exact integers) and then a lookup, so a grid module pays one table read
/// for a cell on an edge and nothing for one inside a face. Grids that wrap the faces
/// (fluids, weather) ask it and know nothing else about the cube. Held by value (a few
/// hundred bytes).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EdgeTable {
    pub n: i64,
    pub links: [[EdgeLink; 4]; FACES],
}

impl EdgeTable {
    /// The table for faces of `n` cells a side (`n` at least 1).
    pub fn new(n: i64) -> EdgeTable {
        let n = n.max(1);
        let mut links = [[EdgeLink::default(); 4]; FACES];
        for (f, sides) in links.iter_mut().enumerate() {
            for (d, link) in sides.iter_mut().enumerate() {
                let edge = |k: i64| -> (i64, i64) {
                    match d {
                        0 => (n - 1, k),
                        1 => (0, k),
                        2 => (k, n - 1),
                        _ => (k, 0),
                    }
                };
                let beyond = |k: i64| {
                    let (i, j) = edge(k);
                    across_cell(f, i + STEPS[d].0, j + STEPS[d].1, n)
                };
                let (g, i0, j0) = beyond(0);
                let (_, i1, j1) = beyond(n - 1);
                let span = (n - 1).max(1);
                let (e0i, e0j) = edge(0);
                // The direction on face `g` whose step from the cell beyond comes back.
                let back = (0..4)
                    .find(|&b| across_cell(g, i0 + STEPS[b].0, j0 + STEPS[b].1, n) == (f, e0i, e0j))
                    .unwrap_or(0);
                *link = EdgeLink {
                    face: g,
                    back,
                    i0,
                    di: (i1 - i0) / span,
                    j0,
                    dj: (j1 - j0) / span,
                };
            }
        }
        EdgeTable { n, links }
    }

    /// Cell `(i, j)` of face `f` stepped in direction `d`: the face, cell and the direction
    /// there that looks back. Inside a face the back direction is the opposite of `d`.
    #[inline]
    pub fn step(&self, f: usize, i: i64, j: i64, d: usize) -> (usize, i64, i64, usize) {
        let (ni, nj) = (i + STEPS[d].0, j + STEPS[d].1);
        if ni >= 0 && nj >= 0 && ni < self.n && nj < self.n {
            return (f, ni, nj, d ^ 1);
        }
        let l = self.links[f % FACES][d];
        let k = if d < 2 { j } else { i };
        (l.face, l.i0 + l.di * k, l.j0 + l.dj * k, l.back)
    }
}

/// The face strip: face `f`'s column `i` is strip column `f * n + i`.
pub fn strip_column(face: usize, i: i64, n: i64) -> i64 {
    face as i64 * n + i
}

/// A strip column back to its face and column on the face (`None` off the strip).
pub fn strip_face(x: i64, n: i64) -> Option<(usize, i64)> {
    if n <= 0 || x < 0 || x >= FACES as i64 * n {
        return None;
    }
    Some(((x / n) as usize, x % n))
}

/// Why a round world's sizes cannot run, or `None`. `cell_m` is the world cell side.
pub fn check(r: &RoundWorld, cell_m: f64) -> Option<String> {
    if !(r.radius_m.is_finite() && r.radius_m > 0.0) {
        return Some(format!("radius_m is {}; it must be above 0", r.radius_m));
    }
    if r.face_cells == 0 || r.face_cells > MAX_FACE_CELLS {
        return Some(format!(
            "face_cells is {}; it must be 1 to {MAX_FACE_CELLS}",
            r.face_cells
        ));
    }
    let side = f64::from(r.face_cells) * cell_m;
    let quarter = f64::from(r.radius_m) * QUARTER_TURN;
    if (side / quarter - 1.0).abs() > SIDE_TOLERANCE {
        return Some(format!(
            "a face side of {side} m ({} cells of {cell_m} m) is not within 2% of a quarter great circle ({quarter:.1} m at radius {} m); use face_cells {}",
            r.face_cells,
            r.radius_m,
            (quarter / cell_m).round().max(1.0)
        ));
    }
    None
}

/// The scene's round world: the lowest scene id with [`RoundWorld`], and how many there
/// are. `None` without one (and without the component type, nothing is looked up).
pub fn round_world(world: &World) -> Option<(Entity, RoundWorld, usize)> {
    world.components().component_id::<RoundWorld>()?;
    let mut best: Option<(u64, Entity, RoundWorld)> = None;
    let mut count = 0usize;
    for r in world.iter_entities() {
        let (Some(rw), Some(id)) = (r.get::<RoundWorld>(), r.get::<SceneId>()) else {
            continue;
        };
        count += 1;
        if best.is_none_or(|b| id.0 < b.0) {
            best = Some((id.0, r.id(), *rw));
        }
    }
    best.map(|(_, e, rw)| (e, rw, count))
}

/// Every round world of the scene, by scene id (lowest first): id, entity, world.
pub fn round_worlds(world: &World) -> Vec<(u64, Entity, RoundWorld)> {
    if world.components().component_id::<RoundWorld>().is_none() {
        return Vec::new();
    }
    let mut out: Vec<(u64, Entity, RoundWorld)> = world
        .iter_entities()
        .filter_map(|r| Some((r.get::<SceneId>()?.0, r.id(), *r.get::<RoundWorld>()?)))
        .collect();
    out.sort_unstable_by_key(|w| w.0);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cross(a: [i8; 3], b: [i8; 3]) -> [i8; 3] {
        [
            a[1] * b[2] - a[2] * b[1],
            a[2] * b[0] - a[0] * b[2],
            a[0] * b[1] - a[1] * b[0],
        ]
    }

    #[test]
    fn faces_are_rotations() {
        for (f, ax) in AXES.iter().enumerate() {
            assert_eq!(cross(ax[2], ax[1]), ax[0], "face {f}: t x s = normal");
            assert_eq!(face_with_normal(ax[0]), f);
            let n = ax[0].map(f64::from);
            assert_eq!(face_of(n), f);
        }
    }

    #[test]
    fn face_points_round_trip() {
        let sp = Sphere::new(1000.0, 1000.0 * QUARTER_TURN);
        for f in 0..FACES {
            for (s, t) in [(0.0, 0.0), (10.0, 1500.0), (785.0, 785.0), (1570.0, 3.0)] {
                let p = sp.point_at(f, s, t, 0.0);
                assert!((sp.height_of(p)).abs() < 1e-9);
                let (s2, t2) = sp.on_face(f, p).unwrap();
                assert!((s - s2).abs() < 1e-9 && (t - t2).abs() < 1e-9, "{f} {s} {t}");
            }
            // The middle of a face locates to that face.
            let p = sp.point_at(f, sp.side * 0.5, sp.side * 0.3, 5.0);
            assert_eq!(sp.locate(p).0, f);
        }
    }

    #[test]
    fn edges_meet_in_space() {
        // A point on a face edge is the same place seen from both faces.
        let sp = Sphere::new(500.0, 500.0 * QUARTER_TURN);
        let side = sp.side;
        for f in 0..FACES {
            for (s, t) in [
                (side, 0.3 * side),
                (0.0, 0.7 * side),
                (0.2 * side, side),
                (0.9 * side, 0.0),
            ] {
                let p = sp.point_at(f, s, t, 0.0);
                let (g, s2, t2) = across(
                    f,
                    s + 1e-9 * (s - 0.5 * side).signum(),
                    t + 1e-9 * (t - 0.5 * side).signum(),
                    side,
                );
                assert_ne!(g, f);
                let q = sp.point_at(g, s2, t2, 0.0);
                let d = (0..3).map(|i| (p[i] - q[i]).abs()).fold(0.0, f64::max);
                assert!(d < 1e-6, "face {f} ({s}, {t}) -> {g} ({s2}, {t2}): {d}");
            }
        }
    }

    #[test]
    fn cells_cross_edges_exactly() {
        let n = 8;
        for f in 0..FACES {
            for j in 1..n - 1 {
                // Off each of the four edges by one cell, and back again.
                for (i, jj) in [(-1, j), (n, j), (j, -1), (j, n)] {
                    let (g, gi, gj) = across_cell(f, i, jj, n);
                    assert_ne!(g, f);
                    assert!(
                        (0..n).contains(&gi) && (0..n).contains(&gj),
                        "{f} {i} {jj} -> {g} {gi} {gj}"
                    );
                    // The neighbour's own neighbour across the same edge is the start.
                    let step = |c: i64| {
                        if c == 0 {
                            -1
                        } else if c == n - 1 {
                            n
                        } else {
                            c
                        }
                    };
                    let (bi, bj) = if gi == 0 || gi == n - 1 {
                        (step(gi), gj)
                    } else {
                        (gi, step(gj))
                    };
                    let back = across_cell(g, bi, bj, n);
                    let inside = (f, i.clamp(0, n - 1), jj.clamp(0, n - 1));
                    assert_eq!(back, inside, "{f} {i} {jj}");
                }
            }
            // Continuous points agree with whole cells: a cell centre past an edge.
            let side = 80.0;
            let c = side / n as f64;
            let (g, s, t) = across(f, -0.5 * c, 2.5 * c, side);
            let (gc, i, j) = across_cell(f, -1, 2, n);
            assert_eq!(g, gc);
            assert_eq!(
                ((s / c - 0.5).round() as i64, (t / c - 0.5).round() as i64),
                (i, j)
            );
        }
    }

    #[test]
    fn corners_fold_twice() {
        let n = 4;
        // Diagonally off a corner: lands on one of the two other faces at that corner.
        let (g, i, j) = across_cell(2, n, n, n);
        assert_ne!(g, 2);
        assert!((0..n).contains(&i) && (0..n).contains(&j));
    }

    #[test]
    fn shared_vertices_are_the_same_place() {
        let n = 6;
        let sp = Sphere::new(100.0, 60.0);
        let c = sp.side / n as f64;
        for f in 0..FACES {
            // Middle: alone. Edge: two copies. Corner: three.
            assert_eq!(shared_vertices(f, 3, 3, n).1, 1);
            assert_eq!(shared_vertices(f, n, 2, n).1, 2);
            assert_eq!(shared_vertices(f, 0, n, n).1, 3);
            for (i, j) in [(n, 2), (0, 4), (1, 0), (5, n), (0, 0), (n, n)] {
                let (copies, k) = shared_vertices(f, i, j, n);
                let p = sp.dir_at(f, i as f64 * c, j as f64 * c);
                for &(g, gi, gj) in &copies[1..k] {
                    let q = sp.dir_at(g, gi as f64 * c, gj as f64 * c);
                    let d = (0..3).map(|a| (p[a] - q[a]).abs()).fold(0.0, f64::max);
                    assert!(d < 1e-12, "{f} ({i},{j}) vs {g} ({gi},{gj})");
                    assert_eq!(canonical_vertex(g, gi, gj, n), canonical_vertex(f, i, j, n));
                }
            }
        }
    }

    #[test]
    fn sizes_are_checked() {
        let r = RoundWorld {
            radius_m: 1000.0,
            face_cells: 157,
        };
        assert_eq!(check(&r, 10.0), None);
        assert!(check(&RoundWorld { face_cells: 100, ..r }, 10.0).is_some());
        assert!(check(&RoundWorld { radius_m: 0.0, ..r }, 10.0).is_some());
    }

    #[test]
    fn the_edge_table_matches_the_cell_rule_and_comes_back() {
        for n in [1i64, 2, 3, 8, 33] {
            let t = EdgeTable::new(n);
            for f in 0..FACES {
                for i in 0..n {
                    for j in 0..n {
                        for (d, (di, dj)) in STEPS.into_iter().enumerate() {
                            let (g, a, b, back) = t.step(f, i, j, d);
                            let want = across_cell(f, i + di, j + dj, n);
                            assert_eq!((g, a, b), want, "n {n} face {f} ({i},{j}) d {d}");
                            // Stepping back from there arrives where it started.
                            let (h, x, y, again) = t.step(g, a, b, back);
                            assert_eq!((h, x, y), (f, i, j), "n {n} back from {g} ({a},{b})");
                            assert_eq!(again, d);
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn strip_maps_faces() {
        assert_eq!(strip_column(3, 5, 16), 53);
        assert_eq!(strip_face(53, 16), Some((3, 5)));
        assert_eq!(strip_face(96, 16), None);
    }
}
