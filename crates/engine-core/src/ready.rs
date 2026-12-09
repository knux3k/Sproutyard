//! What a scene will draw later that the renderer makes ready with its first frame
//! (decision 0724), so the first frame that draws it does not stop to load or compile.
//! Presentation only: no system reads it, and it is not in the state hash.

use bevy_ecs::prelude::Resource;
use bevy_reflect::Reflect;

/// Things drawn after the first frame (a menu opened later, an animal that arrives later) to
/// load or build while the first frame is prepared, or as soon as they are listed.
#[derive(Resource, Reflect, Debug, Clone, PartialEq, Default)]
pub struct RenderReady {
    /// Sprite and UI images, by the names a `UiImage` or `Sprite` uses.
    pub images: Vec<String>,
    /// Skinned meshes will be drawn: the deforming pipelines of the plain material (and its
    /// see-through form) are made now, not on the first skinned draw.
    pub skinned: bool,
}
