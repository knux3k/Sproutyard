//! Pure building blocks of a grid map in 3D (decision 0436): checking a map, finding the
//! copies a chunk draws and merging its solid cells into as few boxes as a greedy cover finds.
//!
//! Ownership: every function borrows the `GridMap` (its rows stay in the component) and
//! returns new `Vec`s that the caller owns; nothing here keeps state between calls. Copies are
//! affine matrices in the 12-float layout of `BulkDraw::transforms`.

use crate::build::cell_byte;
use crate::grid::{GridKind, GridMap};
use engine_core::vmath::qrot;

/// Columns and rows per chunk edge. A chunk is every layer of a 16 x 16 column block: the
/// unit of change tracking, collider rebuilding and drawing. 16 x 16 x 16 cells is at most
/// 4,096 boxes, which fits the 16 bits of a box number in a body key.
pub const CHUNK: usize = 16;
/// Largest map edge in cells (a chunk index then fits 12 bits; 1,048,576 cells a layer).
pub const MAX_EDGE: usize = 1024;
/// Most layers in one map.
pub const MAX_LAYERS: usize = 16;
/// Most palette entries (one byte per cell in a lookup table, one value kept for "empty").
pub const MAX_KINDS: usize = 254;

/// The size of a checked map in cells.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Size {
    /// Columns (local +X).
    pub width: usize,
    /// Rows (local +Z).
    pub depth: usize,
    /// Layers (local +Y).
    pub layers: usize,
}

impl Size {
    /// Chunks across (X) and along (Z).
    pub fn chunks(self) -> (usize, usize) {
        (self.width.div_ceil(CHUNK), self.depth.div_ceil(CHUNK))
    }
}

/// Palette index per ASCII code (`NONE` = empty cell): one array index per cell instead of
/// a search, and no heap.
#[derive(Debug, Clone, Copy)]
pub struct Lookup([u8; 128]);

const NONE: u8 = u8::MAX;

impl Lookup {
    pub fn new(palette: &[GridKind]) -> Self {
        let mut t = [NONE; 128];
        for (i, k) in palette.iter().enumerate() {
            if let [b] = k.symbol.as_bytes()
                && (*b as usize) < 128
                && i < MAX_KINDS
            {
                t[*b as usize] = i as u8;
            }
        }
        Lookup(t)
    }

    /// The palette index of a cell byte, if it is listed.
    pub fn index(&self, b: u8) -> Option<usize> {
        match self.0.get(b as usize) {
            Some(&i) if i != NONE => Some(i as usize),
            _ => None,
        }
    }
}

/// Checks a map's shape and returns its size. Every message names the field it is about.
pub fn check(map: &GridMap) -> Result<Size, String> {
    let c = map.cell_size;
    if ![c.x, c.y, c.z].iter().all(|v| v.is_finite() && *v > 0.0) {
        return Err("`cell_size` must be above 0 on x, y and z".into());
    }
    if map.palette.len() > MAX_KINDS {
        return Err(format!("`palette` holds at most {MAX_KINDS} entries"));
    }
    for (i, k) in map.palette.iter().enumerate() {
        let ok = matches!(k.symbol.as_bytes(), [b] if cell_byte(*b) && *b != b' ');
        if !ok {
            return Err(format!(
                "palette entry {i}: `symbol` must be one printable ASCII character other than space, not {:?}",
                k.symbol
            ));
        }
        if map.palette[..i].iter().any(|o| o.symbol == k.symbol) {
            return Err(format!(
                "palette entry {i}: symbol {:?} is listed twice",
                k.symbol
            ));
        }
        if !k.model.is_empty() && !k.prefab.is_empty() {
            return Err(format!("palette entry {i}: give `model` or `prefab`, not both"));
        }
        if k.turn > 3 {
            return Err(format!(
                "palette entry {i}: `turn` counts quarter turns, 0 to 3, not {}",
                k.turn
            ));
        }
        let finite = [
            k.offset.x, k.offset.y, k.offset.z, k.scale.x, k.scale.y, k.scale.z,
        ]
        .iter()
        .all(|v| v.is_finite());
        if !finite {
            return Err(format!("palette entry {i}: `offset` and `scale` must be finite"));
        }
    }
    if map.layers.is_empty() {
        return Err("`layers` must hold at least one layer".into());
    }
    if map.layers.len() > MAX_LAYERS {
        return Err(format!("`layers` holds at most {MAX_LAYERS} layers"));
    }
    let depth = map.layers[0].rows.len();
    let width = map.layers[0].rows.first().map_or(0, String::len);
    if width > MAX_EDGE || depth > MAX_EDGE {
        return Err(format!(
            "{width} x {depth} cells is over the {MAX_EDGE} x {MAX_EDGE} limit"
        ));
    }
    for (li, layer) in map.layers.iter().enumerate() {
        if layer.rows.len() != depth {
            return Err(format!(
                "layer {li}: {} rows, layer 0 has {depth} (every layer is the same size)",
                layer.rows.len()
            ));
        }
        for (ri, row) in layer.rows.iter().enumerate() {
            if let Some(at) = row.bytes().position(|b| !cell_byte(b)) {
                return Err(format!(
                    "layer {li} row {ri}: column {at} is not printable ASCII (one character per cell)"
                ));
            }
            if row.len() != width {
                return Err(format!(
                    "layer {li} row {ri}: {} characters, row 0 of layer 0 has {width} (every row is as wide)",
                    row.len()
                ));
            }
        }
    }
    Ok(Size {
        width,
        depth,
        layers: map.layers.len(),
    })
}

/// The byte of cell (column `x`, layer `l`, row `z`) of a checked map, or `None` outside it.
fn byte(map: &GridMap, x: usize, l: usize, z: usize) -> Option<u8> {
    map.layers.get(l)?.rows.get(z)?.as_bytes().get(x).copied()
}

/// FNV-1a over the cells of chunk (`cx`, `cz`) on every layer, widened by `ring` cells on
/// each side (clamped to the map): with a ring of 1 it also changes when a neighbour of the
/// chunk's border changes, which the hiding of boxed-in blocks depends on.
pub fn chunk_hash(map: &GridMap, size: Size, cx: usize, cz: usize, ring: usize) -> u64 {
    let x0 = (cx * CHUNK).saturating_sub(ring);
    let x1 = ((cx + 1) * CHUNK + ring).min(size.width);
    let z0 = (cz * CHUNK).saturating_sub(ring);
    let z1 = ((cz + 1) * CHUNK + ring).min(size.depth);
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for layer in &map.layers {
        for row in layer.rows.get(z0..z1).unwrap_or_default() {
            for b in row.as_bytes().get(x0..x1).unwrap_or_default() {
                h ^= *b as u64;
                h = h.wrapping_mul(0x0000_0100_0000_01b3);
            }
        }
    }
    h
}

/// A box of solid cells: first column, layer and row, and its size in cells.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Box3 {
    pub x: u32,
    pub l: u32,
    pub z: u32,
    pub w: u32,
    pub h: u32,
    pub d: u32,
}

/// The solid cells of chunk (`cx`, `cz`) merged into boxes, greedily: from each free solid
/// cell in (layer, row, column) order the box grows along +X as far as it can, then along +Z
/// while whole runs fit, then up while whole rectangles fit. Deterministic, and a box never
/// leaves its chunk, so an edit rebuilds the boxes of one chunk only.
pub fn chunk_boxes(map: &GridMap, look: &Lookup, size: Size, cx: usize, cz: usize) -> Vec<Box3> {
    let x0 = cx * CHUNK;
    let z0 = cz * CHUNK;
    let w = CHUNK.min(size.width.saturating_sub(x0));
    let d = CHUNK.min(size.depth.saturating_sub(z0));
    let n = size.layers;
    // Solid and not yet in a box, per cell of the chunk: (layer * d + row) * w + column.
    let mut free = vec![false; w * d * n];
    for l in 0..n {
        for z in 0..d {
            for x in 0..w {
                let solid = byte(map, x0 + x, l, z0 + z)
                    .and_then(|b| look.index(b))
                    .and_then(|i| map.palette.get(i))
                    .is_some_and(|k| k.solid);
                free[(l * d + z) * w + x] = solid;
            }
        }
    }
    let at = |x: usize, l: usize, z: usize| (l * d + z) * w + x;
    let mut out = Vec::new();
    for l in 0..n {
        for z in 0..d {
            for x in 0..w {
                if !free[at(x, l, z)] {
                    continue;
                }
                let mut bw = 1;
                while x + bw < w && free[at(x + bw, l, z)] {
                    bw += 1;
                }
                let mut bd = 1;
                while z + bd < d && (x..x + bw).all(|i| free[at(i, l, z + bd)]) {
                    bd += 1;
                }
                let mut bh = 1;
                while l + bh < n && (z..z + bd).all(|k| (x..x + bw).all(|i| free[at(i, l + bh, k)])) {
                    bh += 1;
                }
                for ll in l..l + bh {
                    for k in z..z + bd {
                        for i in x..x + bw {
                            free[at(i, ll, k)] = false;
                        }
                    }
                }
                out.push(Box3 {
                    x: (x0 + x) as u32,
                    l: l as u32,
                    z: (z0 + z) as u32,
                    w: bw as u32,
                    h: bh as u32,
                    d: bd as u32,
                });
            }
        }
    }
    out
}

/// An affine transform in the layout of `BulkDraw::transforms`: the three axis columns, then
/// the translation.
pub type Affine = [f32; 12];

/// The identity transform.
pub const IDENTITY: Affine = [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0];

/// `a * b`: `b` applied first.
pub fn mul(a: &Affine, b: &Affine) -> Affine {
    let col = |v: [f32; 3]| {
        [
            a[0] * v[0] + a[3] * v[1] + a[6] * v[2],
            a[1] * v[0] + a[4] * v[1] + a[7] * v[2],
            a[2] * v[0] + a[5] * v[1] + a[8] * v[2],
        ]
    };
    let x = col([b[0], b[1], b[2]]);
    let y = col([b[3], b[4], b[5]]);
    let z = col([b[6], b[7], b[8]]);
    let t = col([b[9], b[10], b[11]]);
    [
        x[0],
        x[1],
        x[2],
        y[0],
        y[1],
        y[2],
        z[0],
        z[1],
        z[2],
        t[0] + a[9],
        t[1] + a[10],
        t[2] + a[11],
    ]
}

/// Translation, rotation (quaternion x, y, z, w) and scale as one transform.
pub fn affine(t: [f32; 3], r: [f32; 4], s: [f32; 3]) -> Affine {
    let x = qrot(r, [s[0], 0.0, 0.0]);
    let y = qrot(r, [0.0, s[1], 0.0]);
    let z = qrot(r, [0.0, 0.0, s[2]]);
    [
        x[0], x[1], x[2], y[0], y[1], y[2], z[0], z[1], z[2], t[0], t[1], t[2],
    ]
}

/// A quarter turn count about +Y as a transform (counter-clockwise seen from above). Exact:
/// no sine or cosine, so turned copies line up with the grid to the bit.
pub fn turn(quarters: u32) -> Affine {
    let (c, s) = match quarters % 4 {
        0 => (1.0, 0.0),
        1 => (0.0, 1.0),
        2 => (-1.0, 0.0),
        _ => (0.0, -1.0),
    };
    // A turn about +Y by angle a sends +X to (cos a, 0, -sin a) and +Z to (sin a, 0, cos a).
    [c, 0.0, -s, 0.0, 1.0, 0.0, s, 0.0, c, 0.0, 0.0, 0.0]
}

/// Where a palette entry's model sits in its cell: the cell's centre, the quarter turn, then
/// the entry's offset and scale (offset in the turned frame).
pub fn kind_local(k: &GridKind) -> Affine {
    let base = turn(k.turn);
    let rest = affine(
        [k.offset.x, k.offset.y, k.offset.z],
        [0.0, 0.0, 0.0, 1.0],
        [k.scale.x, k.scale.y, k.scale.z],
    );
    mul(&base, &rest)
}

/// The copies of chunk (`cx`, `cz`): for every cell with a palette entry, its palette index
/// and its transform `at * cell centre * kinds[index]`. A cell of a `block` entry whose six
/// neighbours are all inside the map and `block` cells is left out: nothing of it can show.
pub fn chunk_copies(
    map: &GridMap,
    look: &Lookup,
    size: Size,
    at: &Affine,
    kinds: &[Affine],
    cx: usize,
    cz: usize,
) -> Vec<(u16, Affine)> {
    let c = map.cell_size;
    let block = |x: usize, l: usize, z: usize| {
        byte(map, x, l, z)
            .and_then(|b| look.index(b))
            .and_then(|i| map.palette.get(i))
            .is_some_and(|k| k.block)
    };
    let mut out = Vec::new();
    let x1 = ((cx + 1) * CHUNK).min(size.width);
    let z1 = ((cz + 1) * CHUNK).min(size.depth);
    for l in 0..size.layers {
        for z in cz * CHUNK..z1 {
            for x in cx * CHUNK..x1 {
                let Some(i) = byte(map, x, l, z).and_then(|b| look.index(b)) else {
                    continue;
                };
                let (Some(k), Some(local)) = (map.palette.get(i), kinds.get(i)) else {
                    continue;
                };
                if k.block
                    && x > 0
                    && l > 0
                    && z > 0
                    && block(x - 1, l, z)
                    && block(x + 1, l, z)
                    && block(x, l - 1, z)
                    && block(x, l + 1, z)
                    && block(x, l, z - 1)
                    && block(x, l, z + 1)
                {
                    continue;
                }
                let centre = [
                    (x as f32 + 0.5) * c.x,
                    (l as f32 + 0.5) * c.y,
                    (z as f32 + 0.5) * c.z,
                ];
                let mut cell = IDENTITY;
                cell[9..12].copy_from_slice(&centre);
                out.push((i as u16, mul(at, &mul(&cell, local))));
            }
        }
    }
    out
}

/// The local centre of a box and its half size, in map units.
pub fn box_local(b: &Box3, cell: [f32; 3]) -> ([f32; 3], [f32; 3]) {
    let centre = [
        (b.x as f32 + b.w as f32 * 0.5) * cell[0],
        (b.l as f32 + b.h as f32 * 0.5) * cell[1],
        (b.z as f32 + b.d as f32 * 0.5) * cell[2],
    ];
    let half = [
        b.w as f32 * cell[0] * 0.5,
        b.h as f32 * cell[1] * 0.5,
        b.d as f32 * cell[2] * 0.5,
    ];
    (centre, half)
}
