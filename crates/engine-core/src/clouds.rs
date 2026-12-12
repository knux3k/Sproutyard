//! Clouds, rain and snow as looks (REN-14, decisions 0408 and 0409).
//!
//! - [`Clouds`] draws a cloud layer in the `Sky` pass, lit by the sun and moon, and shades the
//!   ground under it where the sun is hidden.
//! - [`Precipitation`] draws rain or snow round each view, slanted by `Wind` and stopped by
//!   roofs.
//! - [`CloudQuality`] draws the layer seen from inside or above it at half resolution
//!   (REN-16, decision 0598).
//!
//! Both are presentation: no system reads them, they change no state and no hash. Where the
//! scene has a weather field (WLD-14), the renderer reads its cloud, rain and snow there in
//! place of the numbers given here (`WeatherAccess`, engine core). Without either resource
//! nothing is drawn and nothing costs anything.

use bevy_ecs::prelude::*;
use bevy_reflect::Reflect;

/// A layer of cloud over the whole sky (REN-14, decision 0408). Drawn by the `Sky` pass, so
/// it needs a `Sky`; the ground under a cloud is shaded from the first `DirectionalLight`.
/// With a `Weather` field in the scene, its cloud cover is read per place and `cover` is used
/// only off the field's map.
#[derive(Resource, Reflect, Debug, Clone, Copy, PartialEq)]
pub struct Clouds {
    /// Share of the sky covered, 0 (clear) to 1 (overcast).
    pub cover: f32,
    /// Height of the layer's base above y = 0, metres (1,500 is usual).
    pub height: f32,
    /// Depth of the layer, metres (thin wisps 100, heavy cloud 1,500).
    pub thickness: f32,
    /// How fast the layer drifts, m/s, along `Wind` (along +X without one). With a `Weather`
    /// field the drift follows the weather's wind instead.
    pub speed: f32,
}

/// What falls in a [`Precipitation`].
#[derive(Reflect, Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PrecipitationKind {
    #[default]
    Rain,
    Snow,
}

/// Rain or snow round every view (REN-14, decision 0409): streaks or flakes in a box that
/// follows the camera, denser with `rate`, slanted by `Wind`, hidden under whatever casts a
/// shadow above them (a roof, a tree). A shader can read how wet things look through
/// `weather_wetness()` (SHADERS.md). With a `Weather` field in the scene, the kind and rate
/// at the camera's cell are used in place of these.
#[derive(Resource, Reflect, Debug, Clone, Copy, PartialEq)]
pub struct Precipitation {
    pub kind: PrecipitationKind,
    /// Liquid water falling, mm per hour: 1 light, 4 steady, 15 heavy, 50 a downpour. Snow
    /// counts its melted water (1 mm/h is steady snow).
    pub rate: f32,
}

/// How the cloud layer is drawn when seen from inside or above it (REN-16, decision 0598): at
/// full resolution (the default without this resource), or at half the width and height and
/// stretched over the view, a quarter of the cost for a softer edge. A quality setting:
/// presentation only, like `Clouds`.
#[derive(Resource, Reflect, Debug, Clone, Copy, PartialEq, Default)]
pub struct CloudQuality {
    /// Draw the layer, and rain and snow seen from afar, at half resolution.
    pub half_resolution: bool,
}

/// Highest `rate` a [`Precipitation`] takes, mm/h.
pub const MAX_RATE: f32 = 500.0;

/// Refuses a `Clouds` whose numbers are not finite or out of range.
pub fn check_clouds(value: &mut dyn Reflect) -> Result<(), String> {
    let Some(c) = value.downcast_mut::<Clouds>() else {
        return Err("a value of another type was given for `Clouds`".to_string());
    };
    if !(c.cover.is_finite() && (0.0..=1.0).contains(&c.cover)) {
        return Err(format!("cover is {}; give 0 (clear) to 1 (overcast)", c.cover));
    }
    if !(c.height.is_finite() && (1.0..=20_000.0).contains(&c.height)) {
        return Err(format!(
            "height is {}; give 1 to 20000 m (1500 is usual)",
            c.height
        ));
    }
    if !(c.thickness.is_finite() && (1.0..=10_000.0).contains(&c.thickness)) {
        return Err(format!("thickness is {}; give 1 to 10000 m", c.thickness));
    }
    if !(c.speed.is_finite() && (0.0..=200.0).contains(&c.speed)) {
        return Err(format!("speed is {}; give 0 to 200 m/s", c.speed));
    }
    Ok(())
}

/// Refuses a `Precipitation` whose rate is not finite or out of range.
pub fn check_precipitation(value: &mut dyn Reflect) -> Result<(), String> {
    let Some(p) = value.downcast_mut::<Precipitation>() else {
        return Err("a value of another type was given for `Precipitation`".to_string());
    };
    if !(p.rate.is_finite() && (0.0..=MAX_RATE).contains(&p.rate)) {
        return Err(format!(
            "rate is {}; give 0 to {MAX_RATE} mm/h (4 is steady rain)",
            p.rate
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn checks_refuse_out_of_range_numbers() {
        let mut c = Clouds {
            cover: 0.5,
            height: 1500.0,
            thickness: 600.0,
            speed: 10.0,
        };
        assert!(check_clouds(&mut c).is_ok());
        c.cover = 1.5;
        assert!(check_clouds(&mut c).is_err());
        c.cover = 0.5;
        c.height = f32::NAN;
        assert!(check_clouds(&mut c).is_err());
        let mut p = Precipitation {
            kind: PrecipitationKind::Snow,
            rate: 2.0,
        };
        assert!(check_precipitation(&mut p).is_ok());
        p.rate = -1.0;
        assert!(check_precipitation(&mut p).is_err());
    }
}
