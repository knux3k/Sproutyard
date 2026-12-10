//! Decals (REN-7, decisions 0391 and 0392): marks projected onto the world.
//!
//! All three components are presentation: the renderer reads them and no system does, so a
//! scene without them draws and hashes as before.
//!
//! - [`Decal`]: a box around the entity, projected along its local -Y onto opaque surfaces,
//!   changing their base colour by an image's alpha.
//! - [`DecalSurface`]: beside a `Decal`, also bends the normal and sets the roughness.
//! - [`RefuseDecals`]: an entity whose surfaces no decal lands on (a character standing in a
//!   blob shadow's box, a glass pane).

use crate::spatial::Vec2;
use bevy_ecs::prelude::Component;
use bevy_reflect::Reflect;

/// Largest side of a decal's box in metres.
pub const MAX_SIZE: f32 = 1000.0;

/// A mark projected onto the surfaces inside a box (decision 0391): `size.x` by `depth` by
/// `size.y` metres around the entity, scaled and turned by its transform, projected along
/// the entity's local -Y. Unturned, it lands on the floor; turn it to face a wall
/// (for a wall facing +Z: a rotation of 90 degrees about X).
///
/// - `image`: a picture file (PNG); its colour replaces the surface's base colour by its
///   alpha times `opacity`. Its top edge lies toward the entity's local -Z.
/// - `opacity`: 0 to 1.
/// - `fade_seconds`: 0 keeps it; otherwise it fades out over that many seconds of game time
///   from game tick `start_tick` (`engine.tick` when a script spawns it), then draws nothing
///   (decision 0392). Give the entity `DestroyAt` (or call `engine.destroy`) to remove it
///   then.
#[derive(Component, Reflect, Debug, Clone, PartialEq)]
pub struct Decal {
    pub image: String,
    pub size: Vec2,
    pub depth: f32,
    pub opacity: f32,
    pub fade_seconds: f32,
    pub start_tick: u64,
}

impl Default for Decal {
    fn default() -> Self {
        Self {
            image: String::new(),
            size: Vec2 { x: 1.0, y: 1.0 },
            depth: 1.0,
            opacity: 1.0,
            fade_seconds: 0.0,
            start_tick: 0,
        }
    }
}

impl Decal {
    /// How much of `opacity` is left at game time `now` (seconds) with ticks of `dt`
    /// seconds: 1 until it starts, then `1 - t²` over `fade_seconds`, so a mark holds most of
    /// its strength for a while and then goes quickly. 0 when it has faded.
    pub fn fade_at(&self, now: f64, dt: f64) -> f32 {
        if self.fade_seconds <= 0.0 {
            return 1.0;
        }
        let age = now - self.start_tick as f64 * dt;
        let t = (age / self.fade_seconds as f64).clamp(0.0, 1.0) as f32;
        1.0 - t * t
    }
}

/// Beside a [`Decal`]: the mark also bends the surface normal with `normal_image` (a
/// tangent-space normal map, empty for none) and replaces the roughness with `roughness`
/// (0 to 1; negative keeps the surface's), both by the decal's alpha (decision 0391).
#[derive(Component, Reflect, Debug, Clone, PartialEq)]
pub struct DecalSurface {
    pub normal_image: String,
    pub roughness: f32,
}

impl Default for DecalSurface {
    fn default() -> Self {
        Self {
            normal_image: String::new(),
            roughness: -1.0,
        }
    }
}

/// No decal lands on this entity's models (decision 0392).
#[derive(Component, Reflect, Debug, Clone, Copy, PartialEq, Default)]
pub struct RefuseDecals;

/// Load-time check of [`Decal`].
pub fn check_decal(value: &mut dyn bevy_reflect::Reflect) -> Result<(), String> {
    let Some(d) = value.downcast_mut::<Decal>() else {
        return Err("a value of another type was given for `Decal`".to_string());
    };
    if d.image.trim().is_empty() {
        return Err("`Decal.image` must name a picture file".to_string());
    }
    for (name, v) in [("size.x", d.size.x), ("size.y", d.size.y), ("depth", d.depth)] {
        if !(v.is_finite() && v > 0.0 && v <= MAX_SIZE) {
            return Err(format!(
                "`Decal.{name}` must be above 0 and at most {MAX_SIZE} metres, got {v}"
            ));
        }
    }
    if !(d.opacity.is_finite() && (0.0..=1.0).contains(&d.opacity)) {
        return Err(format!("`Decal.opacity` must be 0 to 1, got {}", d.opacity));
    }
    if !(d.fade_seconds.is_finite() && d.fade_seconds >= 0.0) {
        return Err(format!(
            "`Decal.fade_seconds` must be 0 (keep) or more, got {}",
            d.fade_seconds
        ));
    }
    Ok(())
}

/// Load-time check of [`DecalSurface`].
pub fn check_decal_surface(value: &mut dyn bevy_reflect::Reflect) -> Result<(), String> {
    let Some(d) = value.downcast_mut::<DecalSurface>() else {
        return Err("a value of another type was given for `DecalSurface`".to_string());
    };
    if !(d.roughness.is_finite() && d.roughness <= 1.0) {
        return Err(format!(
            "`DecalSurface.roughness` must be 0 to 1, or negative to keep the surface's, got {}",
            d.roughness
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn check_refuses_bad_numbers_and_an_empty_image() {
        let ok = Decal {
            image: "marks/hole.png".into(),
            ..Default::default()
        };
        assert!(check_decal(&mut ok.clone()).is_ok());
        let mut flat = Decal {
            depth: 0.0,
            ..ok.clone()
        };
        assert!(check_decal(&mut flat).unwrap_err().contains("depth"));
        let mut strong = Decal {
            opacity: 1.5,
            ..ok.clone()
        };
        assert!(check_decal(&mut strong).unwrap_err().contains("opacity"));
        let mut nameless = Decal::default();
        assert!(check_decal(&mut nameless).unwrap_err().contains("image"));
        let mut shiny = DecalSurface {
            roughness: 2.0,
            ..Default::default()
        };
        assert!(check_decal_surface(&mut shiny).is_err());
        assert!(check_decal_surface(&mut DecalSurface::default()).is_ok());
    }

    #[test]
    fn fading_follows_game_time_from_the_start_tick() {
        let d = Decal {
            image: "a.png".into(),
            fade_seconds: 2.0,
            start_tick: 60,
            ..Default::default()
        };
        let dt = 1.0 / 60.0;
        assert_eq!(d.fade_at(0.5, dt), 1.0, "before it starts");
        assert_eq!(d.fade_at(1.0, dt), 1.0);
        assert!((d.fade_at(2.0, dt) - 0.75).abs() < 1e-6, "halfway: 1 - 0.25");
        assert_eq!(d.fade_at(3.0, dt), 0.0);
        assert_eq!(d.fade_at(99.0, dt), 0.0);
        let kept = Decal {
            fade_seconds: 0.0,
            ..d
        };
        assert_eq!(kept.fade_at(99.0, dt), 1.0);
    }
}
