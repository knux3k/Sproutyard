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
//! `gpu.rs`). One swapchain per eye, each eye a render pass of `Renderer::render_views`.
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
use engine_render::renderer::{DEPTH_FORMAT, Renderer, Target};
use engine_xr::gaze::{self, Gaze, GazeScript, GazeStatus};
use engine_xr::{XrComfort, XrHaptics, XrRig, XrTracked};
use openxr as xr;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::time::{Duration, Instant};

mod card;
pub mod controls;
pub mod gpu;
mod vignette;

pub use controls::HandJoints;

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
    /// Show the engine's start card before the first tick (decision 0940).
    pub title_card: bool,
    /// The game uses eye gaze (decision 0990): ask the runtime for it, and call
    /// [`XrHooks::gaze`] each frame. Off, the runtime is never asked.
    pub eye_gaze: bool,
    /// With `eye_gaze`: scripted eyes instead of the runtime's, which is then not asked.
    pub gaze_script: Option<GazeScript>,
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
            title_card: false,
            eye_gaze: false,
            gaze_script: None,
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
    /// Whether the next tick runs now (decision 0817). `due` is what the headset's display
    /// time says, and the default's answer. Hooks that play in a session answer with its
    /// host's frames instead and put the tick's input into `sim`. Asked again until it says no.
    fn run_tick(&mut self, _sim: &mut Sim, due: bool) -> bool {
        due
    }
    /// After each fixed tick, before the next: per-tick outputs (`UiEvents`, a tick's
    /// events) are read here, since a frame may run several ticks or none.
    fn tick(&mut self, _sim: &mut Sim) {}
    /// After the simulation caught up, before rendering (play sounds here).
    fn after_ticks(&mut self, _sim: &mut Sim) {}
    /// Tracked hand joints this frame (play space), for drawing hands. `None` per hand
    /// when hand tracking is off or the hand is not seen.
    fn hands(&mut self, _sim: &mut Sim, _joints: &[Option<HandJoints>; 2]) {}
    /// Whether the player has eye gaze on right now (decision 0990); asked every frame.
    fn gaze_wanted(&self) -> bool {
        false
    }
    /// Where the player looks this frame, or why that is not known: after the frame's ticks,
    /// before it is drawn. Only with [`XrOptions::eye_gaze`]. It must not become game state;
    /// `engine_xr::gaze::GazeWatch` turns it into the game's choice.
    fn gaze(&mut self, _sim: &mut Sim, _gaze: &Gaze) -> Result<(), Errors> {
        Ok(())
    }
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
    /// Controller profiles whose extension the runtime offers and the instance enabled
    /// (decision 0913).
    extension_profiles: Vec<&'static str>,
    /// The runtime lists the eye gaze extension; it is on only when asked for (decision 0990).
    eye_gaze_offered: bool,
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

fn instance(app_name: &str, eye_gaze: bool) -> Result<Base, XrError> {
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
    ext.ext_eye_gaze_interaction = eye_gaze && available.ext_eye_gaze_interaction;
    // Not in the openxr crate's typed set, so it goes by name.
    let frame_profile = available
        .other
        .iter()
        .any(|n| n.as_slice() == controls::FRAME_EXTENSION.as_bytes());
    if frame_profile {
        ext.other.push(controls::FRAME_EXTENSION.as_bytes().to_vec());
    }
    let extension_profiles = controls::enable_extension_profiles(&available, &mut ext);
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
        extension_profiles,
        eye_gaze_offered: available.ext_eye_gaze_interaction,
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
    let base = instance("Sproutyard probe", false)?;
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
        "extension_controller_profiles": base.extension_profiles,
        "eye_gaze": base.eye_gaze_offered,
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

struct Eye {
    swapchain: xr::Swapchain<xr::Vulkan>,
    textures: Vec<wgpu::Texture>,
    views: Vec<wgpu::TextureView>,
    width: u32,
    height: u32,
    msaa: Option<wgpu::TextureView>,
    depth: wgpu::TextureView,
}

fn attachment(
    device: &wgpu::Device,
    w: u32,
    h: u32,
    format: wgpu::TextureFormat,
    samples: u32,
) -> wgpu::TextureView {
    device
        .create_texture(&wgpu::TextureDescriptor {
            label: Some("xr eye attachment"),
            size: wgpu::Extent3d {
                width: w,
                height: h,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: samples,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            view_formats: &[],
        })
        .create_view(&Default::default())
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

/// The play space in the world: where the room's floor origin is (with the rig's height
/// offset), without scale, and the rig's `ViewScale` (decision 0447) the room is seen at.
#[derive(Clone, Copy)]
struct PlaySpace {
    room: glam::Mat4,
    scale: f32,
}

impl PlaySpace {
    /// Where an eye with pose `local` in the room (metres) is in the world. The view scale
    /// moves the eye out from the room's origin (eye distance and height grow with it) but is
    /// not part of the result, so the eye's view space is in world metres as a window camera's
    /// is, and the near and far planes the camera's `ViewScale` already scaled keep their
    /// meaning (decision 0901). At scale 1 the eye is placed exactly as before.
    fn eye(&self, local: glam::Mat4) -> glam::Mat4 {
        if self.scale == 1.0 {
            return self.room * local;
        }
        let (_, rotation, translation) = local.to_scale_rotation_translation();
        self.room * glam::Mat4::from_rotation_translation(rotation, translation * self.scale)
    }
}

/// The eye's view of the frame for one OpenXR view: pose `local` in the room, field of view
/// `fov`, the near and far planes and clear colour of `cam`.
fn eye_view(
    space: &PlaySpace,
    local: glam::Mat4,
    fov: &xr::Fovf,
    cam: &engine_render::extract::CameraData,
) -> View {
    let (near, far) = match cam.camera.projection {
        engine_core::spatial::Projection::Perspective { near, far, .. } => (near, far),
        engine_core::spatial::Projection::Orthographic { near, far, .. } => (near.max(0.01), far),
    };
    let world = space.eye(local);
    let c = cam.camera.clear_color;
    View {
        view: world.inverse(),
        proj: projection(fov, near, far),
        eye: world.w_axis.truncate(),
        clear: [c.r, c.g, c.b, c.a],
    }
}

/// Where the play space is in the world: the camera's rig (with its height offset), or the
/// camera itself when it is not tracked.
fn play_space(sim: &mut Sim, camera: u64, pace: &Pacer) -> PlaySpace {
    let world = &mut sim.world;
    let mut q = world.query::<(Entity, &SceneId)>();
    let ids: BTreeMap<u64, Entity> = q.iter(world).map(|(e, id)| (id.0, e)).collect();
    let unscaled = |room| PlaySpace { room, scale: 1.0 };
    let Some(&cam) = ids.get(&camera) else {
        return unscaled(glam::Mat4::IDENTITY);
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
        let scale = world
            .get::<engine_core::frame::ViewScale>(rig)
            .map_or(1.0, engine_core::frame::ViewScale::get);
        let room =
            placed(world, rig, t.rig.0) * glam::Mat4::from_translation(glam::Vec3::new(0.0, h * scale, 0.0));
        return PlaySpace { room, scale };
    }
    unscaled(placed(world, cam, camera))
}

/// Puts a tracked gaze's world ray where the room is in the world, as [`PlaySpace::eye`] puts
/// the eyes: the view scale moves the origin and leaves the direction's length alone.
fn place_gaze(gaze: &mut Gaze, space: &PlaySpace) {
    let origin = glam::Vec3::from(gaze.origin) * space.scale;
    gaze.world_origin = space.room.transform_point3(origin).to_array();
    // The rig's own transform may still carry a scale, so the length is set back to one.
    let direction = space.room.transform_vector3(gaze.direction.into()).to_array();
    gaze.world_direction = gaze::unit(direction).unwrap_or(gaze.direction);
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
    // Scripted eyes stand in for the player's, so the runtime is not asked for theirs.
    let ask_gaze = opts.eye_gaze && opts.gaze_script.is_none();
    let base = instance(&opts.app_name, ask_gaze)?;
    let (xi, system) = (&base.instance, base.system);
    let props = xi.properties().map_err(session_err("runtime properties"))?;
    let sys = xi
        .system_properties(system)
        .map_err(session_err("headset properties"))?;
    let mut controls = controls::Controls::new(xi)?;
    controls.suggest(xi, base.frame_profile, &base.extension_profiles)?;
    if ask_gaze && base.eye_gaze_offered {
        controls.add_gaze(xi);
    }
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
    let mut eyes = Vec::new();
    for v in &config {
        let scale = opts.resolution_scale.clamp(0.25, 2.0);
        let w = ((v.recommended_image_rect_width as f32 * scale) as u32).clamp(16, v.max_image_rect_width);
        let h = ((v.recommended_image_rect_height as f32 * scale) as u32).clamp(16, v.max_image_rect_height);
        let swapchain = session
            .create_swapchain(&xr::SwapchainCreateInfo {
                create_flags: xr::SwapchainCreateFlags::EMPTY,
                usage_flags: xr::SwapchainUsageFlags::COLOR_ATTACHMENT,
                format: gpu::vk_format(format),
                sample_count: 1,
                width: w,
                height: h,
                face_count: 1,
                array_size: 1,
                mip_count: 1,
            })
            .map_err(session_err("swapchain"))?;
        let images = swapchain
            .enumerate_images()
            .map_err(session_err("swapchain images"))?;
        let textures = images
            .iter()
            .map(|&img| gpu::wrap_image(&gpu, img, format, w, h))
            .collect::<Result<Vec<_>, _>>()?;
        let views = textures
            .iter()
            .map(|t| t.create_view(&Default::default()))
            .collect();
        eyes.push(Eye {
            swapchain,
            textures,
            views,
            width: w,
            height: h,
            msaa: (samples > 1).then(|| attachment(&gpu.device, w, h, format, samples)),
            depth: attachment(&gpu.device, w, h, DEPTH_FORMAT, samples),
        });
    }
    let mut renderer = Renderer::new(&gpu.device, &gpu.queue, format, samples, opts.base_dir.clone());
    let mut shots = engine_render::ShotDraws::for_renderer(&renderer);
    renderer.set_streaming(true);
    let vignette = vignette::Vignette::new(&gpu.device, format);
    // The start card (decision 0940): a card that cannot be made is told and left out.
    let mut problems: Vec<String> = Vec::new();
    let mut card = None;
    let mut card_frames: u64 = 0;
    if opts.title_card {
        match card::CardLayer::new(&session, &gpu, format) {
            Ok(c) => card = Some(c),
            Err(e) => problems.push(e.message),
        }
    }

    // Scene changes and save loads build their world off this thread while frames go on
    // (decisions 0909 and 0918): the loading card shows meanwhile, placed in the world.
    sim.hold_scene_changes(true);
    let mut loading = engine_render::loading::SceneLoading::new();
    let mut load_layer: Option<card::LoadingLayer> = None;
    let mut loading_frames: u64 = 0;

    // Tick accumulator and the placements of the tick before (decision 0410).
    // A headset's ticks may use 4 ms of a frame while fast forward is asked (0357).
    let mut pace = Pacer::with_share(engine_core::time::SHARE_HEADSET);
    let mut last_display: Option<i64> = None;
    let mut last_inputs = BTreeMap::new();
    let mut event_buf = xr::EventDataBuffer::new();
    let mut running = false;
    let mut states: Vec<String> = Vec::new();
    let mut states_at: Vec<f64> = Vec::new();
    let mut steps = FirstFrame::default();
    let mut frames: u64 = 0;
    let mut rendered: u64 = 0;
    let mut exit_requested = false;
    // Whether the game closed itself after hearing the runtime end the session (0917).
    let mut closed_by_game: Option<bool> = None;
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
    // What could not be drawn and was told already (decision 0773).
    let mut undrawn = engine_render::Problems::default();
    // Eye gaze (decision 0990): how near to a gaze the run came, for the report, and the
    // camera drawn last, whose play space places the ray in the world.
    let mut gaze_best = GazeStatus::NotOffered;
    let mut drawn_camera: Option<u64> = None;
    let started = Instant::now();
    let mut result: Result<(), Errors> = Ok(());

    'main: loop {
        while let Some(event) = xi.poll_event(&mut event_buf).map_err(session_err("events"))? {
            match event {
                xr::Event::SessionStateChanged(e) => {
                    states.push(format!("{:?}", e.state()).to_lowercase());
                    states_at.push((started.elapsed().as_secs_f64() * 1000.0).round() / 1000.0);
                    match e.state() {
                        xr::SessionState::READY => {
                            session
                                .begin(xr::ViewConfigurationType::PRIMARY_STEREO)
                                .map_err(session_err("begin session"))?;
                            running = true;
                        }
                        xr::SessionState::STOPPING => {
                            // The runtime ends the session (the player quit from its menu):
                            // a game that asked hears it first (decision 0917). After the
                            // game's own `WindowControl.close` it already knows, and under the
                            // start card (0940) no tick has run, so it has nothing to save.
                            if !exit_requested
                                && card.is_none()
                                && let Some(wait) = engine_core::ui::CloseNotice::wait(
                                    sim.world.get_resource::<engine_core::ui::CloseNotice>(),
                                )
                            {
                                closed_by_game = Some(hear_close(&mut sim, &mut pace, hooks, wait)?);
                            }
                            session.end().map_err(session_err("end session"))?;
                            running = false;
                        }
                        xr::SessionState::EXITING | xr::SessionState::LOSS_PENDING => break 'main,
                        _ => {}
                    }
                }
                xr::Event::InstanceLossPending(_) => break 'main,
                xr::Event::InteractionProfileChanged(_) => controls.profiles_changed(xi, &session),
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

        steps.frame(rendered);
        let fs = frame_wait.wait().map_err(session_err("wait frame"))?;
        steps.mark(if rendered == 0 {
            "wait_frame"
        } else {
            "next_wait_frame"
        });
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
        let gaze_on = opts.eye_gaze && hooks.gaze_wanted();
        let reading = controls.read(
            &session,
            &spaces,
            &space,
            t,
            sim.tick(),
            &mut last_inputs,
            gaze_on,
        );
        max_tracked = max_tracked.max(reading.tracked_sources);
        // The start card (decision 0940): a press skips it, and nothing read while it shows
        // reaches the game. It holds while the world's models still stream in.
        let mut card_look = None;
        if let Some(c) = card.as_mut() {
            let now = Instant::now();
            if reading.events.iter().any(card::skips) {
                c.timer.skip();
            }
            let ready = frames > 0 && renderer.models_loading() == 0;
            card_look = if fs.should_render && !exit_requested {
                c.timer.look(now, ready)
            } else {
                // Nothing is shown this frame (the headset is off the face, or the run is
                // ending): the card's clock waits, so it is not used up unseen.
                Some(engine_render::title_card::CardLook {
                    content: 0.0,
                    cover: 1.0,
                })
            };
            if card_look.is_none() {
                // Done: the runtime's images go with the swapchain, so the GPU finishes first.
                let _ = gpu.device.poll(wgpu::PollType::wait_indefinitely());
                card = None;
            }
        }
        if let Some(look) = card_look {
            // No tick, and the card's time is not owed to the simulation.
            last_display = None;
            let mut shown = false;
            if fs.should_render && !exit_requested {
                let frame: FrameData = pace.extract_for(&sim.world, opts.camera);
                match undrawn.sift(renderer.prepare(&frame)) {
                    Ok(found) => found.iter().for_each(|d| hooks.problem(d)),
                    Err(e) => {
                        result = Err(e);
                        break;
                    }
                }
                if let Some(c) = card.as_mut() {
                    if let Ok((_, views)) =
                        session.locate_views(xr::ViewConfigurationType::PRIMARY_STEREO, t, &space)
                    {
                        c.quad.place(&views);
                    }
                    match c.draw(&gpu, look) {
                        Ok(()) => shown = true,
                        Err(e) => problems.push(e.message),
                    }
                }
            }
            let layer = card.as_ref().filter(|_| shown).and_then(|c| c.quad.layer(&space));
            match &layer {
                Some(l) => frame_stream.end(t, blend, &[l]),
                None => frame_stream.end(t, blend, &[]),
            }
            .map_err(session_err("end frame"))?;
            frames += 1;
            card_frames += 1;
            continue;
        }
        // While a scene loads nothing read reaches the game and no tick runs (decision 0918).
        if !loading.busy() {
            if let Err(e) = hooks.inputs(&mut sim, &reading.events) {
                result = Err(e);
                break;
            }
            hooks.hands(&mut sim, &reading.joints);
            steps.mark("inputs");

            // Catch the simulation up with display time, in fixed ticks.
            if let Some(prev) = last_display {
                // Scaled by `TimeControl.scale` (decision 0340); capped at 8 ticks.
                let elapsed = (t.as_nanos() - prev) as f64 * 1e-9;
                pace.add(elapsed, &sim.world);
            }
            last_display = Some(t.as_nanos());
            while !opts.max_ticks.is_some_and(|m| sim.tick() >= m) {
                // A tick asked for a scene change, or a save load builds its world: no tick
                // runs until it is in place.
                if sim.held_scene_change().is_some() || sim.building() {
                    break;
                }
                let due = pace.due(&sim.world);
                if !hooks.run_tick(&mut sim, due) {
                    if due {
                        pace.hold(&sim.world);
                    }
                    break;
                }
                if due {
                    pace.step(&mut sim);
                } else {
                    pace.step_early(&mut sim);
                }
                hooks.tick(&mut sim);
            }
        }
        // The next world is built off this thread and put in place here (decision 0918).
        let step = loading.update(&mut sim, renderer.models_loading());
        if step == engine_render::loading::LoadStep::Done {
            // As the window does: the loading's time is not owed to the simulation, and what
            // the old scene drew and the new one does not goes.
            pace.reset();
            last_display = None;
            drawn_camera = None; // the old scene's
            renderer.trim(&pace.extract_for(&sim.world, opts.camera));
        }
        hooks.after_ticks(&mut sim);
        if loading.busy() {
            last_display = None;
            let mut shown = false;
            if fs.should_render && !exit_requested {
                if loading.uploading() {
                    // The new world's meshes, textures and pipelines come in behind the card a
                    // few milliseconds a frame, and its models stream in (decision 0919).
                    let frame: FrameData = pace.extract_for(&sim.world, opts.camera);
                    let (found, left) = renderer.prepare_step(&frame);
                    match undrawn.sift(found) {
                        Ok(found) => found.iter().for_each(|d| hooks.problem(d)),
                        Err(e) => {
                            result = Err(e);
                            break;
                        }
                    }
                    loading.prepared(left);
                }
                if load_layer.as_ref().is_none_or(|l| l.loading != loading.count()) {
                    // A new loading's card: the old one's images go first, after the GPU.
                    if load_layer.is_some() {
                        let _ = gpu.device.poll(wgpu::PollType::wait_indefinitely());
                        load_layer = None;
                    }
                    match card::LoadingLayer::new(&session, &gpu, format, &loading, &opts.base_dir) {
                        Ok(l) => load_layer = Some(l),
                        Err(e) => problems.push(e.message),
                    }
                }
                if let Some(l) = load_layer.as_mut() {
                    if let Ok((_, views)) =
                        session.locate_views(xr::ViewConfigurationType::PRIMARY_STEREO, t, &space)
                    {
                        l.quad.place(&views);
                    }
                    match l.draw(&gpu, loading.card().2) {
                        Ok(()) => shown = true,
                        Err(e) => problems.push(e.message),
                    }
                }
            }
            let layer = load_layer
                .as_ref()
                .filter(|_| shown)
                .and_then(|l| l.quad.layer(&space));
            match &layer {
                Some(l) => frame_stream.end(t, blend, &[l]),
                None => frame_stream.end(t, blend, &[]),
            }
            .map_err(session_err("end frame"))?;
            // Listed like any frame, with no eye drawing time.
            if opts.frame_list && !exit_requested {
                if frame_list.len() < FRAME_LIST_MAX {
                    let r3 = |v: f64| (v * 1000.0).round() / 1000.0;
                    frame_list.push(json!([interval.map(r3), Value::Null, periods]));
                } else {
                    frames_unlisted += 1;
                }
            }
            frames += 1;
            loading_frames += 1;
            continue;
        }
        if load_layer.is_some() {
            // The loading is over: its card's images go with its swapchain, after the GPU.
            let _ = gpu.device.poll(wgpu::PollType::wait_indefinitely());
            load_layer = None;
        }
        // The one place the gaze exists: XR-2's foveation reads this value too. Not while a
        // scene loads, as no input is read then; a scene's first frame has no camera yet to say
        // where the play space is.
        let mut placed = None;
        if opts.eye_gaze
            && let Some(cam) = drawn_camera
        {
            let mut gaze = match &opts.gaze_script {
                Some(s) if gaze_on => s.at(sim.tick()),
                Some(_) => Gaze::none(GazeStatus::Off),
                None => {
                    let focused = states.last().is_some_and(|s| s == "focused");
                    controls.gaze(&session, &spaces, &space, t, gaze_on, focused)
                }
            };
            gaze_best = gaze_best.max(gaze.status);
            if gaze.status == GazeStatus::Tracked {
                let found = play_space(&mut sim, cam, &pace);
                place_gaze(&mut gaze, &found);
                placed = Some((cam, found));
            }
            if let Err(e) = hooks.gaze(&mut sim, &gaze) {
                result = Err(e);
                break;
            }
        }
        // A game quits from the headset as from a window (decision 0915): `WindowControl.close`
        // asks the runtime to end the session, which then stops the loop.
        if !exit_requested
            && sim
                .world
                .get_resource::<engine_core::ui::WindowControl>()
                .is_some_and(|w| w.close)
        {
            exit_requested = true;
            let _ = session.request_exit();
        }
        if let Some(mut h) = sim.world.get_resource_mut::<XrHaptics>() {
            let pulses = std::mem::take(&mut h.pulses);
            controls.vibrate(&session, &pulses);
        }

        steps.mark("ticks");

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
                &mut eyes,
                &pace,
                &mut undrawn,
                hooks,
                &mut steps,
                placed,
            ) {
                Ok((v, head, cam)) => {
                    layers_views = v;
                    drawn_camera = Some(cam);
                    rendered += 1;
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
        if layers_views.len() == eyes.len() && !layers_views.is_empty() {
            let views: Vec<xr::CompositionLayerProjectionView<xr::Vulkan>> = layers_views
                .iter()
                .zip(&eyes)
                .map(|(v, eye)| {
                    xr::CompositionLayerProjectionView::new()
                        .pose(v.pose)
                        .fov(v.fov)
                        .sub_image(
                            xr::SwapchainSubImage::new()
                                .swapchain(&eye.swapchain)
                                .image_array_index(0)
                                .image_rect(xr::Rect2Di {
                                    offset: xr::Offset2Di { x: 0, y: 0 },
                                    extent: xr::Extent2Di {
                                        width: eye.width as i32,
                                        height: eye.height as i32,
                                    },
                                }),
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
        steps.mark("end_frame");
        frames += 1;
    }

    // A change still loading when the session ended ends here, as it would have headless
    // (decision 0918): its thread ends. Its card goes first, after the GPU.
    let _ = gpu.device.poll(wgpu::PollType::wait_indefinitely());
    drop(load_layer);
    loading.finish(&mut sim);
    sim.hold_scene_changes(false);

    // Tear down in order: GPU work done, wgpu views of runtime images gone, then the
    // swapchains and session, then the GPU (which owns the Vulkan device and instance).
    let _ = gpu.device.poll(wgpu::PollType::wait_indefinitely());
    for e in &mut eyes {
        e.views.clear();
        e.textures.clear();
    }
    let _ = gpu.device.poll(wgpu::PollType::wait_indefinitely());
    let eye_sizes: Vec<Value> = eyes.iter().map(|e| json!([e.width, e.height])).collect();
    // Pipelines made after the first frame (decision 0412): each one stalled a frame.
    let late_pipelines = renderer.late_pipelines();
    let late_fonts = renderer.late_fonts();
    drop(eyes);
    drop(spaces);
    drop(space);
    drop(frame_stream);
    drop(frame_wait);
    drop(session);
    drop(renderer);
    drop(vignette);
    drop(gpu);
    result?;
    problems.extend(no_focus(&states, rendered));
    let report = json!({
        "runtime": format!("{} {}", props.runtime_name, props.runtime_version),
        "headset": sys.system_name,
        "play_space": space_name,
        "eye_size": eye_sizes,
        "msaa": samples,
        "hand_tracking": base.hand_tracking,
        "refused_controller_profiles": controls.refused_profiles,
        "session_states": states,
        "session_states_s": states_at,
        "frames": frames,
        "frames_rendered": rendered,
        "ticks": sim.tick(),
        "tracked_sources_max": max_tracked,
        "render_cpu_ms": stats(&mut cpu_ms),
        "first_frame_ms": steps.to_json(),
        "frame_interval_ms": stats(&mut loop_ms),
        "display_period_ms": median_ms(&mut period_ns),
        "frames_late": frames_late,
        "late_pipelines": late_pipelines,
        "late_fonts": late_fonts,
        "display_periods_missed": periods_missed,
        "problems": problems,
        "title_card_frames": card_frames,
        "loading_frames": loading_frames,
    });
    let mut report = report;
    if opts.eye_gaze {
        // How far it got, never where anyone looked.
        report["eye_gaze"] = json!(gaze_best.word());
    }
    if let Some(closed) = closed_by_game {
        report["closed_by_game"] = json!(closed);
    }
    if opts.frame_list {
        report["frame_list_columns"] = json!(["interval_ms", "render_cpu_ms", "display_periods"]);
        report["frame_list"] = Value::Array(frame_list);
        report["frames_unlisted"] = json!(frames_unlisted);
    }
    Ok((sim, report))
}

/// Where the first drawn frame's time went, step by step, up to the wait for the frame after it.
/// That frame makes the pipelines and may wait on the runtime, so it can take seconds, and a
/// single total doesn't say which of the two did. Later frames are not timed here.
#[derive(Default)]
struct FirstFrame {
    /// When the last step ended; `None` once the frame after the first has started.
    last: Option<Instant>,
    steps: Vec<(&'static str, f64)>,
}

impl FirstFrame {
    /// A loop turn starts, with `rendered` frames drawn so far.
    fn frame(&mut self, rendered: u64) {
        if rendered == 0 {
            self.steps.clear();
        }
        self.last = (rendered == 0 || (rendered == 1 && self.last.is_some())).then(Instant::now);
    }

    /// `step` ended now.
    fn mark(&mut self, step: &'static str) {
        let Some(last) = self.last else { return };
        let now = Instant::now();
        self.steps.push((step, (now - last).as_secs_f64() * 1000.0));
        // The wait after the first frame is the last step.
        self.last = (step != "next_wait_frame").then_some(now);
    }

    /// The steps in milliseconds, or null when no frame was drawn.
    fn to_json(&self) -> Value {
        if !self.steps.iter().any(|(step, _)| *step == "draw") {
            return Value::Null;
        }
        let ms = |v: f64| json!((v * 1000.0).round() / 1000.0);
        Value::Object(self.steps.iter().map(|&(k, v)| (k.to_owned(), ms(v))).collect())
    }
}

/// A run that drew but never had the runtime's input focus. OpenXR gives controller input only
/// to a focused session, so without this line the run looks like one with broken controllers.
fn no_focus(states: &[String], rendered: u64) -> Option<String> {
    let focused = states.iter().any(|s| s == "focused");
    (rendered > 0 && !focused).then(|| {
        "the session never had input focus, so the game got no controller input: close the \
         runtime's menu or dashboard, and let the run last longer"
            .to_owned()
    })
}

/// The runtime is ending the session and the game asked to hear it (decision 0917): sets the
/// recorded action `window.close` to 1, then runs ticks without frames, as fast as they run,
/// until the game sets `WindowControl.close` or `wait` passes, in wall time or in game time,
/// whichever comes first. The hooks see every tick, so a save the game asks for is written.
/// Returns whether the game closed itself.
pub fn hear_close(
    sim: &mut Sim,
    pace: &mut Pacer,
    hooks: &mut dyn XrHooks,
    wait: Duration,
) -> Result<bool, Errors> {
    let event = engine_input::InputEvent {
        tick: sim.tick(),
        input: None,
        action: Some(engine_core::ui::CLOSE_ACTION.to_string()),
        value: 1.0,
        ..engine_input::InputEvent::default()
    };
    hooks.inputs(sim, &[event])?;
    let dt = sim
        .world
        .get_resource::<engine_core::builtin::FixedStep>()
        .map_or(engine_core::builtin::DEFAULT_DT, |s| s.dt);
    // At least one tick, so the action is seen even with a very long tick.
    let ticks = ((wait.as_secs_f64() / f64::from(dt.max(1e-6))).ceil() as u64).max(1);
    let end = Instant::now() + wait;
    let mut ran = 0;
    while ran < ticks {
        // In a session the next tick may have to come first (decision 0817).
        if hooks.run_tick(sim, true) {
            pace.step(sim);
            hooks.tick(sim);
            ran += 1;
        } else {
            std::thread::sleep(Duration::from_millis(1));
        }
        hooks.after_ticks(sim);
        if sim
            .world
            .get_resource::<engine_core::ui::WindowControl>()
            .is_some_and(|w| w.close)
        {
            return Ok(true);
        }
        if Instant::now() >= end {
            break;
        }
    }
    Ok(false)
}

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
    eyes: &mut [Eye],
    pace: &Pacer,
    problems: &mut engine_render::Problems,
    hooks: &mut dyn XrHooks,
    steps: &mut FirstFrame,
    placed: Option<(u64, PlaySpace)>,
) -> Result<(Vec<xr::View>, glam::Mat4, u64), Errors> {
    let (_, views) = session
        .locate_views(xr::ViewConfigurationType::PRIMARY_STEREO, t, space)
        .map_err(session_err("eye poses"))?;
    let frame: FrameData = pace.extract_for(&sim.world, opts.camera);
    let (cam, lost) = problems.camera(pick_camera(&frame, opts.camera))?;
    for problem in lost.iter().chain(&problems.sift(renderer.prepare(&frame))?) {
        hooks.problem(problem);
    }
    // The gaze may have worked it out already this frame; it walks the scene's ids.
    let space = match placed {
        Some((camera, found)) if camera == cam.entity => found,
        _ => play_space(sim, cam.entity, pace),
    };
    let clear = cam.camera.clear_color;
    steps.mark("prepare");
    let mut indices = Vec::new();
    for eye in eyes.iter_mut() {
        let i = eye
            .swapchain
            .acquire_image()
            .map_err(session_err("acquire eye image"))?;
        eye.swapchain
            .wait_image(xr::Duration::INFINITE)
            .map_err(session_err("wait eye image"))?;
        indices.push(i as usize);
    }
    steps.mark("eye_images");
    let mut eye_views = Vec::new();
    let mut head = glam::Mat4::IDENTITY;
    for v in views.iter().take(eyes.len()) {
        let p = &v.pose;
        let local = glam::Mat4::from_rotation_translation(
            glam::Quat::from_xyzw(p.orientation.x, p.orientation.y, p.orientation.z, p.orientation.w),
            glam::Vec3::new(p.position.x, p.position.y, p.position.z),
        );
        let view = eye_view(&space, local, &v.fov, &cam);
        head = space.eye(local);
        eye_views.push(view);
    }
    let targets: Vec<Target> = eyes
        .iter()
        .zip(&indices)
        .map(|(eye, &i)| Target {
            color: eye.msaa.as_ref().unwrap_or(&eye.views[i]),
            resolve: eye.msaa.as_ref().map(|_| &eye.views[i]),
            depth: &eye.depth,
            width: eye.width,
            height: eye.height,
        })
        .collect();
    // Camera shots (decision 0286) are drawn after the eyes, in the same frame.
    shots.collect(&gpu.device, &mut sim.world);
    let screen = eyes.first().map_or((1920, 1080), |e| (e.width, e.height));
    // The eyes come first; shots take the views left (decision 0886).
    shots.plan(
        &gpu.device,
        &mut sim.world,
        ([clear.r, clear.g, clear.b, clear.a], screen),
        engine_render::MAX_VIEWS.saturating_sub(eye_views.len()),
    );
    let shot_views = shots.views();
    let mut pairs: Vec<(View, &Target)> = eye_views.iter().copied().zip(targets.iter()).collect();
    let screens = pairs.len();
    pairs.extend(shot_views.iter().map(|(v, t)| (*v, t)));
    let mut encoder = gpu.device.create_command_encoder(&Default::default());
    renderer.render_views_ui(&frame, &pairs, screens, &mut encoder);
    drop(pairs);
    drop(shot_views);
    shots.finish(&gpu.device, renderer, &mut encoder);
    let strength = sim.world.get_resource::<XrComfort>().map_or(0.0, |c| c.vignette);
    for (eye, &i) in eyes.iter().zip(&indices) {
        vignette.draw(
            &gpu.queue,
            &mut encoder,
            &eye.views[i],
            strength,
            eye.width as f32 / eye.height as f32,
        );
    }
    steps.mark("draw");
    gpu.queue.submit([encoder.finish()]);
    steps.mark("submit");
    shots.submitted();
    for eye in eyes.iter_mut() {
        eye.swapchain
            .release_image()
            .map_err(session_err("release eye image"))?;
    }
    steps.mark("release_images");
    // The head sits between the eyes.
    if let (Some(a), Some(b)) = (eye_views.first(), eye_views.last()) {
        let mid = (a.eye + b.eye) * 0.5;
        let (_, r, _) = head.to_scale_rotation_translation();
        head = glam::Mat4::from_rotation_translation(r, mid);
    }
    Ok((views, head, cam.entity))
}

#[cfg(test)]
mod eye_tests;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_first_drawn_frame_is_timed_and_no_other() {
        let mut f = FirstFrame::default();
        f.frame(0);
        f.mark("wait_frame");
        assert_eq!(f.to_json(), Value::Null, "nothing drawn yet");
        f.frame(0);
        f.mark("wait_frame");
        f.mark("draw");
        f.frame(1);
        f.mark("next_wait_frame");
        f.mark("inputs");
        f.frame(1);
        f.mark("next_wait_frame");
        let names: Vec<_> = f.steps.iter().map(|(k, _)| *k).collect();
        assert_eq!(names, ["wait_frame", "draw", "next_wait_frame"]);
        assert!(f.to_json()["draw"].is_number());
    }

    #[test]
    fn a_gaze_is_placed_with_the_rig_turned_and_scaled() {
        // The rig at x = 5, a quarter turn left, twice the size: ahead becomes -X.
        let space = PlaySpace {
            room: glam::Mat4::from_rotation_translation(
                glam::Quat::from_rotation_y(std::f32::consts::FRAC_PI_2),
                glam::Vec3::new(5.0, 0.0, 0.0),
            ),
            scale: 2.0,
        };
        let mut g = Gaze::tracked([0.0, 1.5, 0.0], [0.0, 0.0, -1.0]);
        place_gaze(&mut g, &space);
        assert_eq!(g.origin, [0.0, 1.5, 0.0], "the play space ray stays");
        let near = |a: [f32; 3], b: [f32; 3]| a.iter().zip(b).all(|(a, b)| (a - b).abs() < 1e-5);
        assert!(near(g.world_origin, [5.0, 3.0, 0.0]));
        assert!(near(g.world_direction, [-1.0, 0.0, 0.0]));
        // The ray starts where an eye at the same place is drawn from.
        let eye = space.eye(glam::Mat4::from_translation(g.origin.into()));
        assert!(near(g.world_origin, eye.w_axis.truncate().to_array()));
    }

    #[test]
    fn a_run_without_input_focus_says_why_the_controllers_are_silent() {
        let states = |list: &[&str]| list.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>();
        let visible = states(&["idle", "ready", "synchronized", "visible", "stopping"]);
        assert!(no_focus(&visible, 300).is_some_and(|p| p.contains("input focus")));
        assert_eq!(no_focus(&states(&["ready", "visible", "focused"]), 300), None);
        // Nothing drawn: another problem, told elsewhere.
        assert_eq!(no_focus(&visible, 0), None);
    }

    /// Hooks standing in for a game: they keep what they were fed and set
    /// `WindowControl.close` on the tick after `close_after` ticks, if given.
    struct Game {
        fed: Vec<engine_input::InputEvent>,
        ticks: u64,
        close_after: Option<u64>,
    }

    impl XrHooks for Game {
        fn inputs(&mut self, _sim: &mut Sim, events: &[engine_input::InputEvent]) -> Result<(), Errors> {
            self.fed.extend_from_slice(events);
            Ok(())
        }
        fn tick(&mut self, sim: &mut Sim) {
            self.ticks += 1;
            if self.close_after.is_some_and(|n| self.ticks >= n)
                && let Some(mut w) = sim.world.get_resource_mut::<engine_core::ui::WindowControl>()
            {
                w.close = true;
            }
        }
    }

    fn closing_sim() -> Sim {
        let scene = r#"{"format":"marionette.scene","version":1,"entities":[],
            "resources":{"WindowControl":{"lock_cursor":false,"close":false}}}"#;
        Sim::with_modules(scene, None, 1, Default::default(), ".".into()).unwrap()
    }

    #[test]
    fn a_game_told_of_the_session_ending_closes_itself_after_its_save() {
        let mut sim = closing_sim();
        let mut pace = Pacer::new();
        let mut game = Game {
            fed: Vec::new(),
            ticks: 0,
            close_after: Some(3),
        };
        let closed = hear_close(&mut sim, &mut pace, &mut game, Duration::from_secs(2)).unwrap();
        assert!(closed);
        assert_eq!(game.ticks, 3, "it stops on the tick the game closed");
        assert_eq!(sim.tick(), 3);
        assert_eq!(game.fed.len(), 1);
        assert_eq!(game.fed[0].action.as_deref(), Some("window.close"));
        assert_eq!(game.fed[0].value, 1.0);
        assert_eq!(game.fed[0].tick, 0, "fed for the first tick it runs");
    }

    #[test]
    fn a_close_heard_while_a_world_builds_plays_on_in_the_new_world() {
        let dir = engine_host::temp_dir("xr-close-build").unwrap();
        let next = dir.path().join("next.scene.json");
        std::fs::write(
            &next,
            r#"{"format":"marionette.scene","version":1,
            "entities":[{"id":7,"name":"new","components":{}}],
            "resources":{"WindowControl":{"lock_cursor":false,"close":false}}}"#,
        )
        .unwrap();
        let mut sim = closing_sim();
        sim.hold_scene_changes(true);
        sim.world.insert_resource(engine_core::module::SceneChange {
            path: next.to_string_lossy().into_owned(),
        });
        sim.step();
        assert!(sim.begin_scene_change(None));
        assert!(sim.building());
        let mut pace = Pacer::new();
        let mut game = Game {
            fed: Vec::new(),
            ticks: 0,
            close_after: Some(2),
        };
        let closed = hear_close(&mut sim, &mut pace, &mut game, Duration::from_secs(2)).unwrap();
        assert!(closed);
        assert!(
            !sim.building(),
            "the first tick waited for the build and put it in place"
        );
        assert_eq!(
            game.fed[0].tick, 1,
            "the close is fed for the next tick, as without a build"
        );
        let mut q = sim.world.query::<&engine_core::scene::SceneId>();
        assert_eq!(q.iter(&sim.world).map(|i| i.0).collect::<Vec<_>>(), [7]);
        assert_eq!(sim.tick(), 3);
    }

    #[test]
    fn a_stuck_game_is_ended_once_its_wait_has_passed_in_game_time() {
        let mut sim = closing_sim();
        let mut pace = Pacer::new();
        let mut game = Game {
            fed: Vec::new(),
            ticks: 0,
            close_after: None,
        };
        // 100 ms at the default 60 ticks a second: at most 6 ticks.
        let closed = hear_close(&mut sim, &mut pace, &mut game, Duration::from_millis(100)).unwrap();
        assert!(!closed);
        assert!((1..=6).contains(&game.ticks), "{}", game.ticks);
    }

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
