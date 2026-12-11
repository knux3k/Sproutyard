//! Water surfaces (WLD-5, decisions 0433 and 0434).
//!
//! [`Water`] sits beside a see-through model, usually the `plane` primitive scaled to the
//! water's size. The renderer draws it through the scene copies of REN-9: colour by depth,
//! moving normals, reflections, refraction of what is below and foam where it meets
//! geometry; while the first camera is in its body, the frame's fog is the water's.
//! Presentation only: no system reads it and a scene without it draws as before. What
//! floats is PHY-11's business (`FluidVolume` or a simulated field), not this component's.

use crate::spatial::Color;
use bevy_ecs::prelude::Component;
use bevy_reflect::Reflect;

/// Largest `clarity`, `wave_size`, `foam` and `depth` in metres.
pub const MAX_METRES: f32 = 1000.0;
/// Largest `wave_speed` in metres per second.
pub const MAX_WAVE_SPEED: f32 = 50.0;
/// Largest `under_fog` density (per metre).
pub const MAX_UNDER_FOG: f32 = 10.0;

/// How a water surface looks (decision 0433).
///
/// - `shallow`: tint of the light that comes up through shallow water (alpha unused).
/// - `deep`: colour of deep water, lit by the sun and the sky; also the fog colour under
///   the surface (alpha unused).
/// - `clarity`: metres of water after which a little over a third of the light from below
///   is left (more is clearer). 0.01 to 1000.
/// - `refraction`: index of refraction, 1 to 3 (water 1.33).
/// - `waves`: strength of the moving ripples in the normals, 0 (still) to 1.
/// - `wave_size`: length of the longest ripple in metres, 0.01 to 1000.
/// - `wave_speed`: how fast the ripples travel, metres per second, 0 to 50.
/// - `foam`: metres from geometry below the surface within which foam shows; 0 is none.
/// - `under_fog`: fog density per metre while the camera is under the surface (decision
///   0434), 0 to 10; 0 keeps the scene's fog.
/// - `depth`: metres the body reaches below the surface, for the under-the-surface test.
#[derive(Component, Reflect, Debug, Clone, Copy, PartialEq)]
pub struct Water {
    pub shallow: Color,
    pub deep: Color,
    pub clarity: f32,
    pub refraction: f32,
    pub waves: f32,
    pub wave_size: f32,
    pub wave_speed: f32,
    pub foam: f32,
    pub under_fog: f32,
    pub depth: f32,
}

impl Default for Water {
    fn default() -> Self {
        Self {
            shallow: Color {
                r: 0.75,
                g: 0.95,
                b: 0.9,
                a: 1.0,
            },
            deep: Color {
                r: 0.01,
                g: 0.05,
                b: 0.07,
                a: 1.0,
            },
            clarity: 3.0,
            refraction: 1.33,
            waves: 0.4,
            wave_size: 4.0,
            wave_speed: 0.8,
            foam: 0.3,
            under_fog: 0.25,
            depth: 10.0,
        }
    }
}

/// Load-time check of [`Water`].
pub fn check_water(value: &mut dyn bevy_reflect::Reflect) -> Result<(), String> {
    let Some(w) = value.downcast_mut::<Water>() else {
        return Err("a value of another type was given for `Water`".to_string());
    };
    let ranges = [
        ("clarity", w.clarity, 0.01, MAX_METRES),
        (
            "refraction",
            w.refraction,
            1.0,
            crate::see_through::MAX_REFRACTION,
        ),
        ("waves", w.waves, 0.0, 1.0),
        ("wave_size", w.wave_size, 0.01, MAX_METRES),
        ("wave_speed", w.wave_speed, 0.0, MAX_WAVE_SPEED),
        ("foam", w.foam, 0.0, MAX_METRES),
        ("under_fog", w.under_fog, 0.0, MAX_UNDER_FOG),
        ("depth", w.depth, 0.0, MAX_METRES),
        ("shallow.r", w.shallow.r, 0.0, 1.0),
        ("shallow.g", w.shallow.g, 0.0, 1.0),
        ("shallow.b", w.shallow.b, 0.0, 1.0),
        ("deep.r", w.deep.r, 0.0, 1.0),
        ("deep.g", w.deep.g, 0.0, 1.0),
        ("deep.b", w.deep.b, 0.0, 1.0),
    ];
    for (name, v, lo, hi) in ranges {
        if !(v.is_finite() && (lo..=hi).contains(&v)) {
            return Err(format!("`Water.{name}` must be {lo} to {hi}, got {v}"));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn check_refuses_numbers_out_of_range() {
        assert!(check_water(&mut Water::default()).is_ok());
        for bad in [
            Water {
                clarity: 0.0,
                ..Default::default()
            },
            Water {
                refraction: 0.9,
                ..Default::default()
            },
            Water {
                waves: f32::NAN,
                ..Default::default()
            },
            Water {
                deep: Color {
                    r: 0.0,
                    g: 2.0,
                    b: 0.0,
                    a: 1.0,
                },
                ..Default::default()
            },
        ] {
            let mut v = bad;
            let err = check_water(&mut v).unwrap_err();
            assert!(err.contains("Water."), "{err}");
        }
    }
}
