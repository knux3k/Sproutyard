//! A player's quality choice laid over the scene's opt-in looks (decision 0610, roadmap SHP-1).
//!
//! The host (a window, a headless run asked with `settings`, a screenshot) puts a
//! [`QualityOverrides`] in the world; extraction lowers the looks the scene turned on with it.
//! It is presentation: never registered, saved or hashed, and no system reads it, so every
//! preset gives the same state hash. Without the resource a frame is extracted as before.
//!
//! The same three names mean cheaper settings on a phone or standalone headset (decision
//! 0593, roadmap PLT-3): [`DeviceClass::HERE`] says which machine this build runs on, so a
//! player's settings file and menu are the same everywhere.

use bevy_ecs::prelude::*;

/// Preset names, lowest first. On a desktop `high` changes nothing: the scene as its author
/// made it.
pub const PRESETS: [&str; 3] = ["low", "medium", "high"];

/// The kind of machine the presets are tuned for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DeviceClass {
    /// A desktop, laptop or handheld PC GPU.
    Desktop,
    /// A phone, tablet or standalone headset GPU: a tile renderer with little bandwidth and a
    /// tight power budget. Cheap multisampling, expensive full-screen passes and shadow maps.
    Phone,
}

impl DeviceClass {
    /// The class of the machine this build runs on: Android builds are phones.
    pub const HERE: Self = if cfg!(target_os = "android") {
        Self::Phone
    } else {
        Self::Desktop
    };
}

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
    /// Stores model textures as GPU blocks (BC7, ASTC or ETC2, whichever the GPU samples;
    /// decisions 0283, 0593) as if the scene had `TextureCompression` with normal maps kept
    /// exact. A quarter of the texture memory and bandwidth for a small loss of detail.
    pub texture_compression: bool,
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
        texture_compression: false,
    };

    /// The overrides of a preset in [`PRESETS`] on this machine ([`DeviceClass::HERE`]).
    pub fn preset(name: &str) -> Option<Self> {
        Self::preset_for(name, DeviceClass::HERE)
    }

    /// The overrides of a preset in [`PRESETS`] for a machine of `class`.
    pub fn preset_for(name: &str, class: DeviceClass) -> Option<Self> {
        match class {
            DeviceClass::Desktop => Self::desktop(name),
            DeviceClass::Phone => Self::phone(name),
        }
    }

    fn desktop(name: &str) -> Option<Self> {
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
                texture_compression: false,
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

    /// Phone presets (decision 0593). Every one keeps textures as blocks and turns ray tracing
    /// off (phone GPUs have little bandwidth and rarely ray queries). Multisampling stays on
    /// above `low`: a tile GPU resolves it in tile memory, so it costs little. Shadow maps,
    /// cascades and the render scale carry the rest.
    fn phone(name: &str) -> Option<Self> {
        let base = Self {
            ray_tracing: false,
            texture_compression: true,
            ..Self::NONE
        };
        match name {
            "low" => Some(Self {
                shadow_resolution_max: 512,
                cascades_max: 1,
                lod_scale: 2.0,
                render_scale: 0.65,
                bloom: false,
                msaa: 1,
                ..base
            }),
            "medium" => Some(Self {
                shadow_resolution_max: 1024,
                cascades_max: 2,
                lod_scale: 1.5,
                render_scale: 0.8,
                ..base
            }),
            "high" => Some(Self {
                shadow_resolution_max: 2048,
                cascades_max: 2,
                lod_scale: 1.25,
                ..base
            }),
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

    /// Phone presets are cheaper than the desktop ones of the same name, cheapest at `low`,
    /// and always keep textures as blocks (decision 0593).
    #[test]
    fn phone_presets_are_cheaper_than_desktop_ones() {
        let at = |name, class| QualityOverrides::preset_for(name, class).unwrap();
        for name in PRESETS {
            let (desk, phone) = (at(name, DeviceClass::Desktop), at(name, DeviceClass::Phone));
            assert!(
                phone.shadow_resolution_max <= desk.shadow_resolution_max,
                "{name}"
            );
            assert!(phone.cascades_max <= desk.cascades_max, "{name}");
            assert!(phone.render_scale <= desk.render_scale, "{name}");
            assert!(phone.texture_compression && !desk.texture_compression, "{name}");
            assert!(!phone.ray_tracing && !phone.is_none(), "{name}");
        }
        let (low, medium) = (at("low", DeviceClass::Phone), at("medium", DeviceClass::Phone));
        assert!(low.render_scale < medium.render_scale && low.msaa < medium.msaa);
        assert_eq!(QualityOverrides::preset_for("ultra", DeviceClass::Phone), None);
        assert_eq!(DeviceClass::HERE, DeviceClass::Desktop, "tests run on a desktop");
    }
}
