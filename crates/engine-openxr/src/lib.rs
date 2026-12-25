//! Sproutyard on a headset through OpenXR (decision 0190).
//!
//! [`run`] opens an OpenXR session on the installed runtime (SteamVR, Monado, a standalone
//! headset's runtime), renders the scene to both eyes with the engine's renderer and feeds
//! the headset's poses, buttons, sticks and hands into the simulation as input events
//! (`engine-xr` turns them into gameplay). The simulation still runs in fixed ticks;
//! the display rate only decides how many ticks run before each frame.
//!
//! [`probe`] says whether this machine has a runtime and a headset, without rendering.
//!
//! Graphics: Vulkan (the runtime creates the Vulkan instance and device, wgpu wraps them;
//! `gpu.rs`). Both eyes in one render pass where the GPU has multiview, into one two-layer
//! swapchain (or two swapchains the pass is copied into); else a pass per eye (decision 0906,
//! `eyes.rs`).
//! The OpenXR loader and the Vulkan loader are opened at run time, so nothing here is needed
//! to build or to run without a headset.
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
#![deny(clippy::clone_on_ref_ptr)]

use bevy_ecs::prelude::*;
use engine_core::scene::SceneId;
use engine_core::spatial::Transform;
use engine_core::{Diagnostic, Errors, Sim};
use engine_render::extract::{FrameData, View};
use engine_render::gpu::pick_camera;
use engine_render::pace::Pacer;
use engine_render::renderer::{Renderer, Target};
use engine_xr::{XrComfort, XrHaptics, XrRig, XrTracked};
use openxr as xr;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::time::{Duration, Instant};

pub mod controls;
pub mod eyes;
pub mod gpu;
mod vignette;

pub use controls::HandJoints;
pub use eyes::{EyeImages, Stereo};

pub mod codes {
    /// No OpenXR loader or no active runtime on this machine.
    pub const NO_RUNTIME: &str = "xr.no_runtime";
    /// A runtime exists but no headset is connected (or it is asleep).
    pub const NO_HEADSET: &str = "xr.no_headset";
    /// A runtime is installed but would not start an app, usually because no headset is
    /// connected (SteamVR does this instead of reporting no headset).
    pub const RUNTIME_REFUSED: &str = "xr.runtime_refused";
    /// The runtime cannot give us a usable Vulkan GPU.
    pub const VULKAN: &str = "xr.vulkan";
    /// Session, swapchain or frame loop failure.
    pub const SESSION: &str = "xr.session";
}

/// An error with a stable code (converted to engine [`Errors`]).
#[derive(Debug)]
pub struct XrError {
    pub code: &'static str,
    pub message: String,
    pub fix: Option<String>,
}

impl XrError {
    pub fn new(code: &'static str, message: String) -> Self {
        Self {
            code,
            message,
            fix: None,
        }
    }
    pub fn fix(mut self, fix: &str) -> Self {
        self.fix = Some(fix.into());
        self
    }
}

impl From<XrError> for Errors {
    fn from(e: XrError) -> Self {
        let mut d = Diagnostic::error(e.code, e.message);
        if let Some(f) = e.fix {
            d = d.fix(f);
        }
        d.into()
    }
}

/// Options for [`run`].
#[derive(Debug, Clone)]
pub struct XrOptions {
    /// Camera entity (default: the lowest-id camera). Its near/far planes and clear colour
    /// are used; its [`XrTracked`] rig places the eyes in the world.
    pub camera: Option<u64>,
    /// MSAA samples per eye (1 or 4).
    pub sample_count: u32,
    /// Stop after this many frames (tests); `None` runs until the runtime ends the session.
    pub max_frames: Option<u64>,
    /// Stop after this many ticks.
    pub max_ticks: Option<u64>,
    /// Multiplies the runtime's recommended eye size (1.0 = recommended).
    pub resolution_scale: f32,
    pub base_dir: PathBuf,
    /// Shown by the runtime (for example in SteamVR's binding settings).
    pub app_name: String,
    /// Put every frame's interval, render CPU time and display periods in the report
    /// (`frame_list`, at most [`FRAME_LIST_MAX`] frames).
    pub frame_list: bool,
}

/// Most frames kept in a report's `frame_list` (about 25 minutes at 90 Hz); later frames are
/// counted but not listed.
pub const FRAME_LIST_MAX: usize = 131_072;

/// Display periods a frame's predicted display time moved past the previous frame's: 1 when
/// the runtime showed every frame, 2 or more when it had to skip a display slot because the
/// app was late (decision 0707). 0 for the first frame or a runtime that reports no period.
pub fn periods_advanced(prev_ns: Option<i64>, now_ns: i64, period_ns: i64) -> u32 {
    match prev_ns {
        Some(p) if period_ns > 0 && now_ns > p => {
            ((now_ns - p) as f64 / period_ns as f64).round().max(1.0) as u32
        }
        _ => 0,
    }
}

impl Default for XrOptions {
    fn default() -> Self {
        Self {
            camera: None,
            sample_count: 4,
            max_frames: None,
            max_ticks: None,
            resolution_scale: 1.0,
            base_dir: PathBuf::from("."),
            app_name: "Sproutyard".into(),
            frame_list: false,
        }
    }
}

/// What the headset loop hands back to its caller each frame. Defaults do nothing.
pub trait XrHooks {
    /// The frame's controller and pose input, to queue for the next tick. The default queues
    /// it as it is; a host with the player's bindings looks at the buttons first.
    fn inputs(&mut self, sim: &mut Sim, events: &[engine_input::InputEvent]) -> Result<(), Errors> {
        feed(sim, events)
    }
    /// After each fixed tick, before the next: per-tick outputs (`UiEvents`, a tick's
    /// events) are read here, since a frame may run several ticks or none.
    fn tick(&mut self, _sim: &mut Sim) {}
    /// After the simulation caught up, before rendering (play sounds here).
    fn after_ticks(&mut self, _sim: &mut Sim) {}
    /// Tracked hand joints this frame (play space), for drawing hands. `None` per hand
    /// when hand tracking is off or the hand is not seen.
    fn hands(&mut self, _sim: &mut Sim, _joints: &[Option<HandJoints>; 2]) {}
    /// Something in the scene could not be drawn and the game goes on without it (decision
    /// 0773). Called once per problem; the default writes it to standard error.
    fn problem(&mut self, problem: &engine_core::Diagnostic) {
        eprintln!("render: {problem}");
    }
    /// The head's world pose as rendered this frame (position, rotation x y z w): fresher
    /// than the tick's head entity, for 3D sound (`engine_audio::Player::set_head`).
    fn head(&mut self, _position: [f32; 3], _rotation: [f32; 4]) {}
}

pub struct NoHooks;
impl XrHooks for NoHooks {}

/// Environment variable naming an OpenXR loader library to use instead of the search below.
pub const LOADER_ENV: &str = "SPROUTYARD_OPENXR_LOADER";

/// Where the OpenXR loader is looked for, in order: `SPROUTYARD_OPENXR_LOADER`, beside the
/// executable, the system library search, then (Windows) the loader SteamVR ships in its
/// default install folder. Shipped games put the loader beside the executable (the packager
/// warns when it is missing); the SteamVR fallback only helps development builds.
fn loader_candidates() -> Vec<std::path::PathBuf> {
    let name = if cfg!(windows) {
        "openxr_loader.dll"
    } else {
        "libopenxr_loader.so.1"
    };
    let mut out = Vec::new();
    if let Some(p) = std::env::var_os(LOADER_ENV) {
        out.push(p.into());
    }
    if let Some(dir) = std::env::current_exe()
        .ok()
        .and_then(|e| e.parent().map(|d| d.to_path_buf()))
    {
        out.push(dir.join(name));
    }
    out.push(name.into());
    if cfg!(windows) {
        for root in ["ProgramFiles(x86)", "ProgramFiles"] {
            if let Some(r) = std::env::var_os(root) {
                out.push(
                    std::path::PathBuf::from(r)
                        .join(r"Steam\steamapps\common\SteamVR\bin\win64")
                        .join(name),
                );
            }
        }
    }
    out
}

fn entry() -> Result<xr::Entry, XrError> {
    let mut tried = Vec::new();
    for path in loader_candidates() {
        // A bare name goes through the system library search; a full path must exist.
        if path.components().count() > 1 && !path.exists() {
            continue;
        }
        // SAFETY: loads an OpenXR loader library, which only registers its own functions.
        match unsafe { xr::Entry::load_from(&path, &()) } {
            Ok(e) => return Ok(e),
            Err(e) => tried.push(format!("{}: {e}", path.display())),
        }
    }
    Err(XrError::new(
        codes::NO_RUNTIME,
        format!("no OpenXR loader found (tried {})", tried.join("; ")),
    )
    .fix(&format!(
        "put openxr_loader.dll (Windows) or libopenxr_loader.so.1 (Linux) beside the executable, \
         or set {LOADER_ENV} to its path; SteamVR ships one in SteamVR\\bin\\win64"
    )))
}

struct Base {
    instance: xr::Instance,
    system: xr::SystemId,
    hand_tracking: bool,
    /// The runtime offers the Steam Frame controller profile (decision 0727).
    frame_profile: bool,
}

/// The application name as runtimes may use it: SteamVR builds file names from it (saved
/// controller bindings), so path separators and other unsafe characters become `_`, and it is
/// cut to OpenXR's 127-byte limit.
pub fn safe_app_name(name: &str) -> String {
    let mut out: String = name
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, ' ' | '-' | '_' | '.') {
                c
            } else {
                '_'
            }
        })
        .collect();
    out.truncate(127);
    let out = out.trim().to_string();
    if out.is_empty() { "Sproutyard".into() } else { out }
}

fn instance(app_name: &str) -> Result<Base, XrError> {
    let app_name = &safe_app_name(app_name);
    let entry = entry()?;
    let available = entry.enumerate_extensions().map_err(|e| {
        XrError::new(codes::NO_RUNTIME, format!("no active OpenXR runtime: {e}"))
            .fix("start SteamVR (or monado-service) and set it as the OpenXR runtime")
    })?;
    if !available.khr_vulkan_enable2 {
        return Err(XrError::new(
            codes::VULKAN,
            "the OpenXR runtime does not offer Vulkan (XR_KHR_vulkan_enable2)".into(),
        ));
    }
    let mut ext = xr::ExtensionSet::default();
    ext.khr_vulkan_enable2 = true;
    ext.ext_hand_tracking = available.ext_hand_tracking;
    // Not in the openxr crate's typed set, so it goes by name.
    let frame_profile = available
        .other
        .iter()
        .any(|n| n.as_slice() == controls::FRAME_EXTENSION.as_bytes());
    if frame_profile {
        ext.other.push(controls::FRAME_EXTENSION.as_bytes().to_vec());
    }
    let instance = entry
        .create_instance(
            &xr::ApplicationInfo {
                application_name: app_name,
                application_version: 0,
                engine_name: "Sproutyard",
                engine_version: 0,
                api_version: xr::Version::new(1, 0, 0),
            },
            &ext,
            &[],
            &(),
        )
        .map_err(refused)?;
    let system = instance
        .system(xr::FormFactor::HEAD_MOUNTED_DISPLAY)
        .map_err(|e| {
            XrError::new(codes::NO_HEADSET, format!("no headset found: {e}"))
                .fix("connect and wake the headset, then try again")
        })?;
    let hand_tracking =
        available.ext_hand_tracking && instance.supports_hand_tracking(system).unwrap_or(false);
    Ok(Base {
        instance,
        system,
        hand_tracking,
        frame_profile,
    })
}

/// Explains a failed `xrCreateInstance`. A runtime that is installed but has no headset
/// (SteamVR with the headset off or not linked) refuses apps with a runtime failure, which
/// reads as "no runtime" unless said plainly.
fn refused(e: xr::sys::Result) -> XrError {
    if e == xr::sys::Result::ERROR_RUNTIME_UNAVAILABLE {
        return XrError::new(codes::NO_RUNTIME, format!("no active OpenXR runtime: {e}"))
            .fix("install SteamVR (or monado-service) and set it as the OpenXR runtime");
    }
    XrError::new(
        codes::RUNTIME_REFUSED,
        format!(
            "the OpenXR runtime refused to start an app ({e}); with SteamVR this usually means \
             no headset is connected, with Monado that monado-service is not running"
        ),
    )
    .fix(
        "connect and wake the headset (for a wireless or Steam Link headset, link it first), \
         then try again; the runtime's own log names the reason",
    )
}

/// Checks for an OpenXR runtime and headset without opening a session. The result names
/// the runtime, the headset, the recommended eye size and whether hand tracking exists.
pub fn probe() -> Result<Value, Errors> {
    let base = instance("Sproutyard probe")?;
    let props = base
        .instance
        .properties()
        .map_err(|e| XrError::new(codes::NO_RUNTIME, e.to_string()))?;
    let sys = base
        .instance
        .system_properties(base.system)
        .map_err(|e| XrError::new(codes::NO_HEADSET, e.to_string()))?;
    let views = base
        .instance
        .enumerate_view_configuration_views(base.system, xr::ViewConfigurationType::PRIMARY_STEREO)
        .map_err(|e| XrError::new(codes::NO_HEADSET, e.to_string()))?;
    Ok(json!({
        "runtime": format!("{} {}", props.runtime_name, props.runtime_version),
        "headset": sys.system_name,
        "eyes": views.iter().map(|v| json!({
            "recommended": [v.recommended_image_rect_width, v.recommended_image_rect_height],
            "max": [v.max_image_rect_width, v.max_image_rect_height],
        })).collect::<Vec<_>>(),
        "position_tracking": sys.tracking_properties.position_tracking,
        "hand_tracking": base.hand_tracking,
        "frame_controller_profile": base.frame_profile,
    }))
}

/// Frame time statistics (milliseconds).
fn stats(v: &mut [f64]) -> Value {
    if v.is_empty() {
        return Value::Null;
    }
    v.sort_by(|a, b| a.total_cmp(b));
    let at = |q: f64| v[((v.len() - 1) as f64 * q).round() as usize];
    let avg = v.iter().sum::<f64>() / v.len() as f64;
    json!({ "avg": (avg * 1000.0).round() / 1000.0, "p50": (at(0.5) * 1000.0).round() / 1000.0,
            "p99": (at(0.99) * 1000.0).round() / 1000.0, "max": (at(1.0) * 1000.0).round() / 1000.0 })
}

/// The middle of a list of nanosecond periods, in milliseconds (`null` when empty).
fn median_ms(v: &mut [i64]) -> Value {
    if v.is_empty() {
        return Value::Null;
    }
    v.sort_unstable();
    json!((v[v.len() / 2] as f64 / 1e3).round() / 1e3)
}

/// Asymmetric projection for one eye (right-handed, looking down -Z, depth 0..1 as the
/// renderer's other projections).
pub fn projection(fov: &xr::Fovf, near: f32, far: f32) -> glam::Mat4 {
    let (l, r) = (fov.angle_left.tan(), fov.angle_right.tan());
    let (d, u) = (fov.angle_down.tan(), fov.angle_up.tan());
    glam::Mat4::from_cols(
        glam::Vec4::new(2.0 / (r - l), 0.0, 0.0, 0.0),
        glam::Vec4::new(0.0, 2.0 / (u - d), 0.0, 0.0),
        glam::Vec4::new((r + l) / (r - l), (u + d) / (u - d), far / (near - far), -1.0),
        glam::Vec4::new(0.0, 0.0, near * far / (near - far), 0.0),
    )
}

fn mat(t: engine_core::spatial::Vec3, q: engine_core::spatial::Quat) -> glam::Mat4 {
    glam::Mat4::from_rotation_translation(
        glam::Quat::from_xyzw(q.x, q.y, q.z, q.w),
        glam::Vec3::new(t.x, t.y, t.z),
    )
}

/// Where the play space is in the world: the camera's rig (with its height offset), or the
/// camera itself when it is not tracked.
fn play_space(sim: &mut Sim, camera: u64, pace: &Pacer) -> glam::Mat4 {
    let world = &mut sim.world;
    let mut q = world.query::<(Entity, &SceneId)>();
    let ids: BTreeMap<u64, Entity> = q.iter(world).map(|(e, id)| (id.0, e)).collect();
    let Some(&cam) = ids.get(&camera) else {
        return glam::Mat4::IDENTITY;
    };
    // Rig or camera, blended between the last two ticks under `FrameInterpolation` (0410).
    let placed = |world: &bevy_ecs::world::World, e: Entity, id: u64| {
        let t = world.get::<Transform>(e).copied().unwrap_or_default();
        if engine_render::pace::settings(world).is_none() {
            return mat(t.translation, t.rotation);
        }
        let (tr, r) = pace.blend_placement(
            world,
            e,
            id,
            glam::Vec3::new(t.translation.x, t.translation.y, t.translation.z),
            glam::Quat::from_xyzw(t.rotation.x, t.rotation.y, t.rotation.z, t.rotation.w),
        );
        glam::Mat4::from_rotation_translation(r, tr)
    };
    if let Some(t) = world.get::<XrTracked>(cam).copied()
        && let Some(&rig) = ids.get(&t.rig.0)
    {
        let h = world.get::<XrRig>(rig).map_or(0.0, |r| r.height_offset);
        // The rig's `ViewScale` (decision 0447) scales the tracked space: eye distance and
        // height grow with it. A rig without one is placed exactly as before.
        let space = placed(world, rig, t.rig.0);
        let space = match world.get::<engine_core::frame::ViewScale>(rig).map(|v| v.get()) {
            Some(s) if s != 1.0 => space * glam::Mat4::from_scale(glam::Vec3::splat(s)),
            _ => space,
        };
        return space * glam::Mat4::from_translation(glam::Vec3::new(0.0, h, 0.0));
    }
    placed(world, cam, camera)
}

fn feed(sim: &mut Sim, events: &[engine_input::InputEvent]) -> Result<(), Errors> {
    if events.is_empty() {
        return Ok(());
    }
    engine_input::feed(&mut sim.world, events)
}

fn session_err(what: &str) -> impl Fn(xr::sys::Result) -> XrError + '_ {
    move |e| XrError::new(codes::SESSION, format!("{what}: {e}"))
}

/// Runs the scene on the headset until the runtime ends the session (the player quits from
/// the runtime's menu), `max_frames` or `max_ticks`. Returns the simulation and a report:
/// runtime and headset names, eye size, frames, ticks, frame times.
pub fn run(mut sim: Sim, opts: XrOptions, hooks: &mut dyn XrHooks) -> Result<(Sim, Value), Errors> {
    let base = instance(&opts.app_name)?;
    let (xi, system) = (&base.instance, base.system);
    let props = xi.properties().map_err(session_err("runtime properties"))?;
    let sys = xi
        .system_properties(system)
        .map_err(session_err("headset properties"))?;
    let mut controls = controls::Controls::new(xi)?;
    controls.suggest(xi, base.frame_profile)?;
    let (gpu, vk) = gpu::create(xi, system)?;
    // SAFETY: the handles are the Vulkan objects the runtime made for this system.
    let (session, mut frame_wait, mut frame_stream) = unsafe {
        xi.create_session::<xr::Vulkan>(
            system,
            &xr::vulkan::SessionCreateInfo {
                instance: vk.instance as _,
                physical_device: vk.physical_device as _,
                device: vk.device as _,
                queue_family_index: vk.queue_family,
                queue_index: 0,
            },
        )
    }
    .map_err(session_err("cannot start a headset session"))?;
    let spaces = controls.attach(&session, base.hand_tracking)?;
    let space_types = session.enumerate_reference_spaces().unwrap_or_default();
    let (space_type, space_name) = if space_types.contains(&xr::ReferenceSpaceType::STAGE) {
        (xr::ReferenceSpaceType::STAGE, "stage")
    } else {
        (xr::ReferenceSpaceType::LOCAL, "local")
    };
    let space = session
        .create_reference_space(space_type, xr::Posef::IDENTITY)
        .map_err(session_err("play space"))?;
    let blend = xi
        .enumerate_environment_blend_modes(system, xr::ViewConfigurationType::PRIMARY_STEREO)
        .ok()
        .and_then(|m| m.first().copied())
        .unwrap_or(xr::EnvironmentBlendMode::OPAQUE);
    let formats = session
        .enumerate_swapchain_formats()
        .map_err(session_err("swapchain formats"))?;
    let format = gpu::pick_format(&formats).ok_or_else(|| {
        XrError::new(
            codes::SESSION,
            "the runtime offers no 8-bit sRGB swapchain format".into(),
        )
    })?;
    let config = xi
        .enumerate_view_configuration_views(system, xr::ViewConfigurationType::PRIMARY_STEREO)
        .map_err(session_err("eye sizes"))?;
    let samples = if opts.sample_count > 1 { 4 } else { 1 };
    let mut renderer = Renderer::new(&gpu.device, &gpu.queue, format, samples, opts.base_dir.clone());
    let (w, h) = eye_size(&config, opts.resolution_scale)?;
    let make = |layers: u32, usage: xr::SwapchainUsageFlags| {
        session.create_swapchain(&xr::SwapchainCreateInfo {
            create_flags: xr::SwapchainCreateFlags::EMPTY,
            usage_flags: usage,
            format: gpu::vk_format(format),
            sample_count: 1,
            width: w,
            height: h,
            face_count: 1,
            array_size: layers,
            mip_count: 1,
        })
    };
    // Both eyes in one pass where the GPU can (decision 0906): one two-layer swapchain, or,
    // when the runtime refuses one, a swapchain per eye the pass is copied into.
    let colour = xr::SwapchainUsageFlags::COLOR_ATTACHMENT;
    let mut stereo = Stereo::PerEye;
    let mut stereo_note = if !renderer.single_pass_stereo() {
        "a pass per eye: the GPU has no multiview".to_string()
    } else if std::env::var("SPROUTYARD_SINGLE_PASS_STEREO").as_deref() == Ok("0") {
        "a pass per eye: SPROUTYARD_SINGLE_PASS_STEREO=0".to_string()
    } else {
        String::new()
    };
    let mut chains = Vec::new();
    if stereo_note.is_empty() {
        match make(2, colour) {
            Ok(c) => {
                chains.push(c);
                stereo = Stereo::ArrayImage;
            }
            Err(e) => {
                stereo_note = format!("one pass, copied into each eye: no two-layer swapchain ({e})");
                stereo = Stereo::Copied;
            }
        }
    }
    if chains.is_empty() {
        let usage = if stereo == Stereo::Copied {
            colour | xr::SwapchainUsageFlags::TRANSFER_DST
        } else {
            colour
        };
        for _ in 0..2 {
            chains.push(make(1, usage).map_err(session_err("swapchain"))?);
        }
    }
    if !stereo_note.is_empty() {
        eprintln!("xr: {stereo_note}");
    }
    let (layers, copied) = (
        if stereo == Stereo::ArrayImage { 2 } else { 1 },
        stereo == Stereo::Copied,
    );
    let mut images = Vec::new();
    for chain in &chains {
        let list = chain
            .enumerate_images()
            .map_err(session_err("swapchain images"))?
            .iter()
            .map(|&img| gpu::wrap_image(&gpu, img, format, (w, h, layers), copied))
            .collect::<Result<Vec<_>, _>>()?;
        images.push(list);
    }
    let eyes = EyeImages::new(&gpu.device, (w, h), (format, samples), stereo, images);
    if stereo != Stereo::PerEye {
        // The stereo pipelines with the first frame's warm-up, not late (decision 0412).
        renderer.warm_stereo();
    }
    let mut shots = engine_render::ShotDraws::for_renderer(&renderer);
    renderer.set_streaming(true);
    let vignette = vignette::Vignette::new(&gpu.device, format);

    // Tick accumulator and the placements of the tick before (decision 0410).
    // A headset's ticks may use 4 ms of a frame while fast forward is asked (0357).
    let mut pace = Pacer::with_share(engine_core::time::SHARE_HEADSET);
    let mut last_display: Option<i64> = None;
    let mut last_inputs = BTreeMap::new();
    let mut event_buf = xr::EventDataBuffer::new();
    let mut running = false;
    let mut states: Vec<String> = Vec::new();
    let mut frames: u64 = 0;
    let mut rendered: u64 = 0;
    let mut exit_requested = false;
    let mut cpu_ms = Vec::new();
    let mut loop_ms = Vec::new();
    // Late frames as the runtime saw them (decision 0707): its predicted display time skips
    // a slot when the previous frame came too late.
    let mut period_ns: Vec<i64> = Vec::new();
    let mut last_predicted: Option<i64> = None;
    let mut frames_late: u64 = 0;
    let mut periods_missed: u64 = 0;
    let mut frame_list: Vec<Value> = Vec::new();
    let mut frames_unlisted: u64 = 0;
    let mut last_wait: Option<Instant> = None;
    let mut max_tracked = 0usize;
    let mut frames_one_pass: u64 = 0;
    let mut told_two_passes = false;
    let mut problems: Vec<String> = Vec::new();
    // What could not be drawn and was told already (decision 0773).
    let mut undrawn = engine_render::Problems::default();
    let started = Instant::now();
    let mut result: Result<(), Errors> = Ok(());

    'main: loop {
        while let Some(event) = xi.poll_event(&mut event_buf).map_err(session_err("events"))? {
            match event {
                xr::Event::SessionStateChanged(e) => {
                    states.push(format!("{:?}", e.state()).to_lowercase());
                    match e.state() {
                        xr::SessionState::READY => {
                            session
                                .begin(xr::ViewConfigurationType::PRIMARY_STEREO)
                                .map_err(session_err("begin session"))?;
                            running = true;
                        }
                        xr::SessionState::STOPPING => {
                            session.end().map_err(session_err("end session"))?;
                            running = false;
                        }
                        xr::SessionState::EXITING | xr::SessionState::LOSS_PENDING => break 'main,
                        _ => {}
                    }
                }
                xr::Event::InstanceLossPending(_) => break 'main,
                _ => {}
            }
        }
        if !running {
            if !exit_requested && frames == 0 && started.elapsed() > Duration::from_secs(30) {
                result = Err(
                    XrError::new(codes::NO_HEADSET, "the headset never became ready (30 s)".into())
                        .fix("put the headset on (its proximity sensor wakes it) and keep the runtime open")
                        .into(),
                );
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
            continue;
        }
        let done =
            opts.max_frames.is_some_and(|m| frames >= m) || opts.max_ticks.is_some_and(|m| sim.tick() >= m);
        if done && !exit_requested {
            exit_requested = true;
            let _ = session.request_exit();
        }
        // After asking to exit, frames keep going (empty) until the runtime stops the
        // session, as the OpenXR spec requires.

        let fs = frame_wait.wait().map_err(session_err("wait frame"))?;
        let now = Instant::now();
        if let Some(l) = last_wait {
            loop_ms.push((now - l).as_secs_f64() * 1000.0);
        }
        last_wait = Some(now);
        frame_stream.begin().map_err(session_err("begin frame"))?;
        let t = fs.predicted_display_time;
        let period = fs.predicted_display_period.as_nanos();
        let periods = periods_advanced(last_predicted, t.as_nanos(), period);
        last_predicted = Some(t.as_nanos());
        if period > 0 {
            period_ns.push(period);
        }
        if periods > 1 && !exit_requested {
            frames_late += 1;
            periods_missed += u64::from(periods - 1);
        }
        let interval = if frames > 0 { loop_ms.last().copied() } else { None };
        let mut frame_cpu: Option<f64> = None;

        // Input for the next tick, sampled for when this frame will be seen.
        let reading = controls.read(&session, &spaces, &space, t, sim.tick(), &mut last_inputs);
        max_tracked = max_tracked.max(reading.tracked_sources);
        if let Err(e) = hooks.inputs(&mut sim, &reading.events) {
            result = Err(e);
            break;
        }
        hooks.hands(&mut sim, &reading.joints);

        // Catch the simulation up with display time, in fixed ticks.
        if let Some(prev) = last_display {
            // Scaled by `TimeControl.scale` (decision 0340); capped at 8 ticks.
            let elapsed = (t.as_nanos() - prev) as f64 * 1e-9;
            pace.add(elapsed, &sim.world);
        }
        last_display = Some(t.as_nanos());
        while pace.due(&sim.world) && !opts.max_ticks.is_some_and(|m| sim.tick() >= m) {
            pace.step(&mut sim);
            hooks.tick(&mut sim);
        }
        hooks.after_ticks(&mut sim);
        if let Some(mut h) = sim.world.get_resource_mut::<XrHaptics>() {
            let pulses = std::mem::take(&mut h.pulses);
            controls.vibrate(&session, &pulses);
        }

        let mut layers_views = Vec::new();
        if fs.should_render && !exit_requested {
            let cpu = Instant::now();
            match render_eyes(
                &mut sim,
                &opts,
                &gpu,
                &mut renderer,
                &mut shots,
                &vignette,
                &session,
                &space,
                t,
                (&mut chains, &eyes),
                &pace,
                &mut undrawn,
                hooks,
            ) {
                Ok((v, head, one_pass)) => {
                    layers_views = v;
                    rendered += 1;
                    if one_pass {
                        frames_one_pass += 1;
                    } else if stereo != Stereo::PerEye && !told_two_passes {
                        // Told once (decision 0906): this frame has something one pass does
                        // not cover (bloom, render scale, screen UI, ...; `Renderer::render_stereo`).
                        told_two_passes = true;
                        eprintln!(
                            "xr: a frame drew a pass per eye: it uses something one pass does not cover"
                        );
                    }
                    let (_, r, t) = head.to_scale_rotation_translation();
                    hooks.head(t.to_array(), r.to_array());
                }
                Err(e) => {
                    problems.push(e.0.first().map(|d| d.message.clone()).unwrap_or_default());
                    if problems.len() > 8 {
                        result = Err(e);
                        break;
                    }
                }
            }
            let ms = cpu.elapsed().as_secs_f64() * 1000.0;
            cpu_ms.push(ms);
            frame_cpu = Some(ms);
        }
        if opts.frame_list && !exit_requested {
            if frame_list.len() < FRAME_LIST_MAX {
                let r3 = |v: f64| (v * 1000.0).round() / 1000.0;
                frame_list.push(json!([interval.map(r3), frame_cpu.map(r3), periods]));
            } else {
                frames_unlisted += 1;
            }
        }
        if layers_views.len() == 2 {
            let views: Vec<xr::CompositionLayerProjectionView<xr::Vulkan>> = layers_views
                .iter()
                .enumerate()
                .filter_map(|(e, v)| {
                    // One two-layer swapchain (layer per eye) or a swapchain per eye.
                    let (chain, layer) = match chains.get(e) {
                        Some(c) if chains.len() == 2 => (c, 0),
                        _ => (chains.first()?, e as u32),
                    };
                    Some(
                        xr::CompositionLayerProjectionView::new()
                            .pose(v.pose)
                            .fov(v.fov)
                            .sub_image(
                                xr::SwapchainSubImage::new()
                                    .swapchain(chain)
                                    .image_array_index(layer)
                                    .image_rect(xr::Rect2Di {
                                        offset: xr::Offset2Di { x: 0, y: 0 },
                                        extent: xr::Extent2Di {
                                            width: w as i32,
                                            height: h as i32,
                                        },
                                    }),
                            ),
                    )
                })
                .collect();
            let layer = xr::CompositionLayerProjection::new().space(&space).views(&views);
            frame_stream
                .end(t, blend, &[&layer])
                .map_err(session_err("end frame"))?;
        } else {
            frame_stream
                .end(t, blend, &[])
                .map_err(session_err("end frame"))?;
        }
        frames += 1;
    }

    // Tear down in order: GPU work done, wgpu views of runtime images gone, then the
    // swapchains and session, then the GPU (which owns the Vulkan device and instance).
    let _ = gpu.device.poll(wgpu::PollType::wait_indefinitely());
    drop(eyes);
    let _ = gpu.device.poll(wgpu::PollType::wait_indefinitely());
    let eye_sizes = json!([[w, h], [w, h]]);
    // Pipelines made after the first frame (decision 0412): each one stalled a frame.
    let late_pipelines = renderer.late_pipelines();
    let late_fonts = renderer.late_fonts();
    drop(chains);
    drop(spaces);
    drop(space);
    drop(frame_stream);
    drop(frame_wait);
    drop(session);
    drop(renderer);
    drop(vignette);
    drop(gpu);
    result?;
    let report = json!({
        "runtime": format!("{} {}", props.runtime_name, props.runtime_version),
        "headset": sys.system_name,
        "play_space": space_name,
        "eye_size": eye_sizes,
        "msaa": samples,
        // How the eyes were drawn (decision 0906) and why not in one pass, if not.
        "stereo": stereo.name(),
        "stereo_note": stereo_note,
        "frames_one_pass": frames_one_pass,
        "hand_tracking": base.hand_tracking,
        "refused_controller_profiles": controls.refused_profiles,
        "session_states": states,
        "frames": frames,
        "frames_rendered": rendered,
        "ticks": sim.tick(),
        "tracked_sources_max": max_tracked,
        "render_cpu_ms": stats(&mut cpu_ms),
        "frame_interval_ms": stats(&mut loop_ms),
        "display_period_ms": median_ms(&mut period_ns),
        "frames_late": frames_late,
        "late_pipelines": late_pipelines,
        "late_fonts": late_fonts,
        "display_periods_missed": periods_missed,
        "problems": problems,
    });
    let mut report = report;
    if opts.frame_list {
        report["frame_list_columns"] = json!(["interval_ms", "render_cpu_ms", "display_periods"]);
        report["frame_list"] = Value::Array(frame_list);
        report["frames_unlisted"] = json!(frames_unlisted);
    }
    Ok((sim, report))
}

/// The swapchains' size for both eyes: the runtime's recommended size times `scale`. Both
/// eyes share one size (a two-layer image needs it); where a runtime recommends two, the
/// larger of each side within both eyes' maximum.
fn eye_size(config: &[xr::ViewConfigurationView], scale: f32) -> Result<(u32, u32), XrError> {
    let [a, b] = config else {
        return Err(XrError::new(
            codes::SESSION,
            format!("the runtime reports {} eye views, not 2", config.len()),
        ));
    };
    let scale = scale.clamp(0.25, 2.0);
    let side = |rec: u32, rec2: u32, max: u32| ((rec.max(rec2) as f32 * scale) as u32).clamp(16, max.max(16));
    Ok((
        side(
            a.recommended_image_rect_width,
            b.recommended_image_rect_width,
            a.max_image_rect_width.min(b.max_image_rect_width),
        ),
        side(
            a.recommended_image_rect_height,
            b.recommended_image_rect_height,
            a.max_image_rect_height.min(b.max_image_rect_height),
        ),
    ))
}

/// Draws both eyes into the swapchains' next images. Returns the views to show, the head's
/// pose and whether the eyes shared one pass.
#[allow(clippy::too_many_arguments)]
fn render_eyes(
    sim: &mut Sim,
    opts: &XrOptions,
    gpu: &engine_render::Gpu,
    renderer: &mut Renderer,
    shots: &mut engine_render::ShotDraws,
    vignette: &vignette::Vignette,
    session: &xr::Session<xr::Vulkan>,
    space: &xr::Space,
    t: xr::Time,
    (chains, eyes): (&mut [xr::Swapchain<xr::Vulkan>], &EyeImages),
    pace: &Pacer,
    problems: &mut engine_render::Problems,
    hooks: &mut dyn XrHooks,
) -> Result<(Vec<xr::View>, glam::Mat4, bool), Errors> {
    let (_, views) = session
        .locate_views(xr::ViewConfigurationType::PRIMARY_STEREO, t, space)
        .map_err(session_err("eye poses"))?;
    let frame: FrameData = pace.extract(&sim.world);
    let (cam, lost) = problems.camera(pick_camera(&frame, opts.camera))?;
    for problem in lost.iter().chain(&problems.sift(renderer.prepare(&frame))?) {
        hooks.problem(problem);
    }
    let (near, far) = match cam.camera.projection {
        engine_core::spatial::Projection::Perspective { near, far, .. } => (near, far),
        engine_core::spatial::Projection::Orthographic { near, far, .. } => (near.max(0.01), far),
    };
    let space_m = play_space(sim, cam.entity, pace);
    let clear = cam.camera.clear_color;
    let mut acquired = Vec::new();
    for chain in chains.iter_mut() {
        let i = chain.acquire_image().map_err(session_err("acquire eye image"))?;
        chain
            .wait_image(xr::Duration::INFINITE)
            .map_err(session_err("wait eye image"))?;
        acquired.push(i as usize);
    }
    // One two-layer swapchain serves both eyes, else one swapchain each.
    let index = [
        acquired.first().copied().unwrap_or(0),
        acquired.last().copied().unwrap_or(0),
    ];
    let mut eye_views = Vec::new();
    let mut head = glam::Mat4::IDENTITY;
    for v in views.iter().take(2) {
        let p = &v.pose;
        let local = glam::Mat4::from_rotation_translation(
            glam::Quat::from_xyzw(p.orientation.x, p.orientation.y, p.orientation.z, p.orientation.w),
            glam::Vec3::new(p.position.x, p.position.y, p.position.z),
        );
        let world = space_m * local;
        head = world;
        eye_views.push(View {
            view: world.inverse(),
            proj: projection(&v.fov, near, far),
            eye: world.w_axis.truncate(),
            clear: [clear.r, clear.g, clear.b, clear.a],
        });
    }
    let [left, right] = eye_views[..] else {
        return Err(XrError::new(
            codes::SESSION,
            format!("the runtime located {} eyes, not 2", eye_views.len()),
        )
        .into());
    };
    // Camera shots (decision 0286) are drawn after the eyes, in the same frame.
    shots.collect(&gpu.device, &mut sim.world);
    // The eyes come first; shots take the views left (decision 0886).
    shots.plan(
        &gpu.device,
        &mut sim.world,
        ([clear.r, clear.g, clear.b, clear.a], eyes.size()),
        engine_render::MAX_VIEWS.saturating_sub(2),
    );
    let shot_views = shots.views();
    let shot_pairs: Vec<(View, &Target)> = shot_views.iter().map(|(v, t)| (*v, t)).collect();
    let mut encoder = gpu.device.create_command_encoder(&Default::default());
    let drawn = eyes.draw(
        renderer,
        &frame,
        ([left, right], index),
        &shot_pairs,
        &mut encoder,
    );
    drop(shot_pairs);
    drop(shot_views);
    shots.finish(&gpu.device, renderer, &mut encoder);
    let strength = sim.world.get_resource::<XrComfort>().map_or(0.0, |c| c.vignette);
    let (w, h) = eyes.size();
    for (e, &i) in index.iter().enumerate() {
        if let Some(view) = eyes.final_view(e, i) {
            vignette.draw(&gpu.queue, &mut encoder, view, strength, w as f32 / h as f32);
        }
    }
    gpu.queue.submit([encoder.finish()]);
    shots.submitted();
    for chain in chains.iter_mut() {
        chain.release_image().map_err(session_err("release eye image"))?;
    }
    let Some((_, one_pass)) = drawn else {
        return Err(XrError::new(
            codes::SESSION,
            "the runtime gave an eye image index out of range".into(),
        )
        .into());
    };
    // The head sits between the eyes.
    let mid = (left.eye + right.eye) * 0.5;
    let (_, r, _) = head.to_scale_rotation_translation();
    head = glam::Mat4::from_rotation_translation(r, mid);
    Ok((views, head, one_pass))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_skipped_display_slot_counts_as_a_late_frame() {
        let period = 11_111_111; // 90 Hz
        assert_eq!(periods_advanced(None, 5_000, period), 0, "first frame");
        assert_eq!(periods_advanced(Some(0), period, period), 1, "on time");
        assert_eq!(periods_advanced(Some(0), period + 400_000, period), 1, "jitter");
        assert_eq!(
            periods_advanced(Some(0), 2 * period, period),
            2,
            "one slot skipped"
        );
        assert_eq!(periods_advanced(Some(0), 3 * period + 100, period), 3);
        assert_eq!(periods_advanced(Some(0), period, 0), 0, "no period reported");
        assert_eq!(periods_advanced(Some(10), 10, period), 0, "time did not move");
    }

    #[test]
    fn the_period_middle_is_in_milliseconds() {
        assert_eq!(median_ms(&mut []), Value::Null);
        assert_eq!(
            median_ms(&mut [11_111_111, 11_111_111, 16_666_666]),
            json!(11.111)
        );
    }

    #[test]
    fn app_names_are_safe_as_file_names() {
        assert_eq!(
            safe_app_name("Sproutyard - examples/xr.scene.json"),
            "Sproutyard - examples_xr.scene.json"
        );
        assert_eq!(safe_app_name(r"a\b:c"), "a_b_c");
        assert_eq!(safe_app_name("  "), "Sproutyard");
        assert_eq!(safe_app_name(&"x".repeat(300)).len(), 127);
    }

    #[test]
    fn a_refusing_runtime_is_not_reported_as_missing() {
        assert_eq!(
            refused(xr::sys::Result::ERROR_RUNTIME_UNAVAILABLE).code,
            codes::NO_RUNTIME
        );
        let e = refused(xr::sys::Result::ERROR_RUNTIME_FAILURE);
        assert_eq!(e.code, codes::RUNTIME_REFUSED);
        assert!(e.message.contains("no headset is connected"), "{}", e.message);
        assert!(e.fix.unwrap().contains("headset"));
    }

    #[test]
    fn the_loader_beside_the_executable_comes_before_the_system_search() {
        let c = loader_candidates();
        let beside = c.iter().position(|p| p.components().count() > 1).unwrap();
        let system = c.iter().position(|p| p.components().count() == 1).unwrap();
        assert!(beside < system, "{c:?}");
    }
}
