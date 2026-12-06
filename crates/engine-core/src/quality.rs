//! A player's quality choice laid over the scene's opt-in looks (decision 0610, roadmap SHP-1).
//!
//! The host (a window, a headless run asked with `settings`, a screenshot) puts a
//! [`QualityOverrides`] in the world; extraction lowers the looks the scene turned on with it.
//! It is presentation: never registered, saved or hashed, and no system reads it, so every
//! preset gives the same state hash. Without the resource a frame is extracted as before.

use bevy_ecs::prelude::*;

/// Preset names, lowest first. `high` changes nothing: the scene as its author made it.
pub const PRESETS: [&str; 3] = ["low", "medium", "high"];

/// What a preset (and the player's own render scale and brightness) does to the looks of a
/// frame. Each field only lowers or scales a look the scene opted into; none turns a look on.
#[derive(Resource, Debug, Clone, Copy, PartialEq)]
pub struct QualityOverrides {
    /// Largest shadow map size in texels; 0 turns shadow maps off.
    pub shadow_resolution_max: u32,
    /// Most shadow cascades; below 2 keeps one map.
    pub cascades_max: u32,
    /// Multiplies the `LevelOfDetail` sizes (2 switches to reduced meshes at twice the size).
    pub lod_scale: f32,
    /// Multiplies the scene's `RenderScale` (1 when it has none).
    pub render_scale: f32,
    /// Keeps `Bloom`.
    pub bloom: bool,
    /// Keeps `RayTracing`.
    pub ray_tracing: bool,
    /// Multiplies the `ToneMapping` exposure (scenes without tone mapping are not changed).
    pub brightness: f32,
    /// Multisampling of a window opened with these settings: 1 or 4.
    pub msaa: u32,
}

impl QualityOverrides {
    /// Changes nothing (the `high` preset at render scale and brightness 1).
    pub const NONE: Self = Self {
        shadow_resolution_max: u32::MAX,
        cascades_max: 4,
        lod_scale: 1.0,
        render_scale: 1.0,
        bloom: true,
        ray_tracing: true,
        brightness: 1.0,
        msaa: 4,
    };

    /// The overrides of a preset in [`PRESETS`].
    pub fn preset(name: &str) -> Option<Self> {
        match name {
            "low" => Some(Self {
                shadow_resolution_max: 1024,
                cascades_max: 2,
                lod_scale: 2.0,
                render_scale: 0.75,
                bloom: false,
                ray_tracing: false,
                brightness: 1.0,
                msaa: 1,
            }),
            "medium" => Some(Self {
                shadow_resolution_max: 2048,
                cascades_max: 3,
                lod_scale: 1.5,
                ray_tracing: false,
                ..Self::NONE
            }),
            "high" => Some(Self::NONE),
            _ => None,
        }
    }

    /// True when extraction would change nothing.
    pub fn is_none(&self) -> bool {
        *self == Self::NONE
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn presets_go_from_cheap_to_unchanged() {
        assert!(QualityOverrides::preset("high").unwrap().is_none());
        let low = QualityOverrides::preset("low").unwrap();
        let medium = QualityOverrides::preset("medium").unwrap();
        assert!(low.shadow_resolution_max < medium.shadow_resolution_max);
        assert!(low.lod_scale > medium.lod_scale && medium.lod_scale > 1.0);
        assert!(!low.bloom && medium.bloom);
        assert!(PRESETS.iter().all(|p| QualityOverrides::preset(p).is_some()));
        assert_eq!(QualityOverrides::preset("ultra"), None);
    }
}
