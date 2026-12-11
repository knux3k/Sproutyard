//! See-through surfaces that read the scene behind them (REN-9, decisions 0395 and 0396).
//!
//! [`SeeThrough`] sits beside a model whose material blends (glTF `BLEND`, or a `Material`
//! whose base colour alpha is under 1). Presentation only: no system reads it and the
//! renderer draws a model without it exactly as before.

use crate::spatial::Color;
use bevy_ecs::prelude::Component;
use bevy_reflect::Reflect;

/// Largest index of refraction accepted (diamond is about 2.4).
pub const MAX_REFRACTION: f32 = 3.0;
/// Largest `thickness` and `fade` in metres.
pub const MAX_DISTANCE: f32 = 100.0;

/// How a see-through model shows what is behind it (decision 0395).
///
/// - `refraction`: index of refraction, 1 (straight, the default) to 3; glass is about 1.5,
///   water 1.33.
/// - `thickness`: metres behind the surface where the bent ray is measured; more bends
///   further. 0 to 100.
/// - `blur`: 0 (clear) to 1 (frosted): how rough the transmission is.
/// - `tint`: colour of the light passing through (alpha unused); white keeps it.
/// - `fade`: metres over which the surface fades in from where it meets geometry behind it
///   (water at a shore, fog cards in a floor); 0 is a hard edge.
/// - `crossing`: draw it with the order-independent blend (decision 0396), for surfaces
///   that cross one another, such as panes, leaves or smoke cards. Such a surface does not
///   bend or blur what is behind it; `fade` still applies.
#[derive(Component, Reflect, Debug, Clone, Copy, PartialEq)]
pub struct SeeThrough {
    pub refraction: f32,
    pub thickness: f32,
    pub blur: f32,
    pub tint: Color,
    pub fade: f32,
    pub crossing: bool,
}

impl Default for SeeThrough {
    fn default() -> Self {
        Self {
            refraction: 1.0,
            thickness: 0.1,
            blur: 0.0,
            tint: Color::default(),
            fade: 0.0,
            crossing: false,
        }
    }
}

/// Load-time check of [`SeeThrough`].
pub fn check_see_through(value: &mut dyn bevy_reflect::Reflect) -> Result<(), String> {
    let Some(s) = value.downcast_mut::<SeeThrough>() else {
        return Err("a value of another type was given for `SeeThrough`".to_string());
    };
    let ranges = [
        ("refraction", s.refraction, 1.0, MAX_REFRACTION),
        ("thickness", s.thickness, 0.0, MAX_DISTANCE),
        ("blur", s.blur, 0.0, 1.0),
        ("fade", s.fade, 0.0, MAX_DISTANCE),
        ("tint.r", s.tint.r, 0.0, 1.0),
        ("tint.g", s.tint.g, 0.0, 1.0),
        ("tint.b", s.tint.b, 0.0, 1.0),
    ];
    for (name, v, lo, hi) in ranges {
        if !(v.is_finite() && (lo..=hi).contains(&v)) {
            return Err(format!("`SeeThrough.{name}` must be {lo} to {hi}, got {v}"));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn check_refuses_numbers_out_of_range() {
        assert!(check_see_through(&mut SeeThrough::default()).is_ok());
        for bad in [
            SeeThrough {
                refraction: 0.5,
                ..Default::default()
            },
            SeeThrough {
                blur: 1.5,
                ..Default::default()
            },
            SeeThrough {
                fade: f32::NAN,
                ..Default::default()
            },
            SeeThrough {
                tint: Color {
                    r: 2.0,
                    g: 1.0,
                    b: 1.0,
                    a: 1.0,
                },
                ..Default::default()
            },
        ] {
            let err = check_see_through(&mut bad.clone()).unwrap_err();
            assert!(err.contains("SeeThrough."), "{err}");
        }
    }
}
