//! Pad button pictures drawn inside text (decision 0757, roadmap INP-1 and KIT-16).
//!
//! A prompt set is a small JSON file named `*.prompts.json` that maps pad button names to PNG
//! files beside it. A scene adds it to a text font list like any font (`UiFontDefault`, or
//! `UiTextStyle::font`); [`crate::text::Fonts`] then draws the private-use character of each
//! button ([`pad_prompt_char`]) as that picture. The input host writes those characters into
//! `{bind:..}` labels when a prompt set is in use, so a prompt shows the button the player
//! has to press.
//!
//! Ownership: [`load`] reads the files and returns plain [`Picture`]s (one byte per pixel,
//! the PNG's alpha) that the caller owns; nothing keeps the files open. A picture is drawn as
//! a distance field, so it takes the text colour: use the outline variants of a prompt pack,
//! whose buttons keep their letter as a gap in the ring.

use std::path::Path;

/// First private-use character of the pad prompts.
pub const PROMPT_FIRST: u32 = 0xE000;
/// Pad button and stick names a set may picture, in character order: the name at index `i` is
/// the character `U+E000 + i`. (`engine-input` keeps the same list for its labels; a test
/// in `engine-agent`, which sees both, holds the two equal.)
pub const PAD_PROMPTS: [&str; 18] = [
    "South",
    "East",
    "West",
    "North",
    "LeftTrigger",
    "RightTrigger",
    "LeftTrigger2",
    "RightTrigger2",
    "LeftThumb",
    "RightThumb",
    "Select",
    "Start",
    "DPadUp",
    "DPadDown",
    "DPadLeft",
    "DPadRight",
    "LeftStick",
    "RightStick",
];
/// The file suffix that makes a font name a prompt set.
pub const SET_SUFFIX: &str = ".prompts.json";
/// Largest picture file read (bytes) and side (pixels); bigger ones are reported and skipped.
const MAX_FILE: usize = 1 << 20;
const MAX_SIDE: u32 = 1024;

/// The character that draws pad button `name`.
pub fn pad_prompt_char(name: &str) -> Option<char> {
    let i = PAD_PROMPTS.iter().position(|n| *n == name)?;
    char::from_u32(PROMPT_FIRST + i as u32)
}

/// One picture: coverage per pixel, row by row from the top.
#[derive(Debug, Clone, PartialEq)]
pub struct Picture {
    pub ch: char,
    pub width: u32,
    pub height: u32,
    pub coverage: Vec<u8>,
}

/// Reads the set `file` (inside `base_dir`) and every picture it names. A picture that cannot be
/// read goes to the second list with its reason; the rest still load. A file that is not a
/// prompt set is an error.
pub fn load(file: &str, base_dir: &Path) -> Result<(Vec<Picture>, Vec<String>), String> {
    let path = base_dir.join(file);
    let text = engine_host::files::read_to_string(&path).map_err(|e| format!("cannot read {file}: {e}"))?;
    let v: serde_json::Value = serde_json::from_str(&text).map_err(|e| format!("{file}: {e}"))?;
    if v["format"] != "sproutyard.prompts" || v["version"] != 1 {
        return Err(format!(
            "{file} is not a prompt set (format sproutyard.prompts, version 1)"
        ));
    }
    let pad = v["pad"]
        .as_object()
        .ok_or_else(|| format!("{file}: \"pad\" must map button names to PNG files"))?;
    let dir = path.parent().unwrap_or(base_dir);
    let mut pictures = Vec::new();
    let mut problems = Vec::new();
    for (name, png_file) in pad {
        let Some(ch) = pad_prompt_char(name) else {
            problems.push(format!("{file}: unknown pad button {name}"));
            continue;
        };
        let Some(png_file) = png_file.as_str() else {
            problems.push(format!("{file}: {name} must be a file name"));
            continue;
        };
        match read_picture(&dir.join(png_file), ch) {
            Ok(p) => pictures.push(p),
            Err(e) => problems.push(format!("{file}: {name}: {e}")),
        }
    }
    Ok((pictures, problems))
}

fn read_picture(path: &Path, ch: char) -> Result<Picture, String> {
    let bytes = engine_host::files::read(path).map_err(|e| format!("cannot read {}: {e}", path.display()))?;
    if bytes.len() > MAX_FILE {
        return Err(format!("{} is over {MAX_FILE} bytes", path.display()));
    }
    decode_coverage(&bytes, ch)
}

/// A PNG's alpha as coverage; a picture without alpha uses its brightness.
pub fn decode_coverage(bytes: &[u8], ch: char) -> Result<Picture, String> {
    let mut decoder = png::Decoder::new(std::io::Cursor::new(bytes));
    decoder.set_transformations(png::Transformations::normalize_to_color8());
    let mut reader = decoder.read_info().map_err(|e| e.to_string())?;
    let (w, h) = (reader.info().width, reader.info().height);
    if w == 0 || h == 0 || w > MAX_SIDE || h > MAX_SIDE {
        return Err(format!(
            "picture is {w} x {h}, wanted 1 to {MAX_SIDE} pixels a side"
        ));
    }
    let mut buf = vec![0; reader.output_buffer_size().ok_or("image too large")?];
    let info = reader.next_frame(&mut buf).map_err(|e| e.to_string())?;
    let pixels = &buf[..info.buffer_size()];
    let coverage: Vec<u8> = match info.color_type {
        png::ColorType::Rgba => pixels.as_chunks::<4>().0.iter().map(|p| p[3]).collect(),
        png::ColorType::GrayscaleAlpha => pixels.as_chunks::<2>().0.iter().map(|p| p[1]).collect(),
        png::ColorType::Rgb => pixels
            .as_chunks::<3>()
            .0
            .iter()
            .map(|p| ((u32::from(p[0]) + u32::from(p[1]) + u32::from(p[2])) / 3) as u8)
            .collect(),
        _ => pixels.to_vec(),
    };
    if coverage.len() != (w * h) as usize {
        return Err("unexpected pixel count".into());
    }
    Ok(Picture {
        ch,
        width: w,
        height: h,
        coverage,
    })
}

/// `src` scaled to `w` x `h` with bilinear sampling, for baking at the atlas size.
pub fn resample(src: &Picture, w: u32, h: u32) -> Vec<u8> {
    let mut out = vec![0u8; (w * h) as usize];
    let (sw, sh) = (src.width as f32, src.height as f32);
    let at = |x: i64, y: i64| -> f32 {
        let x = x.clamp(0, i64::from(src.width) - 1) as usize;
        let y = y.clamp(0, i64::from(src.height) - 1) as usize;
        f32::from(src.coverage[y * src.width as usize + x])
    };
    for y in 0..h {
        for x in 0..w {
            let fx = (x as f32 + 0.5) * sw / w as f32 - 0.5;
            let fy = (y as f32 + 0.5) * sh / h as f32 - 0.5;
            let (x0, y0) = (fx.floor(), fy.floor());
            let (tx, ty) = (fx - x0, fy - y0);
            let (x0, y0) = (x0 as i64, y0 as i64);
            let top = at(x0, y0) * (1.0 - tx) + at(x0 + 1, y0) * tx;
            let bottom = at(x0, y0 + 1) * (1.0 - tx) + at(x0 + 1, y0 + 1) * tx;
            out[(y * w + x) as usize] = (top * (1.0 - ty) + bottom * ty).round().clamp(0.0, 255.0) as u8;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn characters_follow_the_list() {
        assert_eq!(pad_prompt_char("South"), Some('\u{E000}'));
        assert_eq!(pad_prompt_char("RightStick"), Some('\u{E011}'));
        assert_eq!(pad_prompt_char("Nope"), None);
    }

    #[test]
    fn resample_keeps_a_flat_picture_flat() {
        let p = Picture {
            ch: 'a',
            width: 4,
            height: 4,
            coverage: vec![200; 16],
        };
        assert!(resample(&p, 7, 5).iter().all(|v| *v == 200));
    }
}
