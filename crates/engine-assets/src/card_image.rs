//! The picture of the engine's start card (decision 0940): "Made with <engine name>" under a
//! small sprout mark, on a dark ground.
//!
//! Painted on the CPU into an [`Image`] the size of its target (a window, a headset's card
//! layer), so a window and a headset show the same picture and the picture is checked without
//! a GPU. Painting a 1280 x 720 card takes a few milliseconds, once per card.
//!
//! Ownership: [`paint`] returns the only copy of the pixels; nothing is cached. The font is
//! the embedded `builtin:sans` (static bytes), parsed once per call and dropped on return.

use crate::Image;

/// The card's ground (sRGB bytes); the renderer clears to it before the picture fades in.
pub const GROUND: [u8; 3] = [0x0c, 0x10, 0x0e];
const STEM: [u8; 3] = [0x5f, 0xbf, 0x6a];
const LEAF: [u8; 3] = [0x8e, 0xe0, 0x8f];
const SMALL_TEXT: [u8; 3] = [0x8a, 0x94, 0x8e];
const NAME_TEXT: [u8; 3] = [0xf2, 0xf5, 0xf0];

/// The layout is drawn for a target this tall and scaled to the real one.
const DESIGN_H: f32 = 720.0;
/// The name never runs wider than this share of the card.
const MOST_WIDTH: f32 = 0.8;

/// A rectangle turned about its centre: centre, size, and turn in degrees (positive turns
/// counter-clockwise on screen, y down).
struct Bar {
    centre: (f32, f32),
    size: (f32, f32),
    turn: f32,
    color: [u8; 3],
}

/// Paints the card for a `width` x `height` target with `name` as the engine's name.
pub fn paint(width: u32, height: u32, name: &str) -> Result<Image, String> {
    let (w, h) = (width.max(1), height.max(1));
    let rgba = [GROUND[0], GROUND[1], GROUND[2], 255].repeat(w as usize * h as usize);
    let mut img = Image {
        width: w,
        height: h,
        rgba,
        srgb: true,
    };
    // Layout units are pixels of a 720-pixel-tall card, measured from the centre.
    let k = h as f32 / DESIGN_H;
    let (cx, cy) = (w as f32 / 2.0, h as f32 / 2.0);
    let at = |x: f32, y: f32| (cx + x * k, cy + y * k);
    // The sprout: a stem on a strip of ground, a leaf to each side of its top.
    let s = 1.6 * k;
    let base = at(0.0, -25.0).1;
    let bars = [
        Bar {
            centre: (cx, base - 23.0 * s),
            size: (6.0 * s, 46.0 * s),
            turn: 0.0,
            color: STEM,
        },
        Bar {
            centre: (cx, base + 2.0 * s),
            size: (44.0 * s, 4.0 * s),
            turn: 0.0,
            color: STEM,
        },
        Bar {
            centre: (cx - 13.0 * s, base - 50.0 * s),
            size: (26.0 * s, 12.0 * s),
            turn: -28.0,
            color: LEAF,
        },
        Bar {
            centre: (cx + 13.0 * s, base - 58.0 * s),
            size: (26.0 * s, 12.0 * s),
            turn: 28.0,
            color: LEAF,
        },
    ];
    for bar in &bars {
        fill_bar(&mut img, bar);
    }
    let font = sans()?;
    text(
        &mut img,
        font,
        "Made with",
        28.0 * k,
        (cx, at(0.0, 47.0).1),
        SMALL_TEXT,
    );
    // A long name gets smaller rather than running off the card.
    let mut size = 72.0 * k;
    let most = w as f32 * MOST_WIDTH;
    let wide = text_width(font, name, size);
    if wide > most {
        size *= most / wide;
    }
    text(&mut img, font, name, size, (cx, at(0.0, 125.0).1), NAME_TEXT);
    Ok(img)
}

/// What a scene's loading card shows in a headset (decision 0918), in sRGB bytes: the same
/// parts a window draws (`engine_render::loading`), painted into one picture.
pub struct LoadingLook<'a> {
    /// The card's ground.
    pub background: [u8; 3],
    /// The bar's colour; its track is the same colour a quarter over the ground.
    pub bar: [u8; 3],
    /// The scene's picture, stretched over the whole card as a window stretches it.
    pub image: Option<&'a Image>,
    /// The tip line under the picture, over the bar.
    pub tip: Option<&'a str>,
}

/// The bar's rows and columns on a `width` x `height` loading picture: a quarter of the
/// width, centred, an eighth of the height above the bottom.
pub fn loading_bar_rect(width: u32, height: u32) -> (u32, u32, u32, u32) {
    let (w, h) = (width.max(1), height.max(1));
    let bar_w = (w / 4).max(1);
    let bar_h = (h / 120).max(2);
    let x0 = (w - bar_w) / 2;
    let y0 = h - h / 8 - bar_h;
    (x0, y0, x0 + bar_w, y0 + bar_h)
}

/// Paints a loading picture for a `width` x `height` target; the bar starts empty
/// ([`paint_loading_bar`] fills it).
pub fn paint_loading(width: u32, height: u32, look: &LoadingLook) -> Result<Image, String> {
    let (w, h) = (width.max(1), height.max(1));
    let g = look.background;
    let mut img = Image {
        width: w,
        height: h,
        rgba: [g[0], g[1], g[2], 255].repeat(w as usize * h as usize),
        srgb: true,
    };
    if let Some(pic) = look.image.filter(|p| p.width > 0 && p.height > 0) {
        stretch_over(&mut img, pic);
    }
    if let Some(tip) = look.tip.filter(|t| !t.is_empty()) {
        let font = sans()?;
        let (_, y0, _, _) = loading_bar_rect(w, h);
        let mut size = 28.0 * h as f32 / DESIGN_H;
        let most = w as f32 * MOST_WIDTH;
        let wide = text_width(font, tip, size);
        if wide > most {
            size *= most / wide;
        }
        text(
            &mut img,
            font,
            tip,
            size,
            (w as f32 / 2.0, y0 as f32 - size),
            look.bar,
        );
    }
    paint_loading_bar(&mut img, 0.0, look);
    Ok(img)
}

/// The built-in sans font, read once per process (decision 0919): reading it took most of
/// the time a loading picture took to paint, in the first frame of a loading. One font, kept
/// for the process.
fn sans() -> Result<&'static fontdue::Font, String> {
    static SANS: std::sync::OnceLock<Result<fontdue::Font, String>> = std::sync::OnceLock::new();
    SANS.get_or_init(|| {
        let bytes =
            crate::text::builtin_font(crate::text::BUILTIN_SANS).ok_or("the built-in font is missing")?;
        fontdue::Font::from_bytes(bytes, fontdue::FontSettings::default())
            .map_err(|e| format!("cannot read the built-in font: {e}"))
    })
    .as_ref()
    .map_err(String::clone)
}

/// Paints the bar of a loading picture at `progress` (0 to 1) and returns the first row and
/// the number of rows it covers, so only they are uploaded again.
pub fn paint_loading_bar(img: &mut Image, progress: f32, look: &LoadingLook) -> (u32, u32) {
    let (x0, y0, x1, y1) = loading_bar_rect(img.width, img.height);
    let fill_to = x0 + ((x1 - x0) as f32 * progress.clamp(0.0, 1.0)).round() as u32;
    let mut track = look.background;
    for (t, b) in track.iter_mut().zip(look.bar) {
        *t = (f32::from(*t) + (f32::from(b) - f32::from(*t)) * 0.25).round() as u8;
    }
    for y in y0..y1 {
        for x in x0..x1 {
            let c = if x < fill_to { look.bar } else { track };
            let i = (y as usize * img.width as usize + x as usize) * 4;
            img.rgba[i..i + 3].copy_from_slice(&c);
            img.rgba[i + 3] = 255;
        }
    }
    (y0, y1 - y0)
}

/// `pic` stretched over the whole of `img` (nearest texel), blended by its alpha.
fn stretch_over(img: &mut Image, pic: &Image) {
    let (w, h) = (img.width as usize, img.height as usize);
    let (pw, ph) = (pic.width as usize, pic.height as usize);
    if pic.rgba.len() < pw * ph * 4 {
        return;
    }
    for y in 0..h {
        let py = (y * ph / h).min(ph - 1);
        for x in 0..w {
            let px = (x * pw / w).min(pw - 1);
            let s = (py * pw + px) * 4;
            let src = [pic.rgba[s], pic.rgba[s + 1], pic.rgba[s + 2]];
            blend(img, (y * w + x) * 4, src, f32::from(pic.rgba[s + 3]) / 255.0);
        }
    }
}

/// A linear-light colour channel (0 to 1) as an sRGB byte.
pub fn srgb_byte(linear: f32) -> u8 {
    let c = linear.clamp(0.0, 1.0);
    let s = if c <= 0.003_130_8 {
        c * 12.92
    } else {
        1.055 * c.powf(1.0 / 2.4) - 0.055
    };
    (s * 255.0).round() as u8
}

/// Blends `color` at `cover` (0 to 1) over the pixel at `i` (sRGB bytes: the card is flat
/// colours, so blending in sRGB is close enough and keeps this integer-cheap).
fn blend(img: &mut Image, i: usize, color: [u8; 3], cover: f32) {
    let a = cover.clamp(0.0, 1.0);
    for c in 0..3 {
        let d = f32::from(img.rgba[i + c]);
        img.rgba[i + c] = (d + (f32::from(color[c]) - d) * a).round() as u8;
    }
}

/// Fills a turned rectangle, 4 x 4 samples per pixel at its edges.
fn fill_bar(img: &mut Image, bar: &Bar) {
    let (sin, cos) = bar.turn.to_radians().sin_cos();
    let (hw, hh) = (bar.size.0 / 2.0, bar.size.1 / 2.0);
    let reach = hw.hypot(hh);
    let (x0, x1) = clamp_span(bar.centre.0 - reach, bar.centre.0 + reach, img.width);
    let (y0, y1) = clamp_span(bar.centre.1 - reach, bar.centre.1 + reach, img.height);
    // Into the bar's own frame: the turn undone (y down, so counter-clockwise on screen is a
    // negative angle in the usual maths frame).
    let inside = |x: f32, y: f32| {
        let (dx, dy) = (x - bar.centre.0, y - bar.centre.1);
        let u = dx * cos - dy * sin;
        let v = dx * sin + dy * cos;
        u.abs() <= hw && v.abs() <= hh
    };
    for y in y0..y1 {
        for x in x0..x1 {
            let mut hits = 0u32;
            for sy in 0..4 {
                for sx in 0..4 {
                    let px = x as f32 + (sx as f32 + 0.5) / 4.0;
                    let py = y as f32 + (sy as f32 + 0.5) / 4.0;
                    hits += u32::from(inside(px, py));
                }
            }
            if hits > 0 {
                let i = (y as usize * img.width as usize + x as usize) * 4;
                blend(img, i, bar.color, hits as f32 / 16.0);
            }
        }
    }
}

/// Whole pixels from `a` to `b`, kept inside `0..limit`.
fn clamp_span(a: f32, b: f32, limit: u32) -> (u32, u32) {
    let lo = a.floor().max(0.0) as u32;
    let hi = (b.ceil().max(0.0) as u32).min(limit);
    (lo.min(hi), hi)
}

fn text_width(font: &fontdue::Font, s: &str, size: f32) -> f32 {
    let mut wide = 0.0;
    let mut prev: Option<char> = None;
    for c in s.chars() {
        if let Some(p) = prev {
            wide += font.horizontal_kern(p, c, size).unwrap_or(0.0);
        }
        wide += font.metrics(c, size).advance_width;
        prev = Some(c);
    }
    wide
}

/// One line of `s` at `size` pixels per em, centred on `centre.0`, baseline at `centre.1`.
fn text(img: &mut Image, font: &fontdue::Font, s: &str, size: f32, centre: (f32, f32), color: [u8; 3]) {
    let mut pen = centre.0 - text_width(font, s, size) / 2.0;
    let baseline = centre.1;
    let mut prev: Option<char> = None;
    for c in s.chars() {
        if let Some(p) = prev {
            pen += font.horizontal_kern(p, c, size).unwrap_or(0.0);
        }
        let (m, cover) = font.rasterize(c, size);
        let left = (pen + m.xmin as f32).round() as i64;
        let top = (baseline - m.ymin as f32 - m.height as f32).round() as i64;
        for gy in 0..m.height {
            for gx in 0..m.width {
                let (x, y) = (left + gx as i64, top + gy as i64);
                if x < 0 || y < 0 || x >= i64::from(img.width) || y >= i64::from(img.height) {
                    continue;
                }
                let a = cover[gy * m.width + gx];
                if a > 0 {
                    let i = (y as usize * img.width as usize + x as usize) * 4;
                    blend(img, i, color, f32::from(a) / 255.0);
                }
            }
        }
        pen += m.advance_width;
        prev = Some(c);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn px(img: &Image, x: u32, y: u32) -> [u8; 3] {
        let i = ((y * img.width + x) * 4) as usize;
        [img.rgba[i], img.rgba[i + 1], img.rgba[i + 2]]
    }

    /// Rows that hold any pixel brighter than the ground.
    fn lit_rows(img: &Image) -> Vec<u32> {
        (0..img.height)
            .filter(|&y| (0..img.width).any(|x| px(img, x, y)[1] > GROUND[1] + 40))
            .collect()
    }

    #[test]
    fn the_loading_picture_has_its_ground_picture_tip_and_a_bar_that_fills() {
        let look = LoadingLook {
            background: [10, 20, 30],
            bar: [250, 250, 250],
            image: None,
            tip: Some("Press the trigger to jump"),
        };
        let mut img = paint_loading(1280, 720, &look).unwrap();
        assert_eq!(px(&img, 0, 0), [10, 20, 30]);
        let (x0, y0, x1, y1) = loading_bar_rect(1280, 720);
        assert_eq!((x0, x1), (480, 800));
        assert!(y1 > y0 && y1 < 720 - 80);
        // Empty: all track; the tip's ink is above the bar.
        assert_eq!(px(&img, x0 + 2, y0), [70, 78, 85]);
        assert!((0..1280).any(|x| px(&img, x, y0 - 30)[0] > 128));
        let (first, rows) = paint_loading_bar(&mut img, 0.5, &look);
        assert_eq!((first, rows), (y0, y1 - y0));
        assert_eq!(px(&img, x0 + 2, y0), [250, 250, 250]);
        assert_eq!(px(&img, x1 - 2, y0), [70, 78, 85]);
        // A picture is stretched over the whole card, its alpha blended.
        let pic = Image {
            width: 2,
            height: 1,
            rgba: vec![255, 0, 0, 255, 0, 0, 255, 0],
            srgb: true,
        };
        let with = LoadingLook {
            image: Some(&pic),
            tip: None,
            ..look
        };
        let img = paint_loading(64, 36, &with).unwrap();
        assert_eq!(px(&img, 1, 1), [255, 0, 0]);
        assert_eq!(px(&img, 60, 1), [10, 20, 30], "a clear texel shows the ground");
        assert_eq!(srgb_byte(1.0), 255);
        assert_eq!(srgb_byte(0.0), 0);
        assert_eq!(srgb_byte(0.2158), 128);
    }

    #[test]
    fn the_card_is_the_target_size_on_its_ground() {
        let img = paint(320, 180, "Sproutyard").unwrap();
        assert_eq!((img.width, img.height), (320, 180));
        assert_eq!(img.rgba.len(), 320 * 180 * 4);
        assert!(img.srgb);
        assert_eq!(px(&img, 0, 0), GROUND);
        assert_eq!(px(&img, 319, 179), GROUND);
    }

    #[test]
    fn the_mark_and_both_lines_are_drawn_and_centred() {
        let img = paint(1280, 720, "Sproutyard").unwrap();
        // The stem's middle is stem green.
        assert_eq!(px(&img, 640, 295), STEM);
        let rows = lit_rows(&img);
        // Mark, then "Made with", then the name: from about 220 to 500 rows down, so the
        // whole sits a little above the middle.
        assert!(
            rows.first().is_some_and(|&y| (210..240).contains(&y)),
            "{:?}",
            rows.first()
        );
        assert!(
            rows.last().is_some_and(|&y| (480..510).contains(&y)),
            "{:?}",
            rows.last()
        );
        // The name's ink is centred within a few pixels.
        let lit: Vec<u32> = (0..1280)
            .filter(|&x| (400..500).any(|y| px(&img, x, y)[0] > 128))
            .collect();
        let (a, b) = (lit[0], lit[lit.len() - 1]);
        assert!(((a + b) as i32 / 2 - 640).abs() < 6, "{a}..{b}");
    }

    #[test]
    fn the_layout_scales_with_the_target_height() {
        let small = paint(640, 360, "Sproutyard").unwrap();
        let big = paint(1280, 720, "Sproutyard").unwrap();
        let (s, b) = (lit_rows(&small), lit_rows(&big));
        let span = |r: &[u32]| r[r.len() - 1] - r[0];
        let ratio = span(&b) as f32 / span(&s) as f32;
        assert!((ratio - 2.0).abs() < 0.1, "{ratio}");
    }

    #[test]
    fn a_long_name_stays_on_the_card() {
        let img = paint(640, 360, "A Very Long Engine Name Indeed").unwrap();
        let y = 232;
        let lit: Vec<u32> = (0..640).filter(|&x| px(&img, x, y)[0] > 128).collect();
        assert!(!lit.is_empty());
        assert!(
            lit[0] >= 640 / 10 - 2 && lit[lit.len() - 1] <= 640 - 640 / 10 + 2,
            "{lit:?}"
        );
    }
}
