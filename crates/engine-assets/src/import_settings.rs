//! Per-asset import options in a sidecar `<file>.import.json` (decision 0551).
//!
//! `textures/rock.png` is read with `textures/rock.png.import.json` beside it, when that file
//! exists. The sidecar holds only what differs from the defaults. Loaders in this crate apply
//! colour space, maximum size, model scale and up axis; the renderer reads `filter` and
//! `compression`; `streaming` is for sounds (the audio player reads that field itself,
//! decision 0509; `asset_info` reports it).
//!
//! Ownership: [`ImportSettings`] is a small plain struct, copied freely. A sidecar is read
//! through the game file layer and refused past [`MAX_BYTES`].

use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

/// The sidecar's file name suffix.
pub const SUFFIX: &str = ".import.json";
/// Largest sidecar read; a bigger file is an error, not a load.
pub const MAX_BYTES: u64 = 16 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ColourSpace {
    /// Colour data: bytes are sRGB.
    Srgb,
    /// Data such as normal or roughness maps: bytes are linear.
    Linear,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Filter {
    Linear,
    /// Pixel art: no blending between texels.
    Nearest,
}

/// How a CAD model's levels of detail are made (decision 0798).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Levels {
    /// The surfaces meshed again, coarser, and small parts dropped where parts merge.
    Surface,
    /// The renderer's simplifier on the finest mesh, as for every other model.
    Simplify,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Compression {
    /// The renderer's default (block compression where the build and the size allow it).
    Auto,
    /// Never compress this asset.
    None,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UpAxis {
    Y,
    /// A model made with Z up is turned to Y up when loaded.
    Z,
}

/// What a sidecar may set. Every field is optional; `None` keeps the default.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ImportSettings {
    /// Images: `srgb` or `linear`.
    pub colour_space: Option<ColourSpace>,
    /// Images: the longest side in pixels at most (halved whole, never above this).
    pub max_size: Option<u32>,
    /// Images: `linear` or `nearest` sampling.
    pub filter: Option<Filter>,
    /// Images and model textures: `auto` or `none`.
    pub compression: Option<Compression>,
    /// Models: a factor on every position (1 = as authored).
    pub scale: Option<f32>,
    /// Models: `y` (default; `z` for STEP files, whose default is the CAD layout) or `z`.
    pub up_axis: Option<UpAxis>,
    /// Sounds: decode while playing instead of before.
    pub streaming: Option<bool>,
    /// CAD models (STEP): largest distance of the mesh from the true surface, in millimetres
    /// (default 0.25).
    pub chord_mm: Option<f64>,
    /// CAD models: largest angle between neighbouring normals along a curve, in degrees
    /// (default 20).
    pub angle_deg: Option<f64>,
    /// CAD models: faces meeting within this angle share smooth normals, sharper edges stay
    /// hard, in degrees (default 15).
    pub smooth_deg: Option<f64>,
    /// CAD models: metres of the model one repeat of a texture covers along and across the
    /// grain (AST-21, default 1).
    pub grain_metres: Option<f32>,
    /// CAD models: bake wear into vertex colours (AST-21, decision 0797); off without it.
    pub wear: Option<Wear>,
    /// CAD models: `surface` (default) or `simplify` levels of detail (AST-22, decision 0798).
    pub levels: Option<Levels>,
}

/// What a STEP model's baked wear is given (decision 0797). Lengths in metres in the model
/// as loaded (Y up, after `scale`).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Wear {
    /// Points that wear what is near them: blue is 1 there and 0 at `reach`.
    #[serde(default)]
    pub sources: Vec<WearSource>,
    /// How far above the model's lowest point blue reaches; none without it.
    pub ground: Option<f32>,
}

/// One wear source.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WearSource {
    pub at: [f32; 3],
    pub reach: f32,
}

/// Most wear sources a sidecar may list.
pub const MAX_WEAR_SOURCES: usize = 64;

impl ImportSettings {
    pub fn is_default(&self) -> bool {
        *self == Self::default()
    }

    /// Checks the values (not the file): a size of at least 4, a scale that is positive and
    /// finite.
    pub fn check(&self) -> Result<(), String> {
        if let Some(m) = self.max_size
            && !(4..=16384).contains(&m)
        {
            return Err(format!("max_size {m} must be between 4 and 16384"));
        }
        if let Some(s) = self.scale
            && !(s.is_finite() && s > 0.0 && s <= 1.0e6)
        {
            return Err(format!("scale {s} must be a number above 0 and at most 1000000"));
        }
        if let Some(c) = self.chord_mm
            && !(c.is_finite() && (0.001..=100.0).contains(&c))
        {
            return Err(format!("chord_mm {c} must be between 0.001 and 100"));
        }
        if let Some(a) = self.angle_deg
            && !(a.is_finite() && (1.0..=90.0).contains(&a))
        {
            return Err(format!("angle_deg {a} must be between 1 and 90"));
        }
        if let Some(a) = self.smooth_deg
            && !(a.is_finite() && (0.0..=90.0).contains(&a))
        {
            return Err(format!("smooth_deg {a} must be between 0 and 90"));
        }
        if let Some(g) = self.grain_metres
            && !(g.is_finite() && (0.001..=1000.0).contains(&g))
        {
            return Err(format!("grain_metres {g} must be between 0.001 and 1000"));
        }
        if let Some(w) = &self.wear {
            if w.sources.len() > MAX_WEAR_SOURCES {
                return Err(format!(
                    "wear has {} sources; at most {MAX_WEAR_SOURCES}",
                    w.sources.len()
                ));
            }
            let length = |v: f32| v.is_finite() && v > 0.0 && v <= 1.0e6;
            for (i, s) in w.sources.iter().enumerate() {
                if !s.at.iter().all(|v| v.is_finite()) || !length(s.reach) {
                    return Err(format!(
                        "wear source {i} needs a finite `at` and a `reach` above 0"
                    ));
                }
            }
            if let Some(g) = w.ground
                && !length(g)
            {
                return Err(format!("wear ground {g} must be above 0"));
            }
        }
        Ok(())
    }
}

/// The sidecar path of an asset file.
pub fn sidecar_path(file: &Path) -> PathBuf {
    let mut name = file.as_os_str().to_os_string();
    name.push(SUFFIX);
    PathBuf::from(name)
}

/// The settings of `file`: defaults when it has no sidecar, an error naming the sidecar when it
/// cannot be read or holds something invalid.
pub fn load_for(file: &Path) -> Result<ImportSettings, String> {
    let side = sidecar_path(file);
    if !engine_host::files::exists(&side) {
        return Ok(ImportSettings::default());
    }
    let bytes =
        engine_host::files::read(&side).map_err(|e| format!("cannot read {}: {e}", side.display()))?;
    if bytes.len() as u64 > MAX_BYTES {
        return Err(format!("{} is larger than {MAX_BYTES} bytes", side.display()));
    }
    let s: ImportSettings =
        serde_json::from_slice(&bytes).map_err(|e| format!("import settings {}: {e}", side.display()))?;
    s.check()
        .map_err(|e| format!("import settings {}: {e}", side.display()))?;
    Ok(s)
}

/// Like [`load_for`] for callers that cannot report: a broken sidecar counts as none (the
/// loader that reads the same file reports it).
pub fn load_or_default(file: &Path) -> ImportSettings {
    load_for(file).unwrap_or_default()
}

/// Shrinks `img` by whole halvings (box average) until its longest side is at most `max`.
/// Never goes below 1 pixel.
pub fn limit_size(img: &mut crate::Image, max: u32) {
    while img.width.max(img.height) > max && img.width.max(img.height) > 1 {
        let (w, h) = (img.width, img.height);
        let (nw, nh) = ((w / 2).max(1), (h / 2).max(1));
        let mut out = Vec::with_capacity((nw * nh * 4) as usize);
        for y in 0..nh {
            for x in 0..nw {
                let mut sum = [0u32; 4];
                let mut n = 0u32;
                for dy in 0..2 {
                    for dx in 0..2 {
                        let (sx, sy) = ((x * 2 + dx).min(w - 1), (y * 2 + dy).min(h - 1));
                        let i = ((sy * w + sx) * 4) as usize;
                        for (acc, &b) in sum.iter_mut().zip(&img.rgba[i..i + 4]) {
                            *acc += u32::from(b);
                        }
                        n += 1;
                    }
                }
                out.extend(sum.iter().map(|s| ((s + n / 2) / n) as u8));
            }
        }
        img.width = nw;
        img.height = nh;
        img.rgba = out;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn halves_until_it_fits() {
        let mut img = crate::Image {
            width: 8,
            height: 4,
            rgba: vec![200; 8 * 4 * 4],
            srgb: true,
        };
        limit_size(&mut img, 4);
        assert_eq!((img.width, img.height, img.rgba.len()), (4, 2, 32));
        assert!(img.rgba.iter().all(|&b| b == 200));
    }

    #[test]
    fn rejects_unknown_fields_and_bad_values() {
        assert!(serde_json::from_str::<ImportSettings>(r#"{"colour":"srgb"}"#).is_err());
        let s = ImportSettings {
            max_size: Some(2),
            ..Default::default()
        };
        assert!(s.check().is_err());
        let s = ImportSettings {
            scale: Some(-1.0),
            ..Default::default()
        };
        assert!(s.check().is_err());
        assert!(ImportSettings::default().check().is_ok());
    }
}
