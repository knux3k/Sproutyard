//! Applies a player's [`QualityOverrides`] to an extracted frame (decision 0610). Only the
//! frame changes: the world, its hash and the scene's own look resources stay as they are.

use crate::extract::FrameData;
use engine_core::quality::QualityOverrides;

/// Lowers the looks of `frame` as `q` says. Looks the scene left off stay off.
pub(crate) fn apply(frame: &mut FrameData, q: &QualityOverrides) {
    if q.is_none() {
        return;
    }
    if q.shadow_resolution_max == 0 {
        frame.shadows = None;
        frame.cascades = None;
    } else if let Some(s) = frame.shadows.as_mut() {
        s.resolution = s.resolution.min(q.shadow_resolution_max);
    }
    if let Some((count, far)) = frame.cascades {
        frame.cascades = (q.cascades_max >= 2).then_some((count.min(q.cascades_max), far));
    }
    if let Some(lod) = frame.lod.as_mut() {
        let k = q.lod_scale.max(0.0);
        lod.medium_below *= k;
        lod.low_below *= k;
        lod.hide_below *= k;
    }
    if q.render_scale != 1.0 {
        let base = frame.scale.unwrap_or(crate::scale::ScaleSettings {
            scale: 1.0,
            sharpness: 0.0,
            foveation: 0.0,
        });
        frame.scale = Some(crate::scale::ScaleSettings {
            scale: (base.scale * q.render_scale).clamp(crate::scale::MIN_SCALE, crate::scale::MAX_SCALE),
            ..base
        });
    }
    if !q.bloom {
        frame.bloom = None;
    }
    if !q.ray_tracing {
        frame.ray_tracing = None;
    }
    if q.texture_compression && frame.texture_compression.is_none() {
        // As `TextureCompression { normal_maps: false }`: normal maps stay exact (0593).
        frame.texture_compression = Some(false);
    }
    if let Some(e) = frame.exposure.as_mut() {
        *e *= q.brightness.max(0.0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use engine_core::spatial::Shadows;

    #[test]
    fn low_lowers_only_what_the_scene_turned_on() {
        let mut f = FrameData {
            shadows: Some(Shadows {
                distance: 20.0,
                resolution: 4096,
                softness: 1.0,
            }),
            cascades: Some((4, 80.0)),
            bloom: Some((1.0, 0.2)),
            exposure: Some(1.0),
            ..FrameData::default()
        };
        let mut low = QualityOverrides::preset("low").unwrap();
        low.brightness = 1.5;
        apply(&mut f, &low);
        assert_eq!(f.shadows.unwrap().resolution, 1024);
        assert_eq!(f.cascades, Some((2, 80.0)));
        assert_eq!(f.bloom, None);
        assert_eq!(f.exposure, Some(1.5));
        assert_eq!(f.scale.unwrap().scale, 0.75);
        assert_eq!(f.lod, None, "no level of detail was turned on");

        let mut plain = FrameData::default();
        apply(&mut plain, &QualityOverrides::NONE);
        assert!(plain.scale.is_none() && plain.shadows.is_none());
        assert_eq!(plain.texture_compression, None);
    }

    /// A phone preset stores textures as blocks with normal maps exact, unless the scene
    /// already chose (decision 0593).
    #[test]
    fn phone_presets_compress_textures() {
        use engine_core::quality::DeviceClass;
        let phone = QualityOverrides::preset_for("high", DeviceClass::Phone).unwrap();
        let mut f = FrameData::default();
        apply(&mut f, &phone);
        assert_eq!(f.texture_compression, Some(false));
        let mut chosen = FrameData {
            texture_compression: Some(true),
            ..FrameData::default()
        };
        apply(&mut chosen, &phone);
        assert_eq!(chosen.texture_compression, Some(true));
    }
}
