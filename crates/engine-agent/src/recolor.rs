//! Free recoloring of existing art (decision 0749): a PNG, a `.gltf` or a `.glb` gets new
//! colors from a hue shift, saturation and value scales, a colorize target or exact color
//! swaps. No provider, no spend: the pixels or material factors are rewritten on the spot.
//!
//! Ownership: each call reads one file into a buffer this module owns, edits it in place and
//! writes the result once; nothing is kept between calls. PNG pixels are changed as stored
//! (sRGB bytes, alpha untouched); glTF factors are linear, so they go to sRGB and back.

use crate::{Agent, Op, codes, op};
use engine_core::{Diagnostic, Errors};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

pub(crate) fn ops() -> Vec<Op> {
    vec![op(
        "recolor_asset",
        "Recolor a PNG, .gltf or .glb at no cost (no generation): shift `hue` (degrees), scale \
         `saturation` and `value`, `colorize` to one color keeping light and dark, or `swap` exact \
         colors (placeholder dots to a palette). Writes `out`. A glTF's colors come from its \
         material factors; recolor its texture PNGs too.",
        true,
        recolor_asset,
    )]
}

fn bad(message: impl Into<String>, fix: impl Into<String>) -> Errors {
    Diagnostic::error(codes::BAD_INPUT, message).fix(fix).into()
}

/// Largest file read, in bytes.
const MAX_FILE: u64 = 256 * 1024 * 1024;

/// Replace one color by another before the other changes apply.
#[derive(Deserialize, JsonSchema, Clone, Debug)]
#[serde(deny_unknown_fields)]
pub struct Swap {
    /// `#rrggbb` to look for.
    pub from: String,
    /// `#rrggbb` to put there (alpha stays).
    pub to: String,
    /// Largest per-channel difference (0-255) that still counts as `from`. Default 0 (exact).
    #[serde(default)]
    pub tolerance: u8,
}

/// Input of `recolor_asset`.
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RecolorInput {
    /// A `.png`, `.gltf` or `.glb` of the project.
    pub path: String,
    /// File to write, same kind as `path`; may equal `path` to change it in place.
    pub out: String,
    /// Degrees to rotate every hue (-360 to 360).
    pub hue: Option<f32>,
    /// Saturation scale (0 grey, 1 same, above 1 stronger). Default 1.
    pub saturation: Option<f32>,
    /// Brightness scale (0 black, 1 same). Default 1.
    pub value: Option<f32>,
    /// `#rrggbb`: take this hue and saturation, keep each pixel's brightness. Applied before
    /// `hue`, `saturation` and `value`.
    pub colorize: Option<String>,
    /// Exact color swaps, tried first; a swapped pixel skips the other changes.
    #[serde(default)]
    pub swap: Vec<Swap>,
}

/// Result of `recolor_asset`.
#[derive(Serialize, JsonSchema, Debug)]
pub struct RecolorOutput {
    /// The file written.
    pub out: String,
    /// `png`, `gltf` or `glb`.
    pub kind: String,
    /// PNG: pixels changed. glTF: colors changed (base color and emissive factors).
    pub changed: usize,
    /// glTF: materials that also use a color texture, which this call did not touch.
    pub textured_materials: usize,
    /// What to do next, when something was left alone.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

/// A color change, parsed once from the input.
struct Plan {
    hue: f32,
    sat: f32,
    val: f32,
    colorize: Option<(f32, f32)>,
    swaps: Vec<([u8; 3], [u8; 3], u8)>,
}

fn parse_hex(text: &str) -> Result<[u8; 3], Errors> {
    let h = text.strip_prefix('#').unwrap_or(text);
    if h.len() != 6 || !h.is_ascii() {
        return Err(bad(
            format!("`{text}` is not a color"),
            "write colors as `#rrggbb`",
        ));
    }
    let mut out = [0u8; 3];
    for (i, o) in out.iter_mut().enumerate() {
        *o = u8::from_str_radix(&h[i * 2..i * 2 + 2], 16)
            .map_err(|_| bad(format!("`{text}` is not a color"), "write colors as `#rrggbb`"))?;
    }
    Ok(out)
}

impl Plan {
    fn new(input: &RecolorInput) -> Result<Self, Errors> {
        let (hue, sat, val) = (
            input.hue.unwrap_or(0.0),
            input.saturation.unwrap_or(1.0),
            input.value.unwrap_or(1.0),
        );
        if !(hue.is_finite() && sat.is_finite() && val.is_finite())
            || hue.abs() > 360.0
            || !(0.0..=16.0).contains(&sat)
            || !(0.0..=16.0).contains(&val)
        {
            return Err(bad(
                "`hue` must be within -360..360, `saturation` and `value` within 0..16",
                "use small values such as hue 120, saturation 1.2",
            ));
        }
        let colorize = match &input.colorize {
            Some(c) => {
                let (h, s, _) = rgb_to_hsv(parse_hex(c)?.map(|b| f32::from(b) / 255.0));
                Some((h, s))
            }
            None => None,
        };
        let mut swaps = Vec::with_capacity(input.swap.len());
        for s in &input.swap {
            swaps.push((parse_hex(&s.from)?, parse_hex(&s.to)?, s.tolerance));
        }
        let plan = Plan {
            hue,
            sat,
            val,
            colorize,
            swaps,
        };
        if !plan.has_global() && plan.swaps.is_empty() {
            return Err(bad(
                "nothing to change",
                "give `hue`, `saturation`, `value`, `colorize` or `swap`",
            ));
        }
        Ok(plan)
    }

    fn has_global(&self) -> bool {
        self.hue != 0.0 || self.sat != 1.0 || self.val != 1.0 || self.colorize.is_some()
    }

    /// The new color for `c` (components 0..1, display space), or `c` itself.
    fn apply(&self, c: [f32; 3]) -> [f32; 3] {
        if !self.has_global() {
            return c;
        }
        let (mut h, mut s, mut v) = rgb_to_hsv(c);
        if let Some((ch, cs)) = self.colorize {
            (h, s) = (ch, cs);
        }
        h = (h + self.hue).rem_euclid(360.0);
        s = (s * self.sat).clamp(0.0, 1.0);
        v = (v * self.val).clamp(0.0, 1.0);
        hsv_to_rgb(h, s, v)
    }

    /// One 8-bit pixel; true when it changed.
    fn pixel(&self, px: &mut [u8]) -> bool {
        let rgb = [px[0], px[1], px[2]];
        let new = if let Some((_, to, _)) = self
            .swaps
            .iter()
            .find(|(from, _, tol)| from.iter().zip(rgb).all(|(a, b)| a.abs_diff(b) <= *tol))
        {
            *to
        } else if self.has_global() {
            self.apply(rgb.map(|b| f32::from(b) / 255.0))
                .map(|f| (f * 255.0).round().clamp(0.0, 255.0) as u8)
        } else {
            rgb
        };
        let changed = new != rgb;
        px[..3].copy_from_slice(&new);
        changed
    }
}

fn rgb_to_hsv([r, g, b]: [f32; 3]) -> (f32, f32, f32) {
    let max = r.max(g).max(b);
    let d = max - r.min(g).min(b);
    let h = if d == 0.0 {
        0.0
    } else if max == r {
        60.0 * ((g - b) / d).rem_euclid(6.0)
    } else if max == g {
        60.0 * ((b - r) / d + 2.0)
    } else {
        60.0 * ((r - g) / d + 4.0)
    };
    (h, if max == 0.0 { 0.0 } else { d / max }, max)
}

fn hsv_to_rgb(h: f32, s: f32, v: f32) -> [f32; 3] {
    let c = v * s;
    let x = c * (1.0 - ((h / 60.0).rem_euclid(2.0) - 1.0).abs());
    let m = v - c;
    let (r, g, b) = match (h / 60.0) as u32 % 6 {
        0 => (c, x, 0.0),
        1 => (x, c, 0.0),
        2 => (0.0, c, x),
        3 => (0.0, x, c),
        4 => (x, 0.0, c),
        _ => (c, 0.0, x),
    };
    [r + m, g + m, b + m]
}

fn to_srgb(l: f32) -> f32 {
    if l <= 0.003_130_8 {
        l * 12.92
    } else {
        1.055 * l.powf(1.0 / 2.4) - 0.055
    }
}

fn to_linear(s: f32) -> f32 {
    if s <= 0.040_45 {
        s / 12.92
    } else {
        ((s + 0.055) / 1.055).powf(2.4)
    }
}

/// Changes the first three numbers of a glTF factor array (linear); true when it changed.
fn recolor_factor(plan: &Plan, factor: &mut Value) -> bool {
    let Some(arr) = factor.as_array_mut() else {
        return false;
    };
    let mut c = [0.0f32; 3];
    for (slot, v) in c.iter_mut().zip(arr.iter()) {
        let Some(f) = v.as_f64() else { return false };
        *slot = f as f32;
    }
    if arr.len() < 3 {
        return false;
    }
    let before = c.map(|l| (to_srgb(l.clamp(0.0, 1.0)) * 255.0).round() as u8);
    let mut px = [before[0], before[1], before[2], 255];
    if !plan.pixel(&mut px) {
        return false;
    }
    for (v, b) in arr.iter_mut().zip(px).take(3) {
        if let Some(n) = serde_json::Number::from_f64(f64::from(to_linear(f32::from(b) / 255.0))) {
            *v = Value::Number(n);
        }
    }
    true
}

/// Recolors the materials of a glTF document; returns (colors changed, textured materials).
fn recolor_gltf_json(plan: &Plan, doc: &mut Value) -> (usize, usize) {
    let (mut changed, mut textured) = (0, 0);
    let Some(materials) = doc.get_mut("materials").and_then(Value::as_array_mut) else {
        return (0, 0);
    };
    for m in materials {
        if let Some(p) = m.get_mut("pbrMetallicRoughness") {
            if p.get("baseColorTexture").is_some() {
                textured += 1;
            }
            if let Some(f) = p.get_mut("baseColorFactor") {
                changed += usize::from(recolor_factor(plan, f));
            } else if p.get("baseColorTexture").is_none() {
                // The default factor is white: a white material takes the swap or tint too.
                let mut f = serde_json::json!([1.0, 1.0, 1.0, 1.0]);
                if recolor_factor(plan, &mut f) {
                    p["baseColorFactor"] = f;
                    changed += 1;
                }
            }
        }
        if let Some(f) = m.get_mut("emissiveFactor") {
            changed += usize::from(recolor_factor(plan, f));
        }
    }
    (changed, textured)
}

/// Splits a `.glb` into its JSON chunk text and the chunks after it.
fn split_glb(bytes: &[u8]) -> Result<(&[u8], &[u8]), Errors> {
    let word = |at: usize| {
        bytes
            .get(at..at + 4)
            .and_then(|b| <[u8; 4]>::try_from(b).ok())
            .map(u32::from_le_bytes)
    };
    let wrong = || {
        bad(
            "not a readable .glb",
            "export the model as glTF binary (version 2)",
        )
    };
    if bytes.get(..4) != Some(b"glTF") || word(4) != Some(2) || word(16) != Some(0x4E4F_534A) {
        return Err(wrong());
    }
    let len = word(12).ok_or_else(wrong)? as usize;
    let json = bytes.get(20..20 + len).ok_or_else(wrong)?;
    let rest = bytes.get(20 + len..).ok_or_else(wrong)?;
    Ok((json, rest))
}

fn join_glb(json: &[u8], rest: &[u8]) -> Result<Vec<u8>, Errors> {
    // The JSON chunk is padded with spaces to a multiple of four bytes.
    let padded = json.len().div_ceil(4) * 4;
    let total = 20 + padded + rest.len();
    let too_big = || bad("the model is over 4 GiB", "split the model");
    let mut out = Vec::with_capacity(total);
    out.extend_from_slice(b"glTF");
    out.extend_from_slice(&2u32.to_le_bytes());
    out.extend_from_slice(&u32::try_from(total).map_err(|_| too_big())?.to_le_bytes());
    out.extend_from_slice(&u32::try_from(padded).map_err(|_| too_big())?.to_le_bytes());
    out.extend_from_slice(&0x4E4F_534Au32.to_le_bytes());
    out.extend_from_slice(json);
    out.resize(20 + padded, b' ');
    out.extend_from_slice(rest);
    Ok(out)
}

fn recolor_asset(agent: &mut Agent, input: RecolorInput) -> Result<RecolorOutput, Errors> {
    let plan = Plan::new(&input)?;
    let kind = match input
        .path
        .rsplit('.')
        .next()
        .map(str::to_ascii_lowercase)
        .as_deref()
    {
        Some("png") => "png",
        Some("gltf") => "gltf",
        Some("glb") => "glb",
        _ => {
            return Err(bad(
                "only .png, .gltf and .glb files can be recolored",
                "give one of those",
            ));
        }
    };
    if !input.out.to_ascii_lowercase().ends_with(&format!(".{kind}")) {
        return Err(bad(
            format!("`out` must end in .{kind}"),
            "keep the same kind of file",
        ));
    }
    let src = agent.resolve(&input.path)?;
    let len = std::fs::metadata(&src).map(|m| m.len()).map_err(|e| {
        Errors::from(
            Diagnostic::error(codes::NOT_FOUND, format!("cannot read `{}`: {e}", input.path))
                .fix("give a file relative to the project root"),
        )
    })?;
    if len > MAX_FILE {
        return Err(bad(
            format!("`{}` is over {MAX_FILE} bytes", input.path),
            "recolor a smaller file",
        ));
    }
    let bytes = std::fs::read(&src).map_err(|e| {
        Errors::from(Diagnostic::error(
            codes::NOT_FOUND,
            format!("cannot read `{}`: {e}", input.path),
        ))
    })?;
    let (data, changed, textured) = match kind {
        "png" => {
            let mut img = engine_assets::decode_png(&bytes).map_err(|e| {
                bad(
                    format!("`{}` is not a PNG this engine reads: {e}", input.path),
                    "save it as an 8-bit PNG",
                )
            })?;
            let changed = img
                .rgba
                .as_chunks_mut::<4>()
                .0
                .iter_mut()
                .filter(|px| px[3] != 0)
                .map(|px| plan.pixel(px))
                .filter(|c| *c)
                .count();
            (
                engine_assets::encode_png(img.width, img.height, &img.rgba),
                changed,
                0,
            )
        }
        "gltf" => {
            let mut doc: Value = serde_json::from_slice(&bytes).map_err(|e| {
                bad(
                    format!("`{}` is not glTF JSON: {e}", input.path),
                    "export the model again",
                )
            })?;
            let (c, t) = recolor_gltf_json(&plan, &mut doc);
            let text = serde_json::to_vec_pretty(&doc)
                .map_err(|e| Errors::from(Diagnostic::error(codes::INTERNAL, e.to_string())))?;
            (text, c, t)
        }
        _ => {
            let (json, rest) = split_glb(&bytes)?;
            let mut doc: Value = serde_json::from_slice(json).map_err(|e| {
                bad(
                    format!("`{}` has unreadable glTF JSON: {e}", input.path),
                    "export the model again",
                )
            })?;
            let (c, t) = recolor_gltf_json(&plan, &mut doc);
            let text = serde_json::to_vec(&doc)
                .map_err(|e| Errors::from(Diagnostic::error(codes::INTERNAL, e.to_string())))?;
            (join_glb(&text, rest)?, c, t)
        }
    };
    agent.write_file(&input.out, &data)?;
    let note = (textured > 0).then(|| {
        format!(
            "{textured} material(s) use a color texture, which stays as it was: run `recolor_asset` on its PNG \
             too (its file name is in the model's `images`)"
        )
    });
    Ok(RecolorOutput {
        out: input.out,
        kind: kind.into(),
        changed,
        textured_materials: textured,
        note,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn input(f: impl FnOnce(&mut RecolorInput)) -> RecolorInput {
        let mut i = RecolorInput {
            path: "a.png".into(),
            out: "b.png".into(),
            hue: None,
            saturation: None,
            value: None,
            colorize: None,
            swap: vec![],
        };
        f(&mut i);
        i
    }

    #[test]
    fn hue_shift_turns_red_to_green() {
        let plan = Plan::new(&input(|i| i.hue = Some(120.0))).unwrap();
        let mut px = [255, 0, 0, 200];
        assert!(plan.pixel(&mut px));
        assert_eq!(px, [0, 255, 0, 200]);
    }

    #[test]
    fn swap_is_exact_and_skips_the_rest() {
        let plan = Plan::new(&input(|i| {
            i.swap = vec![Swap {
                from: "#0000ff".into(),
                to: "#22aa22".into(),
                tolerance: 0,
            }];
        }))
        .unwrap();
        let mut hit = [0, 0, 255, 255];
        let mut miss = [0, 0, 250, 255];
        assert!(plan.pixel(&mut hit));
        assert!(!plan.pixel(&mut miss));
        assert_eq!(hit, [0x22, 0xaa, 0x22, 255]);
    }

    #[test]
    fn colorize_keeps_brightness() {
        let plan = Plan::new(&input(|i| i.colorize = Some("#00ff00".into()))).unwrap();
        let mut px = [100, 100, 100, 255];
        plan.pixel(&mut px);
        // Grey has no hue, so colorize gives it the target's full saturation at the same value.
        assert_eq!(px, [0, 100, 0, 255]);
    }

    #[test]
    fn nothing_to_change_and_bad_colors_are_refused() {
        assert!(Plan::new(&input(|_| {})).is_err());
        assert!(Plan::new(&input(|i| i.colorize = Some("red".into()))).is_err());
    }

    #[test]
    fn gltf_factor_is_recolored_in_linear_space() {
        let plan = Plan::new(&input(|i| i.hue = Some(120.0))).unwrap();
        let mut doc = serde_json::json!({"materials": [
            {"pbrMetallicRoughness": {"baseColorFactor": [1.0, 0.0, 0.0, 0.5]}},
            {"pbrMetallicRoughness": {"baseColorTexture": {"index": 0}}}
        ]});
        assert_eq!(recolor_gltf_json(&plan, &mut doc), (1, 1));
        let f = &doc["materials"][0]["pbrMetallicRoughness"]["baseColorFactor"];
        assert_eq!(f[0].as_f64(), Some(0.0));
        assert_eq!(f[1].as_f64(), Some(1.0));
        assert_eq!(f[3].as_f64(), Some(0.5));
    }

    #[test]
    fn glb_round_trips_its_json_and_binary_chunks() {
        let json = br#"{"asset":{"version":"2.0"}}"#;
        let rest = [4u8, 0, 0, 0, b'B', b'I', b'N', 0, 1, 2, 3, 4];
        let glb = join_glb(json, &rest).unwrap();
        assert_eq!(glb.len() % 4, 0);
        let (j, r) = split_glb(&glb).unwrap();
        assert!(j.starts_with(json));
        assert_eq!(r, rest);
    }
}
