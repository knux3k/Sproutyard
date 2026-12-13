//! The debug layers the development console asked for (decision 0638): added to the copy of
//! each window frame with the code `observe_screenshot` uses. Presentation only; the
//! simulation never reads `ConsoleLayers`, and a build without the console never has it.

use crate::debug_draw::{self, DebugRequest};
use crate::extract::{CameraData, FrameData};
use bevy_ecs::world::World;
use engine_core::console::ConsoleLayers;

/// Draws the console's layers and labels onto `frame` as seen by `cam` on a `size` window.
/// Nothing happens when none are on. A layer that cannot be drawn is skipped silently: a
/// debug view must never stop the game.
pub fn apply(frame: &mut FrameData, world: &World, cam: &CameraData, size: (u32, u32)) {
    let Some(on) = world.get_resource::<ConsoleLayers>().filter(|l| !l.is_empty()) else {
        return;
    };
    if size.1 == 0 {
        return;
    }
    let view = cam.view(size.0 as f32 / size.1 as f32);
    let req = DebugRequest {
        // A copy: the request owns its names, the resource stays the console's.
        layers: on.layers.clone(),
        labels: on.labels,
    };
    let _ = debug_draw::apply(frame, world, &view, size, &req);
}
