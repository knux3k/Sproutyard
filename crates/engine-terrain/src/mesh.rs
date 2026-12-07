//! Meshes built from the grid (decision 0429): per chunk one draw mesh per detail level, each
//! with a skirt round its edge so neighbours at different levels leave no cracks, and one
//! height grid for the chunk's collider.
//!
//! Ownership: every function borrows the grid and returns owned meshes; the module stores
//! them in `GameMeshes` (shared `Arc`s the renderer and physics read).

use crate::grid::{CHUNK, Grid};
use engine_core::mesh::GameMesh;

/// Detail levels per chunk: every 1, 2, 4 and 8 cells.
pub const LEVELS: usize = 4;

/// Corner of chunk `(cx, cz)` in metres from the terrain's corner, and its size in cells.
pub fn chunk_span(g: &Grid, cx: usize, cz: usize) -> ([f32; 2], usize, usize) {
    let c = g.cell_mm as f64 / 1000.0;
    let (x0, z0) = (cx * CHUNK, cz * CHUNK);
    let w = CHUNK.min(g.columns - x0);
    let d = CHUNK.min(g.rows - z0);
    ([(x0 as f64 * c) as f32, (z0 as f64 * c) as f32], w, d)
}

fn metres(g: &Grid, x: usize, z: usize) -> f32 {
    (g.mm(x, z) as f64 / 1000.0) as f32
}

/// The draw mesh of chunk `(cx, cz)` at `level` (0 = every vertex), positions relative to
/// the chunk's corner. Vertex colours hold the four layer weights (0 to 1).
pub fn chunk_mesh(g: &Grid, cx: usize, cz: usize, level: usize) -> GameMesh {
    let (_, w, d) = chunk_span(g, cx, cz);
    let (x0, z0) = (cx * CHUNK, cz * CHUNK);
    let step = 1usize << level.min(LEVELS - 1);
    // Sample columns: every `step` cells, always including the far edge.
    let mut xs: Vec<usize> = (0..w).step_by(step).collect();
    xs.push(w);
    let mut zs: Vec<usize> = (0..d).step_by(step).collect();
    zs.push(d);
    let c = (g.cell_mm as f64 / 1000.0) as f32;
    let cm = g.cell_mm as f32 / 1000.0;
    let mut m = GameMesh::default();
    let (nx, nz) = (xs.len(), zs.len());
    m.positions.reserve(nx * nz + 2 * (nx + nz));
    let (mut lo, mut hi) = (f32::MAX, f32::MIN);
    for &lz in &zs {
        for &lx in &xs {
            let (x, z) = (x0 + lx, z0 + lz);
            let y = metres(g, x, z);
            lo = lo.min(y);
            hi = hi.max(y);
            m.positions.push([lx as f32 * c, y, lz as f32 * c]);
            m.normals.push(normal(g, x, z, step, cm));
            let wt = g.weights[z * g.vx() + x];
            m.colors.push(wt.map(|v| f32::from(v) / 255.0));
        }
    }
    for j in 0..nz - 1 {
        for i in 0..nx - 1 {
            let a = (j * nx + i) as u32;
            let (b, cc, dd) = (a + 1, a + nx as u32, a + nx as u32 + 1);
            // Diagonal from the low corner to the high corner, as the collider has it;
            // counter-clockwise seen from +Y.
            m.indices.extend_from_slice(&[a, dd, b, a, cc, dd]);
        }
    }
    // The skirt: the edge ring copied down by the chunk's height range plus a margin, the
    // most a coarser neighbour's edge can differ from this one.
    let drop = (hi - lo) + cm;
    let ring: Vec<u32> = (0..nx)
        .map(|i| i as u32)
        .chain((1..nz).map(|j| (j * nx + nx - 1) as u32))
        .chain((0..nx - 1).rev().map(|i| ((nz - 1) * nx + i) as u32))
        .chain((1..nz - 1).rev().map(|j| (j * nx) as u32))
        .collect();
    let first = m.positions.len() as u32;
    for &v in &ring {
        let p = m.positions[v as usize];
        m.positions.push([p[0], p[1] - drop, p[2]]);
        let n = m.normals[v as usize];
        m.normals.push(n);
        let col = m.colors[v as usize];
        m.colors.push(col);
    }
    let n = ring.len();
    for k in 0..n {
        let (a, b) = (ring[k], ring[(k + 1) % n]);
        let (a2, b2) = (first + k as u32, first + ((k + 1) % n) as u32);
        // The ring runs +X along the near edge first, so a, b, a2 faces outward.
        m.indices.extend_from_slice(&[a, b, a2, b, b2, a2]);
    }
    m.uvs = m.positions.iter().map(|p| [p[0], p[2]]).collect();
    m
}

/// Normal at vertex `(x, z)` from heights `step` vertices away (clamped at the edges).
fn normal(g: &Grid, x: usize, z: usize, step: usize, cell: f32) -> [f32; 3] {
    let xl = x.saturating_sub(step);
    let xr = (x + step).min(g.columns);
    let zl = z.saturating_sub(step);
    let zr = (z + step).min(g.rows);
    let sx = (metres(g, xr, z) - metres(g, xl, z)) / ((xr - xl).max(1) as f32 * cell);
    let sz = (metres(g, x, zr) - metres(g, x, zl)) / ((zr - zl).max(1) as f32 * cell);
    let n = [-sx, 1.0, -sz];
    let len = (n[0] * n[0] + 1.0 + n[2] * n[2]).sqrt();
    [n[0] / len, n[1] / len, n[2] / len]
}

/// The collider grid of chunk `(cx, cz)`: rows along +Z of vertices along +X, as
/// `GameMesh::grid` lays them out, centred on the chunk, heights in metres. Physics reads
/// only positions; no triangles are stored.
pub fn collider_grid(g: &Grid, cx: usize, cz: usize) -> GameMesh {
    let (_, w, d) = chunk_span(g, cx, cz);
    let (x0, z0) = (cx * CHUNK, cz * CHUNK);
    let c = g.cell_mm as f64 / 1000.0;
    let (hw, hd) = (w as f64 * c * 0.5, d as f64 * c * 0.5);
    let mut m = GameMesh::default();
    m.positions.reserve((w + 1) * (d + 1));
    for lz in 0..=d {
        for lx in 0..=w {
            m.positions.push([
                (lx as f64 * c - hw) as f32,
                metres(g, x0 + lx, z0 + lz),
                (lz as f64 * c - hd) as f32,
            ]);
        }
    }
    m
}

#[cfg(test)]
mod tests {
    use super::*;

    fn grid(columns: usize, rows: usize) -> Grid {
        let n = (columns + 1) * (rows + 1);
        let heights: Vec<u16> = (0..n).map(|i| (i % 7) as u16 * 100).collect();
        Grid {
            columns,
            rows,
            cell_mm: 1000,
            step_mm: 1,
            base_heights: heights.clone(),
            heights,
            weights: vec![[255, 0, 0, 0]; n],
            base_weights: vec![[255, 0, 0, 0]; n],
        }
    }

    #[test]
    fn levels_share_edges_and_have_skirts() {
        let g = grid(100, 70);
        let full = chunk_mesh(&g, 0, 0, 0);
        // 65 x 65 surface vertices plus a ring of 256.
        assert_eq!(full.positions.len(), 65 * 65 + 256);
        assert!(full.validate().is_ok());
        let coarse = chunk_mesh(&g, 0, 0, 3);
        assert_eq!(coarse.positions.len(), 9 * 9 + 32);
        // The corner vertices are the same at every level.
        assert_eq!(full.positions[0], coarse.positions[0]);
        // The partial chunk at the far edge: 36 x 6 cells.
        let edge = chunk_mesh(&g, 1, 1, 0);
        assert_eq!(edge.positions.len(), 37 * 7 + 2 * (37 + 7) - 4);
        let col = collider_grid(&g, 1, 1);
        assert_eq!(col.positions.len(), 37 * 7);
        assert_eq!(col.positions[0][0], -18.0);
    }
}
