//! Sproutyard world-space UI: panels and distance-field text placed in the 3D world.
//!
//! - Scene types ([`components`]): `UiPanel` + `UiContent` (one entity per panel), `UiAnchor`,
//!   `UiFontConfig`.
//! - Input hook ([`runtime::UiPointers`]): any source (XR controllers, a mouse ray, a script)
//!   writes rays or touch points; the panels produce [`runtime::UiEvents`] and change their
//!   own values. Nothing here depends on a particular input source.
//! - World canvases ([`components::UiCanvas`], decision 0202): screen UI nodes marked
//!   `UiOnCanvas` are drawn on a rectangle in the world and pressed by the same pointers, so a
//!   screen menu becomes a VR menu without changes.
//! - Drawing: the module registers a `QuadDrawHook`; the renderer draws the quads with a
//!   distance-field shader, so text is crisp at any size and distance.
//!
//! Add it to an engine with `Engine::builder().module(Ui3dModule)` (or the `ui3d` cargo
//! feature of `engine-agent`). Games that do not use it pay nothing.
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
#![deny(clippy::clone_on_ref_ptr)]

pub mod bind;
pub mod boxes;
pub mod canvas;
pub mod components;
pub mod focus;
pub mod focus_walk;
/// The distance-field font atlas now lives in the assets crate (decision 0520), shared with screen text.
pub use engine_assets::sdf as font;
pub mod layout;
pub mod module;
pub mod runtime;
pub mod screen;
mod shown;
pub mod text_field;

pub use components::*;
pub use module::{Ui3dModule, UiInputSet};
pub use runtime::{PointerKind, UiEvent, UiEventKind, UiEvents, UiPointer, UiPointers, UiRuntime};
