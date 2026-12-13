//! Sproutyard engine core: ECS world, schema registry, text scene format and validator,
//! fixed-step loop with seeded RNG, and errors as data. No graphics, no network.
//!
//! The ECS is [`bevy_ecs`] used standalone; type descriptions come from [`bevy_reflect`].

// Application code returns errors instead of panicking (decision 0104, docs/ai/CODE-RULES.md).
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
#![deny(clippy::clone_on_ref_ptr)]

pub mod access;
pub mod actions;
pub mod active;
pub mod bodies;
pub mod brand;
pub mod builtin;
pub mod captions;
pub mod cells;
pub mod climate;
pub mod clouds;
pub mod compat;
pub mod compose;
pub mod console;
pub mod copy;
pub mod debug;
pub mod decal;
pub mod depth_of_field;
pub mod error;
pub mod fields;
pub mod frame;
pub mod game_data;
pub mod ghost;
pub mod ground;
pub mod hierarchy;
pub mod image;
pub mod jobdata;
pub mod json_span;
pub mod light2d;
pub mod live_edit;
pub mod mesh;
pub mod migrate;
pub mod module;
pub mod noise;
pub mod occlusion;
pub mod particles;
pub mod parts;
pub mod person_only;
pub mod pointer;
pub mod post;
pub mod prefab;
pub mod profile;
pub mod quality;
pub mod ready;
pub mod registry;
pub mod reload;
pub mod ribbon;
pub mod rng;
pub mod round;
pub mod scene;
pub mod scene_index;
pub mod schema;
pub mod see_through;
pub mod shader;
pub mod shots;
pub mod sim;
pub mod sky;
pub mod slow;
pub mod spatial;
pub mod sprite;
pub mod state_diff;
pub mod strings;
pub mod tags;
pub mod text_entry;
pub mod time;
pub mod tokens;
pub mod tween;
pub mod ui;
pub mod ui_motion;
pub mod ui_screen;
pub mod variant;
pub mod vmath;
pub mod water;
pub mod weather;
pub mod wind;

pub use error::{Diagnostic, Errors, Result, Severity};
pub use module::{EngineEvent, EventLog, Module, Modules, SceneDir, SimSnapshot, Stage};
pub use registry::{Kind, Registry};
pub use scene::Scene;
pub use sim::{Checkpoint, Sim, StateCapture};

/// A registry with every built-in type.
pub fn default_registry() -> Registry {
    let mut r = Registry::new();
    builtin::register_builtins(&mut r);
    r
}
