//! Debug views (decision 0420): pictures that show one thing the renderer computed instead
//! of the lit image, for an agent that cannot tell from a picture why it is dark or slow.
//!
//! Seven views are a value of the lit shader's surface (`debug_color` in `pbr.wgsl`, picked
//! by bits of the lights uniform's flag word). Overdraw and wireframe need other pipeline
//! state (additive blending, line rasterization), so they are a pass of their own over the
//! static models (`renderer/debug_pass.rs`). A frame drawn with a view keeps every count and
//! cull of the plain frame: only the colour of a fragment changes, and the overlay passes
//! add their draws.

use crate::extract::FrameData;

/// One debug view. `code` is the number the shader switches on (0 is the lit picture).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum DebugView {
    /// Base colour times tint and texture, linear.
    BaseColour,
    /// World-space shading normal, `n * 0.5 + 0.5`.
    Normals,
    /// Distance from the eye as grey `1 / (1 + d / 10)`: white at the eye, half at 10 m.
    Depth,
    /// Roughness in red, metallic in green.
    RoughnessMetallic,
    /// Lights reaching each pixel, on the ramp of [`DebugView::RAMP`].
    LightCount,
    /// The sun shadow cascade read (1 red, 2 green, 3 blue, 4 yellow; grey outside every
    /// map or without shadows), darker where the sun is shadowed.
    ShadowCascade,
    /// The level of detail drawn (0 full detail), on the ramp.
    LevelOfDetail,
    /// Fragments per pixel over static models, 1/16 grey each, depth test off.
    Overdraw,
    /// Triangle edges of static models in white over the dimmed base colour. Needs a device
    /// that draws lines from triangles (`POLYGON_MODE_LINE`).
    Wireframe,
}

impl DebugView {
    pub const ALL: [DebugView; 9] = [
        Self::BaseColour,
        Self::Normals,
        Self::Depth,
        Self::RoughnessMetallic,
        Self::LightCount,
        Self::ShadowCascade,
        Self::LevelOfDetail,
        Self::Overdraw,
        Self::Wireframe,
    ];

    /// The counting ramp of the light count and level of detail views.
    pub const RAMP: &'static str =
        "0 dark blue, 1 blue, 2 cyan, 3 green, 4 yellow-green, 5 yellow, 6 orange, 7 red, 8+ white";

    /// Its name in operations (`observe_screenshot`'s `view`).
    pub fn name(self) -> &'static str {
        match self {
            Self::BaseColour => "base_colour",
            Self::Normals => "normals",
            Self::Depth => "depth",
            Self::RoughnessMetallic => "roughness_metallic",
            Self::LightCount => "light_count",
            Self::ShadowCascade => "shadow_cascade",
            Self::LevelOfDetail => "lod",
            Self::Overdraw => "overdraw",
            Self::Wireframe => "wireframe",
        }
    }

    /// The view named `name`, as [`DebugView::name`] spells it.
    pub fn parse(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|v| v.name() == name)
    }

    /// The number `debug_color` in `pbr.wgsl` switches on.
    pub(crate) fn code(self) -> u32 {
        match self {
            Self::BaseColour => 1,
            Self::Normals => 2,
            Self::Depth => 3,
            Self::RoughnessMetallic => 4,
            Self::LightCount => 5,
            Self::ShadowCascade => 6,
            Self::LevelOfDetail => 7,
            Self::Overdraw => 8,
            Self::Wireframe => 9,
        }
    }

    /// Takes off `frame` what would hide the view's values: bloom, post effects, depth of
    /// field and a tone curve other than filmic (they would blur and grade them), render scale, fog, the sky and environment background,
    /// reflection probes and ray tracing; and makes every camera clear to black. What is
    /// drawn, culled and counted stays as it was. Sprites, particles and screen UI draw as
    /// usual on top.
    pub fn strip(frame: &mut FrameData) {
        frame.bloom = None;
        frame.effects = Default::default();
        // Either sends the world through the HDR target, where the debug pass draws no
        // overlay (decision 0886); the filmic curve is the one drawn without it.
        frame.depth_of_field = None;
        frame.tone_curve = Default::default();
        frame.scale = None;
        frame.fog = None;
        frame.sky = None;
        frame.environment = None;
        frame.probes.clear();
        frame.ray_tracing = None;
        for c in &mut frame.cameras {
            c.camera.clear_color = engine_core::spatial::Color {
                r: 0.0,
                g: 0.0,
                b: 0.0,
                a: 1.0,
            };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::DebugView;

    #[test]
    fn names_and_codes_are_distinct_and_parse_back() {
        let mut codes: Vec<u32> = DebugView::ALL.iter().map(|v| v.code()).collect();
        codes.dedup();
        assert_eq!(
            codes,
            (1..=9).collect::<Vec<_>>(),
            "codes 1..9 in order, as pbr.wgsl"
        );
        for v in DebugView::ALL {
            assert_eq!(DebugView::parse(v.name()), Some(v));
        }
        assert_eq!(DebugView::parse("lit"), None);
    }

    #[test]
    fn strip_leaves_nothing_that_needs_the_hdr_target() {
        let mut frame = crate::extract::FrameData {
            depth_of_field: Some(engine_core::depth_of_field::DepthOfField::default()),
            tone_curve: engine_core::spatial::ToneCurveKind::Neutral,
            exposure: Some(1.0),
            ..Default::default()
        };
        DebugView::strip(&mut frame);
        assert!(frame.depth_of_field.is_none());
        assert_eq!(frame.tone_curve, engine_core::spatial::ToneCurveKind::Filmic);
    }
}
