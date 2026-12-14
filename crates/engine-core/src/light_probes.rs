//! Baked light for still scenes (REN-11, decisions 0398 and 0399).
//!
//! [`LightProbes`] puts a grid of light probes in a box around its entity. The operation
//! `light_bake` draws the still scene from every probe, keeps how much light arrives from
//! each direction (four numbers per colour), and writes that to the file the component
//! names. The renderer then lights every surface in the box from the grid instead of the
//! flat `AmbientLight` or `Environment` light: a ball rolling through a room picks up the
//! colour of the floor the sun falls on. [`NotBaked`] keeps a moving object out of the
//! bake. Presentation only: no system reads either component, and a scene without them draws
//! exactly as before.

use crate::spatial::Vec3;
use bevy_ecs::prelude::Component;
use bevy_reflect::Reflect;

/// Most probes along one axis of the grid.
pub const MAX_PER_AXIS: u32 = 64;
/// Most probes in one grid (a bake draws the scene six times per probe and bounce).
pub const MAX_PROBES: u32 = 8192;
/// Most times light is passed on between surfaces in a bake.
pub const MAX_BOUNCES: u32 = 4;
/// Smallest spacing between probes, in metres.
pub const MIN_SPACING: f32 = 0.1;

/// A grid of baked light probes in a box centred on the entity (decision 0398).
///
/// - `extent`: half size of the box in metres along x, y and z (the entity's rotation is not
///   used). Keep the probes in the air: a probe inside a wall sees its back faces and darkens
///   what is near it.
/// - `spacing`: metres between probes (0.1 or more); the grid is centred in the box with
///   `floor(2 * extent / spacing) + 1` probes per axis, at most 64 per axis and 8192 in all.
/// - `file`: the bake, relative to the scene file (`room.light`); `light_bake` writes it. A
///   missing or out-of-date file draws the scene without the grid, with a warning.
/// - `bounces`: how often light is passed on between surfaces (1 to 4): 1 is light that hit
///   one surface on its way to the probe, 2 also lights the walls from the grid.
///
/// One grid per scene: with several, the one with the lowest entity id is used.
#[derive(Component, Reflect, Debug, Clone, PartialEq)]
pub struct LightProbes {
    pub extent: Vec3,
    pub spacing: f32,
    pub file: String,
    pub bounces: u32,
}

impl Default for LightProbes {
    fn default() -> Self {
        Self {
            extent: Vec3 {
                x: 4.0,
                y: 2.0,
                z: 4.0,
            },
            spacing: 1.0,
            file: String::new(),
            bounces: 2,
        }
    }
}

impl LightProbes {
    /// Probes per axis: `floor(2 * extent / spacing) + 1`, at least 1 and at most
    /// [`MAX_PER_AXIS`].
    pub fn counts(&self) -> [u32; 3] {
        let spacing = self.spacing.max(MIN_SPACING);
        [self.extent.x, self.extent.y, self.extent.z].map(|e| {
            // A hair over, so 3.6 / 1.2 counts 3 whole spacings, not 2.9999998.
            let n = (2.0 * e.abs() / spacing + 1e-4).floor() + 1.0;
            if n.is_finite() {
                (n as u32).clamp(1, MAX_PER_AXIS)
            } else {
                1
            }
        })
    }
}

/// Keeps an entity's model out of a `light_bake`: put it on what moves through a baked room
/// (a ball, a door, a character), so the grid does not hold its shadow or colour where it
/// stood during the bake. It is still lit by the grid (decision 0398).
#[derive(Component, Reflect, Debug, Clone, Copy, PartialEq, Default)]
pub struct NotBaked;

/// Load-time check of [`LightProbes`].
pub fn check_light_probes(value: &mut dyn bevy_reflect::Reflect) -> Result<(), String> {
    let Some(p) = value.downcast_mut::<LightProbes>() else {
        return Err("a value of another type was given for `LightProbes`".to_string());
    };
    for (name, v) in [
        ("extent.x", p.extent.x),
        ("extent.y", p.extent.y),
        ("extent.z", p.extent.z),
    ] {
        if !(v.is_finite() && (0.0..=10_000.0).contains(&v)) {
            return Err(format!("`LightProbes.{name}` must be 0 to 10000 metres, got {v}"));
        }
    }
    if !(p.spacing.is_finite() && p.spacing >= MIN_SPACING) {
        return Err(format!(
            "`LightProbes.spacing` must be at least {MIN_SPACING} metres, got {}",
            p.spacing
        ));
    }
    if !(1..=MAX_BOUNCES).contains(&p.bounces) {
        return Err(format!(
            "`LightProbes.bounces` must be 1 to {MAX_BOUNCES}, got {}",
            p.bounces
        ));
    }
    if p.file.trim().is_empty() {
        return Err("`LightProbes.file` names the bake, relative to the scene file (room.light)".to_string());
    }
    let n = p.counts();
    let total = n.iter().map(|&c| u64::from(c)).product::<u64>();
    if total > u64::from(MAX_PROBES) {
        return Err(format!(
            "`LightProbes` makes {}x{}x{} = {total} probes, more than {MAX_PROBES}: raise `spacing` or shrink `extent`",
            n[0], n[1], n[2]
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn grid(x: f32, spacing: f32) -> LightProbes {
        LightProbes {
            extent: Vec3 { x, y: 1.0, z: 0.0 },
            spacing,
            file: "a.light".to_string(),
            bounces: 2,
        }
    }

    #[test]
    fn counts_cover_the_box() {
        assert_eq!(grid(2.0, 1.0).counts(), [5, 3, 1]);
        assert_eq!(grid(2.2, 1.0).counts(), [5, 3, 1]);
        assert_eq!(grid(1.8, 1.2).counts(), [4, 2, 1]);
        assert_eq!(grid(1000.0, 0.5).counts(), [MAX_PER_AXIS, 5, 1]);
    }

    #[test]
    fn check_refuses_bad_grids() {
        assert!(check_light_probes(&mut grid(2.0, 1.0)).is_ok());
        assert!(check_light_probes(&mut grid(2.0, 0.0)).is_err());
        assert!(check_light_probes(&mut grid(f32::NAN, 1.0)).is_err());
        let mut many = grid(31.0, 1.0);
        many.extent.y = 31.0;
        many.extent.z = 31.0;
        assert!(check_light_probes(&mut many).unwrap_err().contains("8192"));
        let mut no_file = grid(2.0, 1.0);
        no_file.file.clear();
        assert!(check_light_probes(&mut no_file).is_err());
        let mut bounces = grid(2.0, 1.0);
        bounces.bounces = 0;
        assert!(check_light_probes(&mut bounces).is_err());
    }
}
