//! Placing a generated asset on an entity without hand-measured numbers (decision 0554): the
//! numbers of a `ModelPlacement` that fits a measured model into the box of an entity's
//! collider, and the `SpriteRegion` and sprite size that crop a sprite's padding. Pure
//! functions of measured values; `generate_run`'s `place` reads the scene and writes them.
//!
//! The model side relies on what normalization guarantees ([`crate::model`]): the model's
//! origin is the middle of its footprint at its lowest point, so putting the origin at the
//! bottom middle of the box stands it on whatever the box stands on.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// How a model is sized to the box.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Fit {
    /// One scale for every axis, as large as fits inside the box (keeps proportions).
    #[default]
    Contain,
    /// Each axis scaled to the box (a car stretched to its collider).
    Stretch,
    /// One scale for every axis that makes the model as tall as the box.
    Height,
}

/// `ModelPlacement` values: offset in the entity's turned frame (unscaled), rotation as a
/// quaternion `[x, y, z, w]`, scale in the model's own axes.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, JsonSchema)]
pub struct Fitted {
    pub offset: [f64; 3],
    pub rotation: [f64; 4],
    pub scale: [f64; 3],
}

/// Rounds to 1e-4: placements are written into scene files people read.
fn r4(v: f64) -> f64 {
    // Adding 0.0 turns -0.0 into 0.0.
    (v * 1e4).round() / 1e4 + 0.0
}

/// Fits a model of normalized `size` (from the model report) into a box of `target` size
/// whose center is `center`, both in the entity's frame in meters. `turn_degrees` turns the
/// model about +Y first and must be a multiple of 90 (other values are rounded to one).
/// Returns `None` when a size is zero or not finite.
pub fn model_placement(
    size: [f64; 3],
    target: [f64; 3],
    center: [f64; 3],
    turn_degrees: f64,
    fit: Fit,
) -> Option<Fitted> {
    let ok = |v: &[f64; 3]| v.iter().all(|x| x.is_finite() && *x > 1e-9);
    if !ok(&size) || !ok(&target) || !center.iter().all(|x| x.is_finite()) {
        return None;
    }
    let quarter = ((turn_degrees / 90.0).round() as i64).rem_euclid(4);
    // A quarter turn swaps the model's x and z in the entity's frame.
    let swapped = quarter % 2 == 1;
    let seen = if swapped {
        [size[2], size[1], size[0]]
    } else {
        size
    };
    let per_axis = [target[0] / seen[0], target[1] / seen[1], target[2] / seen[2]];
    let k = match fit {
        Fit::Stretch => per_axis,
        Fit::Contain => [per_axis[0].min(per_axis[1]).min(per_axis[2]); 3],
        Fit::Height => [per_axis[1]; 3],
    };
    let scale = if swapped { [k[2], k[1], k[0]] } else { k };
    let half = (quarter as f64) * std::f64::consts::FRAC_PI_4;
    Some(Fitted {
        offset: [r4(center[0]), r4(center[1] - target[1] * 0.5), r4(center[2])],
        rotation: [0.0, r4(half.sin()), 0.0, r4(half.cos())],
        scale: scale.map(r4),
    })
}

/// The box `(size, center)` of a `Collider` value (scene JSON) on an entity with this
/// `Transform.scale` and optional `ColliderOffset` translation, in the entity's frame.
/// `None` for shapes without a simple box (meshes, height fields, hulls).
pub fn collider_box(
    collider: &Value,
    scale: [f64; 3],
    offset: Option<[f64; 3]>,
) -> Option<([f64; 3], [f64; 3])> {
    let shape = collider.get("shape")?.as_object()?;
    let (kind, v) = shape.iter().next()?;
    let f = |key: &str| v.get(key).and_then(Value::as_f64);
    let vec3 = |key: &str| -> Option<[f64; 3]> {
        let o = v.get(key)?;
        Some([
            o.get("x")?.as_f64()?,
            o.get("y")?.as_f64()?,
            o.get("z").and_then(Value::as_f64).unwrap_or(0.0),
        ])
    };
    let half: [f64; 3] = match kind.as_str() {
        "Cuboid" => vec3("half_extents")?,
        "RoundCuboid" => vec3("half_extents")?,
        "Ball" => [f("radius")?; 3],
        "Capsule" => {
            let r = f("radius")?;
            [r, f("half_height")? + r, r]
        }
        "Cylinder" | "Cone" => {
            let r = f("radius")?;
            [r, f("half_height")?, r]
        }
        _ => return None,
    };
    let size = [0, 1, 2].map(|i| 2.0 * half[i] * scale[i].abs());
    let off = offset.unwrap_or([0.0; 3]);
    let center = [0, 1, 2].map(|i| off[i] * scale[i]);
    Some((size, center))
}

/// `SpriteRegion` `[x, y, width, height]` and the sprite width for a sprite `height` tall:
/// the visible box when the image has one, else the whole image.
pub fn sprite_region(image_size: [u32; 2], opaque_bounds: Option<[u32; 4]>, height: f64) -> ([u32; 4], f64) {
    let region = opaque_bounds.unwrap_or([0, 0, image_size[0], image_size[1]]);
    let width = if region[3] == 0 {
        height
    } else {
        height * f64::from(region[2]) / f64::from(region[3])
    };
    (region, r4(width))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_model_stands_on_the_bottom_of_its_box() {
        let f = model_placement(
            [1.0, 2.0, 0.5],
            [2.0, 8.0, 2.0],
            [0.0, 0.0, 0.0],
            0.0,
            Fit::Height,
        )
        .unwrap();
        assert_eq!(f.offset, [0.0, -4.0, 0.0]);
        assert_eq!(f.scale, [4.0, 4.0, 4.0]);
        assert_eq!(f.rotation, [0.0, 0.0, 0.0, 1.0]);
        let s = model_placement(
            [1.0, 2.0, 0.5],
            [2.0, 8.0, 2.0],
            [0.0, 1.0, 0.0],
            0.0,
            Fit::Stretch,
        )
        .unwrap();
        assert_eq!(s.scale, [2.0, 4.0, 4.0]);
        assert_eq!(s.offset, [0.0, -3.0, 0.0]);
        let c = model_placement([1.0, 2.0, 0.5], [2.0, 8.0, 2.0], [0.0; 3], 0.0, Fit::Contain).unwrap();
        assert_eq!(c.scale, [2.0; 3]);
    }

    #[test]
    fn a_quarter_turn_swaps_the_axes_it_fits() {
        // Long along x; turned a quarter, it must fill a box that is long along z.
        let f = model_placement([4.0, 1.0, 1.0], [1.0, 1.0, 4.0], [0.0; 3], 90.0, Fit::Stretch).unwrap();
        assert_eq!(f.scale, [1.0, 1.0, 1.0]);
        let q = r4(std::f64::consts::FRAC_1_SQRT_2);
        assert_eq!(f.rotation, [0.0, q, 0.0, q]);
        assert!(model_placement([0.0, 1.0, 1.0], [1.0; 3], [0.0; 3], 0.0, Fit::Contain).is_none());
    }

    #[test]
    fn collider_boxes_follow_shape_scale_and_offset() {
        let cube = json!({"shape": {"Cuboid": {"half_extents": {"x": 0.5, "y": 0.5, "z": 0.5}}}});
        assert_eq!(
            collider_box(&cube, [1.2, 8.0, 1.2], None),
            Some(([1.2, 8.0, 1.2], [0.0, 0.0, 0.0]))
        );
        let capsule = json!({"shape": {"Capsule": {"half_height": 0.5, "radius": 0.25}}});
        assert_eq!(
            collider_box(&capsule, [1.0; 3], Some([0.0, 1.0, 0.0])),
            Some(([0.5, 1.5, 0.5], [0.0, 1.0, 0.0]))
        );
        let hull = json!({"shape": {"ConvexHull": {"model": "a.glb"}}});
        assert_eq!(collider_box(&hull, [1.0; 3], None), None);
    }

    #[test]
    fn sprite_regions_crop_to_the_visible_box() {
        assert_eq!(
            sprite_region([64, 64], Some([8, 4, 32, 48]), 1.5),
            ([8, 4, 32, 48], 1.0)
        );
        assert_eq!(sprite_region([64, 32], None, 1.0), ([0, 0, 64, 32], 2.0));
    }
}
