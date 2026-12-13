//! Pure building blocks of a tile map (decision 0440): checking a map, looking up palette
//! symbols, and turning one chunk of cells into sprite quads and merged collision boxes.
//!
//! Ownership: every function borrows the `TileMap` (its rows stay in the component) and
//! returns new `Vec`s that the caller owns; nothing here keeps state between calls.

use crate::{TileKind, TileMap};
use engine_core::spatial::QuadVertex;
use engine_core::vmath::qrot;

/// Cells per chunk edge. A chunk is the unit of drawing, culling, collider rebuilding and
/// change tracking: 32 x 32 cells is 1,024 quads (36 KB of vertices) and at most 512 boxes.
pub const CHUNK: usize = 32;
/// Largest map edge in cells (16.7 million cells at most, a 16 MB text).
pub const MAX_EDGE: usize = 4096;
/// Most layers in one map.
pub const MAX_LAYERS: usize = 16;

/// The size of a checked map in cells.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Size {
    pub width: usize,
    pub height: usize,
}

impl Size {
    /// Chunks across and down.
    pub fn chunks(self) -> (usize, usize) {
        (self.width.div_ceil(CHUNK), self.height.div_ceil(CHUNK))
    }
}

/// Palette index per ASCII code (`NONE` = empty cell). A fixed table: one array index per
/// cell instead of a search, and no heap.
#[derive(Debug, Clone, Copy)]
pub struct Lookup([u8; 128]);

const NONE: u8 = u8::MAX;

impl Lookup {
    pub fn new(palette: &[TileKind]) -> Self {
        let mut t = [NONE; 128];
        for (i, k) in palette.iter().enumerate() {
            if let [b] = k.symbol.as_bytes()
                && (*b as usize) < 128
                && i < NONE as usize
            {
                t[*b as usize] = i as u8;
            }
        }
        Lookup(t)
    }

    /// The palette entry of a cell byte, if it is listed.
    pub fn kind<'a>(&self, palette: &'a [TileKind], b: u8) -> Option<&'a TileKind> {
        let i = *self.0.get(b as usize)?;
        if i == NONE { None } else { palette.get(i as usize) }
    }
}

/// True for a byte a row may hold: printable ASCII and space.
pub fn cell_byte(b: u8) -> bool {
    (0x20..=0x7e).contains(&b)
}

/// Checks a map's shape and returns its size. Every message names the field it is about.
pub fn check(map: &TileMap) -> Result<Size, String> {
    if map.tile_size.width == 0 || map.tile_size.height == 0 {
        return Err("`tile_size` must be at least 1 x 1 pixels".into());
    }
    let (cw, ch) = (map.cell_size.x, map.cell_size.y);
    if !(cw.is_finite() && ch.is_finite() && cw > 0.0 && ch > 0.0) {
        return Err("`cell_size` must be above 0 on x and y".into());
    }
    if !(map.depth.is_finite() && map.depth >= 0.0) {
        return Err("`depth` must be 0 or more".into());
    }
    if map.palette.len() > 254 {
        return Err("`palette` holds at most 254 entries".into());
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
    }
    if map.layers.len() > MAX_LAYERS {
        return Err(format!("`layers` holds at most {MAX_LAYERS} layers"));
    }
    let mut size: Option<Size> = None;
    for (li, layer) in map.layers.iter().enumerate() {
        let height = layer.rows.len();
        let width = layer.rows.first().map_or(0, String::len);
        if width > MAX_EDGE || height > MAX_EDGE {
            return Err(format!(
                "layer {li}: {width} x {height} cells is over the {MAX_EDGE} x {MAX_EDGE} limit"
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
                    "layer {li} row {ri}: {} characters, row 0 has {width} (every row is as wide)",
                    row.len()
                ));
            }
        }
        let this = Size { width, height };
        match size {
            None => size = Some(this),
            Some(s) if s != this => {
                return Err(format!(
                    "layer {li} is {width} x {height} cells, layer 0 is {} x {} (every layer is the same size)",
                    s.width, s.height
                ));
            }
            Some(_) => {}
        }
    }
    Ok(size.unwrap_or_default())
}

/// The cells of chunk `(cx, cy)` of one layer, row by row, as `(column, row, byte)`.
pub(crate) fn cells<'a>(
    rows: &'a [String],
    size: Size,
    cx: usize,
    cy: usize,
) -> impl Iterator<Item = (usize, usize, u8)> + 'a {
    let (x0, y0) = (cx * CHUNK, cy * CHUNK);
    let (x1, y1) = ((x0 + CHUNK).min(size.width), (y0 + CHUNK).min(size.height));
    rows.get(y0..y1)
        .into_iter()
        .flatten()
        .enumerate()
        .flat_map(move |(dy, row)| {
            row.as_bytes()
                .get(x0..x1)
                .into_iter()
                .flatten()
                .enumerate()
                .map(move |(dx, b)| (x0 + dx, y0 + dy, *b))
        })
}

/// FNV-1a over a chunk's cells: tells whether a chunk changed since it was built without
/// keeping a copy of its text.
pub fn chunk_hash(rows: &[String], size: Size, cx: usize, cy: usize) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for (_, _, b) in cells(rows, size, cx, cy) {
        h ^= b as u64;
        h = h.wrapping_mul(0x0000_0100_0000_01b3);
    }
    h
}

/// [`chunk_hash`] over the chunk and the ring of cells round it: a chunk whose tiles depend
/// on their neighbours (edge rules, decision 0446) changes when a cell next to it does.
pub fn chunk_hash_ring(rows: &[String], size: Size, cx: usize, cy: usize) -> u64 {
    let (x0, y0) = (cx * CHUNK, cy * CHUNK);
    let (x1, y1) = ((x0 + CHUNK).min(size.width), (y0 + CHUNK).min(size.height));
    let (rx0, ry0) = (x0.saturating_sub(1), y0.saturating_sub(1));
    let (rx1, ry1) = ((x1 + 1).min(size.width), (y1 + 1).min(size.height));
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for row in rows.get(ry0..ry1).into_iter().flatten() {
        for b in row.as_bytes().get(rx0..rx1).into_iter().flatten() {
            h ^= u64::from(*b);
            h = h.wrapping_mul(0x0000_0100_0000_01b3);
        }
    }
    h
}

/// The outline of a layer's solid cells (not one-way) that falls to chunk `(cx, cy)`, for 2D
/// shadows (decision 0445): every border between a solid cell and a cell that is not solid
/// (or the map's edge), merged into straight runs. A chunk owns the top and left borders of
/// its cells, and the bottom and right borders of the map where it touches them, so no
/// border is listed twice. In map-local cell units: `[x0, y0, x1, y1]`, rows down.
pub fn chunk_edges(
    map: &TileMap,
    rows: &[String],
    look: &Lookup,
    size: Size,
    cx: usize,
    cy: usize,
) -> Vec<[u32; 4]> {
    let solid = |x: usize, y: usize| -> bool {
        rows.get(y)
            .and_then(|r| r.as_bytes().get(x))
            .and_then(|b| look.kind(&map.palette, *b))
            .is_some_and(|k| k.solid && !k.one_way)
    };
    // `x` and `y` may be one past the map; `None` below 0.
    let at = |x: Option<usize>, y: Option<usize>| match (x, y) {
        (Some(x), Some(y)) if x < size.width && y < size.height => solid(x, y),
        _ => false,
    };
    let (x0, y0) = (cx * CHUNK, cy * CHUNK);
    let (x1, y1) = ((x0 + CHUNK).min(size.width), (y0 + CHUNK).min(size.height));
    let last_row = if y1 == size.height { y1 } else { y1 - 1 };
    let last_col = if x1 == size.width { x1 } else { x1 - 1 };
    let mut out = Vec::new();
    // Horizontal borders: line `y` lies between rows `y - 1` and `y`.
    for y in y0..=last_row {
        let mut run: Option<usize> = None;
        for x in x0..=x1 {
            let edge = x < x1 && at(Some(x), y.checked_sub(1)) != at(Some(x), Some(y));
            match (edge, run) {
                (true, None) => run = Some(x),
                (false, Some(s)) => {
                    out.push([s as u32, y as u32, x as u32, y as u32]);
                    run = None;
                }
                _ => {}
            }
        }
    }
    // Vertical borders: line `x` lies between columns `x - 1` and `x`.
    for x in x0..=last_col {
        let mut run: Option<usize> = None;
        for y in y0..=y1 {
            let edge = y < y1 && at(x.checked_sub(1), Some(y)) != at(Some(x), Some(y));
            match (edge, run) {
                (true, None) => run = Some(y),
                (false, Some(s)) => {
                    out.push([x as u32, s as u32, x as u32, y as u32]);
                    run = None;
                }
                _ => {}
            }
        }
    }
    out
}

/// A rectangle of solid cells: first column, first row, columns, rows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rect {
    pub x: usize,
    pub y: usize,
    pub w: usize,
    pub h: usize,
}

/// Solid cells of one chunk merged into rectangles, greedily: the first uncovered solid cell
/// in row order starts a run as wide as it goes, which then grows down while the whole run
/// below is solid and uncovered. Exact cover, no overlap, a fixed order (so physics gets the
/// same boxes in the same order on every machine). Within a chunk only, so an edit changes
/// only its chunk's boxes.
pub fn chunk_rects(
    map: &TileMap,
    rows: &[String],
    look: &Lookup,
    size: Size,
    cx: usize,
    cy: usize,
) -> Vec<Rect> {
    rects_of(map, rows, look, size, cx, cy, false)
}

/// The same for the chunk's one-way cells (solid and one-way, decision 0472): merged among
/// themselves only, so a one-way box never covers a solid cell.
pub fn chunk_one_way_rects(
    map: &TileMap,
    rows: &[String],
    look: &Lookup,
    size: Size,
    cx: usize,
    cy: usize,
) -> Vec<Rect> {
    rects_of(map, rows, look, size, cx, cy, true)
}

fn rects_of(
    map: &TileMap,
    rows: &[String],
    look: &Lookup,
    size: Size,
    cx: usize,
    cy: usize,
    one_way: bool,
) -> Vec<Rect> {
    let (x0, y0) = (cx * CHUNK, cy * CHUNK);
    let (w, h) = (
        (x0 + CHUNK).min(size.width) - x0,
        (y0 + CHUNK).min(size.height) - y0,
    );
    // One bit row per chunk row: solid cells, then cells already in a rectangle.
    let mut solid = [0u32; CHUNK];
    for (x, y, b) in cells(rows, size, cx, cy) {
        if look
            .kind(&map.palette, b)
            .is_some_and(|k| k.solid && k.one_way == one_way)
        {
            solid[y - y0] |= 1 << (x - x0);
        }
    }
    let mut out = Vec::new();
    for y in 0..h {
        while solid[y] != 0 {
            let start = solid[y].trailing_zeros() as usize;
            let run = (solid[y] >> start).trailing_ones() as usize;
            let mask = run_mask(start, run);
            let mut rows_down = 1;
            while y + rows_down < h && solid[y + rows_down] & mask == mask {
                rows_down += 1;
            }
            for r in &mut solid[y..y + rows_down] {
                *r &= !mask;
            }
            out.push(Rect {
                x: x0 + start,
                y: y0 + y,
                w: run.min(w - start),
                h: rows_down,
            });
        }
    }
    out
}

fn run_mask(start: usize, run: usize) -> u32 {
    let bits = if run >= 32 { u32::MAX } else { (1u32 << run) - 1 };
    bits << start
}

/// Where a map sits and how its tiles map to the tileset. Built once per map per refresh.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Placement {
    pub translation: [f32; 3],
    /// Quaternion x, y, z, w.
    pub rotation: [f32; 4],
    pub scale: [f32; 3],
    pub cell: [f32; 2],
    /// Tileset image size in pixels.
    pub image: [u32; 2],
    pub tile: [u32; 2],
    pub color: [f32; 4],
}

impl Placement {
    /// World position of a point in the map's plane (x right, y up; cell row 0 at the top,
    /// so rows go toward -y).
    pub fn world(&self, x: f32, y: f32, z: f32) -> [f32; 3] {
        let s = [x * self.scale[0], y * self.scale[1], z * self.scale[2]];
        let r = qrot(self.rotation, s);
        [
            self.translation[0] + r[0],
            self.translation[1] + r[1],
            self.translation[2] + r[2],
        ]
    }

    /// The local centre of cell `(x, y)` (column, row).
    pub fn cell_centre(&self, x: f32, y: f32) -> [f32; 2] {
        [(x + 0.5) * self.cell[0], -(y + 0.5) * self.cell[1]]
    }

    /// Texture coordinates (u0, v0, u1, v1) of tile `index`, half a texel in from each edge
    /// as sprite regions are, so neighbours never bleed in. `None` past the last tile.
    fn uv(&self, index: u32) -> Option<[f32; 4]> {
        let columns = self.image[0] / self.tile[0];
        let rows = self.image[1] / self.tile[1];
        if columns == 0 || rows == 0 || index >= columns.saturating_mul(rows) {
            return None;
        }
        let (px, py) = ((index % columns) * self.tile[0], (index / columns) * self.tile[1]);
        let (w, h) = (self.image[0] as f32, self.image[1] as f32);
        Some([
            (px as f32 + 0.5) / w,
            (py as f32 + 0.5) / h,
            ((px + self.tile[0]) as f32 - 0.5) / w,
            ((py + self.tile[1]) as f32 - 0.5) / h,
        ])
    }
}

/// Quads of the listed cells of one chunk of one layer, and the box round them (world
/// space). Cells whose tile index is past the tileset's last tile are skipped and counted.
#[allow(clippy::too_many_arguments)]
pub fn chunk_quads(
    map: &TileMap,
    rows: &[String],
    look: &Lookup,
    size: Size,
    at: &Placement,
    (rules, tick): (&crate::rules::RuleSet, u64),
    cx: usize,
    cy: usize,
) -> (Vec<QuadVertex>, [[f32; 3]; 2], usize) {
    let mut v = Vec::new();
    let mut missing = 0;
    let (mut lo, mut hi) = ([f32::MAX; 3], [f32::MIN; 3]);
    let (cw, ch) = (at.cell[0], at.cell[1]);
    for (x, y, b) in cells(rows, size, cx, cy) {
        let Some(kind) = look.kind(&map.palette, b) else {
            continue;
        };
        let tile = rules.tile(kind.tile, b, (x, y), rows, size, tick);
        let Some([mut u0, mut v0, mut u1, mut v1]) = at.uv(tile) else {
            missing += 1;
            continue;
        };
        if kind.flip_x {
            std::mem::swap(&mut u0, &mut u1);
        }
        if kind.flip_y {
            std::mem::swap(&mut v0, &mut v1);
        }
        let (x0, y1) = (x as f32 * cw, -(y as f32) * ch);
        let (x1, y0) = (x0 + cw, y1 - ch);
        for (px, py, u, vv) in [
            (x0, y0, u0, v1),
            (x1, y0, u1, v1),
            (x1, y1, u1, v0),
            (x0, y1, u0, v0),
        ] {
            let p = at.world(px, py, 0.0);
            for i in 0..3 {
                lo[i] = lo[i].min(p[i]);
                hi[i] = hi[i].max(p[i]);
            }
            v.push(QuadVertex {
                position: p,
                uv: [u, vv],
                color: at.color,
            });
        }
    }
    if v.is_empty() {
        (lo, hi) = ([0.0; 3], [0.0; 3]);
    }
    (v, [lo, hi], missing)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{TileLayer, TileSize};
    use engine_core::spatial::{Color, Vec2};

    fn map(rows: &[&str]) -> TileMap {
        TileMap {
            tileset: "builtin:white".into(),
            tile_size: TileSize { width: 1, height: 1 },
            cell_size: Vec2 { x: 1.0, y: 1.0 },
            depth: 0.0,
            color: Color::default(),
            palette: vec![
                TileKind {
                    symbol: "#".into(),
                    tile: 0,
                    solid: true,
                    one_way: false,
                    flip_x: false,
                    flip_y: false,
                },
                TileKind {
                    symbol: "=".into(),
                    tile: 0,
                    solid: true,
                    one_way: true,
                    flip_x: false,
                    flip_y: false,
                },
            ],
            layers: vec![TileLayer {
                rows: rows.iter().map(|r| r.to_string()).collect(),
                layer: 0,
            }],
        }
    }

    fn rects(rows: &[&str]) -> Vec<Rect> {
        let m = map(rows);
        let size = check(&m).unwrap();
        let look = Lookup::new(&m.palette);
        let (nx, ny) = size.chunks();
        let mut out = Vec::new();
        for cy in 0..ny {
            for cx in 0..nx {
                out.extend(chunk_rects(&m, &m.layers[0].rows, &look, size, cx, cy));
            }
        }
        out
    }

    fn edges(rows: &[&str]) -> Vec<[u32; 4]> {
        let m = map(rows);
        let size = check(&m).unwrap();
        let look = Lookup::new(&m.palette);
        let (nx, ny) = size.chunks();
        let mut out = Vec::new();
        for cy in 0..ny {
            for cx in 0..nx {
                out.extend(chunk_edges(&m, &m.layers[0].rows, &look, size, cx, cy));
            }
        }
        out
    }

    #[test]
    fn edges_outline_solid_cells_once() {
        // One 2 x 2 block: four merged sides.
        let got = edges(&["....", ".##.", ".##.", "...."]);
        assert_eq!(got.len(), 4, "{got:?}");
        assert!(got.contains(&[1, 1, 3, 1]) && got.contains(&[1, 3, 3, 3]));
        assert!(got.contains(&[1, 1, 1, 3]) && got.contains(&[3, 1, 3, 3]));
        // One-way cells cast no shadow; a block on the map's edge is closed by its border.
        assert!(edges(&["==", ".."]).is_empty());
        assert_eq!(edges(&["#"]).len(), 4);
    }

    #[test]
    fn edges_across_chunk_borders_are_not_doubled() {
        // A wall row 40 cells long crosses the border of the first two chunks.
        let row: String = "#".repeat(40);
        let dots: String = ".".repeat(40);
        let got = edges(&[&dots, &row, &dots]);
        // Top and bottom, each cut at the chunk border, and the two ends.
        let total: u32 = got.iter().filter(|e| e[1] == e[3]).map(|e| e[2] - e[0]).sum();
        assert_eq!(total, 80, "{got:?}");
        assert_eq!(got.iter().filter(|e| e[0] == e[2]).count(), 2, "{got:?}");
    }

    /// Every solid cell is in exactly one rectangle and no rectangle holds an empty cell.
    fn covers_exactly(rows: &[&str], got: &[Rect]) {
        let h = rows.len();
        let w = rows[0].len();
        let mut seen = vec![0u8; w * h];
        for r in got {
            for y in r.y..r.y + r.h {
                for x in r.x..r.x + r.w {
                    assert_eq!(rows[y].as_bytes()[x], b'#', "{r:?} holds a non-solid cell");
                    seen[y * w + x] += 1;
                }
            }
        }
        for y in 0..h {
            for x in 0..w {
                let want = u8::from(rows[y].as_bytes()[x] == b'#');
                assert_eq!(seen[y * w + x], want, "cell {x},{y}");
            }
        }
    }

    #[test]
    fn a_frame_of_walls_is_four_boxes() {
        let rows = ["#####", "#...#", "#...#", "#####"];
        let got = rects(&rows);
        covers_exactly(&rows, &got);
        assert_eq!(got.len(), 4, "{got:?}");
    }

    #[test]
    fn a_full_block_is_one_box_per_chunk_and_one_way_cells_are_left_out() {
        let full: Vec<String> = (0..40).map(|_| "#".repeat(40)).collect();
        let r: Vec<&str> = full.iter().map(String::as_str).collect();
        let got = rects(&r);
        covers_exactly(&r, &got);
        assert_eq!(got.len(), 4, "a 40 x 40 block spans four chunks: {got:?}");
        assert!(rects(&["==", "=="]).is_empty());
    }

    #[test]
    fn a_checkerboard_merges_nothing_and_still_covers_exactly() {
        let rows: Vec<String> = (0..33)
            .map(|y| {
                (0..33)
                    .map(|x| if (x + y) % 2 == 0 { '#' } else { '.' })
                    .collect()
            })
            .collect();
        let r: Vec<&str> = rows.iter().map(String::as_str).collect();
        let got = rects(&r);
        covers_exactly(&r, &got);
        assert_eq!(got.len(), 545);
    }

    #[test]
    fn checks_name_the_field() {
        let mut m = map(&["##", "#"]);
        assert!(check(&m).unwrap_err().contains("row 1"));
        m.layers[0].rows = vec!["#é".into()];
        assert!(check(&m).unwrap_err().contains("ASCII"));
        m.layers[0].rows = vec!["##".into()];
        m.palette[1].symbol = "#".into();
        assert!(check(&m).unwrap_err().contains("twice"));
        m.palette[1].symbol = "ab".into();
        assert!(check(&m).unwrap_err().contains("palette entry 1"));
    }

    #[test]
    fn quads_follow_the_tileset_grid_and_flips() {
        let mut m = map(&["#."]);
        m.palette[0].flip_x = true;
        m.palette[0].tile = 3;
        let size = check(&m).unwrap();
        let look = Lookup::new(&m.palette);
        let at = Placement {
            translation: [10.0, 0.0, 0.0],
            rotation: [0.0, 0.0, 0.0, 1.0],
            scale: [1.0; 3],
            cell: [2.0, 1.0],
            image: [64, 32],
            tile: [16, 16],
            color: [1.0; 4],
        };
        let (v, bounds, missing) = chunk_quads(
            &m,
            &m.layers[0].rows,
            &look,
            size,
            &at,
            (&crate::rules::RuleSet::none(), 0),
            0,
            0,
        );
        assert_eq!((v.len(), missing), (4, 0));
        // Tile 3 is column 3 of row 0; flipped, the left edge samples its right side.
        assert!((v[0].uv[0] - 63.5 / 64.0).abs() < 1e-6, "{:?}", v[0]);
        assert_eq!(v[0].position, [10.0, -1.0, 0.0]);
        assert_eq!(bounds, [[10.0, -1.0, 0.0], [12.0, 0.0, 0.0]]);
        m.palette[0].tile = 8;
        let (v, _, missing) = chunk_quads(
            &m,
            &m.layers[0].rows,
            &look,
            size,
            &at,
            (&crate::rules::RuleSet::none(), 0),
            0,
            0,
        );
        assert_eq!((v.len(), missing), (0, 1));
    }
}
