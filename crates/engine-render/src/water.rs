//! Water surfaces (WLD-5, decisions 0433 and 0434): what the extraction takes from `Water`
//! components, and the fog under the surface.
//!
//! A `Water` entity is listed among the frame's see-through entities, so it gets a slot and
//! the scene-reading pipeline of REN-9 (`renderer/see_through.rs`); its water numbers ride
//! in the same settings array, and `shaders/water.wgsl` draws it. The frame owns both lists
//! (`FrameData::see_through`, `FrameData::water`), sorted by entity id; nothing here keeps
//! state between frames. The fog under the surface is chosen when the frame is recorded,
//! from its first view's eye ([`under`]), since only then is the camera known.

use crate::extract::{Blend, FrameData, ViewShift};
use engine_core::builtin::Position;
use engine_core::scene::SceneId;
use engine_core::see_through::SeeThrough;
use engine_core::spatial::{LookAt, Transform};
use engine_core::water::Water;
use glam::{Mat4, Vec3};

/// One `Water` of the frame.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct WaterData {
    pub entity: u64,
    pub water: Water,
    /// Where it is drawn: the body test reads it (decision 0434).
    pub world: Mat4,
}

/// The `Water` of entity `id`, if it has one.
pub(crate) fn water_of(frame: &FrameData, id: u64) -> Option<&Water> {
    frame
        .water
        .binary_search_by_key(&id, |w| w.entity)
        .ok()
        .map(|i| &frame.water[i].water)
}

/// The fog while `eye` is in a water body (decision 0434): the first body in entity order
/// that holds it and has `under_fog`, as (colour, density). `None` keeps the scene's fog.
pub fn under(frame: &FrameData, eye: Vec3) -> Option<(Vec3, f32)> {
    frame
        .water
        .iter()
        .find(|w| w.water.under_fog > 0.0 && in_body(&w.world, w.water.depth, eye))
        .map(|w| {
            let d = w.water.deep;
            (Vec3::new(d.r, d.g, d.b), w.water.under_fog)
        })
}

/// The three water words of the settings array (`water_a`, `water_b`, `water_c` in
/// `see_through.wgsl`).
pub(crate) fn gpu_words(w: &Water) -> [[f32; 4]; 3] {
    [
        [w.shallow.r, w.shallow.g, w.shallow.b, w.clarity],
        [w.deep.r, w.deep.g, w.deep.b, w.foam],
        [w.waves, w.wave_size, w.wave_speed, 1.0],
    ]
}

/// The `SeeThrough` a water draws with: its refraction; the rest is water.wgsl's.
fn see_through_of(w: &Water) -> SeeThrough {
    SeeThrough {
        refraction: w.refraction,
        ..SeeThrough::default()
    }
}

/// Lists the world's `Water` entities in `frame.water` and among `frame.see_through` (where
/// `Water` wins over a `SeeThrough` on the same entity). Runs after the see-through list is
/// extracted.
pub(crate) fn extract(
    world: &bevy_ecs::world::World,
    (blend, shift): (Option<&Blend>, Option<&ViewShift>),
    frame: &mut FrameData,
) {
    let Some(mut q) = world.try_query::<(
        bevy_ecs::entity::Entity,
        &SceneId,
        &Water,
        Option<&Transform>,
        Option<&Position>,
        Option<&LookAt>,
    )>() else {
        return;
    };
    frame.water = q
        .iter(world)
        .map(|(e, id, w, t, p, l)| WaterData {
            entity: id.0,
            water: *w,
            world: crate::extract::place(world, (blend, shift), e, id.0, (t, p, l)),
        })
        .collect();
    frame.water.sort_unstable_by_key(|w| w.entity);
    for w in &frame.water {
        let st = see_through_of(&w.water);
        match frame.see_through.binary_search_by_key(&w.entity, |(e, _)| *e) {
            Ok(i) => frame.see_through[i].1 = st,
            Err(i) => frame.see_through.insert(i, (w.entity, st)),
        }
    }
}

/// The point `p` is in the body of a water whose world matrix is `m`: inside the `plane`
/// primitive's unit square in the entity's own space, at or below the surface and at most
/// `depth` metres (world) below it (decision 0434). A matrix that cannot be inverted holds
/// nothing.
pub fn in_body(m: &Mat4, depth: f32, p: Vec3) -> bool {
    if m.determinant().abs() < 1e-12 {
        return false;
    }
    let local = m.inverse().transform_point3(p);
    let up = m.transform_vector3(Vec3::Y);
    let up_len = up.length();
    if up_len < 1e-6 {
        return false;
    }
    // Depth is in world metres: measured along the surface's up in the world, so a plane
    // scaled in y does not stretch it.
    let surface = m.transform_point3(Vec3::new(local.x, 0.0, local.z));
    let below = (surface - p).dot(up / up_len);
    local.x.abs() <= 0.5 && local.z.abs() <= 0.5 && (0.0..=depth).contains(&below)
}

#[cfg(test)]
mod tests {
    use super::*;
    use glam::Quat;

    #[test]
    fn body_is_the_scaled_square_down_to_depth() {
        // A 20 x 10 m pool whose surface is at y = 1.
        let m = Mat4::from_scale_rotation_translation(
            Vec3::new(20.0, 1.0, 10.0),
            Quat::IDENTITY,
            Vec3::new(0.0, 1.0, 0.0),
        );
        assert!(in_body(&m, 3.0, Vec3::new(0.0, 0.5, 0.0)));
        assert!(in_body(&m, 3.0, Vec3::new(9.9, -1.9, 4.9)));
        assert!(!in_body(&m, 3.0, Vec3::new(0.0, 1.1, 0.0)), "above the surface");
        assert!(!in_body(&m, 3.0, Vec3::new(0.0, -2.1, 0.0)), "below the body");
        assert!(!in_body(&m, 3.0, Vec3::new(10.1, 0.5, 0.0)), "beside the pool");
        // The depth stays in metres when the plane is scaled in y.
        let tall = Mat4::from_scale(Vec3::new(4.0, 10.0, 4.0));
        assert!(in_body(&tall, 2.0, Vec3::new(0.0, -1.9, 0.0)));
        assert!(!in_body(&tall, 2.0, Vec3::new(0.0, -2.1, 0.0)));
        // A flattened plane holds nothing.
        assert!(!in_body(
            &Mat4::from_scale(Vec3::new(1.0, 0.0, 1.0)),
            2.0,
            Vec3::ZERO
        ));
    }
}
