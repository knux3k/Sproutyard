//! Drawing fluid fields (package WLD-10, decision 0439): a surface mesh per coarse chunk at
//! up to three detail levels, one per open fine tile, built from the column tops and drawn
//! through a bulk draw hook with the module's game shader. Presentation only: nothing here
//! is read by the step, saved or hashed, and a field without [`FluidSurface`] builds nothing.
//!
//! - Vertices sit on cell corners; a corner's height, colour and flow are the means of the
//!   wet cells around it, so neighbouring chunks share their edge exactly at one level. Only
//!   wet cells get triangles; cells under an open tile are left to the tile, whose mesh has
//!   a skirt hanging down round its edge (and every chunk has one too, for levels that
//!   differ), so no seam shows a gap.
//! - The vertex colour is the top layer's type colour mixed toward the colours of what is
//!   dissolved in it; its alpha grows with depth up to `fade_m`. The UV holds the flow in m/s
//!   for the moving ripples.
//! - Heights are eased between ticks: the normal's Y holds how far the vertex moved since the
//!   mesh before (the shader blends by the frame's place between ticks), X and Z the slope.
//!   The draw hook passes that place only for meshes built on the latest tick and 1 (fully
//!   moved) for older ones, so a mesh that stops changing is not built again.
//! - Only chunks whose cells changed are rebuilt, at most `chunks_per_tick` a tick (nearest
//!   to the field's first fine tile is not known in the step, so in chunk order from where
//!   the last tick stopped); tiles that stepped are rebuilt every tick.
//!
//! Ownership: [`FieldDraw`] lives in the field's working state and owns the last corner
//! heights per mesh; meshes go into `GameMeshes` as owned values; the draw hook only borrows.

use crate::grid::{self, CHUNK, EMPTY, Grid, OUT_SHIFT};
use crate::types::{Consts, Types};
use bevy_ecs::prelude::*;
use bevy_reflect::Reflect;
use engine_core::mesh::GameMesh;
use engine_core::shader::ShaderMaterial;
use std::collections::BTreeMap;

/// Detail levels of a coarse chunk: a vertex on every 1, 2 and 4 cell corners.
pub const LEVELS: usize = 3;
/// Name the surface shader is stored under in `GameShaders`.
pub const SHADER: &str = "engine/fluid_surface";
/// Name of the shader for surfaces bent onto a round world (WLD-20).
pub const SHADER_ROUND: &str = "engine/fluid_surface_round";
/// The two shaders again with [`FluidSurfaceEdge`]'s fade, stored the first time a field
/// asks for it (decision 0871).
pub const SHADER_EDGE: &str = "engine/fluid_surface_edge";
pub const SHADER_ROUND_EDGE: &str = "engine/fluid_surface_round_edge";

/// Draws a field's surface (on the field's entity). Without it a field draws nothing.
#[derive(Component, Reflect, Debug, Clone, PartialEq)]
pub struct FluidSurface {
    /// Surface roughness, 0 (mirror) to 1.
    pub roughness: f32,
    /// Strength of the moving ripples in the normals, 0 (flat) to 1.
    pub waves: f32,
    /// Depth in metres through which a type lets through what its colour's alpha leaves;
    /// shallower is clearer, deeper is darker.
    pub fade_m: f32,
    /// Cells holding less than this many millimetres are drawn dry.
    pub min_depth_mm: u32,
    /// Most changed coarse chunks rebuilt per tick; the rest wait their turn.
    pub chunks_per_tick: u32,
}

impl Default for FluidSurface {
    fn default() -> Self {
        FluidSurface {
            roughness: 0.06,
            waves: 0.35,
            fade_m: 0.8,
            min_depth_mm: 2,
            chunks_per_tick: 32,
        }
    }
}

/// Holds a field's drawn surface while its water barely moves (decision 0868): a changed
/// chunk or tile is rebuilt only once a corner stands more than `mm` millimetres from the
/// height it was last drawn at, a cell turns wet or dry, or a corner's colour or flow moves
/// a step (1/64 of the colour, 0.1 m/s). Drawing only: the step, saves and hashes do not see
/// it. Without it every change is rebuilt. A gusty sea moves a millimetre or so a step, so
/// most of its rebuilds stop; it is compared with what was drawn, never with the last step,
/// so slow drift is drawn once it adds up to `mm`. Two neighbouring chunks may then meet up
/// to `mm` apart at their shared edge; the chunk skirts hide the step.
#[derive(Component, Reflect, Debug, Clone, Copy, PartialEq)]
pub struct FluidSurfaceHold {
    /// The most a drawn corner may stand from the water's height, in millimetres.
    pub mm: f32,
}

impl Default for FluidSurfaceHold {
    fn default() -> Self {
        FluidSurfaceHold { mm: 2.0 }
    }
}

/// Fades a drawn surface (with [`FluidSurface`], on the same entity) where it meets the
/// ground or anything opaque behind it: the water's alpha falls to nothing over the last
/// `fade_m` metres along the view, so the waterline is soft instead of a hard cut through the
/// ground's slope (decision 0871). Drawing only. A frame that draws it keeps a depth copy of
/// its opaque half (decision 0870); without it nothing changes.
#[derive(Component, Reflect, Debug, Clone, Copy, PartialEq)]
pub struct FluidSurfaceEdge {
    /// Metres along the view over which the water fades in from where it meets the scene.
    pub fade_m: f32,
    /// Tint by the water each pixel looks through (the gap along the view, light falling
    /// off as `FluidSurface::fade_m` says) instead of by each cell's mean depth: smooth
    /// across cells, and deeper where the view is shallow. Off by default.
    pub depth_tint: bool,
}

impl Default for FluidSurfaceEdge {
    fn default() -> Self {
        FluidSurfaceEdge {
            fade_m: 0.5,
            depth_tint: false,
        }
    }
}

/// `source` (one of the surface shaders) with the edge fade: it reads the scene's depth and
/// takes its alpha down over `game.params[0].z` metres of gap. With `game.params[0].w` set
/// the alpha is the type's own and falls off with the gap over `game.params[1].x` metres
/// (Beer-Lambert along the view, the same read).
pub fn edge_source(source: &str) -> String {
    let fade = "    let gap = scene_gap(i.world_pos);
    if (game.params[0].w > 0.5) {
        let clear = clamp(1.0 - (*s).base_color.a, 0.0, 1.0);
        (*s).base_color.a = 1.0 - pow(clear, min(gap, 1.0e4) / max(game.params[1].x, 0.001));
    }
    (*s).base_color.a = (*s).base_color.a * clamp(gap / max(game.params[0].z, 0.001), 0.0, 1.0);\n";
    let body = source.replacen(
        "    (*s).metallic = 0.0;\n",
        &format!("    (*s).metallic = 0.0;\n{fade}"),
        1,
    );
    format!("// @scene_depth\n{body}")
}

/// A corner's colour and flow and the patch's drawn cells, rounded to the steps a
/// [`FluidSurfaceHold`] compares: one value a corner, then one a cell.
pub(crate) fn look_key(cs: &Corners) -> Vec<u64> {
    let mut key = Vec::with_capacity(cs.color.len() + cs.drawn.len());
    key.extend(corner_keys(cs));
    key.extend(cs.drawn.iter().map(|&d| u64::from(d)));
    key
}

/// The corner values of [`look_key`]. Plain casts after adding a half round to nearest
/// (`f32::round` is a library call, and this runs for every held chunk's every corner).
fn corner_keys(cs: &Corners) -> impl Iterator<Item = u64> + '_ {
    // `as` turns a negative or NaN float into 0, so only the top needs a bound.
    let tint = |v: f32| (v.min(1.0) * 63.0 + 0.5) as u64;
    let speed = |v: f32| ((v * 10.0 + 32_768.5) as u64).min(65_535);
    cs.color.iter().zip(&cs.flow).map(move |(c, f)| {
        tint(c[0])
            | tint(c[1]) << 6
            | tint(c[2]) << 12
            | tint(c[3]) << 18
            | speed(f[0]) << 24
            | speed(f[1]) << 40
    })
}

/// True when `cs` gives `key` (as [`look_key`] would), compared as it goes: no key is made
/// for a chunk that stays held.
pub(crate) fn same_look(cs: &Corners, key: &[u64]) -> bool {
    let n = cs.color.len();
    key.len() == n + cs.drawn.len()
        && cs.drawn.iter().zip(&key[n..]).all(|(&d, &b)| u64::from(d) == b)
        && corner_keys(cs).zip(&key[..n]).all(|(a, &b)| a == b)
}

/// True when every height stands within `m` of the one drawn. Non-finite heights mark parts
/// that held no water and must match exactly.
pub(crate) fn near(old: &[f32], heights: &[f32], m: f32) -> bool {
    old.len() == heights.len()
        && old.iter().zip(heights).all(|(a, b)| {
            if a.is_finite() && b.is_finite() {
                (a - b).abs() <= m
            } else {
                a.to_bits() == b.to_bits()
            }
        })
}

/// A coarse chunk's build: dry (drop its meshes), held (keep them) or built, with its look
/// key when the field holds its surface.
pub(crate) enum ChunkBuild {
    Dry,
    Held,
    Built(BuiltChunk, Vec<u64>),
}

/// What a mesh build reads besides the grid: per type colour and order, and the step.
pub(crate) struct Look<'a> {
    pub types: &'a Types,
    pub consts: &'a [Consts],
    pub min_um: i64,
    pub fade_m: f32,
    /// The shader tints by the depth it sees ([`FluidSurfaceEdge::depth_tint`]): the colour's
    /// alpha is the type's own (that of `fade_m` of it), not the cell's depth.
    pub type_alpha: bool,
    /// [`Types::glow`]; above 0 the colour's alpha also carries each corner's share of it
    /// ([`pack_glow`]).
    pub glow: f32,
    /// Seconds per step of this grid (flows are cm3 per step).
    pub dt: f32,
}

/// A rectangle of a grid's cells to mesh: `w` x `d` cells from (`x0`, `z0`); corners may
/// average cells up to the bounds `lim` (x from, x to, z from, z to; ends excluded).
pub(crate) struct Patch<'a> {
    pub g: &'a Grid,
    pub x0: usize,
    pub z0: usize,
    pub w: usize,
    pub d: usize,
    pub lim: [usize; 4],
}

/// One cell as drawn.
#[derive(Clone, Copy, Default)]
struct CellLook {
    wet: bool,
    owned: bool,
    surface: f32,
    color: [f32; 4],
    flow: [f32; 2],
}

/// The alpha of a field with a glowing type (decision 0985): vertex colours are bytes, so one
/// channel holds both. The lower half is the alpha of a type that does not glow; the upper
/// half is an opaque one's share (above 0, up to 1) of the field's strongest glow. The surface
/// shaders undo it.
fn pack_glow(alpha: f32, share: f32) -> f32 {
    if share > 0.0 {
        0.5 + 0.5 * share.min(1.0)
    } else {
        0.5 * alpha
    }
}

fn cell_look(g: &Grid, cell: usize, look: &Look) -> CellLook {
    let owned = !g.owned.is_empty() && g.owned[cell];
    let slots = g.cell_slots(cell);
    let (mut depth, mut total) = (0i64, 0u64);
    for s in slots.iter().filter(|s| s.kind != EMPTY) {
        depth += g.depth_um(s.vol);
        total += s.vol;
    }
    if depth < look.min_um.max(1) {
        return CellLook {
            owned,
            ..CellLook::default()
        };
    }
    // The top layer is the lightest one (densest-first order puts it last by rank).
    let Some((si, top)) = slots
        .iter()
        .enumerate()
        .filter(|(_, s)| s.kind != EMPTY && s.vol > 0)
        // A film too thin to draw does not hide a glowing layer under it.
        .max_by_key(|(_, s)| {
            let film = look.glow > 0.0 && g.depth_um(s.vol) < look.min_um;
            (!film, look.consts[s.kind as usize].rank)
        })
    else {
        return CellLook::default();
    };
    let mut color = look
        .types
        .list
        .get(top.kind as usize)
        .map_or([1.0; 4], |t| t.color);
    // What is dissolved in the top layer tints it: a share of 1/8 is its full colour.
    let dis = g.dis[cell * g.layers + si];
    let solutes = look.consts[top.kind as usize].solutes;
    for (place, &k) in solutes.iter().enumerate().filter(|_| dis.iter().any(|&v| v != 0)) {
        if k == EMPTY || dis[place] == 0 {
            continue;
        }
        let share = (dis[place] as f64 / top.vol.max(1) as f64) as f32;
        if let Some(t) = look.types.list.get(k as usize) {
            let m = (share * 8.0).min(1.0) * t.color[3];
            for (c, tc) in color.iter_mut().zip(&t.color[..3]) {
                *c += (tc - *c) * m;
            }
        }
    }
    // Light through a layer falls off with depth (Beer-Lambert): `fade_m` of it lets through
    // what the type's alpha says, deeper lets through less.
    let metres = if look.type_alpha {
        look.fade_m
    } else {
        depth as f32 / 1e6
    };
    let clear = (1.0 - color[3]).clamp(0.0, 1.0);
    color[3] = 1.0 - clear.powf(metres / look.fade_m.max(0.001));
    if look.glow > 0.0 {
        let own = look.types.list.get(top.kind as usize).map_or(0.0, |t| t.glow);
        color[3] = pack_glow(color[3], own / look.glow);
    }
    // Net flow through the top layer's cross-section, m/s.
    let o = g.out[cell * g.layers + si];
    let per = f64::from(1u32 << OUT_SHIFT) * 1e6 * f64::from(look.dt.max(1e-6));
    let area = f64::from(g.depth_um(top.vol).max(1) as f32 / 1e6) * f64::from(g.cell_mm) / 1000.0;
    let q = |a: u64, b: u64| ((a as f64 - b as f64) / per / area) as f32;
    CellLook {
        wet: true,
        owned,
        // `Grid::surface_um` without reading the slots again.
        surface: match g.table(cell) {
            Some(t) => grid::level_in(t, g.depth_um(total)) + g.disp[cell],
            None => g.ground[cell] + g.disp[cell] + depth,
        } as f32
            / 1e6,
        color,
        flow: [q(o[0], o[1]), q(o[2], o[3])],
    }
}

/// Corner values of a patch at full detail: `(w + 1) * (d + 1)` each, row by row.
pub(crate) struct Corners {
    pub w: usize,
    pub d: usize,
    pub height: Vec<f32>,
    color: Vec<[f32; 4]>,
    flow: Vec<[f32; 2]>,
    /// Per cell of the patch: has triangles (wet and not under a tile).
    drawn: Vec<bool>,
    /// The drawn cells lie in columns `[0]..=[1]`, rows `[2]..=[3]` of the patch.
    drawn_box: [usize; 4],
}

/// Works out the corners of `p`; `None` when no cell of it is drawn.
///
/// On a round world (`g.round`) `lim` is the patch's face, and a ring cell past it is the cell
/// across the face edge (none past a face corner, where three cells meet), so a corner on an
/// edge averages the same cells from both faces; they are summed in cell order, so both
/// faces get the same bits and no crack opens.
pub(crate) fn corners(p: &Patch, look: &Look) -> Option<Corners> {
    let g = p.g;
    let [x_lo, x_hi, z_lo, z_hi] = p.lim.map(|v| v as i64);
    // The grid cell at strip column `x`, row `z`, if it is one the patch may average.
    let cell_at = |x: i64, z: i64| -> Option<usize> {
        let (in_x, in_z) = (x >= x_lo && x < x_hi, z >= z_lo && z < z_hi);
        if in_x && in_z {
            return Some(z as usize * g.nx + x as usize);
        }
        let r = g.round.as_ref()?;
        if !in_x && !in_z {
            return None;
        }
        // One step out of the face: from the edge cell, across.
        let (cx, cz, d) = if in_z {
            (x.clamp(x_lo, x_hi - 1), z, if x < x_lo { 1 } else { 0 })
        } else {
            (x, z.clamp(z_lo, z_hi - 1), if z < z_lo { 3 } else { 2 })
        };
        Some(r.step(cx as usize, cz as usize, d, g.nx).0)
    };
    // Cells of the patch plus a ring (others stay dry), with their grid index.
    let (cw, cd) = (p.w + 2, p.d + 2);
    let mut cells = vec![CellLook::default(); cw * cd];
    let mut ids = vec![usize::MAX; cw * cd];
    let mut any = false;
    // The ring cells that are drawn lie in this box (columns lo..=hi, rows lo..=hi).
    let mut wet_box = [usize::MAX, 0, usize::MAX, 0];
    for j in 0..cd {
        let z = p.z0 as i64 + j as i64 - 1;
        for i in 0..cw {
            let x = p.x0 as i64 + i as i64 - 1;
            let Some(cell) = cell_at(x, z) else {
                continue;
            };
            let c = cell_look(g, cell, look);
            let inside = i >= 1 && i <= p.w && j >= 1 && j <= p.d;
            any |= inside && c.wet && !c.owned;
            if c.wet && !c.owned {
                wet_box = [
                    wet_box[0].min(i),
                    wet_box[1].max(i),
                    wet_box[2].min(j),
                    wet_box[3].max(j),
                ];
            }
            cells[j * cw + i] = c;
            ids[j * cw + i] = cell;
        }
    }
    if !any {
        return None;
    }
    let (nw, nd) = (p.w + 1, p.d + 1);
    let mut out = Corners {
        w: p.w,
        d: p.d,
        height: vec![0.0; nw * nd],
        color: vec![[0.0; 4]; nw * nd],
        flow: vec![[0.0; 2]; nw * nd],
        drawn: vec![false; p.w * p.d],
        drawn_box: [usize::MAX, 0, usize::MAX, 0],
    };
    let ordered = g.round.is_some();
    // Corner (i, j) touches ring cells i and i + 1 across, j and j + 1 down: the corners
    // with a drawn cell lie in `wet`, and only corners one step from those take their
    // neighbours' values below. Every corner further out takes the mean of the wet ones
    // with no colour and no flow, so it is set to that without being looked at: most of a
    // chunk round a pond or a stream is dry.
    let wet = [
        wet_box[0].saturating_sub(1),
        wet_box[1].min(nw - 1),
        wet_box[2].saturating_sub(1),
        wet_box[3].min(nd - 1),
    ];
    let near = [
        wet[0].saturating_sub(1),
        (wet[1] + 1).min(nw - 1),
        wet[2].saturating_sub(1),
        (wet[3] + 1).min(nd - 1),
    ];
    for j in wet[2]..=wet[3] {
        for i in wet[0]..=wet[1] {
            // Corner (i, j) touches ring cells (i, j), (i + 1, j), (i, j + 1), (i + 1, j + 1).
            let mut touch = [(i, j), (i + 1, j), (i, j + 1), (i + 1, j + 1)].map(|(a, b)| b * cw + a);
            // Only a corner on the patch's border can touch cells of another face.
            if ordered && (i == 0 || j == 0 || i == p.w || j == p.d) {
                touch.sort_unstable_by_key(|k| ids[*k]);
            }
            let (mut n, mut h, mut col, mut fl) = (0.0f32, 0.0f32, [0.0f32; 4], [0.0f32; 2]);
            for k in touch {
                let c = &cells[k];
                if c.wet && !c.owned {
                    n += 1.0;
                    h += c.surface;
                    for (a, b) in col.iter_mut().zip(c.color) {
                        *a += b;
                    }
                    fl[0] += c.flow[0];
                    fl[1] += c.flow[1];
                }
            }
            let k = j * nw + i;
            if n > 0.0 {
                out.height[k] = h / n;
                out.color[k] = col.map(|v| v / n);
                out.flow[k] = fl.map(|v| v / n);
            } else {
                // No wet cell here: filled from the neighbours below.
                out.height[k] = f32::NAN;
            }
        }
    }
    // A corner with no wet cell takes the height and colour of the wet corners next to it,
    // fully clear, so the surface fades out toward the shore.
    // Corners outside `wet` start as NaN too (no wet cell touches them).
    for (j, row) in out.height.chunks_mut(nw).enumerate() {
        for (i, h) in row.iter_mut().enumerate() {
            if !(wet[0]..=wet[1]).contains(&i) || !(wet[2]..=wet[3]).contains(&j) {
                *h = f32::NAN;
            }
        }
    }
    let is_wet: Vec<bool> = out.height.iter().map(|h| !h.is_nan()).collect();
    // Corners far from any wet one (inside a coarse block at a lower level) take the mean,
    // summed in row order as before, so it has the same bits.
    let (mut sum, mut count) = (0.0f32, 0.0f32);
    for j in wet[2]..=wet[3] {
        for h in &out.height[j * nw + wet[0]..=j * nw + wet[1]] {
            if !h.is_nan() {
                sum += h;
                count += 1.0;
            }
        }
    }
    let mean = sum / count.max(1.0);
    for h in out.height.iter_mut() {
        if h.is_nan() {
            *h = mean;
        }
    }
    for j in near[2]..=near[3] {
        for i in near[0]..=near[1] {
            let k = j * nw + i;
            if is_wet[k] {
                continue;
            }
            let (mut n, mut h, mut col) = (0.0f32, 0.0f32, [0.0f32; 3]);
            for (di, dj) in [(-1i64, 0i64), (1, 0), (0, -1), (0, 1)] {
                let (a, b) = (i as i64 + di, j as i64 + dj);
                if a < 0 || b < 0 || a >= nw as i64 || b >= nd as i64 {
                    continue;
                }
                let q = b as usize * nw + a as usize;
                if is_wet[q] {
                    n += 1.0;
                    h += out.height[q];
                    for (a, b) in col.iter_mut().zip(&out.color[q][..3]) {
                        *a += b;
                    }
                }
            }
            if n == 0.0 {
                out.height[k] = mean;
                continue;
            }
            out.height[k] = h / n;
            out.color[k] = [col[0] / n, col[1] / n, col[2] / n, 0.0];
        }
    }
    for j in 0..p.d {
        for i in 0..p.w {
            let c = &cells[(j + 1) * cw + i + 1];
            let drawn = c.wet && !c.owned;
            out.drawn[j * p.w + i] = drawn;
            if drawn {
                let b = &mut out.drawn_box;
                *b = [b[0].min(i), b[1].max(i), b[2].min(j), b[3].max(j)];
            }
        }
    }
    Some(out)
}

/// The mesh of corners `c` at `level` (vertex every `2^level` cells), positions in metres
/// from the patch's corner. `prev` (full-detail corner heights of the mesh before, same
/// size) gives the easing; `skirt` metres hang below each edge (-Z, +Z, -X, +X; 0 for
/// none). `None`: no triangles.
pub(crate) fn mesh(
    c: &Corners,
    level: usize,
    cell_m: f32,
    prev: Option<&[f32]>,
    skirt: [f32; 4],
    bend: Option<&Bend>,
) -> Option<GameMesh> {
    let step = 1usize << level;
    let mut xs: Vec<usize> = (0..c.w).step_by(step).collect();
    xs.push(c.w);
    let mut zs: Vec<usize> = (0..c.d).step_by(step).collect();
    zs.push(c.d);
    let nw = c.w + 1;
    let (nx, nz) = (xs.len(), zs.len());
    // A block of cells is drawn when any of its cells is.
    let block = |bi: usize, bj: usize| {
        (zs[bj]..zs[bj + 1]).any(|z| (xs[bi]..xs[bi + 1]).any(|x| c.drawn[z * c.w + x]))
    };
    // Only the vertices of the blocks round the drawn cells are made: vertex columns
    // `vi0..=vi1` and rows `vj0..=vj1` of the level's grid. Their slopes still read the
    // corners beside them, so each vertex is the one the whole grid would give.
    let [bx0, bx1, bz0, bz1] = c.drawn_box;
    if bx0 > bx1 || bz0 > bz1 {
        return None;
    }
    let (vi0, vi1) = (bx0 / step, (bx1 / step + 1).min(nx - 1));
    let (vj0, vj1) = (bz0 / step, (bz1 / step + 1).min(nz - 1));
    let cnx = vi1 - vi0 + 1;
    // Index in the mesh of the level grid's vertex (vi, vj).
    let idx = |vi: usize, vj: usize| (vj - vj0) * cnx + (vi - vi0);
    // Coarse chunks have levels of their own, and moving water is stored anew every few ticks:
    // simplified copies cost most of a frame's recording (decision 0964).
    let mut m = GameMesh {
        fixed_detail: true,
        ..GameMesh::default()
    };
    m.positions.reserve(cnx * (vj1 - vj0 + 1));
    for vj in vj0..=vj1 {
        let z = zs[vj];
        for vi in vi0..=vi1 {
            let x = xs[vi];
            let k = z * nw + x;
            let h = c.height[k];
            let at = |i: usize, j: usize| c.height[zs[j] * nw + xs[i]];
            let (il, ir) = (vi.saturating_sub(1), (vi + 1).min(nx - 1));
            let (jl, jr) = (vj.saturating_sub(1), (vj + 1).min(nz - 1));
            let gx = (at(ir, vj) - at(il, vj)) / (((xs[ir] - xs[il]).max(1)) as f32 * cell_m);
            let gz = (at(vi, jr) - at(vi, jl)) / (((zs[jr] - zs[jl]).max(1)) as f32 * cell_m);
            let dy = prev.and_then(|p| p.get(k)).map_or(0.0, |p| p - h);
            let (pos, nrm) = match bend {
                // Not a unit normal: slope and easing for the fluid shader's vertex stage.
                None => ([x as f32 * cell_m, h, z as f32 * cell_m], [gx, dy, gz]),
                // Bent while built: the frame is read by whole cell, no second pass.
                Some(b) => b.vertex(x, z, h, gx, dy, gz),
            };
            m.positions.push(pos);
            m.normals.push(nrm);
            m.uvs.push(c.flow[k]);
            m.colors.push(c.color[k].map(|v| v.clamp(0.0, 1.0)));
        }
    }
    for bj in vj0..vj1 {
        for bi in vi0..vi1 {
            if !block(bi, bj) {
                continue;
            }
            let a = idx(bi, bj) as u32;
            let (b, cc, dd) = (a + 1, a + cnx as u32, a + cnx as u32 + 1);
            m.indices.extend_from_slice(&[a, dd, b, a, cc, dd]);
        }
    }
    if m.indices.is_empty() {
        return None;
    }
    // Skirt: each drawn block on the patch's edge gets its edge copied down by `skirt`
    // (tiles only: coarse chunks meet at one level exactly, and a see-through wall between
    // them would show as a dark line). A drawn block on an edge is inside the made range.
    for bi in vi0..vi1 {
        if skirt[0] > 0.0 && vj0 == 0 && block(bi, 0) {
            wall(&mut m, bend.is_some(), skirt[0], idx(bi, 0), idx(bi + 1, 0));
        }
        if skirt[1] > 0.0 && vj1 == nz - 1 && block(bi, nz - 2) {
            wall(
                &mut m,
                bend.is_some(),
                skirt[1],
                idx(bi + 1, nz - 1),
                idx(bi, nz - 1),
            );
        }
    }
    for bj in vj0..vj1 {
        if skirt[2] > 0.0 && vi0 == 0 && block(0, bj) {
            wall(&mut m, bend.is_some(), skirt[2], idx(0, bj + 1), idx(0, bj));
        }
        if skirt[3] > 0.0 && vi1 == nx - 1 && block(nx - 2, bj) {
            wall(
                &mut m,
                bend.is_some(),
                skirt[3],
                idx(nx - 1, bj),
                idx(nx - 1, bj + 1),
            );
        }
    }
    Some(m)
}

/// Metres the round surface shader takes off a normal's length to find how far the vertex
/// moved since the mesh before (package WLD-20, decision 0653): a bent mesh has no single
/// up for the easing, so the unit normal carries it as its length, `EASE_K + moved`. A
/// vertex moves far less than this between two meshes; at 64 the step is under 0.01 mm.
pub const EASE_K: f32 = 64.0;

/// Where a patch lies on a round world: its face, its corner vertex in face cells, a face's
/// side in cells and the sphere. Plain numbers held by value.
#[derive(Clone, Copy)]
pub(crate) struct OnSphere {
    pub sphere: engine_core::round::Sphere,
    pub face: usize,
    pub i0: i64,
    pub j0: i64,
    pub n: i64,
}

impl OnSphere {
    /// Metres along a face side per cell.
    fn cell(&self) -> f64 {
        self.sphere.side / self.n as f64
    }

    /// The point at height 0 of the patch's corner: where its mesh is placed (planet frame).
    pub fn anchor(&self) -> [f64; 3] {
        let (g, gi, gj) = engine_core::round::canonical_vertex(self.face, self.i0, self.j0, self.n);
        let c = self.cell();
        self.sphere
            .dir_at(g, gi as f64 * c, gj as f64 * c)
            .map(|v| v * self.sphere.radius)
    }
}

/// `Sphere::dir_at`'s sum and scale for face `face` and the tangents `a`, `b` of its two
/// angles, worked the same way, so a vertex gets the same bits from any patch.
fn face_dir(face: usize, a: f64, b: f64) -> [f64; 3] {
    let ax = engine_core::round::AXES[face % engine_core::round::FACES];
    let mut d = [0.0f64; 3];
    for (i, v) in d.iter_mut().enumerate() {
        *v = f64::from(ax[0][i]) + a * f64::from(ax[1][i]) + b * f64::from(ax[2][i]);
    }
    let len = libm::sqrt(d[0] * d[0] + d[1] * d[1] + d[2] * d[2]);
    d.map(|v| v / len)
}

fn unit(d: [f64; 3]) -> [f64; 3] {
    let l = libm::sqrt(d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).max(1e-12);
    d.map(|v| v / l)
}

/// What bending one patch needs at each of its full-detail vertices, worked out once and
/// read by every detail level: the direction from the centre and unit tangents along the
/// face's two grid lines. The equal-angle map is separable, so it takes one `tan` per grid
/// line, not two per vertex. Owns its arrays; [`mesh`] bends while it builds.
pub(crate) struct Bend {
    w: usize,
    /// Per vertex, row by row: the point at height 0 from the anchor (worked in f64, so a
    /// planet's size costs no precision), the direction from the centre and the two unit
    /// tangents, in f32: 48 bytes a vertex.
    frame: Vec<[[f32; 3]; 4]>,
}

impl Bend {
    /// For a patch of `w` x `d` cells at `at`, placed at `anchor` (planet frame).
    pub fn new(at: OnSphere, w: usize, d: usize, anchor: [f64; 3]) -> Bend {
        let c = at.cell();
        let side = at.sphere.side;
        let n = at.n;
        // `tan` of a grid line's angle, as `dir_at` works it.
        let tan = |k: i64| libm::tan(((k as f64 * c) / side - 0.5) * std::f64::consts::FRAC_PI_2);
        // The patch's lines and one past each end (the tangents look one vertex beyond).
        let ta: Vec<f64> = (-1..=w as i64 + 1).map(|i| tan(at.i0 + i)).collect();
        let tb: Vec<f64> = (-1..=d as i64 + 1).map(|j| tan(at.j0 + j)).collect();
        let gw = w + 3;
        let grid: Vec<[f64; 3]> = (0..d + 3)
            .flat_map(|j| (0..gw).map(move |i| (i, j)))
            .map(|(i, j)| face_dir(at.face, ta[i], tb[j]))
            .collect();
        // Grid entry of patch vertex (i, j) moved by (di, dj), each -1, 0 or 1.
        let g = |i: usize, j: usize, di: usize, dj: usize| grid[(j + dj) * gw + i + di];
        let mut frame = Vec::with_capacity((w + 1) * (d + 1));
        let f32s = |d: [f64; 3]| d.map(|e| e as f32);
        for j in 0..=d {
            for i in 0..=w {
                let (fi, fj) = (at.i0 + i as i64, at.j0 + j as i64);
                // A vertex on a face edge is worked on the face that owns it
                // (`canonical_vertex`), so every face sharing it gets the same bits.
                let up = if fi == 0 || fj == 0 || fi == n || fj == n {
                    let (h, hi, hj) = engine_core::round::canonical_vertex(at.face, fi, fj, n);
                    face_dir(h, tan(hi), tan(hj))
                } else {
                    g(i, j, 1, 1)
                };
                let (a, b) = (g(i, j, 2, 1), g(i, j, 0, 1));
                let u = unit([a[0] - b[0], a[1] - b[1], a[2] - b[2]]);
                let (a, b) = (g(i, j, 1, 2), g(i, j, 1, 0));
                let v = unit([a[0] - b[0], a[1] - b[1], a[2] - b[2]]);
                let base = [0, 1, 2].map(|e| up[e] * at.sphere.radius - anchor[e]);
                frame.push([f32s(base), f32s(up), f32s(u), f32s(v)]);
            }
        }
        Bend { w, frame }
    }

    /// Vertex `(x, z)` of the patch at level `h` above the sphere, with slope `(gx, gz)`
    /// and easing `moved`: the position in metres from the anchor and the surface's unit
    /// normal with the easing as its length past [`EASE_K`].
    #[inline]
    fn vertex(&self, x: usize, z: usize, h: f32, gx: f32, moved: f32, gz: f32) -> ([f32; 3], [f32; 3]) {
        let [base, up, u, v] = self.frame[z * (self.w + 1) + x];
        let pos = [0, 1, 2].map(|e| base[e] + up[e] * h);
        let n = [0, 1, 2].map(|e| up[e] - gx * u[e] - gz * v[e]);
        let k = (EASE_K + moved) / (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt().max(1e-12);
        (pos, n.map(|e| e * k))
    }
}

/// Appends `b` to `a` (one mesh of the patches of a coarse chunk on two faces).
pub(crate) fn append(a: &mut GameMesh, b: GameMesh) {
    let base = a.positions.len() as u32;
    a.positions.extend(b.positions);
    a.normals.extend(b.normals);
    a.uvs.extend(b.uvs);
    a.colors.extend(b.colors);
    a.indices.extend(b.indices.into_iter().map(|i| i + base));
}

/// Copies edge `v0`-`v1` of `m` down by `skirt` metres and closes the wall between them.
/// On a bent mesh "down" is against the surface's unit normal.
fn wall(m: &mut GameMesh, bent: bool, skirt: f32, v0: usize, v1: usize) {
    let base = m.positions.len() as u32;
    for v in [v0, v1] {
        let p = m.positions[v];
        let down = if bent {
            let n = m.normals[v];
            let l = (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt().max(1e-12);
            n.map(|e| e / l)
        } else {
            [0.0, 1.0, 0.0]
        };
        m.positions.push([0, 1, 2].map(|e| p[e] - down[e] * skirt));
        m.normals.push(m.normals[v]);
        m.uvs.push(m.uvs[v]);
        // Clear at the bottom: the wall fills the seam without drawing a line along it.
        let mut col = m.colors[v];
        col[3] = 0.0;
        m.colors.push(col);
    }
    let (a, b) = (v0 as u32, v1 as u32);
    m.indices.extend_from_slice(&[a, b, base + 1, a, base + 1, base]);
}

/// Drawing state of one coarse chunk or tile.
#[derive(Default)]
pub(crate) struct Piece {
    /// Has a mesh in `GameMeshes`.
    pub live: bool,
    /// The draw tick (`FieldDraw::frame`) of its last build if that build eased. The draw
    /// hook eases a mesh only on the tick it was built; later frames show it settled, so a
    /// mesh that stops changing needs no second build.
    pub eased_at: Option<u64>,
    /// Waits in the queue.
    pub queued: bool,
    /// Full-detail corner heights of the last mesh.
    pub heights: Vec<f32>,
    /// With a [`FluidSurfaceHold`], the last mesh's [`look_key`]; empty without one.
    pub key: Vec<u64>,
    /// On a round world, where the mesh is placed: metres from the field's origin (the
    /// planet's centre) of its corner at height 0.
    pub at: [f32; 3],
    /// On a round world, the chunk's patches' shape on the sphere (one a face it covers),
    /// made on its first build: about 39 KB a chunk of 32 x 32 cells.
    pub bends: Vec<Bend>,
}

/// Drawing state of one field.
#[derive(Default)]
pub(crate) struct FieldDraw {
    pub look: Option<FluidSurface>,
    /// The [`FluidSurfaceEdge`] drawn, if the field fades at its edge.
    pub edge: Option<FluidSurfaceEdge>,
    pub shader: Option<ShaderMaterial>,
    pub chunks: Vec<Piece>,
    pub queue: std::collections::VecDeque<usize>,
    pub tiles: BTreeMap<(u32, u32), Piece>,
    /// Counts the field's draw ticks (`surface_tick` calls).
    pub frame: u64,
    /// Coarse chunk meshes and tile meshes built last tick, and vertices in them.
    pub built: usize,
    pub vertices: usize,
}

/// Mesh name of coarse chunk `c` of field `id` at `level`.
pub(crate) fn chunk_name(id: u64, c: usize, level: usize) -> String {
    format!("fluid/{id}/c{c}/{level}")
}

/// Mesh name of tile `key` of field `id`.
pub(crate) fn tile_name(id: u64, key: (u32, u32)) -> String {
    format!("fluid/{id}/t{}_{}", key.0, key.1)
}

/// The surface shader's material for a look: roughness, waves (`round`: the shader for
/// meshes bent onto a sphere), and the light of its brightest type (`Types::glow`).
pub(crate) fn shader_of(
    s: &FluidSurface,
    round: bool,
    edge: Option<FluidSurfaceEdge>,
    glow: f32,
) -> ShaderMaterial {
    let shader = match (round, edge.is_some()) {
        (false, false) => SHADER,
        (true, false) => SHADER_ROUND,
        (false, true) => SHADER_EDGE,
        (true, true) => SHADER_ROUND_EDGE,
    };
    let mut params = vec![s.roughness.clamp(0.0, 1.0), s.waves.clamp(0.0, 1.0)];
    if let Some(e) = edge {
        let tint = if e.depth_tint { 1.0 } else { 0.0 };
        params.extend([e.fade_m.max(0.0), tint, s.fade_m.max(0.001)]);
    }
    if glow > 0.0 {
        params.resize(5, 0.0);
        params.push(glow);
    }
    ShaderMaterial {
        shader: shader.to_string(),
        params,
        textures: Vec::new(),
    }
}

/// The patch of coarse chunk `c`.
pub(crate) fn chunk_patch(g: &Grid, c: usize) -> Patch<'_> {
    let ncx = g.chunks_x();
    let (x0, z0) = ((c % ncx) * CHUNK, (c / ncx) * CHUNK);
    Patch {
        g,
        x0,
        z0,
        w: CHUNK.min(g.nx - x0),
        d: CHUNK.min(g.nz - z0),
        lim: [0, g.nx, 0, g.nz],
    }
}

/// The patches of coarse chunk `c` on a round world, one per face it covers (a face of `n`
/// cells that is not a whole number of chunks splits a chunk), each limited to its face, with
/// where it lies on the sphere.
pub(crate) fn round_patches(
    g: &Grid,
    c: usize,
    sphere: engine_core::round::Sphere,
) -> Vec<(Patch<'_>, OnSphere)> {
    let whole = chunk_patch(g, c);
    let n = g.nz.max(1);
    let mut out = Vec::with_capacity(2);
    let mut x = whole.x0;
    let end = whole.x0 + whole.w;
    while x < end {
        let face = x / n;
        let stop = ((face + 1) * n).min(end);
        out.push((
            Patch {
                g,
                x0: x,
                z0: whole.z0,
                w: stop - x,
                d: whole.d,
                lim: [face * n, (face + 1) * n, 0, g.nz],
            },
            OnSphere {
                sphere,
                face,
                i0: (x - face * n) as i64,
                j0: whole.z0 as i64,
                n: n as i64,
            },
        ));
        x = stop;
    }
    out
}

/// Skirt in metres along a face edge of a fine tile on a round world: tiles on two faces do
/// not share their edge corners, so it hides the step between them.
pub const EDGE_SKIRT_M: f32 = 0.05;

/// What one chunk's build gives: full-detail corner heights, whether it eased, its meshes
/// per level, where it is placed and the bends it made (round worlds; zero and none on flat
/// ones).
pub(crate) type BuiltChunk = (Vec<f32>, bool, Vec<Option<GameMesh>>, [f32; 3], Vec<Bend>);

/// Builds coarse chunk `c` of a round field: each face's patch meshed flat, bent onto the
/// sphere and put in one mesh per level, placed at the first patch's corner. `old`: the
/// chunk's corner heights last time (a patch with no water then holds infinities, so it is
/// not eased). `None` when no cell of it is drawn.
pub(crate) fn round_chunk(
    g: &Grid,
    c: usize,
    sphere: engine_core::round::Sphere,
    look: &Look,
    last: &Piece,
    cell_m: f32,
    hold: Option<f32>,
) -> ChunkBuild {
    let (old, cached) = (last.heights.as_slice(), last.bends.as_slice());
    let parts = round_patches(g, c, sphere);
    let Some(anchor) = parts.first().map(|p| p.1.anchor()) else {
        return ChunkBuild::Dry;
    };
    let built: Vec<Option<Corners>> = parts.iter().map(|(p, _)| corners(p, look)).collect();
    if built.iter().all(Option::is_none) {
        return ChunkBuild::Dry;
    }
    let mut heights = Vec::new();
    let mut spans = Vec::with_capacity(parts.len());
    for ((p, _), cs) in parts.iter().zip(&built) {
        let start = heights.len();
        match cs {
            Some(cs) => heights.extend_from_slice(&cs.height),
            None => heights.resize(start + (p.w + 1) * (p.d + 1), f32::INFINITY),
        }
        spans.push(start..heights.len());
    }
    // A dry patch adds one marker to the key, so a patch turning wet or dry is a change.
    let key_of = || -> Vec<u64> {
        built
            .iter()
            .flat_map(|cs| cs.as_ref().map_or_else(|| vec![u64::MAX], look_key))
            .collect()
    };
    if let Some(m) = hold
        && near(old, &heights, m)
        && key_of() == last.key
    {
        return ChunkBuild::Held;
    }
    let key = if hold.is_some() { key_of() } else { Vec::new() };
    // A chunk's shape on the sphere never changes: made on its first build and kept.
    let made: Vec<Bend> = if cached.len() == parts.len() {
        Vec::new()
    } else {
        parts
            .iter()
            .map(|(p, at)| Bend::new(*at, p.w, p.d, anchor))
            .collect()
    };
    let bends = if made.is_empty() { cached } else { &made[..] };
    let same = old.len() == heights.len();
    // A patch that held no water last time has no heights to ease from.
    let eased_ok: Vec<bool> = spans
        .iter()
        .map(|span| {
            old.get(span.clone())
                .is_some_and(|h| h.iter().all(|v| v.is_finite()))
        })
        .collect();
    let eased = same && old != heights.as_slice();
    let meshes = (0..LEVELS)
        .map(|level| {
            let mut all: Option<GameMesh> = None;
            for (((cs, bend), span), fresh) in built.iter().zip(bends).zip(&spans).zip(&eased_ok) {
                let Some(cs) = cs else {
                    continue;
                };
                let prev = old.get(span.clone()).filter(|_| same && *fresh);
                // No skirt: corners on a face edge are the same bits on both faces, and a
                // see-through wall along the edge would show as a line.
                let Some(m) = mesh(cs, level, cell_m, prev, [0.0; 4], Some(bend)) else {
                    continue;
                };
                match all.as_mut() {
                    Some(a) => append(a, m),
                    None => all = Some(m),
                }
            }
            all
        })
        .collect();
    ChunkBuild::Built((heights, eased, meshes, anchor.map(|v| v as f32), made), key)
}

/// Chunk side in metres beyond which a chunk drops one level: level `l` is drawn from
/// `2^(l+1)` chunk sides away (as terrain chunks are).
pub(crate) fn level_for(dist: f32, side: f32) -> usize {
    let mut l = 0;
    let mut edge = side * 2.0;
    while l + 1 < LEVELS && dist > edge {
        l += 1;
        edge *= 2.0;
    }
    l
}

/// Molten fluid (decision 0985), shared by both surface shaders. `r#"` text must be a literal for
/// `concat!`, hence a macro and not a constant.
macro_rules! molten_wgsl {
    () => {
        r#"
fn molten_hash(c: vec3<f32>) -> f32 {
    let q = fract(c * vec3<f32>(0.1031, 0.1030, 0.0973));
    let r = q + dot(q, q.yzx + 33.33);
    return fract((r.x + r.y) * r.z);
}

// Smooth noise, 0 to 1, one bump a metre.
fn molten_noise(p: vec3<f32>) -> f32 {
    let c = floor(p);
    let f = p - c;
    let u = f * f * (3.0 - 2.0 * f);
    let o = vec2<f32>(0.0, 1.0);
    let a = mix(molten_hash(c + o.xxx), molten_hash(c + o.yxx), u.x);
    let b = mix(molten_hash(c + o.xxy), molten_hash(c + o.yxy), u.x);
    let d = mix(molten_hash(c + o.xyx), molten_hash(c + o.yyx), u.x);
    let e = mix(molten_hash(c + o.xyy), molten_hash(c + o.yyy), u.x);
    return mix(mix(a, d, u.y), mix(b, e, u.y), u.z);
}

// How open the crust is at `p`: 1 in a crack, 0 on a plate. Plates of about a metre, broken
// by finer cracks that fade before they are smaller than a pixel (`foot` metres).
fn molten_crack(p: vec3<f32>, foot: f32) -> f32 {
    let wide = abs(molten_noise(p * 1.7) * 2.0 - 1.0);
    let fine = abs(molten_noise(p * 4.3 + 17.0) * 2.0 - 1.0);
    let k = 0.7 * clamp(0.12 / max(foot, 1e-4) - 1.0, 0.0, 1.0);
    return 1.0 - smoothstep(0.02, 0.36, wide * mix(1.0, 0.4 + fine, k));
}

// Dark crust, cracks as bright as the type's glow. The pattern is carried by the flow for
// `span` seconds at a time, in two copies that take turns, so it never shears apart.
fn molten(s: ptr<function, Surface>, i: SurfaceIn, drift: vec3<f32>, foot: f32) {
    let span = 5.0;
    let share = i.color.a * 2.0 - 1.0;
    let hot = i.color.rgb;
    let a = fract(i.time / span);
    let b = fract(i.time / span + 0.5);
    let slow = vec3<f32>(0.0, i.time * 0.06, 0.0);
    let ca = molten_crack(i.world_pos + slow - drift * (a - 0.5) * span, foot);
    let cb = molten_crack(i.world_pos + slow + 7.3 - drift * (b - 0.5) * span, foot);
    let crack = mix(ca, cb, abs(a * 2.0 - 1.0));
    let light = mix(hot, sqrt(hot), crack * crack * crack);
    (*s).emissive = light * (game.params[1].y * share * share * share * (0.16 + 0.84 * crack));
    // A ragged rim of dark crust, not the outline of the cells.
    let rim = share + 0.7 * (molten_noise(i.world_pos * 5.0) - 0.5);
    (*s).base_color = vec4<f32>(hot * 0.1, max((*s).base_color.a, smoothstep(0.1, 0.45, rim)));
    (*s).roughness = 0.85;
}
"#
    };
}

/// The surface shader: the vertex stage eases heights and turns the slope into a normal;
/// the surface stage adds an irregular ripple set (decision 0871) moving with the flow.
pub const SHADER_SOURCE: &str = concat!(
    r#"// @blend alpha
// @double_sided
// @no_shadows
fn vertex(v: ptr<function, Vertex>) {
    let n = (*v).normal;
    (*v).position.y = (*v).position.y + n.y * (1.0 - clamp((*v).value.x, 0.0, 1.0));
    (*v).normal = vec3<f32>(-n.x, 1.0, -n.z);
}

// One wave of the ripple set: slope of amplitude `a`, wave vector `k`, phase speed `w`. It
// fades out from 16 down to 8 pixels a wave length (`foot`: metres a pixel spans there), so
// far and grazing water does not shimmer or show lines.
fn ripple(p: vec2<f32>, k: vec2<f32>, w: f32, a: f32, t: f32, foot: f32) -> vec2<f32> {
    let px = 6.2832 / max(length(k) * foot, 1e-6);
    let fade = clamp(px * 0.125 - 1.0, 0.0, 1.0);
    return k * (cos(dot(p, k) - w * t) * a * fade);
}

// Five waves whose directions turn by the golden angle and whose lengths step by the golden
// ratio, over a slow drifting warp, so no two crests line up into a grid; speeds follow deep
// water (faster for longer waves). `foot` as in `ripple`.
fn ripples(q: vec2<f32>, flow: vec2<f32>, t: f32, foot: f32) -> vec2<f32> {
    let p0 = q - flow * t * 0.5;
    let p = p0 + vec2<f32>(sin(p0.y * 0.23 + t * 0.13), sin(p0.x * 0.19 - t * 0.11)) * 1.7;
    var d = ripple(p, vec2<f32>(1.62, 0.78), 1.9, 0.62, t, foot);
    d = d + ripple(p, vec2<f32>(-1.94, 2.13), 2.4, 0.42, t, foot);
    d = d + ripple(p, vec2<f32>(-2.83, -3.67), 3.1, 0.28, t, foot);
    d = d + ripple(p, vec2<f32>(6.89, -2.38), 3.8, 0.18, t, foot);
    d = d + ripple(p, vec2<f32>(3.10, 11.56), 4.9, 0.10, t, foot);
    return d;
}

// Metres one pixel spans at `p` on a surface facing `n`, seen from the eye: longer where the
// view grazes the surface.
fn pixel_foot(p: vec3<f32>, n: vec3<f32>, eye: vec3<f32>) -> f32 {
    let to_eye = eye - p;
    let dist = length(to_eye);
    let facing = abs(dot(normalize(n), to_eye / max(dist, 1e-6)));
    return dist * view.viewport.w * 1.2 / max(facing, 0.05);
}
"#,
    molten_wgsl!(),
    r#"
fn surface(s: ptr<function, Surface>, i: SurfaceIn) {
    let flow = i.uv;
    let t = i.time;
    let d = ripples(i.world_pos.xz, flow, t, pixel_foot(i.world_pos, i.normal, i.eye));
    let speed = min(length(flow), 2.0);
    let k = game.params[0].y * (0.08 + 0.12 * speed);
    let n = normalize(i.normal + vec3<f32>(d.x * k, 0.0, d.y * k));
    (*s).normal = select(n, -n, dot(n, i.normal) < 0.0);
    (*s).base_color = i.color;
    if (game.params[1].y > 0.0) {
        (*s).base_color.a = min(i.color.a * 2.0, 1.0);
    }
    (*s).roughness = game.params[0].x;
    (*s).metallic = 0.0;
    if (game.params[1].y > 0.0 && i.color.a > 0.5) {
        molten(s, i, vec3<f32>(flow.x, 0.0, flow.y), pixel_foot(i.world_pos, i.normal, i.eye));
    }
}
"#
);

/// The surface shader of round worlds: the normal is the surface's own (meshes are bent) and
/// its length past `EASE_K` is how far the vertex moved, eased along it; the ripples are laid
/// on the two world axes across the normal's largest one, as a face of the cube map would.
pub const SHADER_ROUND_SOURCE: &str = concat!(
    r#"// @blend alpha
// @double_sided
// @no_shadows
fn vertex(v: ptr<function, Vertex>) {
    let l = length((*v).normal);
    let u = (*v).normal / max(l, 1e-6);
    (*v).position = (*v).position + u * (l - 64.0) * (1.0 - clamp((*v).value.x, 0.0, 1.0));
    (*v).normal = u;
}

// One wave of the ripple set: slope of amplitude `a`, wave vector `k`, phase speed `w`. It
// fades out from 16 down to 8 pixels a wave length (`foot`: metres a pixel spans there), so
// far and grazing water does not shimmer or show lines.
fn ripple(p: vec2<f32>, k: vec2<f32>, w: f32, a: f32, t: f32, foot: f32) -> vec2<f32> {
    let px = 6.2832 / max(length(k) * foot, 1e-6);
    let fade = clamp(px * 0.125 - 1.0, 0.0, 1.0);
    return k * (cos(dot(p, k) - w * t) * a * fade);
}

// Five waves whose directions turn by the golden angle and whose lengths step by the golden
// ratio, over a slow drifting warp, so no two crests line up into a grid; speeds follow deep
// water (faster for longer waves). `foot` as in `ripple`.
fn ripples(q: vec2<f32>, flow: vec2<f32>, t: f32, foot: f32) -> vec2<f32> {
    let p0 = q - flow * t * 0.5;
    let p = p0 + vec2<f32>(sin(p0.y * 0.23 + t * 0.13), sin(p0.x * 0.19 - t * 0.11)) * 1.7;
    var d = ripple(p, vec2<f32>(1.62, 0.78), 1.9, 0.62, t, foot);
    d = d + ripple(p, vec2<f32>(-1.94, 2.13), 2.4, 0.42, t, foot);
    d = d + ripple(p, vec2<f32>(-2.83, -3.67), 3.1, 0.28, t, foot);
    d = d + ripple(p, vec2<f32>(6.89, -2.38), 3.8, 0.18, t, foot);
    d = d + ripple(p, vec2<f32>(3.10, 11.56), 4.9, 0.10, t, foot);
    return d;
}

// Metres one pixel spans at `p` on a surface facing `n`, seen from the eye: longer where the
// view grazes the surface.
fn pixel_foot(p: vec3<f32>, n: vec3<f32>, eye: vec3<f32>) -> f32 {
    let to_eye = eye - p;
    let dist = length(to_eye);
    let facing = abs(dot(normalize(n), to_eye / max(dist, 1e-6)));
    return dist * view.viewport.w * 1.2 / max(facing, 0.05);
}
"#,
    molten_wgsl!(),
    r#"
fn surface(s: ptr<function, Surface>, i: SurfaceIn) {
    let flow = i.uv;
    let t = i.time;
    // Ripples laid on the three world planes and blended by how much each faces the normal,
    // so no line shows where a sphere's normal turns from one axis to the next.
    var w = abs(i.normal);
    w = w * w;
    w = w * w;
    w = w / max(w.x + w.y + w.z, 1e-6);
    let p = i.world_pos;
    let foot = pixel_foot(p, i.normal, i.eye);
    let dx = ripples(p.zy, flow, t, foot) * w.x;
    let dy = ripples(p.xz, flow, t, foot) * w.y;
    let dz = ripples(p.xy, flow, t, foot) * w.z;
    let tilt = vec3<f32>(dy.x + dz.x, dx.y + dz.y, dx.x + dy.y);
    let speed = min(length(flow), 2.0);
    let k = game.params[0].y * (0.08 + 0.12 * speed);
    let n = normalize(i.normal + tilt * k);
    (*s).normal = select(n, -n, dot(n, i.normal) < 0.0);
    (*s).base_color = i.color;
    if (game.params[1].y > 0.0) {
        (*s).base_color.a = min(i.color.a * 2.0, 1.0);
    }
    (*s).roughness = game.params[0].x;
    (*s).metallic = 0.0;
    if (game.params[1].y > 0.0 && i.color.a > 0.5) {
        molten(s, i, vec3<f32>(0.0), foot);
    }
}
"#
);
