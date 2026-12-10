//! Depth of field (REN-6, decision 0390).
//!
//! [`DepthOfField`] is presentation: the renderer reads it and no system does. Things at
//! `focus_distance` stay sharp; nearer and farther things blur like through a camera lens. A
//! scene without it, or with `aperture` or `max_blur` at 0, draws as before.

use bevy_ecs::prelude::Resource;
use bevy_reflect::Reflect;

/// Blurs what is nearer or farther than `focus_distance`, the near and far blur kept apart
/// so a sharp subject never leaks into the blurred background behind it (decision 0390).
/// Sprites, panels and screen UI stay sharp. Neutral: `aperture` 0 or `max_blur` 0 (the same
/// pixels as leaving it out, at no cost).
#[derive(Resource, Reflect, Debug, Clone, Copy, PartialEq)]
pub struct DepthOfField {
    /// Distance from the camera, along its view, that is sharp, in meters. 0.05 to 10000.
    pub focus_distance: f32,
    /// Blur radius, in pixels of a 1080-row image, of something very far away: 0 (none) to
    /// 64. A point at distance `d` blurs by `aperture * |1 - focus_distance / d|`, so near
    /// things blur faster than far ones. 4 is gentle, 12 strong.
    pub aperture: f32,
    /// Largest blur radius, in pixels of a 1080-row image: 0 to 64 (above about 24 the blur
    /// turns grainy). Caps the near blur, which would otherwise grow without end.
    pub max_blur: f32,
}

impl Default for DepthOfField {
    fn default() -> Self {
        Self {
            focus_distance: 5.0,
            aperture: 6.0,
            max_blur: 12.0,
        }
    }
}

impl DepthOfField {
    /// True when it changes nothing (it then costs nothing).
    pub fn is_neutral(&self) -> bool {
        self.aperture <= 0.0 || self.max_blur <= 0.0
    }

    /// Signed blur radius in pixels of a 1080-row image of a point `distance` meters from the
    /// camera: negative nearer than the focus, positive farther, capped at `max_blur`. The
    /// renderer's shader computes the same (`coc` in `depth_of_field.wgsl`).
    pub fn blur_at(&self, distance: f32) -> f32 {
        let d = distance.max(1e-4);
        (self.aperture * (1.0 - self.focus_distance / d)).clamp(-self.max_blur, self.max_blur)
    }
}

/// Load-time check of [`DepthOfField`].
pub fn check_depth_of_field(value: &mut dyn bevy_reflect::Reflect) -> Result<(), String> {
    let Some(d) = value.downcast_mut::<DepthOfField>() else {
        return Err("a value of another type was given for `DepthOfField`".to_string());
    };
    if !(d.focus_distance.is_finite() && (0.05..=10000.0).contains(&d.focus_distance)) {
        return Err(format!(
            "`DepthOfField.focus_distance` must be 0.05 to 10000 meters, got {}",
            d.focus_distance
        ));
    }
    for (name, v) in [("aperture", d.aperture), ("max_blur", d.max_blur)] {
        if !(v.is_finite() && (0.0..=64.0).contains(&v)) {
            return Err(format!("`DepthOfField.{name}` must be 0 to 64 pixels, got {v}"));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn check_refuses_out_of_range_numbers() {
        let mut ok = DepthOfField::default();
        assert!(check_depth_of_field(&mut ok).is_ok());
        let mut close = DepthOfField {
            focus_distance: 0.0,
            ..Default::default()
        };
        assert!(
            check_depth_of_field(&mut close)
                .unwrap_err()
                .contains("focus_distance")
        );
        let mut wide = DepthOfField {
            max_blur: 100.0,
            ..Default::default()
        };
        assert!(check_depth_of_field(&mut wide).unwrap_err().contains("max_blur"));
        let mut nan = DepthOfField {
            aperture: f32::NAN,
            ..Default::default()
        };
        assert!(check_depth_of_field(&mut nan).unwrap_err().contains("aperture"));
        assert!(DepthOfField { aperture: 0.0, ..ok }.is_neutral());
        assert!(DepthOfField { max_blur: 0.0, ..ok }.is_neutral());
        assert!(!ok.is_neutral());
    }

    #[test]
    fn blur_is_signed_and_capped() {
        let d = DepthOfField {
            focus_distance: 4.0,
            aperture: 8.0,
            max_blur: 12.0,
        };
        assert_eq!(d.blur_at(4.0), 0.0);
        assert_eq!(d.blur_at(8.0), 4.0);
        assert!(d.blur_at(1e9) > 7.99);
        assert_eq!(d.blur_at(2.0), -8.0);
        assert_eq!(d.blur_at(0.5), -12.0);
    }
}
