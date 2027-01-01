//! Looking with numbers (package AI-10, decision 0669): `observe_look` answers what a view
//! looks like as numbers (brightness, clipping, main colours, pixels and contrast of each
//! visible entity, size and contrast of screen text, warnings with codes, and the regions that
//! changed against a reference image); `observe_screenshot` with `views` tiles several views
//! into one labelled PNG (a sheet), so one picture answers what eight did.
//!
//! Presentation only: both draw the world the way `observe_screenshot` does and never change
//! simulation state. The pixel analysis is plain functions over RGBA buffers (`analyse`,
//! `changed`, `compose`), tested with no GPU.
//!
//! Pixels per entity come from an id picture: the same frame drawn a second time in the
//! unlit base colour view, every model and sprite given one flat colour from `id_colour`
//! (textures, tints, game shaders, decals and post effects taken off), then each pixel read
//! back to its entity. Screen UI, particles, crowds, water and module sprite batches are left
//! out of that picture, so an entity behind the HUD still counts its pixels.

use crate::observe::{
    ScreenshotInput, ScreenshotOutput, WorldTarget, parse_size, render_debug, with_kept, with_world,
};
use crate::{Agent, Op, op, sha256_hex};
use engine_core::spatial::{Color, Material};
use engine_core::{Diagnostic, Errors};
use engine_render::compare::{REFERENCE_THRESHOLD, diff, within_reference_tolerance};
use engine_render::extract::UiLook;
use engine_render::{DebugView, FrameData, Offscreen};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// Warning codes of `observe_look`. Promised names (docs/ai/COMPATIBILITY.md): a code keeps
/// its meaning; a new meaning gets a new code.
pub mod codes {
    /// At least `limits.black` of the pixels are black (every channel at most 4 of 255).
    pub const BLACK_FRAME: &str = "look.black_frame";
    /// At least `limits.white` of the pixels are clipped to white (every channel 251 or more).
    pub const BLOWN_OUT: &str = "look.blown_out";
    /// One colour covers at least `limits.flat` of the picture and no entity or text shows.
    pub const FLAT_COLOUR: &str = "look.flat_colour";
    /// An entity shows, but on fewer than `limits.object_px` pixels.
    pub const TINY_OBJECT: &str = "look.tiny_object";
    /// Screen text is drawn smaller than `limits.text_px` pixels.
    pub const TEXT_TOO_SMALL: &str = "look.text_too_small";
    /// Text against what is behind it under `limits.text_contrast`, or an entity against
    /// the ring around it under `limits.object_contrast` (contrast ratio, 1 to 21).
    pub const LOW_CONTRAST: &str = "look.low_contrast";
}

/// Entities listed per page by default: the answer stays under 2 KB.
const DEFAULT_ENTITIES: usize = 6;
/// Texts and warnings listed at most; the rest are counted.
const TEXTS_SHOWN: usize = 6;
const WARNINGS_SHOWN: usize = 8;
/// Changed regions listed at most, and the grid cell (pixels) changed pixels are merged on.
const REGIONS_SHOWN: usize = 8;
const REGION_CELL: u32 = 16;
/// Pixels around an entity's rectangle its contrast is measured against.
const RING: u32 = 4;
/// Longest entity name returned.
const NAME_CHARS: usize = 16;
/// Tiles a sheet holds at most.
const MAX_TILES: usize = 16;

pub(crate) fn op_look() -> Op {
    op(
        "observe_look",
        "A view as numbers, not a picture: brightness, clipping, main colours, pixels and contrast \
         per entity (paged), text size and contrast, `look.*` warnings; with `reference`, changed \
         regions.",
        false,
        look,
    )
}

// ---------------------------------------------------------------- inputs and outputs

/// Warning thresholds of `observe_look` (input `limits`, by field name).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LookLimits {
    /// Share of black pixels for `look.black_frame`.
    pub black: f64,
    /// Share of white pixels for `look.blown_out`.
    pub white: f64,
    /// Share of the main colour for `look.flat_colour`.
    pub flat: f64,
    /// Pixels under which an entity is `look.tiny_object`.
    pub object_px: u32,
    /// Entity contrast ratio for `look.low_contrast`.
    pub object_contrast: f64,
    /// Text height in pixels for `look.text_too_small`.
    pub text_px: f64,
    /// Text contrast ratio for `look.low_contrast`.
    pub text_contrast: f64,
}

impl Default for LookLimits {
    fn default() -> Self {
        Self {
            black: 0.95,
            white: 0.25,
            flat: 0.99,
            object_px: 64,
            object_contrast: 1.25,
            text_px: 12.0,
            text_contrast: 4.5,
        }
    }
}

impl LookLimits {
    /// The defaults with `given` laid over them; an unknown name is an error that lists the
    /// known ones.
    pub fn from_map(given: &BTreeMap<String, f64>) -> Result<Self, Errors> {
        let mut l = Self::default();
        for (name, &v) in given {
            match name.as_str() {
                "black" => l.black = v,
                "white" => l.white = v,
                "flat" => l.flat = v,
                "object_px" => l.object_px = v.max(0.0).round() as u32,
                "object_contrast" => l.object_contrast = v,
                "text_px" => l.text_px = v,
                "text_contrast" => l.text_contrast = v,
                _ => {
                    return Err(Diagnostic::error(
                        crate::codes::BAD_INPUT,
                        format!("unknown limit `{name}`"),
                    )
                    .fix("use black, white, flat, object_px, object_contrast, text_px or text_contrast")
                    .into());
                }
            }
        }
        Ok(l)
    }
}

#[derive(Deserialize, JsonSchema)]
pub struct LookInput {
    #[serde(flatten)]
    pub target: WorldTarget,
    pub camera: Option<u64>,
    /// `WIDTHxHEIGHT` (default 640x360).
    pub size: Option<String>,
    /// MSAA 1 or 4 (default 4, as screenshots).
    pub msaa: Option<u32>,
    /// First entity of the page.
    #[serde(default)]
    pub offset: usize,
    /// Entities per page (default 6).
    pub limit: Option<usize>,
    /// Warning thresholds by name: black 0.95, white 0.25, flat 0.99 (shares), object_px 64,
    /// object_contrast 1.25, text_px 12, text_contrast 4.5 (contrast ratios).
    #[serde(default)]
    pub limits: BTreeMap<String, f64>,
    /// PNG to compare with.
    pub reference: Option<String>,
}

#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct ColourShare {
    pub hex: String,
    pub share: f64,
}

// `px`: pixels it covers; `rect`: [x0, y0, x1, y1), y down; `contrast`: ratio against a
// 4-pixel ring around `rect` (absent when the ring is off the picture). Plain comments: doc
// comments would grow the tool listing.
#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct EntityLook {
    pub id: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    pub px: u32,
    pub rect: [u32; 4],
    #[serde(skip_serializing_if = "Option::is_none")]
    pub contrast: Option<f64>,
}

// `total`: entities with a pixel; `uncounted`: models and sprites past the 512 nearest, which
// get no id colour (they still hide what is behind them).
#[derive(Serialize)]
pub struct EntityPage {
    pub total: usize,
    #[serde(skip_serializing_if = "is_zero")]
    pub uncounted: usize,
    pub items: Vec<EntityLook>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub next_offset: Option<usize>,
}

// `px`: drawn text height in pixels; `contrast`: ratio of its colour to the pixels behind it.
#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct TextLook {
    pub id: u64,
    pub px: f64,
    pub contrast: f64,
}

#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct Warning {
    pub code: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub id: Option<u64>,
    pub value: f64,
    pub limit: f64,
}

// Against `reference`: `passed` by the reference-image tolerance (decision 0006), the share of
// pixels over its threshold, the mean channel difference, and the changed regions (merged on a
// 16-pixel grid, largest first).
#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct Changed {
    pub passed: bool,
    pub share: f64,
    pub mean: f64,
    pub regions: Vec<[u32; 4]>,
    #[serde(skip_serializing_if = "is_zero")]
    pub more: usize,
}

// `brightness`: mean and spread (standard deviation) of luma, 0 to 1; `clipped`: share of
// pixels clipped to black and to white. The parts below the top level are left untyped in the
// schema (`schemars(with)`): every observe tool is in the core listing, which has a ceiling
// (decision 0669). Their shapes are the structs above.
#[derive(Serialize, JsonSchema)]
pub struct LookOutput {
    pub tick: u64,
    pub camera: u64,
    pub brightness: [f64; 2],
    pub clipped: [f64; 2],
    #[schemars(with = "Vec<serde_json::Value>")]
    pub colours: Vec<ColourShare>,
    #[schemars(with = "serde_json::Value")]
    pub entities: EntityPage,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    #[schemars(with = "Vec<serde_json::Value>")]
    pub texts: Vec<TextLook>,
    #[serde(skip_serializing_if = "is_zero")]
    pub texts_more: usize,
    #[schemars(with = "Vec<serde_json::Value>")]
    pub warnings: Vec<Warning>,
    #[serde(skip_serializing_if = "is_zero")]
    pub warnings_more: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(with = "Option<serde_json::Value>")]
    pub changed: Option<Changed>,
}

fn is_zero(n: &usize) -> bool {
    *n == 0
}

fn round(v: f64, places: i32) -> f64 {
    let k = 10f64.powi(places);
    (v * k).round() / k
}

// ---------------------------------------------------------------- pixel analysis

/// sRGB channel (0 to 1) to linear light.
fn linear(v: f64) -> f64 {
    if v <= 0.040_45 {
        v / 12.92
    } else {
        ((v + 0.055) / 1.055).powf(2.4)
    }
}

/// Linear light (0 to 1) to an sRGB byte.
fn srgb_byte(v: f32) -> u8 {
    let v = f64::from(v.clamp(0.0, 1.0));
    let s = if v <= 0.003_130_8 {
        v * 12.92
    } else {
        1.055 * v.powf(1.0 / 2.4) - 0.055
    };
    (s * 255.0).round() as u8
}

/// Linear value of each sRGB byte.
fn linear_table() -> [f64; 256] {
    let mut t = [0.0; 256];
    for (i, v) in t.iter_mut().enumerate() {
        *v = linear(i as f64 / 255.0);
    }
    t
}

/// WCAG 2 relative luminance of linear RGB.
fn luminance(rgb: [f64; 3]) -> f64 {
    0.2126 * rgb[0] + 0.7152 * rgb[1] + 0.0722 * rgb[2]
}

/// WCAG 2 contrast ratio of two relative luminances, 1 to 21.
pub(crate) fn contrast_ratio(a: f64, b: f64) -> f64 {
    let (hi, lo) = if a >= b { (a, b) } else { (b, a) };
    (hi + 0.05) / (lo + 0.05)
}

/// Palette entries the id picture has: 8 levels per channel.
pub(crate) const ID_COLOURS: usize = 512;

/// The sRGB colour of id picture entry `i` (below [`ID_COLOURS`]): each channel one of
/// 16, 48, .., 240, so a value read back within 10 of it still names the entry.
pub(crate) fn id_colour(i: usize) -> [u8; 3] {
    let level = |k: usize| (16 + 32 * (k & 7)) as u8;
    [level(i >> 6), level(i >> 3), level(i)]
}

/// The entry an id picture pixel names, `None` for the black background or a blend.
pub(crate) fn id_of(p: &[u8; 4]) -> Option<usize> {
    let k = |v: u8| (6..=26).contains(&(v % 32)).then_some(usize::from(v / 32));
    Some((k(p[0])? << 6) | (k(p[1])? << 3) | k(p[2])?)
}

/// One text on screen: its entity, rectangle in pixels, drawn height and linear RGBA colour.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct TextBox {
    pub id: u64,
    pub rect: [f32; 4],
    pub px: f32,
    pub colour: [f32; 4],
}

/// Everything `observe_look` measures, before paging.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Analysis {
    pub brightness: [f64; 2],
    pub clipped: [f64; 2],
    pub colours: Vec<ColourShare>,
    /// Entities with a pixel, most pixels first (names not filled in).
    pub entities: Vec<EntityLook>,
    pub texts: Vec<TextLook>,
    /// Sorted by code, then id.
    pub warnings: Vec<Warning>,
}

/// Measures the `w` x `h` RGBA picture `lit`. `ids` is the id picture of the same frame and
/// `chosen[i]` the entity of entry `i`; `texts` the screen texts drawn on it.
pub(crate) fn analyse(
    lit: &[u8],
    ids: Option<&[u8]>,
    chosen: &[u64],
    texts: &[TextBox],
    (w, h): (u32, u32),
    limits: &LookLimits,
) -> Analysis {
    let lin = linear_table();
    let pixels = lit.as_chunks::<4>().0;
    let n = pixels.len().max(1) as f64;
    let (mut sum, mut sq, mut black, mut white) = (0.0f64, 0.0f64, 0usize, 0usize);
    let mut bins = vec![(0u64, [0u64; 3]); 512];
    for p in pixels {
        let luma = (0.2126 * f64::from(p[0]) + 0.7152 * f64::from(p[1]) + 0.0722 * f64::from(p[2])) / 255.0;
        sum += luma;
        sq += luma * luma;
        if p[0].max(p[1]).max(p[2]) <= 4 {
            black += 1;
        }
        if p[0].min(p[1]).min(p[2]) >= 251 {
            white += 1;
        }
        let b = (usize::from(p[0] >> 5) << 6) | (usize::from(p[1] >> 5) << 3) | usize::from(p[2] >> 5);
        bins[b].0 += 1;
        for (sum, v) in bins[b].1.iter_mut().zip(p) {
            *sum += u64::from(*v);
        }
    }
    let mean = sum / n;
    let spread = (sq / n - mean * mean).max(0.0).sqrt();
    let mut order: Vec<usize> = (0..bins.len()).filter(|&b| bins[b].0 > 0).collect();
    order.sort_by(|a, b| bins[*b].0.cmp(&bins[*a].0).then(a.cmp(b)));
    let colours: Vec<ColourShare> = order
        .iter()
        .take(5)
        .map(|&b| {
            let (count, s) = bins[b];
            let c = s.map(|v| (v / count.max(1)) as u8);
            ColourShare {
                hex: format!("#{:02x}{:02x}{:02x}", c[0], c[1], c[2]),
                share: round(count as f64 / n, 3),
            }
        })
        .collect();

    // Entities: pixels, rectangle and mean luminance from the id picture.
    let mut entities = Vec::new();
    if let Some(ids) = ids {
        let mut cover = vec![(0u32, [u32::MAX, u32::MAX, 0u32, 0u32], 0.0f64); chosen.len().min(ID_COLOURS)];
        for (i, (p, q)) in ids.as_chunks::<4>().0.iter().zip(pixels).enumerate() {
            let Some(e) = id_of(p) else { continue };
            let Some(c) = cover.get_mut(e) else { continue };
            let (x, y) = ((i as u32) % w.max(1), (i as u32) / w.max(1));
            c.0 += 1;
            c.1 = [c.1[0].min(x), c.1[1].min(y), c.1[2].max(x + 1), c.1[3].max(y + 1)];
            c.2 += luminance([lin[q[0] as usize], lin[q[1] as usize], lin[q[2] as usize]]);
        }
        for (e, (px, rect, lum)) in cover.into_iter().enumerate() {
            if px == 0 {
                continue;
            }
            let contrast = ring_luminance(lit, (w, h), rect, &lin)
                .map(|ring| round(contrast_ratio(lum / f64::from(px), ring), 2));
            entities.push(EntityLook {
                id: chosen[e],
                name: None,
                px,
                rect,
                contrast,
            });
        }
        entities.sort_by(|a, b| b.px.cmp(&a.px).then(a.id.cmp(&b.id)));
    }

    let texts: Vec<TextLook> = texts
        .iter()
        .map(|t| TextLook {
            id: t.id,
            px: round(f64::from(t.px), 1),
            contrast: round(text_contrast(lit, (w, h), t, &lin), 2),
        })
        .collect();

    let clipped = [round(black as f64 / n, 3), round(white as f64 / n, 3)];
    let mut warnings = Vec::new();
    let mut warn = |code: &str, id: Option<u64>, value: f64, limit: f64| {
        warnings.push(Warning {
            code: code.to_string(),
            id,
            value,
            limit,
        })
    };
    let (is_black, is_white) = (black as f64 / n >= limits.black, white as f64 / n >= limits.white);
    if is_black {
        warn(codes::BLACK_FRAME, None, clipped[0], limits.black);
    }
    if is_white {
        warn(codes::BLOWN_OUT, None, clipped[1], limits.white);
    }
    let top = order.first().map_or(0.0, |&b| bins[b].0 as f64 / n);
    if !is_black && !is_white && top >= limits.flat && entities.is_empty() && texts.is_empty() {
        warn(codes::FLAT_COLOUR, None, round(top, 3), limits.flat);
    }
    for e in &entities {
        if e.px < limits.object_px {
            warn(
                codes::TINY_OBJECT,
                Some(e.id),
                f64::from(e.px),
                f64::from(limits.object_px),
            );
        }
        if let Some(c) = e.contrast.filter(|c| *c < limits.object_contrast) {
            warn(codes::LOW_CONTRAST, Some(e.id), c, limits.object_contrast);
        }
    }
    for t in &texts {
        if t.px < limits.text_px {
            warn(codes::TEXT_TOO_SMALL, Some(t.id), t.px, limits.text_px);
        }
        if t.contrast < limits.text_contrast {
            warn(codes::LOW_CONTRAST, Some(t.id), t.contrast, limits.text_contrast);
        }
    }
    warnings.sort_by(|a, b| a.code.cmp(&b.code).then(a.id.cmp(&b.id)));
    Analysis {
        brightness: [round(mean, 3), round(spread, 3)],
        clipped,
        colours,
        entities,
        texts,
        warnings,
    }
}

/// Mean relative luminance of the pixels in a ring [`RING`] pixels wide around `rect`
/// (`[x0, y0, x1, y1)`), `None` when none of it is on the picture.
fn ring_luminance(lit: &[u8], (w, h): (u32, u32), rect: [u32; 4], lin: &[f64; 256]) -> Option<f64> {
    let (x0, y0) = (rect[0].saturating_sub(RING), rect[1].saturating_sub(RING));
    let (x1, y1) = ((rect[2] + RING).min(w), (rect[3] + RING).min(h));
    let (mut sum, mut n) = (0.0f64, 0u32);
    for y in y0..y1 {
        for x in x0..x1 {
            if x >= rect[0] && x < rect[2] && y >= rect[1] && y < rect[3] {
                continue;
            }
            let i = ((y * w + x) * 4) as usize;
            let Some(p) = lit.get(i..i + 3) else { continue };
            sum += luminance([lin[p[0] as usize], lin[p[1] as usize], lin[p[2] as usize]]);
            n += 1;
        }
    }
    (n > 0).then(|| sum / f64::from(n))
}

/// Contrast ratio of a text's colour against the pixels behind it: the pixels of its
/// rectangle that differ from the text colour by more than [`REFERENCE_THRESHOLD`] in some
/// channel are the background. Without any, the background is the text colour (ratio 1).
/// A see-through colour is first blended over the background.
fn text_contrast(lit: &[u8], (w, h): (u32, u32), t: &TextBox, lin: &[f64; 256]) -> f64 {
    let ink = [
        srgb_byte(t.colour[0]),
        srgb_byte(t.colour[1]),
        srgb_byte(t.colour[2]),
    ];
    let x0 = t.rect[0].floor().clamp(0.0, w as f32) as u32;
    let y0 = t.rect[1].floor().clamp(0.0, h as f32) as u32;
    let x1 = t.rect[2].ceil().clamp(0.0, w as f32) as u32;
    let y1 = t.rect[3].ceil().clamp(0.0, h as f32) as u32;
    let (mut bg, mut n) = ([0.0f64; 3], 0u32);
    for y in y0..y1 {
        for x in x0..x1 {
            let i = ((y * w + x) * 4) as usize;
            let Some(p) = lit.get(i..i + 3) else { continue };
            if (0..3).any(|c| p[c].abs_diff(ink[c]) > REFERENCE_THRESHOLD) {
                for (sum, v) in bg.iter_mut().zip(p) {
                    *sum += lin[*v as usize];
                }
                n += 1;
            }
        }
    }
    let ink_lin = [0, 1, 2].map(|c| f64::from(t.colour[c].clamp(0.0, 1.0)));
    if n == 0 {
        return 1.0;
    }
    let bg = bg.map(|v| v / f64::from(n));
    let a = f64::from(t.colour[3].clamp(0.0, 1.0));
    let seen = [0, 1, 2].map(|c| a * ink_lin[c] + (1.0 - a) * bg[c]);
    contrast_ratio(luminance(seen), luminance(bg))
}

/// Where the `w` x `h` RGBA pictures `a` and `b` differ: the share of pixels over the
/// reference threshold, and their regions, merged on a [`REGION_CELL`] grid (cells that touch,
/// diagonals too, are one region), each the tight box of its changed pixels, largest first
/// (then top, then left). At most `max` regions; the second value counts the rest.
pub(crate) fn changed(a: &[u8], b: &[u8], (w, h): (u32, u32), max: usize) -> (f64, Vec<[u32; 4]>, usize) {
    let (gw, gh) = (w.div_ceil(REGION_CELL) as usize, h.div_ceil(REGION_CELL) as usize);
    let mut cells: Vec<Option<[u32; 4]>> = vec![None; gw * gh];
    let mut count = 0usize;
    for (i, (pa, pb)) in a.as_chunks::<4>().0.iter().zip(b.as_chunks::<4>().0).enumerate() {
        // The scenario comparison's own rule, pixel by pixel.
        if diff(pa, pb, REFERENCE_THRESHOLD).over_threshold == 0.0 {
            continue;
        }
        count += 1;
        let (x, y) = ((i as u32) % w.max(1), (i as u32) / w.max(1));
        let cell = &mut cells[(y / REGION_CELL) as usize * gw + (x / REGION_CELL) as usize];
        *cell = Some(match *cell {
            Some(r) => [r[0].min(x), r[1].min(y), r[2].max(x + 1), r[3].max(y + 1)],
            None => [x, y, x + 1, y + 1],
        });
    }
    let mut seen = vec![false; cells.len()];
    let mut regions: Vec<[u32; 4]> = Vec::new();
    for start in 0..cells.len() {
        if seen[start] || cells[start].is_none() {
            continue;
        }
        seen[start] = true;
        let mut stack = vec![start];
        let mut r = [u32::MAX, u32::MAX, 0, 0];
        while let Some(c) = stack.pop() {
            if let Some(b) = cells[c] {
                r = [r[0].min(b[0]), r[1].min(b[1]), r[2].max(b[2]), r[3].max(b[3])];
            }
            let (cx, cy) = ((c % gw) as i64, (c / gw) as i64);
            for dy in -1..=1i64 {
                for dx in -1..=1i64 {
                    let (nx, ny) = (cx + dx, cy + dy);
                    if nx < 0 || ny < 0 || nx >= gw as i64 || ny >= gh as i64 {
                        continue;
                    }
                    let k = ny as usize * gw + nx as usize;
                    if !seen[k] && cells[k].is_some() {
                        seen[k] = true;
                        stack.push(k);
                    }
                }
            }
        }
        regions.push(r);
    }
    let area = |r: &[u32; 4]| u64::from(r[2] - r[0]) * u64::from(r[3] - r[1]);
    regions.sort_by(|p, q| area(q).cmp(&area(p)).then(p[1].cmp(&q[1])).then(p[0].cmp(&q[0])));
    let more = regions.len().saturating_sub(max);
    regions.truncate(max);
    let share = count as f64 / (a.len() / 4).max(1) as f64;
    (round(share, 4), regions, more)
}

/// Tiles `tiles` (RGBA, each `tw` x `th`) into one picture, `columns` per row, each under a
/// dark strip with its label in the built-in UI font (white, `scale` pixels per font pixel,
/// cut to the tile's width). Returns the pixels, width and height.
pub(crate) fn compose(
    tiles: &[Vec<u8>],
    labels: &[String],
    (tw, th): (u32, u32),
    columns: u32,
    scale: u32,
) -> (Vec<u8>, u32, u32) {
    use engine_render::assets::font::{CELL_H, CELL_W, atlas, cell};
    let columns = columns.max(1);
    let rows = (tiles.len() as u32).div_ceil(columns).max(1);
    let pad = 2 * scale;
    let strip = CELL_H * scale + 2 * pad;
    let (w, h) = (columns * tw, rows * (strip + th));
    let mut out = [24u8, 24, 24, 255].repeat((w * h) as usize);
    let font = atlas();
    for (i, tile) in tiles.iter().enumerate() {
        let (cx, cy) = ((i as u32 % columns) * tw, (i as u32 / columns) * (strip + th));
        for y in 0..th {
            let src = (y * tw * 4) as usize..((y + 1) * tw * 4) as usize;
            let at = (((cy + strip + y) * w + cx) * 4) as usize;
            if let (Some(row), Some(dst)) = (tile.get(src), out.get_mut(at..at + (tw * 4) as usize)) {
                dst.copy_from_slice(row);
            }
        }
        let fits = ((tw.saturating_sub(2 * pad)) / (CELL_W * scale)) as usize;
        let label = labels.get(i).map_or("", String::as_str);
        for (k, ch) in label.chars().take(fits).enumerate() {
            let (gx, gy) = cell(ch);
            let x0 = cx + pad + k as u32 * CELL_W * scale;
            for fy in 0..CELL_H {
                for fx in 0..CELL_W {
                    let a = (((gy + fy) * font.width + gx + fx) * 4 + 3) as usize;
                    if font.rgba.get(a).is_none_or(|v| *v == 0) {
                        continue;
                    }
                    for sy in 0..scale {
                        for sx in 0..scale {
                            let (x, y) = (x0 + fx * scale + sx, cy + pad + fy * scale + sy);
                            let o = ((y * w + x) * 4) as usize;
                            if let Some(d) = out.get_mut(o..o + 4) {
                                d.copy_from_slice(&[255, 255, 255, 255]);
                            }
                        }
                    }
                }
            }
        }
    }
    (out, w, h)
}

// ---------------------------------------------------------------- frames

/// Turns `frame` into its id picture: every model and sprite of the [`ID_COLOURS`] nearest to
/// `eye` gets the flat colour of its entry (the rest are black and still hide what is behind
/// them); what could change a colour is taken off. Returns the entity of each entry and how
/// many entities got none.
fn paint_ids(frame: &mut FrameData, eye: [f32; 3]) -> (Vec<u64>, usize) {
    let mut nearest: BTreeMap<u64, f32> = BTreeMap::new();
    let places = frame
        .meshes
        .iter()
        .map(|m| (m.entity, m.world.w_axis.truncate()))
        .chain(
            frame
                .sprites
                .iter()
                .map(|s| (s.entity, s.world.w_axis.truncate())),
        );
    for (id, at) in places {
        let at = at.to_array();
        let d = (0..3).map(|k| (at[k] - eye[k]).powi(2)).sum::<f32>().sqrt();
        let e = nearest.entry(id).or_insert(d);
        *e = e.min(d);
    }
    let mut order: Vec<(f32, u64)> = nearest.into_iter().map(|(id, d)| (d, id)).collect();
    order.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
    let uncounted = order.len().saturating_sub(ID_COLOURS);
    let chosen: Vec<u64> = order.into_iter().take(ID_COLOURS).map(|(_, id)| id).collect();
    let mut by_id: Vec<(u64, usize)> = chosen.iter().enumerate().map(|(i, id)| (*id, i)).collect();
    by_id.sort_unstable();
    let colour_of = |id: u64| -> Color {
        let c = by_id
            .binary_search_by_key(&id, |e| e.0)
            .ok()
            .map_or([0.0; 3], |k| {
                id_colour(by_id[k].1).map(|v| linear(f64::from(v) / 255.0) as f32)
            });
        Color {
            r: c[0],
            g: c[1],
            b: c[2],
            a: 1.0,
        }
    };
    for m in &mut frame.meshes {
        m.material = Some(Material {
            base_color: colour_of(m.entity),
            metallic: 0.0,
            roughness: 1.0,
        });
        m.tint = None;
        m.surface = None;
        m.shader = None;
        m.emissive = Default::default();
    }
    for s in &mut frame.sprites {
        let c = colour_of(s.entity);
        s.image = "builtin:white".to_string();
        s.region = None;
        s.color = [c.r, c.g, c.b, 1.0];
    }
    let black = Material {
        base_color: Color {
            r: 0.0,
            g: 0.0,
            b: 0.0,
            a: 1.0,
        },
        metallic: 0.0,
        roughness: 1.0,
    };
    for b in &mut frame.bulk {
        b.material = Some(black);
        b.shader = None;
    }
    frame.ui.clear();
    frame.quads.clear();
    frame.particles.clear();
    frame.crowds.clear();
    frame.sprite_batches.clear();
    frame.decals.clear();
    frame.see_through.clear();
    frame.water.clear();
    frame.exposure = None;
    frame.ambient_occlusion = None;
    frame.depth_of_field = None;
    frame.anti_aliasing = Default::default();
    frame.sky_dome = None;
    frame.clouds = None;
    frame.precipitation = None;
    frame.shadows = None;
    (chosen, uncounted)
}

/// The screen texts of `frame` on a `w` x `h` picture, as the UI pass places them.
fn text_boxes(frame: &FrameData, (w, h): (u32, u32)) -> Vec<TextBox> {
    let (wf, hf) = (w as f32, h as f32);
    let k = engine_core::ui::screen_factor(frame.ui_scale.as_ref(), frame.ui_player.as_ref(), wf, hf);
    frame
        .ui
        .iter()
        .filter_map(|u| match &u.look {
            UiLook::Text { size, color, .. } | UiLook::FontText { size, color, .. } => {
                let (x, y, nw, nh) = engine_core::ui::layout_scaled(&u.node, wf, hf, k);
                let rect = [x.max(0.0), y.max(0.0), (x + nw).min(wf), (y + nh).min(hf)];
                (rect[0] < rect[2] && rect[1] < rect[3]).then_some(TextBox {
                    id: u.entity,
                    rect,
                    px: size * k,
                    colour: *color,
                })
            }
            _ => None,
        })
        .collect()
}

/// A session's kept renderer when it draws with `msaa` samples; otherwise `None`, and the
/// session keeps its own for its screenshots.
fn take_kept(agent: &mut Agent, target: &WorldTarget, msaa: u32) -> Result<Option<Offscreen>, Errors> {
    let Some(id) = &target.session else {
        return Ok(None);
    };
    let s = crate::session::get_mut(agent, id)?;
    Ok(match &s.view {
        Some(o) if o.sample_count() == msaa => s.view.take(),
        _ => None,
    })
}

/// Gives `kept` back to the session when it has none.
fn put_kept(agent: &mut Agent, target: &WorldTarget, kept: Option<Offscreen>) {
    if let Some(id) = &target.session
        && let Ok(s) = crate::session::get_mut(agent, id)
        && s.view.is_none()
    {
        s.view = kept;
    }
}

/// The RGBA pixels of the reference PNG `path`, which must be `size`.
fn read_reference(agent: &Agent, path: &str, size: (u32, u32)) -> Result<Vec<u8>, Errors> {
    let bytes = std::fs::read(agent.resolve(path)?).map_err(|e| {
        Errors::from(
            Diagnostic::error(
                crate::codes::NOT_FOUND,
                format!("cannot read reference {path}: {e}"),
            )
            .file(path)
            .fix("save one with observe_screenshot at the same size"),
        )
    })?;
    let image = engine_render::assets::decode_png(&bytes).map_err(|e| {
        Errors::from(Diagnostic::error(crate::codes::BAD_INPUT, format!("bad reference PNG: {e}")).file(path))
    })?;
    if (image.width, image.height) != size {
        return Err(Diagnostic::error(
            crate::codes::BAD_INPUT,
            format!(
                "reference is {}x{}, the look is {}x{}",
                image.width, image.height, size.0, size.1
            ),
        )
        .file(path)
        .fix("pass `size` as the reference's WIDTHxHEIGHT")
        .into());
    }
    Ok(image.rgba)
}

/// Names (cut to [`NAME_CHARS`]) of the entities `ids`.
fn names_of(world: &bevy_ecs::world::World, ids: &[u64]) -> BTreeMap<u64, String> {
    use engine_core::scene::{SceneId, SceneName};
    let mut out = BTreeMap::new();
    if let Some(mut q) = world.try_query::<(&SceneId, &SceneName)>() {
        for (i, n) in q.iter(world) {
            if ids.contains(&i.0) {
                out.insert(i.0, n.0.chars().take(NAME_CHARS).collect());
            }
        }
    }
    out
}

// ---------------------------------------------------------------- observe_look

fn look(agent: &mut Agent, input: LookInput) -> Result<LookOutput, Errors> {
    let size = parse_size(input.size.as_deref().unwrap_or("640x360"))?;
    let msaa = input.msaa.unwrap_or(4);
    let limits = LookLimits::from_map(&input.limits)?;
    let reference = match &input.reference {
        Some(r) => Some(read_reference(agent, r, size)?),
        None => None,
    };
    let mut kept = take_kept(agent, &input.target, msaa)?;
    // The id picture is drawn without MSAA, so no edge pixel blends two entries: with the
    // lit picture's renderer when that has one sample, else with one of its own.
    let mut single: Option<Offscreen> = None;
    let camera = input.camera;
    let out = with_world(agent, &input.target, |agent, sim, scene| {
        let mut texts = Vec::new();
        let mut cam = 0u64;
        let (lit, _, _) = with_kept(
            agent,
            sim,
            scene,
            camera,
            (size, msaa),
            &mut kept,
            |gpu, off, frame| {
                cam = engine_render::gpu::pick_camera(&frame, camera)?.entity;
                texts = text_boxes(&frame, size);
                off.render(gpu, &frame, camera)?;
                off.read_pixels(gpu)
            },
        )
        .map_err(|e| e.with_file(scene))?;
        let mut chosen = Vec::new();
        let mut uncounted = 0;
        let ids_kept = if msaa == 1 { &mut kept } else { &mut single };
        let (ids, _, _) = with_kept(
            agent,
            sim,
            scene,
            camera,
            (size, 1),
            ids_kept,
            |gpu, off, mut frame| {
                let eye = engine_render::gpu::pick_camera(&frame, camera)?
                    .view(size.0 as f32 / size.1 as f32)
                    .eye
                    .to_array();
                (chosen, uncounted) = paint_ids(&mut frame, eye);
                render_debug(gpu, off, frame, (camera, Some(DebugView::BaseColour)))?;
                off.read_pixels(gpu)
            },
        )
        .map_err(|e| e.with_file(scene))?;
        let a = analyse(&lit, Some(&ids), &chosen, &texts, size, &limits);
        let limit = input.limit.unwrap_or(DEFAULT_ENTITIES).clamp(1, 50);
        let start = input.offset.min(a.entities.len());
        let end = (start + limit).min(a.entities.len());
        let mut items = a.entities[start..end].to_vec();
        let page_ids: Vec<u64> = items.iter().map(|e| e.id).collect();
        let names = names_of(&sim.world, &page_ids);
        for e in &mut items {
            e.name = names.get(&e.id).cloned();
        }
        let changed = reference.as_ref().map(|r| {
            let d = diff(&lit, r, REFERENCE_THRESHOLD);
            let (share, regions, more) = changed(&lit, r, size, REGIONS_SHOWN);
            Changed {
                passed: within_reference_tolerance(&d),
                share,
                mean: round(d.mean, 3),
                regions,
                more,
            }
        });
        let (texts_more, warnings_more) = (
            a.texts.len().saturating_sub(TEXTS_SHOWN),
            a.warnings.len().saturating_sub(WARNINGS_SHOWN),
        );
        Ok(LookOutput {
            tick: sim.tick(),
            camera: cam,
            brightness: a.brightness,
            clipped: a.clipped,
            colours: a.colours,
            entities: EntityPage {
                total: a.entities.len(),
                uncounted,
                items,
                next_offset: (end < a.entities.len()).then_some(end),
            },
            texts: a.texts.into_iter().take(TEXTS_SHOWN).collect(),
            texts_more,
            warnings: a.warnings.into_iter().take(WARNINGS_SHOWN).collect(),
            warnings_more,
            changed,
        })
    });
    put_kept(agent, &input.target, kept);
    out
}

// ---------------------------------------------------------------- sheets

/// `observe_screenshot` with `views`: each tile drawn as a screenshot draws it, then tiled
/// under labels into one PNG. Tiles are drawn in tick order (a `scene` target is stepped
/// forward between them) and placed in the order given.
pub(crate) fn sheet(agent: &mut Agent, input: ScreenshotInput) -> Result<ScreenshotOutput, Errors> {
    let size = parse_size(input.size.as_deref().unwrap_or("320x180"))?;
    let msaa = input.msaa.unwrap_or(4);
    let views = &input.views;
    let bad =
        |m: String, fix: &str| -> Errors { Diagnostic::error(crate::codes::BAD_INPUT, m).fix(fix).into() };
    if views.len() > MAX_TILES || size.0 > 2048 || size.1 > 2048 {
        return Err(bad(
            format!("{} tiles of {}x{}", views.len(), size.0, size.1),
            "draw at most 16 tiles, each at most 2048x2048",
        ));
    }
    let n = views.len() as u32;
    let columns = input
        .columns
        .unwrap_or_else(|| (1..=n).find(|c| c * c >= n).unwrap_or(1))
        .clamp(1, n.max(1));
    let scale = if size.1 >= 360 { 2 } else { 1 };
    if columns * size.0 > 8192 || n.div_ceil(columns) * (size.1 + 12 * scale) > 8192 {
        return Err(bad(
            "the sheet would be over 8192 pixels on a side".into(),
            "use smaller tiles or other `columns`",
        ));
    }
    let name = crate::observe::shot_label(&input.target);
    let read_only = agent.read_only();
    let session = input.target.session.is_some();
    let mut kept = match &input.target.session {
        Some(id) => crate::session::get_mut(agent, id)?.view.take(),
        None => None,
    };
    let wanted = input.out;
    let out = with_world(agent, &input.target, |agent, sim, scene| {
        let start = sim.tick();
        let out = wanted.unwrap_or_else(|| format!(".sproutyard/sheets/{name}-t{start}.png"));
        crate::observe::check_out(read_only, &out)?;
        let mut order: Vec<usize> = (0..views.len()).collect();
        order.sort_by_key(|&i| (views[i].tick.unwrap_or(start), i));
        let mut tiles = vec![Vec::new(); views.len()];
        let mut labels = vec![String::new(); views.len()];
        let (mut gpu, mut ms) = (String::new(), 0.0);
        for i in order {
            let v = views[i];
            let tick = v.tick.unwrap_or(start);
            if tick < sim.tick() {
                return Err(bad(
                    format!(
                        "tile {i} asks for tick {tick}, before the world's tick {}",
                        sim.tick()
                    ),
                    "ask for ticks at or after the target's `ticks`",
                ));
            }
            if tick > sim.tick() {
                if session {
                    return Err(bad(
                        format!("tile {i} asks for tick {tick}; a session is drawn at its own tick"),
                        "use a `scene` target with `ticks`, or step the session first",
                    ));
                }
                sim.run(tick - sim.tick());
            }
            let ((pixels, cam), t, g) = with_kept(
                agent,
                sim,
                scene,
                v.camera,
                (size, msaa),
                &mut kept,
                |gpu, off, frame| {
                    let cam = engine_render::gpu::pick_camera(&frame, v.camera)?.entity;
                    render_debug(gpu, off, frame, (v.camera, v.view.debug()))?;
                    Ok((off.read_pixels(gpu)?, cam))
                },
            )
            .map_err(|e| e.with_file(scene))?;
            let view = v.view.debug().map_or("lit", DebugView::name);
            labels[i] = format!("{view} c{cam} t{tick}");
            tiles[i] = pixels;
            ms += t;
            gpu = g;
        }
        let (pixels, w, h) = compose(&tiles, &labels, size, columns, scale);
        let png = engine_render::assets::encode_png(w, h, &pixels);
        let path = agent.resolve(&out)?;
        crate::write_atomic(&path, &out, &png)?;
        Ok(ScreenshotOutput {
            path: out,
            width: w,
            height: h,
            tick: start,
            sha256: sha256_hex(&png),
            state_hash: sim.state_hash(),
            gpu,
            render_ms: round(ms, 3),
            labels: None,
            debug: None,
            tiles: labels,
        })
    });
    if let Some(id) = &input.target.session
        && let Ok(s) = crate::session::get_mut(agent, id)
    {
        s.view = kept;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const W: u32 = 64;
    const H: u32 = 32;

    fn fill(rgb: [u8; 3]) -> Vec<u8> {
        [rgb[0], rgb[1], rgb[2], 255].repeat((W * H) as usize)
    }

    fn put(px: &mut [u8], r: [u32; 4], rgb: [u8; 3]) {
        for y in r[1]..r[3] {
            for x in r[0]..r[2] {
                let i = ((y * W + x) * 4) as usize;
                px[i..i + 4].copy_from_slice(&[rgb[0], rgb[1], rgb[2], 255]);
            }
        }
    }

    fn codes_of(a: &Analysis) -> Vec<&str> {
        a.warnings.iter().map(|w| w.code.as_str()).collect()
    }

    fn analyse_plain(lit: &[u8], ids: Option<&[u8]>, chosen: &[u64], texts: &[TextBox]) -> Analysis {
        analyse(lit, ids, chosen, texts, (W, H), &LookLimits::default())
    }

    #[test]
    fn id_colours_read_back_through_small_errors_and_reject_the_background() {
        for i in [0, 1, 7, 8, 63, 64, 300, ID_COLOURS - 1] {
            let c = id_colour(i);
            for d in [-3i16, 0, 3] {
                let p = c.map(|v| (i16::from(v) + d).clamp(0, 255) as u8);
                assert_eq!(id_of(&[p[0], p[1], p[2], 255]), Some(i), "{i} {d}");
            }
        }
        assert_eq!(id_of(&[0, 0, 0, 255]), None);
        assert_eq!(id_of(&[255, 255, 255, 255]), None);
        // Halfway between two levels is a blend, not an entry.
        assert_eq!(id_of(&[32, 16, 16, 255]), None);
    }

    #[test]
    fn a_black_frame_raises_black_frame_only() {
        let a = analyse_plain(&fill([0, 0, 0]), None, &[], &[]);
        assert_eq!(codes_of(&a), [codes::BLACK_FRAME]);
        assert_eq!(a.clipped, [1.0, 0.0]);
        assert_eq!(a.brightness, [0.0, 0.0]);
    }

    #[test]
    fn a_blown_out_frame_raises_blown_out_only() {
        let mut px = fill([255, 255, 255]);
        put(&mut px, [0, 0, W, 4], [120, 90, 60]);
        let a = analyse_plain(&px, None, &[], &[]);
        assert_eq!(codes_of(&a), [codes::BLOWN_OUT]);
        assert_eq!(a.colours[0].hex, "#ffffff");
        assert_eq!(a.colours[0].share, 0.875);
    }

    #[test]
    fn a_frame_of_one_colour_with_nothing_in_it_is_flat() {
        let a = analyse_plain(&fill([90, 120, 200]), None, &[], &[]);
        assert_eq!(codes_of(&a), [codes::FLAT_COLOUR]);
        assert_eq!(a.colours.len(), 1);
    }

    #[test]
    fn a_tiny_object_raises_tiny_object_only_and_is_measured() {
        let mut lit = fill([40, 40, 40]);
        let mut ids = fill([0, 0, 0]);
        let big = [0, 20, W, H];
        let small = [30, 5, 34, 9];
        put(&mut lit, big, [120, 120, 120]);
        put(&mut ids, big, id_colour(0));
        put(&mut lit, small, [250, 250, 250]);
        put(&mut ids, small, id_colour(1));
        let a = analyse_plain(&lit, Some(&ids), &[7, 9], &[]);
        assert_eq!(codes_of(&a), [codes::TINY_OBJECT]);
        assert_eq!(a.warnings[0].id, Some(9));
        assert_eq!(a.warnings[0].value, 16.0);
        assert_eq!(a.entities.len(), 2);
        assert_eq!((a.entities[0].id, a.entities[0].px), (7, 768));
        assert_eq!(a.entities[1].rect, small);
        assert!(
            a.entities[1].contrast.is_some_and(|c| c > 10.0),
            "{:?}",
            a.entities[1]
        );
    }

    #[test]
    fn an_object_like_its_surroundings_is_low_contrast() {
        let mut lit = fill([100, 100, 100]);
        let mut ids = fill([0, 0, 0]);
        let r = [10, 4, 30, 24];
        put(&mut lit, r, [104, 104, 104]);
        put(&mut ids, r, id_colour(0));
        let a = analyse_plain(&lit, Some(&ids), &[3], &[]);
        assert_eq!(codes_of(&a), [codes::LOW_CONTRAST]);
        assert_eq!(a.warnings[0].id, Some(3));
    }

    fn grey(v: f32) -> [f32; 4] {
        [v, v, v, 1.0]
    }

    #[test]
    fn low_contrast_text_raises_low_contrast_only() {
        let bg = srgb_byte(0.5);
        let ink = srgb_byte(0.56);
        let mut lit = fill([bg; 3]);
        put(&mut lit, [4, 4, 20, 20], [ink; 3]);
        let text = TextBox {
            id: 5,
            rect: [2.0, 2.0, 40.0, 26.0],
            px: 24.0,
            colour: grey(0.56),
        };
        let a = analyse_plain(&lit, None, &[], &[text]);
        assert_eq!(codes_of(&a), [codes::LOW_CONTRAST]);
        assert_eq!(a.texts[0].id, 5);
        assert!(a.texts[0].contrast < 1.2, "{:?}", a.texts);
    }

    #[test]
    fn small_clear_text_is_too_small_and_white_on_black_is_full_contrast() {
        let mut lit = fill([0, 0, 40]);
        put(&mut lit, [4, 4, 20, 10], [255, 255, 255]);
        let text = TextBox {
            id: 2,
            rect: [2.0, 2.0, 40.0, 12.0],
            px: 8.0,
            colour: grey(1.0),
        };
        let a = analyse_plain(&lit, None, &[], &[text]);
        assert_eq!(codes_of(&a), [codes::TEXT_TOO_SMALL]);
        assert!(a.texts[0].contrast > 15.0, "{:?}", a.texts);
    }

    #[test]
    fn contrast_ratio_follows_wcag() {
        assert_eq!(contrast_ratio(1.0, 0.0), 21.0);
        assert_eq!(contrast_ratio(0.3, 0.3), 1.0);
        assert_eq!(contrast_ratio(0.0, 1.0), contrast_ratio(1.0, 0.0));
    }

    #[test]
    fn changed_regions_merge_neighbours_and_sort_largest_first() {
        let a = fill([10, 10, 10]);
        let mut b = a.clone();
        // Two touching blocks across a cell edge are one region; a far pixel is another.
        put(&mut b, [10, 10, 20, 14], [200, 10, 10]);
        put(&mut b, [20, 12, 24, 20], [200, 10, 10]);
        put(&mut b, [60, 1, 61, 2], [10, 200, 10]);
        // Under the threshold: not a change.
        put(&mut b, [0, 30, 5, 32], [20, 20, 20]);
        let (share, regions, more) = changed(&a, &b, (W, H), 8);
        assert_eq!(regions, vec![[10, 10, 24, 20], [60, 1, 61, 2]]);
        assert_eq!(more, 0);
        assert_eq!(share, round(73.0 / (W * H) as f64, 4));
        let (_, one, more) = changed(&a, &b, (W, H), 1);
        assert_eq!((one.len(), more), (1, 1));
        let (same, none, _) = changed(&a, &a, (W, H), 8);
        assert_eq!((same, none.len()), (0.0, 0));
    }

    #[test]
    fn a_sheet_tiles_in_order_under_labels() {
        let red = [200u8, 0, 0, 255].repeat(16 * 8);
        let blue = [0u8, 0, 200, 255].repeat(16 * 8);
        let labels = vec!["A".to_string(), "B".to_string(), "C".to_string()];
        let (px, w, h) = compose(&[red.clone(), blue, red], &labels, (16, 8), 2, 1);
        let strip = 8 + 4;
        assert_eq!((w, h), (32, 2 * (strip + 8)));
        let at = |x: u32, y: u32| px[((y * w + x) * 4) as usize..((y * w + x) * 4 + 4) as usize].to_vec();
        assert_eq!(at(0, strip), [200, 0, 0, 255]);
        assert_eq!(at(16, strip), [0, 0, 200, 255]);
        assert_eq!(at(0, 2 * strip + 8), [200, 0, 0, 255]);
        // The empty fourth place stays dark.
        assert_eq!(at(20, 2 * strip + 10), [24, 24, 24, 255]);
        // Some label pixels are white, none outside the strips.
        let white = (0..h)
            .flat_map(|y| (0..w).map(move |x| (x, y)))
            .filter(|&(x, y)| at(x, y) == [255, 255, 255, 255])
            .collect::<Vec<_>>();
        assert!(!white.is_empty());
        assert!(white.iter().all(|&(_, y)| y % (strip + 8) < strip), "{white:?}");
    }

    #[test]
    fn a_full_look_answer_stays_under_2kb() {
        let long = "x".repeat(NAME_CHARS);
        let out = LookOutput {
            tick: u64::from(u32::MAX),
            camera: 1_000_000,
            brightness: [0.123, 0.456],
            clipped: [0.123, 0.456],
            colours: (0..5)
                .map(|_| ColourShare {
                    hex: "#aabbcc".into(),
                    share: 0.123,
                })
                .collect(),
            entities: EntityPage {
                total: 10_000,
                uncounted: 9_488,
                items: (0..DEFAULT_ENTITIES as u64)
                    .map(|i| EntityLook {
                        id: 1_000_000 + i,
                        name: Some(long.clone()),
                        px: 230_400,
                        rect: [1280, 720, 1280, 720],
                        contrast: Some(12.34),
                    })
                    .collect(),
                next_offset: Some(6),
            },
            texts: (0..TEXTS_SHOWN as u64)
                .map(|i| TextLook {
                    id: 1_000_000 + i,
                    px: 123.4,
                    contrast: 12.34,
                })
                .collect(),
            texts_more: 100,
            warnings: (0..WARNINGS_SHOWN as u64)
                .map(|i| Warning {
                    code: codes::TEXT_TOO_SMALL.into(),
                    id: Some(1_000_000 + i),
                    value: 12.34,
                    limit: 12.34,
                })
                .collect(),
            warnings_more: 100,
            changed: Some(Changed {
                passed: false,
                share: 0.1234,
                mean: 12.345,
                regions: vec![[1280, 720, 1280, 720]; REGIONS_SHOWN],
                more: 100,
            }),
        };
        let bytes = serde_json::to_string(&out).map(|s| s.len()).unwrap_or(usize::MAX);
        assert!(bytes <= 2048, "{bytes} bytes");
    }
}
