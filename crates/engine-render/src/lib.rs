//! Sproutyard renderer on wgpu: forward PBR for glTF models, batched 2D sprites,
//! offscreen capture to PNG, and an optional window.
//!
//! Rendering reads the ECS world through [`extract::extract`], which takes `&World`, so it
//! cannot change simulation state.
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
#![deny(clippy::clone_on_ref_ptr)]

pub use engine_assets as assets;
pub mod camera_views;
pub mod clouds;
pub mod compare;
pub mod console_layers;
pub mod cull;
pub mod debug_draw;
pub mod debug_view;
pub mod dev_overlay;
pub mod device_lost;
pub mod effects;
mod environment;
pub mod extract;
pub mod face;
pub mod frame_pacing;
pub mod frame_stats;
mod fxaa;
pub mod gpu;
pub mod light2d;
pub mod light_grid;
pub mod loading;
pub mod occlusion;
pub mod pace;
pub mod particles;
mod pass_timer;
mod pipeline_maker;
mod post;
pub mod prepared;
mod probes;
pub mod problems;
mod quality;
mod raytrace;
pub mod renderer;
pub mod scale;
pub mod screen_pointer;
mod screen_quads;
pub mod shader_lib;
pub mod shots;
mod skinning;
mod spritebatch;
pub mod text_keys;
pub mod title_card;
mod ui_text;
pub mod water;
pub mod window;
mod worldquads;

pub use camera_views::CameraViews;
pub use debug_view::DebugView;
pub use extract::{
    EnvironmentData, FrameData, ProbeData, View, extract, extract_at, extract_blended, extract_for,
};
pub use gpu::{FrameTiming, Gpu, GpuObjects, Offscreen};
pub use pace::{MotionHistory, Pacer};
pub use problems::{MOST_TOLD, Problems};
pub use renderer::{MAX_VIEWS, RenderStats, Renderer, TextureUse, ViewCost, WarmProgress};
pub use shots::ShotDraws;
