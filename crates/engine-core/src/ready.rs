//! What a scene will draw later that the renderer makes ready with its first frame
//! (decision 0724), so the first frame that draws it does not stop to load or compile, and
//! what a window shows while the next scene loads (decision 0552). Presentation only: no
//! system reads them.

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

/// What a window shows while it loads the next scene (decision 0552): a background color,
/// an optional picture over the whole screen, a progress bar and one tip. Read from the scene
/// that asks for the change; presentation only, like [`RenderReady`]. Without it the window
/// shows a dark screen with a white bar.
#[derive(Resource, Reflect, Debug, Clone, PartialEq)]
pub struct LoadingCard {
    /// Picture over the whole screen, by the name a `UiImage` uses; "" for none.
    pub image: String,
    /// Screen color behind the picture.
    pub background: crate::spatial::Color,
    /// Color of the progress bar.
    pub bar: crate::spatial::Color,
    /// One is shown under the bar per loading, in turn (the tick picks it); may be empty.
    pub tips: Vec<String>,
}

impl Default for LoadingCard {
    fn default() -> Self {
        use crate::spatial::Color;
        Self {
            image: String::new(),
            background: Color {
                r: 0.02,
                g: 0.02,
                b: 0.03,
                a: 1.0,
            },
            bar: Color::default(),
            tips: Vec::new(),
        }
    }
}
