//! Terrain tiles on a round world (package WLD-15, decisions 0605 and 0606).
//!
//! A `TerrainTiles` on the entity that has `RoundWorld` is ground on a sphere: one tile grid
//! per face, the six side by side in the face strip (`tiles_x = 6 * tiles_z`, face `f` holds
//! tile columns `f * n .. (f + 1) * n`). Everything WLD-9 does per tile (files, noise, edit
//! strings, streaming, save parts, versions) works on the strip unchanged; this file adds
//! what a sphere needs:
//!
//! - heights are whole steps above the sphere along the line from its centre; noise is taken
//!   at the vertex's place on the sphere (three-dimensional noise), and a vertex that several
//!   faces share is computed at one copy (`canonical_vertex`), so faces meet bit for bit;
//! - meshes are bent to the sphere when they are built: a flat chunk mesh's `(x, y, z)` is
//!   the face point `(s + x, t + z)` at height `y`, so skirts hang toward the centre and the
//!   curve is real geometry; colliders are the bent full-detail mesh as a triangle mesh;
//! - a stroke is applied on every face it reaches, each in that face's grid, then every
//!   vertex on a face edge takes the value of its copy on the lowest face (stitching), so a
//!   hole dug across an edge is one hole with equal heights on both sides;
//! - two strip neighbours that are not neighbours on the sphere never share a vertex: copies
//!   and strokes stay inside a face's tile columns.
//!
//! Ownership in C terms: [`Round`] is a few numbers held by value in the tile set's spec;
//! functions borrow the grids and return owned meshes and height arrays.

use crate::grid::{CHUNK, Grid};
use crate::tiles::TerrainTiles;
use engine_core::mesh::GameMesh;
use engine_core::round::{
    FACES, RoundWorld, SIDE_TOLERANCE, Sphere, VertexCopies, canonical_vertex, shared_vertices,
};

/// A tiled terrain's sphere: the round world's sizes and the strip layout.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Round {
    pub sphere: Sphere,
    /// Tile columns per face (= `tiles_z`).
    pub n: u32,
    /// Vertices along a face side (`n * tile_cells`), the face's grid size in cells.
    pub cells: i64,
    pub cell_m: f64,
}

/// Checks a tiled terrain against its entity's `RoundWorld` (decision 0606).
pub(crate) fn check(t: &TerrainTiles, rw: &RoundWorld, p: [f32; 3]) -> Result<Round, String> {
    if p != [0.0; 3] {
        return Err("a round world's tiled terrain must be at the origin (the planet's centre)".into());
    }
    if !(rw.radius_m.is_finite() && rw.radius_m > 0.0) {
        return Err(format!(
            "RoundWorld.radius_m is {}; it must be above 0",
            rw.radius_m
        ));
    }
    if t.tiles_x != 6 * t.tiles_z {
        return Err(format!(
            "on a round world tiles_x is six faces of tiles_z: {} is not 6 x {}",
            t.tiles_x, t.tiles_z
        ));
    }
    let cells = i64::from(t.tiles_z) * i64::from(t.tile_cells);
    let cell_m = f64::from(t.cell_mm) / 1000.0;
    let side = cells as f64 * cell_m;
    let quarter = f64::from(rw.radius_m) * std::f64::consts::FRAC_PI_2;
    if (side / quarter - 1.0).abs() > SIDE_TOLERANCE {
        return Err(format!(
            "a face of {} tiles of {} m is {side} m; it must be within 2% of a quarter great circle ({quarter:.1} m)",
            t.tiles_z,
            f64::from(t.tile_cells) * cell_m
        ));
    }
    Ok(Round {
        sphere: Sphere::new(f64::from(rw.radius_m), side),
        n: t.tiles_z,
        cells,
        cell_m,
    })
}

impl Round {
    /// The face of tile column `x` and the tile's first vertex on that face's grid.
    pub fn tile_origin(&self, key: (u32, u32), tile_cells: usize) -> (usize, i64, i64) {
        let f = (key.0 / self.n) as usize;
        let lx = i64::from(key.0 % self.n);
        (
            f.min(FACES - 1),
            lx * tile_cells as i64,
            i64::from(key.1) * tile_cells as i64,
        )
    }

    /// The tile columns of face `f`, inclusive.
    pub fn face_tiles(&self, f: usize) -> (u32, u32) {
        let lo = f as u32 * self.n;
        (lo, lo + self.n - 1)
    }

    /// The unit direction of a face grid vertex, computed at its canonical copy.
    pub fn vertex_dir(&self, f: usize, i: i64, j: i64) -> [f64; 3] {
        let on_edge = i == 0 || j == 0 || i == self.cells || j == self.cells;
        let (g, gi, gj) = if on_edge {
            canonical_vertex(f, i, j, self.cells)
        } else {
            (f, i, j)
        };
        self.sphere
            .dir_at(g, gi as f64 * self.cell_m, gj as f64 * self.cell_m)
    }

    /// The point on the sphere (height 0) at a chunk's low corner: where its mesh and body
    /// are placed.
    pub fn chunk_anchor(&self, key: (u32, u32), tile_cells: usize, cx: usize, cz: usize) -> [f64; 3] {
        let (f, i0, j0) = self.tile_origin(key, tile_cells);
        let d = self.vertex_dir(f, i0 + (cx * CHUNK) as i64, j0 + (cz * CHUNK) as i64);
        d.map(|v| v * self.sphere.radius)
    }
}

/// Heights a noise recipe gives one tile of a round world: three-dimensional noise at each
/// vertex's place on the sphere, so tiles meet across face edges.
pub(crate) fn noise_heights(
    round: &Round,
    noise: &crate::TerrainNoise,
    tile_cells: usize,
    step_mm: i64,
    key: (u32, u32),
) -> Vec<u16> {
    let side = tile_cells + 1;
    if noise.amplitude_m <= 0.0 {
        return vec![0; side * side];
    }
    let kind = engine_core::noise::Kind::from_number(f64::from(noise.kind));
    let wave = f64::from(noise.wavelength_m).max(round.cell_m);
    let amp_steps = f64::from(noise.amplitude_m) * 1000.0 / step_mm as f64;
    let octaves = f64::from(noise.octaves.max(1));
    let (f, i0, j0) = round.tile_origin(key, tile_cells);
    let mut out = Vec::with_capacity(side * side);
    for j in 0..side {
        for i in 0..side {
            out.push(noise_vertex(
                round,
                kind,
                noise.seed,
                wave,
                amp_steps,
                octaves,
                f,
                i0 + i as i64,
                j0 + j as i64,
            ));
        }
    }
    out
}

/// The noise height in steps of vertex (`i`, `j`) of tile `key` alone (WLD-19's coarse
/// samples): the same value [`noise_heights`] gives there.
pub(crate) fn noise_at(
    round: &Round,
    noise: &crate::TerrainNoise,
    tile_cells: usize,
    step_mm: i64,
    key: (u32, u32),
    i: usize,
    j: usize,
) -> u16 {
    if noise.amplitude_m <= 0.0 {
        return 0;
    }
    let kind = engine_core::noise::Kind::from_number(f64::from(noise.kind));
    let wave = f64::from(noise.wavelength_m).max(round.cell_m);
    let amp_steps = f64::from(noise.amplitude_m) * 1000.0 / step_mm as f64;
    let octaves = f64::from(noise.octaves.max(1));
    let (f, i0, j0) = round.tile_origin(key, tile_cells);
    noise_vertex(
        round,
        kind,
        noise.seed,
        wave,
        amp_steps,
        octaves,
        f,
        i0 + i as i64,
        j0 + j as i64,
    )
}

#[allow(clippy::too_many_arguments)]
fn noise_vertex(
    round: &Round,
    kind: engine_core::noise::Kind,
    seed: u32,
    wave: f64,
    amp_steps: f64,
    octaves: f64,
    f: usize,
    i: i64,
    j: i64,
) -> u16 {
    let d = round.vertex_dir(f, i, j);
    let p = d.map(|v| v * round.sphere.radius / wave);
    let v = engine_core::noise::fbm3(kind, seed, p, octaves, 2.0, 0.5);
    let add = ((v + 1.0) * 0.5 * amp_steps).round();
    add.clamp(0.0, 65535.0) as u16
}

fn sub(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

fn unit(a: [f64; 3]) -> [f64; 3] {
    let l = libm::sqrt(a[0] * a[0] + a[1] * a[1] + a[2] * a[2]);
    if l > 0.0 {
        a.map(|v| v / l)
    } else {
        [0.0, 1.0, 0.0]
    }
}

/// Bends a flat chunk mesh (positions from the chunk's low corner, `y` the height) onto the
/// sphere, relative to the chunk's anchor ([`Round::chunk_anchor`]). Normals are turned from
/// the face grid into the frame of the sphere at each vertex. Skirt vertices (lowered `y`)
/// hang toward the centre.
pub(crate) fn bend(
    m: &mut GameMesh,
    round: &Round,
    key: (u32, u32),
    tile_cells: usize,
    cx: usize,
    cz: usize,
) {
    let (f, i0, j0) = round.tile_origin(key, tile_cells);
    let s0 = (i0 + (cx * CHUNK) as i64) as f64 * round.cell_m;
    let t0 = (j0 + (cz * CHUNK) as i64) as f64 * round.cell_m;
    let anchor = round.chunk_anchor(key, tile_cells, cx, cz);
    let sp = round.sphere;
    let eps = round.cell_m * 0.25;
    for (k, p) in m.positions.iter_mut().enumerate() {
        let (s, t, h) = (s0 + f64::from(p[0]), t0 + f64::from(p[2]), f64::from(p[1]));
        // A vertex on a grid point (all are) is taken at its canonical copy when it lies on
        // a face edge, so neighbouring faces place it on the same bits.
        let gi = (s / round.cell_m).round() as i64;
        let gj = (t / round.cell_m).round() as i64;
        let d = round.vertex_dir(f, gi, gj);
        let at = d.map(|v| v * (sp.radius + h));
        *p = sub(at, anchor).map(|v| v as f32);
        if let Some(n) = m.normals.get_mut(k) {
            let ds = unit(sub(sp.dir_at(f, s + eps, t), sp.dir_at(f, s - eps, t)));
            let dt = unit(sub(sp.dir_at(f, s, t + eps), sp.dir_at(f, s, t - eps)));
            let (nx, ny, nz) = (f64::from(n[0]), f64::from(n[1]), f64::from(n[2]));
            let out = unit(std::array::from_fn(|a| nx * ds[a] + ny * d[a] + nz * dt[a]));
            *n = out.map(|v| v as f32);
        }
    }
}

/// The collider of chunk `(cx, cz)`: its full-detail mesh bent to the sphere, without skirts,
/// as a triangle mesh relative to the chunk's anchor.
pub(crate) fn collider(
    g: &Grid,
    round: &Round,
    key: (u32, u32),
    tile_cells: usize,
    cx: usize,
    cz: usize,
) -> GameMesh {
    let mut m = crate::mesh::chunk_mesh(g, cx, cz, 0);
    let (_, w, d) = crate::mesh::chunk_span(g, cx, cz);
    let grid = (w + 1) * (d + 1);
    m.positions.truncate(grid);
    m.normals.truncate(grid);
    m.colors.truncate(grid);
    m.indices.truncate(w * d * 6);
    bend(&mut m, round, key, tile_cells, cx, cz);
    m
}

/// A stroke's centre on every face it reaches: `(face, centre s, centre t)` in millimetres of
/// that face's grid (extended past its edges), the face of the centre first.
pub(crate) fn stroke_faces(
    round: &Round,
    face: usize,
    s_mm: i64,
    t_mm: i64,
    radius_mm: i64,
) -> Vec<(usize, i64, i64)> {
    let mut out = vec![(face, s_mm, t_mm)];
    let sp = round.sphere;
    let d = sp.dir_at(face, s_mm as f64 / 1000.0, t_mm as f64 / 1000.0);
    let side = sp.side * 1000.0;
    // One cell of margin: smoothing reads a vertex beyond the radius.
    let reach = radius_mm as f64 + round.cell_m * 2000.0;
    for g in (0..FACES).filter(|g| *g != face) {
        let Some((s, t)) = sp.on_face(g, d) else {
            continue;
        };
        let (s, t) = (s * 1000.0, t * 1000.0);
        if s > -reach && s < side + reach && t > -reach && t < side + reach {
            out.push((g, s.round() as i64, t.round() as i64));
        }
    }
    out
}

/// Every edge vertex of face `f` inside the face-grid vertex rectangle `[i0, i1] x [j0, j1]`,
/// with its copies: `(copies, count)` as `shared_vertices` gives them.
pub(crate) fn edge_vertices(round: &Round, f: usize, rect: [i64; 4]) -> Vec<VertexCopies> {
    let n = round.cells;
    let [i0, j0, i1, j1] = rect;
    let mut out = Vec::new();
    for j in j0.max(0)..=j1.min(n) {
        for i in i0.max(0)..=i1.min(n) {
            if i == 0 || j == 0 || i == n || j == n {
                out.push(shared_vertices(f, i, j, n));
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn round() -> Round {
        // 6 x 2 tiles of 64 cells of 1 m: a face of 128 m, radius 81.5 m (quarter 128.0).
        Round {
            sphere: Sphere::new(81.5, 128.0),
            n: 2,
            cells: 128,
            cell_m: 1.0,
        }
    }

    #[test]
    fn edge_vertices_have_one_place() {
        let r = round();
        for f in 0..FACES {
            for (copies, k) in edge_vertices(&r, f, [0, 0, 128, 128]) {
                let p = r.vertex_dir(copies[0].0, copies[0].1, copies[0].2);
                for c in &copies[1..k] {
                    assert_eq!(r.vertex_dir(c.0, c.1, c.2), p, "bit for bit");
                }
            }
        }
    }

    #[test]
    fn a_stroke_near_an_edge_reaches_the_next_face() {
        let r = round();
        // On face 2 (+Y), 1 m from its +X edge: face 0 (+X) too.
        let list = stroke_faces(&r, 2, 127_000, 64_000, 3000);
        assert_eq!(list[0].0, 2);
        assert!(list.iter().any(|l| l.0 == 0), "{list:?}");
        // In the middle of a face: that face only.
        assert_eq!(stroke_faces(&r, 2, 64_000, 64_000, 3000).len(), 1);
    }

    #[test]
    fn bent_corners_meet() {
        let r = round();
        let g = Grid {
            columns: 64,
            rows: 64,
            cell_mm: 1000,
            step_mm: 10,
            heights: vec![100; 65 * 65],
            weights: vec![[255, 0, 0, 0]; 65 * 65],
            base_heights: Vec::new(),
            base_weights: Vec::new(),
        };
        // The last chunk of face 2's last tile column, and the first of face 0's tiles that
        // touches it, meet at the same points in space.
        let a = collider(&g, &r, (5, 0), 64, 0, 0);
        let anchor_a = r.chunk_anchor((5, 0), 64, 0, 0);
        assert_eq!(a.positions.len(), 65 * 65);
        let h = |p: [f32; 3], o: [f64; 3]| {
            let q = [
                f64::from(p[0]) + o[0],
                f64::from(p[1]) + o[1],
                f64::from(p[2]) + o[2],
            ];
            r.sphere.height_of(q)
        };
        for p in &a.positions {
            assert!((h(*p, anchor_a) - 1.0).abs() < 1e-3, "height 1 m everywhere");
        }
    }
}
