//! The `sounds` debug layer (package TLS-2, decision 0631): where sounds come from.
//!
//! Every `AudioSource`: a small cyan ball at the entity, and with `SoundSpatial` a ring of
//! `min_distance` (full gain) and of `max_distance` (silence). Read-only.

use crate::{AudioSource, SoundSpatial};
use bevy_ecs::prelude::*;
use engine_core::active::Off;
use engine_core::debug::{DebugLayers, DebugList, colors};
use engine_core::scene::SceneId;
use engine_core::spatial::Transform;

const MAX: usize = 512;

pub(crate) fn install(world: &mut World) {
    DebugLayers::add(
        world,
        "sounds",
        "sound sources, with their full-gain and silence distances",
        sounds,
    );
}

fn sounds(world: &World, out: &mut DebugList) {
    let Some(mut q) = world
        .try_query_filtered::<(&SceneId, &AudioSource, Option<&SoundSpatial>, &Transform), Without<Off>>()
    else {
        return;
    };
    let mut rows: Vec<_> = q.iter(world).collect();
    rows.sort_by_key(|r| r.0.0);
    for (_, _, spatial, t) in rows.into_iter().take(MAX) {
        let at = [t.translation.x, t.translation.y, t.translation.z];
        out.sphere(at, 0.15, colors::CYAN);
        if let Some(s) = spatial {
            out.sphere(at, s.min_distance, colors::CYAN);
            out.sphere(at, s.max_distance, [0.0, 0.4, 0.5, 1.0]);
        }
    }
}
