//! Sproutyard engine core: ECS world, schema registry, text scene format and validator,
//! fixed-step loop with seeded RNG, and errors as data. No graphics, no network.
//!
//! The ECS is [`bevy_ecs`] used standalone; type descriptions come from [`bevy_reflect`].

// Application code returns errors instead of panicking (decision 0104, docs/ai/CODE-RULES.md).
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
#![deny(clippy::clone_on_ref_ptr)]
// The supported Rust surface (decision 0698, `engine-sdk`) is documented, and the lint keeps it
// so. A module not listed there yet carries `#[allow(missing_docs)]` until it is documented
// and offered; remove the `allow` when it is, and the lint then covers it.
#![deny(missing_docs)]

#[allow(missing_docs)]
pub mod access;
#[allow(missing_docs)]
pub mod actions;
#[allow(missing_docs)]
pub mod active;
#[allow(missing_docs)]
pub mod bodies;
#[allow(missing_docs)]
pub mod brand;
pub mod build;
pub mod builtin;
pub mod captions;
#[allow(missing_docs)]
pub mod cells;
#[allow(missing_docs)]
pub mod climate;
#[allow(missing_docs)]
pub mod clouds;
#[allow(missing_docs)]
pub mod compat;
#[allow(missing_docs)]
pub mod compose;
#[allow(missing_docs)]
pub mod console;
pub mod copy;
#[allow(missing_docs)]
pub mod debug;
#[allow(missing_docs)]
pub mod decal;
#[allow(missing_docs)]
pub mod depth_of_field;
pub mod error;
#[allow(missing_docs)]
pub mod fields;
#[allow(missing_docs)]
pub mod frame;
pub mod gait;
#[allow(missing_docs)]
pub mod game_data;
#[allow(missing_docs)]
pub mod ghost;
#[allow(missing_docs)]
pub mod ground;
#[allow(missing_docs)]
pub mod hierarchy;
#[allow(missing_docs)]
pub mod image;
#[allow(missing_docs)]
pub mod jobdata;
#[allow(missing_docs)]
pub mod json_span;
#[allow(missing_docs)]
pub mod light2d;
#[allow(missing_docs)]
pub mod light_probes;
#[allow(missing_docs)]
pub mod live_edit;
pub mod local_format;
#[allow(missing_docs)]
pub mod mesh;
#[allow(missing_docs)]
pub mod migrate;
// Mostly the physics, navigation and scatter hooks; `Module`, `Stage`, `EventLog`,
// `EngineEvent`, `SimSnapshot` and `SceneDir` are supported and carry their own `deny`.
#[allow(missing_docs)]
pub mod module;
#[allow(missing_docs)]
pub mod noise;
#[allow(missing_docs)]
pub mod occlusion;
#[allow(missing_docs)]
pub mod particles;
#[allow(missing_docs)]
pub mod parts;
#[allow(missing_docs)]
pub mod person_only;
#[allow(missing_docs)]
pub mod pointer;
#[allow(missing_docs)]
pub mod post;
#[allow(missing_docs)]
pub mod prefab;
/// Whether any entity has a component, without building a query.
pub mod present;
#[allow(missing_docs)]
pub mod profile;
#[allow(missing_docs)]
pub mod quality;
#[allow(missing_docs)]
pub mod ready;
pub mod registry;
#[allow(missing_docs)]
pub mod reload;
#[allow(missing_docs)]
pub mod ribbon;
pub mod rng;
#[allow(missing_docs)]
pub mod round;
pub mod scene;
#[allow(missing_docs)]
pub mod scene_index;
#[allow(missing_docs)]
pub mod schema;
#[allow(missing_docs)]
pub mod see_through;
pub mod sets;
#[allow(missing_docs)]
pub mod shader;
pub mod shared_text;
#[allow(missing_docs)]
pub mod shots;
pub mod sim;
#[allow(missing_docs)]
pub mod sky;
#[allow(missing_docs)]
pub mod slow;
// A render-component grab bag; only `Vec2`, `Vec3` and `Quat` are supported and carry their
// own `deny`.
#[allow(missing_docs)]
pub mod spatial;
#[allow(missing_docs)]
pub mod sprite;
#[allow(missing_docs)]
pub mod state_diff;
#[allow(missing_docs)]
pub mod strings;
#[allow(missing_docs)]
pub mod tags;
#[allow(missing_docs)]
pub mod text_entry;
#[allow(missing_docs)]
pub mod time;
#[allow(missing_docs)]
pub mod tokens;
#[allow(missing_docs)]
pub mod touch;
#[allow(missing_docs)]
pub mod tween;
#[allow(missing_docs)]
pub mod ui;
#[allow(missing_docs)]
pub mod ui_motion;
#[allow(missing_docs)]
pub mod ui_screen;
#[allow(missing_docs)]
pub mod variant;
#[allow(missing_docs)]
pub mod vmath;
#[allow(missing_docs)]
pub mod water;
#[allow(missing_docs)]
pub mod weather;
#[allow(missing_docs)]
pub mod wind;

pub use error::{Diagnostic, Errors, Result, Severity};
pub use module::{EngineEvent, EventLog, Module, Modules, SceneDir, SharedPlay, SimSnapshot, Stage};
pub use registry::{Kind, Registry};
pub use scene::Scene;
pub use sets::{EffectsSet, EndSet, InputSet, LiveEffectsSet, LogicSet, PhysicsSet, ScriptSet};
pub use sim::{BuildDone, Checkpoint, SavedState, Sim, StateCapture};

/// A registry with every built-in type.
pub fn default_registry() -> Registry {
    let mut r = Registry::new();
    builtin::register_builtins(&mut r);
    r
}
