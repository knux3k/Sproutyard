//! Ambient occlusion on screen (REN-4, decisions 0386 and 0387).
//!
//! [`AmbientOcclusion`] is presentation: the renderer reads it and no system does. Corners,
//! creases and the ground under props get less of the sky, ambient and environment light;
//! sun, lamps and emissive light are left as they are. A scene without it draws as before.

use bevy_ecs::prelude::Resource;
use bevy_reflect::Reflect;

/// How many depth samples each pixel of [`AmbientOcclusion`] takes, and how wide the blur that
/// smooths them is. The cost of each level is in docs/ai/RENDER-COST.md.
#[derive(Reflect, Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum OcclusionQuality {
    /// 6 samples, a narrow blur: for headsets and slow GPUs. Slightly grainy up close.
    Low,
    /// 12 samples (the usual choice).
    #[default]
    Medium,
    /// 24 samples, a wide blur: for screenshots and fast GPUs.
    High,
}

impl OcclusionQuality {
    /// Depth samples per pixel.
    pub fn samples(self) -> u32 {
        match self {
            Self::Low => 6,
            Self::Medium => 12,
            Self::High => 24,
        }
    }

    /// Taps on each side of the centre in each of the two blur passes.
    pub fn blur_taps(self) -> u32 {
        match self {
            Self::Low => 2,
            Self::Medium => 3,
            Self::High => 5,
        }
    }
}

/// Darkens ambient, sky and environment light where nearby surfaces hide the sky: corners,
/// creases, the ground under props (decision 0386). Worked out from the depth of what the
/// camera sees, at half resolution, and blurred without crossing edges. Neutral:
/// `intensity` 0 (draws the same pixels as leaving it out, and costs nothing).
#[derive(Resource, Reflect, Debug, Clone, Copy, PartialEq)]
pub struct AmbientOcclusion {
    /// How far a surface may be to darken a point, in meters (0.5 suits rooms and people;
    /// 2 suits buildings). 0.05 to 10.
    pub radius: f32,
    /// How dark full occlusion gets: 0 (none) to 4; 1 is the usual strength.
    pub intensity: f32,
    pub quality: OcclusionQuality,
}

impl Default for AmbientOcclusion {
    fn default() -> Self {
        Self {
            radius: 0.5,
            intensity: 1.0,
            quality: OcclusionQuality::Medium,
        }
    }
}

impl AmbientOcclusion {
    /// True when it changes nothing (it then costs nothing).
    pub fn is_neutral(&self) -> bool {
        self.intensity == 0.0
    }
}

/// Load-time check of [`AmbientOcclusion`].
pub fn check_ambient_occlusion(value: &mut dyn bevy_reflect::Reflect) -> Result<(), String> {
    let Some(a) = value.downcast_mut::<AmbientOcclusion>() else {
        return Err("a value of another type was given for `AmbientOcclusion`".to_string());
    };
    if !(a.radius.is_finite() && (0.05..=10.0).contains(&a.radius)) {
        return Err(format!(
            "`AmbientOcclusion.radius` must be 0.05 to 10 meters, got {}",
            a.radius
        ));
    }
    if !(a.intensity.is_finite() && (0.0..=4.0).contains(&a.intensity)) {
        return Err(format!(
            "`AmbientOcclusion.intensity` must be 0 to 4, got {}",
            a.intensity
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn check_refuses_out_of_range_numbers() {
        let mut ok = AmbientOcclusion::default();
        assert!(check_ambient_occlusion(&mut ok).is_ok());
        let mut far = AmbientOcclusion {
            radius: 50.0,
            ..Default::default()
        };
        assert!(check_ambient_occlusion(&mut far).unwrap_err().contains("radius"));
        let mut dark = AmbientOcclusion {
            intensity: f32::NAN,
            ..Default::default()
        };
        assert!(
            check_ambient_occlusion(&mut dark)
                .unwrap_err()
                .contains("intensity")
        );
        assert!(AmbientOcclusion { intensity: 0.0, ..ok }.is_neutral());
    }
}
