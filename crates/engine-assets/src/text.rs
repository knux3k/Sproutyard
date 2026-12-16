//! Text from TrueType and OpenType fonts (decision 0520): glyphs baked on demand into one
//! distance-field atlas, kerning, fallback between fonts, wrapping and alignment.
//!
//! Ownership: [`Fonts`] owns everything on the heap: the font bytes (borrowed from the binary
//! for the two embedded fonts), the parsed outlines, the glyph table and the atlas pixels. A
//! layout call borrows `Fonts` mutably (it may bake new glyphs) and returns a plain
//! [`TextLayout`] the caller owns; nothing in it points back into `Fonts`.
//!
//! The atlas is one channel, [`ATLAS_WIDTH`] wide, and grows in height by doubling up to
//! [`ATLAS_MAX_HEIGHT`] (2 MB at most). Glyphs are baked a block of 128 code points at a time,
//! the first time any character of the block is drawn in that font. A character no font in the
//! chain has, or one that no longer fits in a full atlas, is drawn as a box.
//!
//! Text in a script that joins, runs right to left or is written without spaces (feature
//! `scripts`, decision 0682) takes a second path, `text_shape.rs`: it is shaped, its runs put
//! in visual order and broken by the Unicode line rules, and its glyphs are baked one at a time
//! by glyph id. Those glyphs may be dropped again: [`Fonts::frame`] repacks a nearly full atlas
//! with only the glyphs the last frame drew, so a language with thousands of characters stays
//! inside the same 2 MB. Text in the other scripts lays out exactly as before.

use crate::sdf::sdf_from_coverage;
#[cfg(feature = "scripts")]
#[path = "text_shape.rs"]
mod shape;
use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use std::path::Path;

/// Pixels per em glyphs are baked at. Text at any size samples the same bake.
pub const BAKE_PX: f32 = 48.0;
/// Baked pixels of distance on each side of an outline: the field reaches 0 or 1 this far
/// out, which bounds outlines to `SPREAD / BAKE_PX` em.
pub const SPREAD: u32 = 8;
pub const ATLAS_WIDTH: u32 = 1024;
pub const ATLAS_MAX_HEIGHT: u32 = 2048;
const ATLAS_FIRST_HEIGHT: u32 = 256;
/// Fonts one [`Fonts`] loads at most; later names fall back to the rest of their chain.
pub const MAX_FACES: usize = 16;
/// Kerning pairs remembered per font before the memory is cleared.
const KERN_CACHE_LIMIT: usize = 16_384;
/// Code points per baked block.
const BLOCK_SHIFT: u32 = 7;
/// Pixels per em for glyphs of the scripts with thousands of characters (Han, kana, Hangul,
/// Yi), baked one at a time (decision 0682). Smaller than [`BAKE_PX`] so about 1,100 of them fit
/// beside the Latin blocks; the spread is scaled with it, so the field is the same in em and
/// outlines and shadows keep their width.
pub const DENSE_BAKE_PX: f32 = 32.0;
/// Shaped layouts remembered (by text, fonts and parameters) before the memory is cleared.
#[cfg(feature = "scripts")]
const LAYOUT_CACHE_LIMIT: usize = 512;
/// Blocks [`Fonts::ready`] bakes: Basic Latin and Latin-1 (U+0000 to U+00FF), where common
/// signs such as the middle dot, the degree sign and accented letters live (decision 0715).
const READY_BLOCKS: [u32; 2] = [0, 1];
/// Load errors kept for reporting.
const ERROR_LIMIT: usize = 32;

pub const BUILTIN_SANS: &str = "builtin:sans";
pub const BUILTIN_MONO: &str = "builtin:mono";
static SANS: &[u8] = include_bytes!("../fonts/sans.otf");
static MONO: &[u8] = include_bytes!("../fonts/mono.ttf");
/// Copyright and licence of the embedded fonts; packaged games carry it in their licences.
pub const FONT_LICENSE: &str = include_str!("../fonts/LICENSE-fonts.txt");

/// The bytes of a built-in font by its name (`builtin:sans`, `builtin:mono`), so other text
/// code (world panels) can use the same embedded fonts.
pub fn builtin_font(name: &str) -> Option<&'static [u8]> {
    match name.trim() {
        BUILTIN_SANS => Some(SANS),
        BUILTIN_MONO => Some(MONO),
        _ => None,
    }
}

/// Horizontal placement of each line inside the node.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Align {
    #[default]
    Left,
    Center,
    Right,
}

/// How to lay out one text.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TextParams {
    /// Pixels per em.
    pub size: f32,
    /// The node's width: lines align inside it, and wrap at it when `wrap` is set. Zero or
    /// less aligns inside the widest line and never wraps.
    pub width: f32,
    pub wrap: bool,
    pub align: Align,
    /// Multiple of the first font's own line spacing; zero or less means 1.
    pub line_height: f32,
}

/// One glyph quad of a layout, in pixels from the text's top-left corner (y down), and its
/// rectangle in the atlas in texels (`[x0, y0, x1, y1]`, y down). Texels rather than 0..1
/// because the atlas may grow taller after the layout was made.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PlacedGlyph {
    pub rect: [f32; 4],
    pub texels: [f32; 4],
}

/// One line of a layout: characters `start..end` of the text (counted in chars, trailing
/// spaces left out) and the line's width in pixels.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Line {
    pub start: usize,
    pub end: usize,
    pub width: f32,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct TextLayout {
    pub glyphs: Vec<PlacedGlyph>,
    pub lines: Vec<Line>,
    /// Width of the widest line and height of all lines, in pixels: what the text needs.
    pub width: f32,
    pub height: f32,
    /// Distance from the top of a line to its baseline, in pixels.
    pub ascent: f32,
    /// Characters drawn as a box because no font in the chain has them.
    pub missing: u32,
    /// Glyphs left out because the atlas was full this frame (decision 0682); the next
    /// [`Fonts::frame`] makes room for them.
    pub unbaked: u32,
    /// The glyph id of each entry of `glyphs`, in the same order (the box is 0): with
    /// [`Fonts::glyph_name`] it shows the order shaping chose.
    pub ids: Vec<u16>,
}

/// Index of a loaded font in its [`Fonts`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct FaceId(u8);

/// Where a baked glyph sits: `rect` in em relative to the pen on the baseline (x right,
/// y up: `[x0, y_bottom, x1, y_top]`), `texels` in the atlas (`[x, y, w, h]`, y down).
#[derive(Debug, Clone, Copy, PartialEq)]
struct GlyphQuad {
    rect: [f32; 4],
    texels: [u32; 4],
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct Glyph {
    /// Advance in em.
    advance: f32,
    /// Glyph id in its font, for kerning.
    index: u16,
    /// None for glyphs with no ink (space).
    quad: Option<GlyphQuad>,
}

/// Whether `bytes` is a font this module can draw: the same two parsers and the line metrics
/// that loading a face needs, read from the borrowed bytes without keeping them. The asset
/// pool calls it before it admits a font (decision 0556).
pub fn check_font(bytes: &[u8]) -> Result<(), String> {
    let raster = fontdue::Font::from_bytes(bytes, fontdue::FontSettings::default())
        .map_err(|e| format!("cannot read font: {e}"))?;
    raster
        .horizontal_line_metrics(1.0)
        .ok_or("font has no horizontal line metrics")?;
    ttf_parser::Face::parse(bytes, 0).map_err(|e| format!("cannot read font: {e}"))?;
    Ok(())
}

struct Face {
    /// The font file. Borrowed for the embedded fonts, owned for files.
    bytes: Cow<'static, [u8]>,
    raster: fontdue::Font,
    /// Line metrics in em: ascent above the baseline, descent below it (negative), gap.
    ascent: f32,
    descent: f32,
    line_gap: f32,
    units_per_em: f32,
    /// Whether the font has a `kern` table or GPOS `kern` feature at all.
    kerned: bool,
    /// Kerning in em per glyph pair already looked up (zero included), bounded.
    kern: HashMap<(u16, u16), f32>,
    /// A prompt set (decision 0757): its glyphs are pictures baked when it loads, and the font
    /// bytes only give it line metrics.
    picture: bool,
}

impl Face {
    fn new(bytes: Cow<'static, [u8]>) -> Result<Self, String> {
        let raster = fontdue::Font::from_bytes(&*bytes, fontdue::FontSettings::default())
            .map_err(|e| format!("cannot read font: {e}"))?;
        let lm = raster
            .horizontal_line_metrics(1.0)
            .ok_or("font has no horizontal line metrics")?;
        let face = ttf_parser::Face::parse(&bytes, 0).map_err(|e| format!("cannot read font: {e}"))?;
        let units_per_em = f32::from(face.units_per_em().max(1));
        let tables = face.tables();
        let kerned = tables.kern.is_some()
            || tables.gpos.is_some_and(|g| {
                g.features
                    .into_iter()
                    .any(|f| f.tag == ttf_parser::Tag::from_bytes(b"kern"))
            });
        Ok(Self {
            ascent: lm.ascent,
            descent: lm.descent,
            line_gap: lm.line_gap,
            units_per_em,
            kerned,
            kern: HashMap::new(),
            picture: false,
            raster,
            bytes,
        })
    }

    /// Kerning between two glyphs, in em.
    fn kerning(&mut self, left: u16, right: u16) -> f32 {
        if !self.kerned {
            return 0.0;
        }
        if let Some(k) = self.kern.get(&(left, right)) {
            return *k;
        }
        // Parsing the table directory again is a few microseconds and happens once per new
        // pair; keeping a parsed face would tie its lifetime to `bytes`.
        let units = ttf_parser::Face::parse(&self.bytes, 0)
            .ok()
            .and_then(|f| kern_units(&f, ttf_parser::GlyphId(left), ttf_parser::GlyphId(right)))
            .unwrap_or(0);
        let k = f32::from(units) / self.units_per_em;
        if self.kern.len() >= KERN_CACHE_LIMIT {
            self.kern.clear();
        }
        self.kern.insert((left, right), k);
        k
    }
}

/// Pair kerning in font units: the GPOS `kern` feature's pair adjustments (what modern fonts
/// carry), else the old `kern` table.
fn kern_units(face: &ttf_parser::Face, left: ttf_parser::GlyphId, right: ttf_parser::GlyphId) -> Option<i16> {
    use ttf_parser::gpos::{PairAdjustment, PositioningSubtable};
    let tables = face.tables();
    if let Some(gpos) = tables.gpos {
        let kern_tag = ttf_parser::Tag::from_bytes(b"kern");
        // Each lookup adds its first subtable that holds the pair.
        let mut total: Option<i16> = None;
        for feature in gpos.features.into_iter().filter(|f| f.tag == kern_tag) {
            for index in feature.lookup_indices {
                let Some(lookup) = gpos.lookups.get(index) else {
                    continue;
                };
                for sub in lookup.subtables.into_iter::<PositioningSubtable>() {
                    let PositioningSubtable::Pair(pair) = sub else {
                        continue;
                    };
                    // A subtable applies when it holds the pair; otherwise the next one is tried.
                    let found = match pair {
                        PairAdjustment::Format1 { coverage, sets } => {
                            let Some(i) = coverage.get(left) else {
                                continue;
                            };
                            sets.get(i).and_then(|set| set.get(right))
                        }
                        PairAdjustment::Format2 {
                            coverage,
                            classes,
                            matrix,
                        } => {
                            if !coverage.contains(left) {
                                continue;
                            }
                            matrix.get((classes.0.get(left), classes.1.get(right)))
                        }
                    };
                    if let Some((first, _)) = found {
                        total = Some(total.unwrap_or(0).saturating_add(first.x_advance));
                        break;
                    }
                }
            }
        }
        return total;
    }
    tables
        .kern?
        .subtables
        .into_iter()
        .filter(|s| s.horizontal && !s.variable)
        .find_map(|s| s.glyphs_kerning(left, right))
}

/// The atlas image: one byte per texel (distance, 128 on the outline).
#[derive(Debug, Clone)]
pub struct GlyphAtlas {
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<u8>,
    /// Bumped on every change, so a GPU copy knows when to upload again.
    pub version: u64,
    /// Shelf packer: next free spot and the current row's height.
    x: u32,
    y: u32,
    row: u32,
    /// Set once a glyph did not fit even at the largest height.
    pub full: bool,
}

impl GlyphAtlas {
    fn new() -> Self {
        Self {
            width: ATLAS_WIDTH,
            height: ATLAS_FIRST_HEIGHT,
            pixels: vec![0; (ATLAS_WIDTH * ATLAS_FIRST_HEIGHT) as usize],
            version: 1,
            x: 1,
            y: 1,
            row: 0,
            full: false,
        }
    }

    /// Copies a `w` x `h` field in and returns where it went, growing the atlas when needed.
    fn insert(&mut self, field: &[u8], w: u32, h: u32) -> Option<(u32, u32)> {
        if w + 2 > self.width {
            return None;
        }
        if self.x + w + 1 > self.width {
            self.x = 1;
            self.y += self.row + 1;
            self.row = 0;
        }
        while self.y + h + 1 > self.height {
            if self.height >= ATLAS_MAX_HEIGHT {
                self.full = true;
                return None;
            }
            // The width is fixed, so growing only appends rows: placed glyphs keep their texels.
            self.height *= 2;
            self.pixels.resize((self.width * self.height) as usize, 0);
        }
        let (px, py) = (self.x, self.y);
        for row in 0..h {
            let dst = ((py + row) * self.width + px) as usize;
            let src = (row * w) as usize;
            self.pixels[dst..dst + w as usize].copy_from_slice(&field[src..src + w as usize]);
        }
        self.x += w + 1;
        self.row = self.row.max(h);
        self.version += 1;
        Some((px, py))
    }

    /// Copies a glyph's field out of `old` into this atlas (a repack, decision 0682) and
    /// returns its new place; the rectangle in em does not change.
    fn copy_in(&mut self, old: &GlyphAtlas, q: GlyphQuad) -> Option<GlyphQuad> {
        let [x, y, w, h] = q.texels;
        if x + w > old.width || y + h > old.height {
            return None;
        }
        let mut field = Vec::with_capacity((w * h) as usize);
        for row in y..y + h {
            let start = (row * old.width + x) as usize;
            field.extend_from_slice(&old.pixels[start..start + w as usize]);
        }
        let (nx, ny) = self.insert(&field, w, h)?;
        Some(GlyphQuad {
            rect: q.rect,
            texels: [nx, ny, w, h],
        })
    }

    /// Whether the atlas is at its largest height and past half of it, or a glyph already did
    /// not fit: the point where [`Fonts::frame`] repacks. Half, so one frame can still bring
    /// about 600 new glyphs of a dense script without running out.
    fn crowded(&self) -> bool {
        self.full || (self.height >= ATLAS_MAX_HEIGHT && self.y > ATLAS_MAX_HEIGHT / 2)
    }
}

/// A glyph baked by id for shaped text (decision 0682).
#[derive(Debug, Clone, Copy, PartialEq)]
struct Shaped {
    /// None for a glyph with no ink, or one that did not fit (`ink` set).
    quad: Option<GlyphQuad>,
    ink: bool,
    /// The last frame ([`Fonts::frame`]) that drew it.
    used: u64,
}

/// Loaded fonts and their shared glyph atlas.
pub struct Fonts {
    faces: Vec<Face>,
    /// Font name as written in the scene to its face; None when it failed to load.
    names: HashMap<String, Option<FaceId>>,
    glyphs: HashMap<(FaceId, char), Glyph>,
    blocks: HashSet<(FaceId, u32)>,
    pub atlas: GlyphAtlas,
    /// Drawn for characters no font in the chain has.
    tofu: Glyph,
    /// Why fonts failed to load (bounded); the renderer reports them once.
    pub errors: Vec<String>,
    /// Glyphs of shaped text by font and glyph id (decision 0682). Bounded by the atlas: a
    /// repack drops the ones the last frame did not draw.
    shaped: HashMap<(FaceId, u16), Shaped>,
    /// Frames counted by [`Fonts::frame`]; 0 until a renderer calls it.
    frame: u64,
    /// Times the atlas was repacked to make room.
    pub repacks: u32,
    /// Shaped layouts by what they were made from, so a text that stays on screen is shaped
    /// once. Cleared by a repack (texels move) and when it reaches its limit.
    #[cfg(feature = "scripts")]
    cache: HashMap<shape::LayoutKey, TextLayout>,
}

impl Default for Fonts {
    fn default() -> Self {
        Self::new()
    }
}

impl Fonts {
    pub fn new() -> Self {
        let mut atlas = GlyphAtlas::new();
        let tofu = bake_tofu(&mut atlas);
        Self {
            faces: Vec::new(),
            names: HashMap::new(),
            glyphs: HashMap::new(),
            blocks: HashSet::new(),
            atlas,
            tofu,
            errors: Vec::new(),
            shaped: HashMap::new(),
            frame: 0,
            repacks: 0,
            #[cfg(feature = "scripts")]
            cache: HashMap::new(),
        }
    }

    /// Starts a frame (the renderer calls it once before laying out the frame's text). When
    /// the atlas is nearly full and holds shaped glyphs the last frame did not draw, it is
    /// repacked with only the rest (decision 0682): the memory stays inside
    /// [`ATLAS_MAX_HEIGHT`] for any number of characters over time. Layouts made before this
    /// call hold texels that may have moved.
    pub fn frame(&mut self) {
        self.frame += 1;
        if !self.atlas.crowded() {
            return;
        }
        let last = self.frame - 1;
        let stale = |g: &Shaped| g.used < last || (g.ink && g.quad.is_none());
        if self.shaped.values().any(stale) {
            self.repack(last);
        }
    }

    /// A new atlas with the box, every block-baked glyph and the shaped glyphs drawn since
    /// frame `keep_from`, copied from the old one (no glyph is rasterised again). Keys are
    /// sorted so the new places do not depend on hash order.
    fn repack(&mut self, keep_from: u64) {
        let fresh = GlyphAtlas {
            version: self.atlas.version + 1,
            ..GlyphAtlas::new()
        };
        let old = std::mem::replace(&mut self.atlas, fresh);
        self.tofu.quad = self.tofu.quad.and_then(|q| self.atlas.copy_in(&old, q));
        let mut keys: Vec<(FaceId, char)> = self.glyphs.keys().copied().collect();
        keys.sort_unstable();
        for key in keys {
            let Some(g) = self.glyphs.get_mut(&key) else {
                continue;
            };
            if let Some(q) = g.quad {
                match self.atlas.copy_in(&old, q) {
                    Some(moved) => g.quad = Some(moved),
                    None => {
                        // Cannot happen with the same capacity; bake its block again if it does.
                        self.glyphs.remove(&key);
                        self.blocks.remove(&(key.0, (key.1 as u32) >> BLOCK_SHIFT));
                    }
                }
            }
        }
        self.shaped
            .retain(|_, g| g.used >= keep_from && !(g.ink && g.quad.is_none()));
        let mut keys: Vec<(FaceId, u16)> = self.shaped.keys().copied().collect();
        keys.sort_unstable();
        for key in keys {
            if let Some(g) = self.shaped.get_mut(&key)
                && let Some(q) = g.quad
            {
                g.quad = self.atlas.copy_in(&old, q);
            }
        }
        #[cfg(feature = "scripts")]
        self.cache.clear();
        self.repacks += 1;
    }

    /// A glyph of a shaped text by id, baked on first use at [`BAKE_PX`] or, for a `dense`
    /// script, [`DENSE_BAKE_PX`]; marks it drawn in this frame.
    #[cfg(feature = "scripts")]
    fn shaped_glyph(&mut self, face: FaceId, gid: u16, dense: bool) -> Shaped {
        let frame = self.frame;
        if let Some(g) = self.shaped.get_mut(&(face, gid)) {
            g.used = frame;
            return *g;
        }
        let Some(f) = self.faces.get(face.0 as usize) else {
            return Shaped {
                quad: None,
                ink: false,
                used: frame,
            };
        };
        let px = if dense { DENSE_BAKE_PX } else { BAKE_PX };
        // The same spread in em as the block bakes: SPREAD / BAKE_PX.
        let spread = SPREAD as f32 * px / BAKE_PX;
        let pad = spread.ceil() as usize;
        let (m, bitmap) = f.raster.rasterize_indexed(gid, px);
        let g = if m.width == 0 || m.height == 0 {
            Shaped {
                quad: None,
                ink: false,
                used: frame,
            }
        } else {
            let (w, h) = (m.width + 2 * pad, m.height + 2 * pad);
            let mut cov = vec![0u8; w * h];
            for y in 0..m.height {
                let dst = (y + pad) * w + pad;
                cov[dst..dst + m.width].copy_from_slice(&bitmap[y * m.width..(y + 1) * m.width]);
            }
            let field = sdf_from_coverage(&cov, w, h, spread);
            let (x0, y0) = (
                (m.xmin as f32 - pad as f32) / px,
                (m.ymin as f32 - pad as f32) / px,
            );
            let quad = self
                .atlas
                .insert(&field, w as u32, h as u32)
                .map(|(x, y)| GlyphQuad {
                    rect: [x0, y0, x0 + w as f32 / px, y0 + h as f32 / px],
                    texels: [x, y, w as u32, h as u32],
                });
            Shaped {
                quad,
                ink: true,
                used: frame,
            }
        };
        self.shaped.insert((face, gid), g);
        g
    }

    /// The name a font gives glyph `gid` (`uniFE8E`), when it names its glyphs.
    pub fn glyph_name(&self, face: FaceId, gid: u16) -> Option<String> {
        let f = self.faces.get(face.0 as usize)?;
        let parsed = ttf_parser::Face::parse(&f.bytes, 0).ok()?;
        parsed.glyph_name(ttf_parser::GlyphId(gid)).map(str::to_string)
    }

    /// Shaped glyphs held now (decision 0682), for bounds in tests and reports.
    pub fn shaped_glyphs(&self) -> usize {
        self.shaped.len()
    }

    /// The font named `name` (`builtin:sans`, `builtin:mono`, or a file relative to
    /// `base_dir`), loaded on first use. None when it cannot be read; the reason goes to
    /// [`Fonts::errors`] once.
    pub fn face(&mut self, name: &str, base_dir: &Path) -> Option<FaceId> {
        let name = name.trim();
        if let Some(found) = self.names.get(name) {
            return *found;
        }
        let loaded = if self.faces.len() >= MAX_FACES {
            Err(format!("more than {MAX_FACES} fonts"))
        } else if name.ends_with(crate::prompts::SET_SUFFIX) {
            // The id the face will get, so its pictures can be filed under it.
            let id = FaceId(self.faces.len() as u8);
            self.load_prompts(id, name, base_dir)
        } else {
            let bytes = match name {
                BUILTIN_SANS => Ok(Cow::Borrowed(SANS)),
                BUILTIN_MONO => Ok(Cow::Borrowed(MONO)),
                _ => engine_host::files::read(&base_dir.join(name))
                    .map(Cow::Owned)
                    .map_err(|e| format!("cannot read {name}: {e}")),
            };
            bytes.and_then(Face::new)
        };
        let id = match loaded {
            Ok(face) => {
                let id = FaceId(self.faces.len() as u8);
                self.faces.push(face);
                Some(id)
            }
            Err(e) => {
                if self.errors.len() < ERROR_LIMIT {
                    self.errors.push(format!("font {name}: {e}"));
                }
                None
            }
        };
        self.names.insert(name.to_string(), id);
        id
    }

    /// The chain of fonts for a style: each comma-separated name of `font` that loads, then
    /// `default` (the scene's `UiFontDefault`), then `builtin:sans`, without repeats.
    pub fn chain(&mut self, font: &str, default: &str, base_dir: &Path) -> Vec<FaceId> {
        let mut out = Vec::with_capacity(3);
        for name in font.split(',').chain(default.split(',')).chain([BUILTIN_SANS]) {
            if name.trim().is_empty() {
                continue;
            }
            if let Some(id) = self.face(name, base_dir)
                && !out.contains(&id)
            {
                out.push(id);
            }
        }
        out
    }

    fn glyph(&mut self, face: FaceId, c: char) -> Option<Glyph> {
        if let Some(g) = self.glyphs.get(&(face, c)) {
            return Some(*g);
        }
        let block = (c as u32) >> BLOCK_SHIFT;
        if self.blocks.insert((face, block)) {
            self.bake_block(face, block);
            return self.glyphs.get(&(face, c)).copied();
        }
        None
    }

    /// A prompt set as a face: line metrics of the built-in sans, one glyph per picture. The
    /// pictures are baked now, one em tall (0.9 em), sitting a little below the baseline, with
    /// their ratio kept.
    fn load_prompts(&mut self, id: FaceId, name: &str, base_dir: &Path) -> Result<Face, String> {
        let (pictures, problems) = crate::prompts::load(name, base_dir)?;
        for p in problems {
            if self.errors.len() < ERROR_LIMIT {
                self.errors.push(p);
            }
        }
        let mut face = Face::new(Cow::Borrowed(SANS))?;
        face.picture = true;
        const HEIGHT_EM: f32 = 0.9;
        const BELOW_EM: f32 = 0.15;
        const SIDE_EM: f32 = 0.05;
        let spread = SPREAD as f32;
        for p in pictures {
            let h = (HEIGHT_EM * BAKE_PX).round() as u32;
            let w = ((p.width as f32 * h as f32 / p.height as f32).round() as u32).max(1);
            let (cw, ch) = (w + 2 * SPREAD, h + 2 * SPREAD);
            let small = crate::prompts::resample(&p, w, h);
            let mut cov = vec![0u8; (cw * ch) as usize];
            for y in 0..h {
                let dst = ((y + SPREAD) * cw + SPREAD) as usize;
                cov[dst..dst + w as usize].copy_from_slice(&small[(y * w) as usize..((y + 1) * w) as usize]);
            }
            let field = sdf_from_coverage(&cov, cw as usize, ch as usize, spread);
            let Some((x, y)) = self.atlas.insert(&field, cw, ch) else {
                continue;
            };
            let (x0, y0) = (SIDE_EM - spread / BAKE_PX, -BELOW_EM - spread / BAKE_PX);
            self.glyphs.insert(
                (id, p.ch),
                Glyph {
                    advance: w as f32 / BAKE_PX + 2.0 * SIDE_EM,
                    index: 0,
                    quad: Some(GlyphQuad {
                        rect: [x0, y0, x0 + cw as f32 / BAKE_PX, y0 + ch as f32 / BAKE_PX],
                        texels: [x, y, cw, ch],
                    }),
                },
            );
        }
        Ok(face)
    }

    fn bake_block(&mut self, id: FaceId, block: u32) {
        let Some(face) = self.faces.get(id.0 as usize) else {
            return;
        };
        if face.picture {
            return;
        }
        let first = block << BLOCK_SHIFT;
        for code in first..first + (1 << BLOCK_SHIFT) {
            let Some(c) = char::from_u32(code) else {
                continue;
            };
            if c.is_control() {
                continue;
            }
            let index = face.raster.lookup_glyph_index(c);
            if index == 0 {
                continue;
            }
            let (m, bitmap) = face.raster.rasterize_indexed(index, BAKE_PX);
            let advance = m.advance_width / BAKE_PX;
            let quad = if m.width == 0 || m.height == 0 {
                None
            } else {
                let (w, h) = (m.width as u32 + 2 * SPREAD, m.height as u32 + 2 * SPREAD);
                let mut cov = vec![0u8; (w * h) as usize];
                for y in 0..m.height {
                    let dst = (y + SPREAD as usize) * w as usize + SPREAD as usize;
                    cov[dst..dst + m.width].copy_from_slice(&bitmap[y * m.width..(y + 1) * m.width]);
                }
                let field = sdf_from_coverage(&cov, w as usize, h as usize, SPREAD as f32);
                let Some((x, y)) = self.atlas.insert(&field, w, h) else {
                    // Full: leave the glyph out, so the next font or the box draws it.
                    continue;
                };
                let (x0, y0) = (
                    (m.xmin as f32 - SPREAD as f32) / BAKE_PX,
                    (m.ymin as f32 - SPREAD as f32) / BAKE_PX,
                );
                Some(GlyphQuad {
                    rect: [x0, y0, x0 + w as f32 / BAKE_PX, y0 + h as f32 / BAKE_PX],
                    texels: [x, y, w, h],
                })
            };
            self.glyphs.insert((id, c), Glyph { advance, index, quad });
        }
    }

    /// Loads each comma-separated font of `fonts` and bakes its Basic Latin and Latin-1
    /// letters now (decisions 0713, 0715), so the first text drawn in it costs no load.
    /// `builtin:sans`, the end of every chain, is loaded too. Cheap once done.
    pub fn ready(&mut self, fonts: &str, base_dir: &Path) {
        for name in fonts.split(',').filter(|n| !n.trim().is_empty()) {
            let Some(id) = self.face(name, base_dir) else {
                continue;
            };
            for block in READY_BLOCKS {
                if self.blocks.insert((id, block)) {
                    self.bake_block(id, block);
                }
            }
        }
        self.face(BUILTIN_SANS, base_dir);
    }

    /// Fonts loaded and glyph blocks baked so far: each one was a pause of the frame it
    /// happened in.
    pub fn loads(&self) -> u32 {
        (self.faces.len() + self.blocks.len()) as u32
    }

    /// Lays out `text` with the fonts of `chain` (first font sets the line spacing). Text with
    /// a character of a script that joins, runs right to left or has no spaces is shaped
    /// (decision 0682); the rest is laid out a character at a time.
    pub fn layout(&mut self, text: &str, chain: &[FaceId], p: &TextParams) -> TextLayout {
        #[cfg(feature = "scripts")]
        if shape::needs_shaping(text) {
            return self.layout_shaped(text, chain, p);
        }
        let mut out = TextLayout::default();
        let Some(primary) = chain.first().and_then(|id| self.faces.get(id.0 as usize)) else {
            return out;
        };
        let size = p.size.max(0.0);
        let spacing = if p.line_height > 0.0 { p.line_height } else { 1.0 };
        let line_advance = (primary.ascent - primary.descent + primary.line_gap) * size * spacing;
        let ascent = primary.ascent * size;
        let wrap_at = if p.wrap && p.width > 0.0 {
            p.width
        } else {
            f32::INFINITY
        };

        // 1. Characters to glyphs, with kerning folded into the advance before each glyph.
        let mut items: Vec<Item> = Vec::with_capacity(text.len());
        let mut prev: Option<(FaceId, u16)> = None;
        for c in text.chars() {
            let (face, glyph) = match c {
                '\n' => (None, NEWLINE),
                '\t' => {
                    let space = chain.iter().find_map(|f| self.glyph(*f, ' ').map(|g| (*f, g)));
                    let advance = space.map_or(0.25, |(_, g)| g.advance) * 4.0;
                    (
                        space.map(|(f, _)| f),
                        Glyph {
                            advance,
                            index: 0,
                            quad: None,
                        },
                    )
                }
                c if c.is_control() => (
                    None,
                    Glyph {
                        advance: 0.0,
                        index: 0,
                        quad: None,
                    },
                ),
                c => match chain.iter().find_map(|f| self.glyph(*f, c).map(|g| (*f, g))) {
                    Some((f, g)) => (Some(f), g),
                    None => {
                        out.missing += 1;
                        (None, self.tofu)
                    }
                },
            };
            let kern = match (prev, face) {
                (Some((pf, pi)), Some(f)) if pf == f && glyph.index != 0 => {
                    self.faces[f.0 as usize].kerning(pi, glyph.index) * size
                }
                _ => 0.0,
            };
            prev = face.filter(|_| glyph.index != 0).map(|f| (f, glyph.index));
            items.push(Item {
                c,
                glyph,
                kern,
                advance: glyph.advance * size,
            });
        }

        // 2. Lines: greedy, breaking after runs of spaces; a word wider than the line breaks
        // between characters. Spaces at a wrap are dropped; kerning never spans a line start.
        let mut i = 0;
        let mut start = 0;
        let mut width = 0.0f32;
        // First character after the last run of spaces on this line: where it may break.
        let mut last_break: Option<usize> = None;
        while i < items.len() {
            let it = &items[i];
            if it.c == '\n' {
                out.lines.push(line(&items, start, i));
                i += 1;
                start = i;
                width = 0.0;
                last_break = None;
                continue;
            }
            let space = it.c == ' ' || it.c == '\t';
            let step = if i == start {
                it.advance
            } else {
                it.kern + it.advance
            };
            if !space && i > start && width + step > wrap_at {
                let next = last_break.filter(|b| *b > start).unwrap_or(i);
                out.lines.push(line(&items, start, next));
                start = next;
                i = next;
                width = 0.0;
                last_break = None;
                continue;
            }
            if space {
                last_break = Some(i + 1);
            }
            width += step;
            i += 1;
        }
        out.lines.push(line(&items, start, items.len()));

        // 3. Glyph quads, each line aligned inside the node (or the widest line).
        out.width = out.lines.iter().fold(0.0f32, |m, l| m.max(l.width));
        out.height = line_advance * out.lines.len() as f32;
        out.ascent = ascent;
        let frame = if p.width > 0.0 { p.width } else { out.width };
        for (k, line) in out.lines.iter().enumerate() {
            let shift = match p.align {
                Align::Left => 0.0,
                Align::Center => (frame - line.width) * 0.5,
                Align::Right => frame - line.width,
            };
            // Whole pixels for the line start and baseline keep glyph edges steady.
            let mut pen = shift.round();
            let baseline = (ascent + line_advance * k as f32).round();
            for (j, it) in items[line.start..line.end].iter().enumerate() {
                if j > 0 {
                    pen += it.kern;
                }
                if let Some(q) = it.glyph.quad {
                    out.ids.push(it.glyph.index);
                    out.glyphs.push(PlacedGlyph {
                        rect: [
                            pen + q.rect[0] * size,
                            baseline - q.rect[3] * size,
                            pen + q.rect[2] * size,
                            baseline - q.rect[1] * size,
                        ],
                        texels: [
                            q.texels[0] as f32,
                            q.texels[1] as f32,
                            (q.texels[0] + q.texels[2]) as f32,
                            (q.texels[1] + q.texels[3]) as f32,
                        ],
                    });
                }
                pen += it.advance;
            }
        }
        out
    }
}

struct Item {
    c: char,
    glyph: Glyph,
    /// Kerning with the previous character, in pixels (applied only inside a line).
    kern: f32,
    advance: f32,
}

const NEWLINE: Glyph = Glyph {
    advance: 0.0,
    index: 0,
    quad: None,
};

/// The line of characters `start..end`, trailing spaces left out.
fn line(items: &[Item], start: usize, mut end: usize) -> Line {
    while end > start && (items[end - 1].c == ' ' || items[end - 1].c == '\t') {
        end -= 1;
    }
    let width = items[start..end]
        .iter()
        .enumerate()
        .map(|(j, it)| if j == 0 { it.advance } else { it.kern + it.advance })
        .sum();
    Line { start, end, width }
}

/// The box drawn for missing characters: an outlined rectangle 0.5 em wide and 0.7 em tall.
fn bake_tofu(atlas: &mut GlyphAtlas) -> Glyph {
    let (bw, bh) = ((0.5 * BAKE_PX) as u32, (0.7 * BAKE_PX) as u32);
    let stroke = (0.06 * BAKE_PX).round() as u32;
    let (w, h) = (bw + 2 * SPREAD, bh + 2 * SPREAD);
    let mut cov = vec![0u8; (w * h) as usize];
    for y in 0..bh {
        for x in 0..bw {
            if x < stroke || y < stroke || x >= bw - stroke || y >= bh - stroke {
                cov[((y + SPREAD) * w + x + SPREAD) as usize] = 255;
            }
        }
    }
    let field = sdf_from_coverage(&cov, w as usize, h as usize, SPREAD as f32);
    let x0 = 0.05 - SPREAD as f32 / BAKE_PX;
    let y0 = -(SPREAD as f32) / BAKE_PX;
    let quad = atlas.insert(&field, w, h).map(|(x, y)| GlyphQuad {
        rect: [x0, y0, x0 + w as f32 / BAKE_PX, y0 + h as f32 / BAKE_PX],
        texels: [x, y, w, h],
    });
    Glyph {
        advance: 0.6,
        index: 0,
        quad,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn params(size: f32, width: f32, wrap: bool, align: Align) -> TextParams {
        TextParams {
            size,
            width,
            wrap,
            align,
            line_height: 1.0,
        }
    }

    fn texts(text: &str, l: &TextLayout) -> Vec<String> {
        let chars: Vec<char> = text.chars().collect();
        l.lines
            .iter()
            .map(|ln| chars[ln.start..ln.end].iter().collect())
            .collect()
    }

    fn sans() -> (Fonts, Vec<FaceId>) {
        let mut fonts = Fonts::new();
        let chain = fonts.chain("", "", Path::new("."));
        (fonts, chain)
    }

    /// A 16 x 16 ring as a PNG: opaque on a circle, clear inside and out.
    fn ring_png() -> Vec<u8> {
        let mut px = Vec::new();
        for y in 0..16 {
            for x in 0..16 {
                let d = ((x as f32 - 7.5).powi(2) + (y as f32 - 7.5).powi(2)).sqrt();
                px.extend_from_slice(&[255, 255, 255, if (5.0..7.5).contains(&d) { 255 } else { 0 }]);
            }
        }
        let mut out = Vec::new();
        let mut enc = png::Encoder::new(&mut out, 16, 16);
        enc.set_color(png::ColorType::Rgba);
        enc.set_depth(png::BitDepth::Eight);
        enc.write_header().unwrap().write_image_data(&px).unwrap();
        out
    }

    #[test]
    fn a_prompt_set_draws_its_buttons_as_pictures() {
        let dir = engine_host::temp_dir("prompt-set").unwrap();
        std::fs::write(dir.path().join("ring.png"), ring_png()).unwrap();
        std::fs::write(
            dir.path().join("pad.prompts.json"),
            r#"{"format":"sproutyard.prompts","version":1,"pad":{"South":"ring.png","Nope":"ring.png","East":"missing.png"}}"#,
        )
        .unwrap();
        let mut fonts = Fonts::new();
        let chain = fonts.chain("pad.prompts.json", "", dir.path());
        assert_eq!(chain.len(), 2, "the set and the built-in sans");
        let p = params(20.0, 0.0, false, Align::Left);
        let l = fonts.layout("A \u{E000}", &chain, &p);
        assert_eq!(l.missing, 0);
        // The picture is the last glyph and sits inside the line, with ink.
        let g = l.glyphs.last().unwrap();
        assert!(g.rect[2] > g.rect[0] && g.rect[3] > g.rect[1]);
        // The unknown button name and the missing file are reported, the good one loads.
        assert_eq!(fonts.errors.len(), 2, "{:?}", fonts.errors);
        // A button the set does not have is a box, as for any missing character.
        assert_eq!(fonts.layout("\u{E001}", &chain, &p).missing, 1);
        // Plain text in the set's face does not bake letters into it.
        let before = fonts.atlas.version;
        fonts.layout("A \u{E000}", &chain, &p);
        assert_eq!(fonts.atlas.version, before);
    }

    #[test]
    fn wrapped_paragraphs_break_at_pinned_words() {
        let (mut fonts, chain) = sans();
        let t = "The quick brown fox jumps over the lazy dog. Pack my box with five dozen liquor jugs.";
        let l = fonts.layout(t, &chain, &params(16.0, 120.0, true, Align::Left));
        assert_eq!(
            texts(t, &l),
            [
                "The quick",
                "brown fox",
                "jumps over the",
                "lazy dog. Pack",
                "my box with",
                "five dozen",
                "liquor jugs."
            ]
        );
        assert!(l.lines.iter().all(|ln| ln.width <= 120.0));
        let l = fonts.layout(t, &chain, &params(16.0, 200.0, true, Align::Left));
        assert_eq!(
            texts(t, &l),
            [
                "The quick brown fox",
                "jumps over the lazy dog.",
                "Pack my box with five",
                "dozen liquor jugs."
            ]
        );
        // Forced breaks stay; without wrap nothing else breaks; a long word breaks inside.
        let l = fonts.layout("one\ntwo three", &chain, &params(16.0, 40.0, false, Align::Left));
        assert_eq!(texts("one\ntwo three", &l), ["one", "two three"]);
        let l = fonts.layout("abcdefghijkl", &chain, &params(16.0, 40.0, true, Align::Left));
        assert!(l.lines.len() > 1 && l.lines.iter().all(|ln| ln.width <= 40.0));
        assert_eq!(texts("abcdefghijkl", &l).concat(), "abcdefghijkl");
    }

    #[test]
    fn lines_align_inside_the_node_and_the_size_is_measured() {
        let (mut fonts, chain) = sans();
        let t = "short\na longer line";
        let left = fonts.layout(t, &chain, &params(20.0, 300.0, false, Align::Left));
        let right = fonts.layout(t, &chain, &params(20.0, 300.0, false, Align::Right));
        let center = fonts.layout(t, &chain, &params(20.0, 300.0, false, Align::Center));
        assert_eq!(left.lines, right.lines);
        assert_eq!(left.height, 2.0 * left.height / 2.0);
        assert!(left.width > 100.0 && left.width < 300.0);
        // The first glyph of the first line: shifted by the free space (rounded to a pixel).
        let free = 300.0 - left.lines[0].width;
        let dx = right.glyphs[0].rect[0] - left.glyphs[0].rect[0];
        assert!((dx - free).abs() <= 1.0, "{dx} vs {free}");
        let dc = center.glyphs[0].rect[0] - left.glyphs[0].rect[0];
        assert!((dc - free / 2.0).abs() <= 1.0, "{dc} vs {free}");
        // Line spacing scales the height.
        let double = fonts.layout(
            t,
            &chain,
            &TextParams {
                line_height: 2.0,
                ..params(20.0, 300.0, false, Align::Left)
            },
        );
        assert!((double.height - 2.0 * left.height).abs() < 1e-3);
    }

    #[test]
    fn lower_case_accents_greek_and_cyrillic_are_drawn() {
        let (mut fonts, chain) = sans();
        let t = "abc xyz ÀÉÎõüç ŁŻŠ αβγ ΔΩ Жизнь щёлк";
        let l = fonts.layout(t, &chain, &params(24.0, 0.0, false, Align::Left));
        assert_eq!(l.missing, 0);
        assert_eq!(l.glyphs.len(), t.chars().filter(|c| *c != ' ').count());
        let mut fonts = Fonts::new();
        let mono = fonts.chain(BUILTIN_MONO, "", Path::new("."));
        assert_eq!(
            fonts
                .layout(t, &mono, &params(24.0, 0.0, false, Align::Left))
                .missing,
            0
        );
    }

    /// Decisions 0713 and 0715: a font made ready ahead costs nothing when its first text
    /// (Latin-1 signs and accents included) is laid out.
    #[test]
    fn a_font_made_ready_loads_nothing_when_first_drawn() {
        let mut fonts = Fonts::new();
        fonts.ready(&format!("{BUILTIN_MONO}, missing.ttf"), Path::new("."));
        let after_ready = fonts.loads();
        assert_eq!(
            after_ready, 4,
            "the face, its two Latin blocks and the sans fallback"
        );
        assert_eq!(fonts.errors.len(), 1, "a font that cannot be read is reported");
        fonts.ready(BUILTIN_MONO, Path::new("."));
        assert_eq!(fonts.loads(), after_ready, "asking again does nothing");
        let chain = fonts.chain(BUILTIN_MONO, "", Path::new("."));
        let l = fonts.layout(
            "Assembler · 42° é!",
            &chain,
            &params(18.0, 0.0, false, Align::Left),
        );
        assert_eq!(l.missing, 0);
        assert_eq!(
            fonts.loads(),
            after_ready,
            "nothing loads when the text is laid out"
        );
    }

    #[test]
    fn a_missing_glyph_falls_back_to_the_next_font_then_a_box() {
        let mut fonts = Fonts::new();
        // U+037F is in the sans font only; U+6F22 in neither.
        let only_mono = [fonts
            .face(BUILTIN_MONO, Path::new("."))
            .into_iter()
            .collect::<Vec<_>>()]
        .concat();
        let p = params(24.0, 0.0, false, Align::Left);
        assert_eq!(fonts.layout("a\u{37F}", &only_mono, &p).missing, 1);
        let chain = fonts.chain(BUILTIN_MONO, "", Path::new("."));
        assert_eq!(chain.len(), 2);
        let l = fonts.layout("a\u{37F}\u{6F22}", &chain, &p);
        assert_eq!(l.missing, 1);
        // The box is drawn, so every character has a quad.
        assert_eq!(l.glyphs.len(), 3);
        // A font that cannot be read is reported once and skipped.
        let chain = fonts.chain("no-such-font.ttf", "", Path::new("."));
        assert_eq!(chain.len(), 1);
        fonts.chain("no-such-font.ttf", "", Path::new("."));
        assert_eq!(fonts.errors.len(), 1);
    }

    #[test]
    fn kerning_tightens_pairs() {
        let (mut fonts, chain) = sans();
        let p = params(48.0, 0.0, false, Align::Left);
        let pair = fonts.layout("AV", &chain, &p).width;
        let apart = fonts.layout("A", &chain, &p).width + fonts.layout("V", &chain, &p).width;
        assert!(pair < apart - 1.0, "{pair} vs {apart}");
    }

    #[test]
    fn the_atlas_stays_bounded() {
        let (mut fonts, chain) = sans();
        let mut all = String::new();
        for c in (0x20u32..0x2600).filter_map(char::from_u32) {
            all.push(c);
        }
        fonts.layout(&all, &chain, &params(12.0, 0.0, false, Align::Left));
        assert!(fonts.atlas.height <= ATLAS_MAX_HEIGHT);
        assert_eq!(
            fonts.atlas.pixels.len(),
            (fonts.atlas.width * fonts.atlas.height) as usize
        );
    }
}
