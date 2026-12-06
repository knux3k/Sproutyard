//! Post effects (REN-5, decisions 0388 and 0389): optional resources that change the finished
//! picture of the world, one resource per effect. A scene without them draws as before, and
//! each one set to its neutral value draws the same pixels as leaving it out.
//!
//! The renderer combines them in one fixed order (decision 0388): `PostShader` on the scene
//! light, then in one pass chromatic aberration, `AutoExposure` and the exposure of
//! `ToneMapping`, colour grading before the tone curve, the tone curve, the lookup image,
//! sharpening, vignette and film grain. Sprites and UI are drawn after it and never change.
//!
//! `AntiAliasing` (REN-2) lives here too: it smooths edges where they are drawn (cut-outs,
//! highlights) and, at 1x, with one pass over the world picture before sprites and UI.
//!
//! They are presentation: no system reads them. A game that offers a brightness or "film
//! look" setting writes them from its settings.

use bevy_ecs::prelude::Resource;
use bevy_reflect::Reflect;

/// Most numbers a [`PostShader`] passes to its shader (`post_params.values`, 4 vec4s).
pub const MAX_POST_PARAMS: usize = 16;

/// Colour grading of the scene, before and after the tone curve. Neutral: `exposure` 0,
/// `contrast` 1, `saturation` 1, `temperature` 0, `tint` 0, `lookup` empty.
#[derive(Resource, Reflect, Debug, Clone, PartialEq)]
pub struct ColorGrading {
    /// Brightness change in stops (1 doubles the light, -1 halves it), on top of
    /// `ToneMapping.exposure`.
    pub exposure: f32,
    /// Spread of brightness around middle grey (1 = unchanged, 1.2 punchier, 0.8 flatter).
    pub contrast: f32,
    /// Colour strength (0 = grey, 1 = unchanged, 1.3 vivid).
    pub saturation: f32,
    /// White balance from -1 (cooler, blue) to 1 (warmer, orange); 0 = unchanged.
    pub temperature: f32,
    /// From -1 (greener) to 1 (more magenta); 0 = unchanged.
    pub tint: f32,
    /// Optional lookup image applied last: a PNG strip of N squares of N by N pixels side by
    /// side (N 2 to 64; 256 by 16 or 1024 by 32), red across each square, green down, blue
    /// from square to square, colours in sRGB. Relative to the scene file, or `generated:`.
    /// An identity strip leaves the picture as it is. Empty = none.
    pub lookup: String,
}

impl ColorGrading {
    /// True when every field is neutral (it then changes nothing and costs nothing).
    pub fn is_neutral(&self) -> bool {
        self.exposure == 0.0
            && self.contrast == 1.0
            && self.saturation == 1.0
            && self.temperature == 0.0
            && self.tint == 0.0
            && self.lookup.is_empty()
    }
}

/// Darkens the picture toward its corners. Neutral: `intensity` 0.
#[derive(Resource, Reflect, Debug, Clone, Copy, PartialEq)]
pub struct Vignette {
    /// How dark the corners get, 0 (none) to 1 (black).
    pub intensity: f32,
    /// How far in the darkening starts, 0 (only at the corners, hard) to 1 (from the centre,
    /// soft).
    pub smoothness: f32,
}

/// Fine noise over the picture, like film. Neutral: `intensity` 0.
#[derive(Resource, Reflect, Debug, Clone, Copy, PartialEq)]
pub struct FilmGrain {
    /// Strength, 0 (none) to 1 (heavy); 0.1 to 0.3 is subtle.
    pub intensity: f32,
    /// Grain size in pixels of the drawn image (1 or more).
    pub size: f32,
}

/// Splits red and blue toward the edges, like a cheap lens. Neutral: `intensity` 0.
#[derive(Resource, Reflect, Debug, Clone, Copy, PartialEq)]
pub struct ChromaticAberration {
    /// 0 (none) to 1 (strong: about 1% of the image width at the corners).
    pub intensity: f32,
}

/// Crisper edges (an unsharp mask of the four neighbours). Neutral: `amount` 0.
#[derive(Resource, Reflect, Debug, Clone, Copy, PartialEq)]
pub struct Sharpen {
    /// 0 (none) to 1 (strong); 0.2 to 0.5 helps a scaled-down `RenderScale`.
    pub amount: f32,
}

/// Brightens dark views and darkens bright ones from the average brightness of the scene,
/// like an eye or a camera adapting. Multiplies the exposure, within `min` and `max` stops.
/// Neutral: `min`, `max` and `compensation` all 0.
#[derive(Resource, Reflect, Debug, Clone, Copy, PartialEq)]
pub struct AutoExposure {
    /// Lowest change in stops (-2 lets a bright view get four times darker).
    pub min: f32,
    /// Highest change in stops (2 lets a dark view get four times brighter).
    pub max: f32,
    /// Stops added after adapting (0 aims the average at middle grey; 1 is brighter).
    pub compensation: f32,
    /// Stops per second when the view gets brighter than the eye is used to (0 = at once).
    pub speed_up: f32,
    /// Stops per second when it gets darker (0 = at once; eyes adapt to dark more slowly).
    pub speed_down: f32,
}

impl AutoExposure {
    /// True when it can change nothing.
    pub fn is_neutral(&self) -> bool {
        self.min == 0.0 && self.max == 0.0 && self.compensation == 0.0
    }
}

/// A game's own full-screen pass over the scene light, before every other effect (decision
/// 0389). The shader writes `fn post(i: PostIn) -> vec3<f32>`; see docs/ai/SHADERS.md,
/// "Post shaders". Neutral: an empty `shader`.
#[derive(Resource, Reflect, Debug, Clone, PartialEq, Default)]
pub struct PostShader {
    /// A name stored in `GameShaders`, or a `.wgsl` file relative to the scene file.
    pub shader: String,
    /// Up to 16 numbers, read in the shader as `post_params.values[i / 4][i % 4]`; missing
    /// ones are zero.
    pub params: Vec<f32>,
}

/// Smoother edges (REN-2, decisions 0383 and 0384). Each part works only where it can help:
/// `post` on frames drawn without multisampling, `cutouts` on frames drawn with it, so one
/// setting serves every quality preset. Neutral: `post` and `cutouts` false, `specular` 0.
#[derive(Resource, Reflect, Debug, Clone, Copy, PartialEq, Default)]
pub struct AntiAliasing {
    /// One image pass (FXAA) that softens stair-stepped edges of frames drawn at 1x
    /// multisampling (the `low` preset, a 1x window or shot). Sprites and UI are drawn after
    /// it and stay crisp.
    pub post: bool,
    /// Cut-out materials (alpha mode `MASK`: leaves, fences, hair) get soft edges from
    /// their alpha under multisampling (alpha to coverage) instead of a hard cut.
    pub cutouts: bool,
    /// Calms shimmering highlights on curved or bumpy shiny surfaces by roughening them
    /// where the normal changes within a pixel. 0 = off, 1 = the usual strength, up to 4.
    pub specular: f32,
}

impl AntiAliasing {
    /// True when it changes nothing (it then costs nothing).
    pub fn is_neutral(&self) -> bool {
        !self.post && !self.cutouts && self.specular == 0.0
    }
}

/// Load-time check of [`AntiAliasing`].
pub fn check_anti_aliasing(value: &mut dyn Reflect) -> Result<(), String> {
    let Some(a) = value.downcast_mut::<AntiAliasing>() else {
        return Err("a value of another type was given for `AntiAliasing`".to_string());
    };
    finite("AntiAliasing", &[("specular", a.specular)])?;
    if !(0.0..=4.0).contains(&a.specular) {
        return Err(format!(
            "`AntiAliasing.specular` must be 0 to 4, got {}",
            a.specular
        ));
    }
    Ok(())
}

fn finite(name: &str, values: &[(&str, f32)]) -> Result<(), String> {
    for (field, v) in values {
        if !v.is_finite() {
            return Err(format!("`{name}.{field}` must be a number, got {v}"));
        }
    }
    Ok(())
}

/// Load-time check of [`ColorGrading`].
pub fn check_color_grading(value: &mut dyn Reflect) -> Result<(), String> {
    let Some(g) = value.downcast_mut::<ColorGrading>() else {
        return Err("a value of another type was given for `ColorGrading`".to_string());
    };
    finite(
        "ColorGrading",
        &[
            ("exposure", g.exposure),
            ("contrast", g.contrast),
            ("saturation", g.saturation),
            ("temperature", g.temperature),
            ("tint", g.tint),
        ],
    )?;
    if g.contrast < 0.0 || g.saturation < 0.0 {
        return Err(format!(
            "`ColorGrading.contrast` and `saturation` must be 0 or more, got {} and {}",
            g.contrast, g.saturation
        ));
    }
    Ok(())
}

/// Load-time check of [`AutoExposure`].
pub fn check_auto_exposure(value: &mut dyn Reflect) -> Result<(), String> {
    let Some(a) = value.downcast_mut::<AutoExposure>() else {
        return Err("a value of another type was given for `AutoExposure`".to_string());
    };
    finite(
        "AutoExposure",
        &[
            ("min", a.min),
            ("max", a.max),
            ("compensation", a.compensation),
            ("speed_up", a.speed_up),
            ("speed_down", a.speed_down),
        ],
    )?;
    if a.min > a.max {
        return Err(format!(
            "`AutoExposure.min` ({}) must not be above `max` ({})",
            a.min, a.max
        ));
    }
    Ok(())
}

/// Load-time check of [`PostShader`].
pub fn check_post_shader(value: &mut dyn Reflect) -> Result<(), String> {
    let Some(p) = value.downcast_mut::<PostShader>() else {
        return Err("a value of another type was given for `PostShader`".to_string());
    };
    if p.params.len() > MAX_POST_PARAMS {
        return Err(format!(
            "`PostShader.params` holds at most {MAX_POST_PARAMS} numbers, got {}",
            p.params.len()
        ));
    }
    Ok(())
}

/// Load-time check of the effects with plain numbers.
pub fn check_numbers(value: &mut dyn Reflect) -> Result<(), String> {
    if let Some(v) = value.downcast_mut::<Vignette>() {
        return finite(
            "Vignette",
            &[("intensity", v.intensity), ("smoothness", v.smoothness)],
        );
    }
    if let Some(g) = value.downcast_mut::<FilmGrain>() {
        return finite("FilmGrain", &[("intensity", g.intensity), ("size", g.size)]);
    }
    if let Some(c) = value.downcast_mut::<ChromaticAberration>() {
        return finite("ChromaticAberration", &[("intensity", c.intensity)]);
    }
    if let Some(s) = value.downcast_mut::<Sharpen>() {
        return finite("Sharpen", &[("amount", s.amount)]);
    }
    Err("a value of another type was given for a post effect".to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn neutral_values_are_recognised() {
        let g = ColorGrading {
            exposure: 0.0,
            contrast: 1.0,
            saturation: 1.0,
            temperature: 0.0,
            tint: 0.0,
            lookup: String::new(),
        };
        assert!(g.is_neutral());
        assert!(
            !ColorGrading {
                contrast: 1.1,
                ..g.clone()
            }
            .is_neutral()
        );
        let a = AutoExposure {
            min: 0.0,
            max: 0.0,
            compensation: 0.0,
            speed_up: 3.0,
            speed_down: 1.0,
        };
        assert!(a.is_neutral());
        assert!(!AutoExposure { max: 1.0, ..a }.is_neutral());
    }

    #[test]
    fn checks_refuse_values_the_shader_cannot_use() {
        let mut a = AutoExposure {
            min: 1.0,
            max: -1.0,
            compensation: 0.0,
            speed_up: 0.0,
            speed_down: 0.0,
        };
        assert!(check_auto_exposure(&mut a).is_err());
        let mut p = PostShader {
            shader: "x.wgsl".into(),
            params: vec![0.0; 17],
        };
        assert!(check_post_shader(&mut p).is_err());
        let mut v = Vignette {
            intensity: f32::NAN,
            smoothness: 0.5,
        };
        assert!(check_numbers(&mut v).is_err());
        let mut s = Sharpen { amount: 0.3 };
        assert!(check_numbers(&mut s).is_ok());
        let mut aa = AntiAliasing {
            specular: 5.0,
            ..Default::default()
        };
        assert!(check_anti_aliasing(&mut aa).is_err());
        aa.specular = 1.0;
        assert!(check_anti_aliasing(&mut aa).is_ok());
        assert!(AntiAliasing::default().is_neutral());
        assert!(!aa.is_neutral());
    }
}
