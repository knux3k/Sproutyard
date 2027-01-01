//! Windowed mode: a thin presentation layer over the same renderer and simulation.
//!
//! The simulation still advances in fixed ticks; wall-clock time only decides how many
//! ticks to run before each frame, never what a tick computes.
//!
//! This crate knows nothing about input or audio modules. Live keyboard and mouse input,
//! `UiButton` clicks and per-frame work (playing sounds) reach the caller through
//! [`WindowHooks`], which queues them for the next tick so they enter the simulation the same
//! way scripted input does.
//!
//! Play feel (decisions 0170, 0171, 0173): the present mode, frame queue depth and an optional
//! frame cap are options; F11 or Alt+Enter toggles borderless fullscreen; losing focus releases
//! every held key and button; a minimized or hidden window sleeps instead of spinning; every run
//! measures its frame pacing and input latency into a [`FrameStats`].

// The desktop loop (`run_windowed`, `App`) needs a blocking GPU start and an OS window; a
// web page runs its own loop in `engine-web` and uses the shared pieces here (key names,
// buttons, `Presenter`'s drawing), so on that target the desktop-only imports go unused.
#![cfg_attr(target_arch = "wasm32", allow(unused_imports))]

use crate::extract::{FrameData, View};
use crate::frame_stats::FrameStats;
use crate::gpu::{Gpu, pick_camera};
use crate::pace::Pacer;
use crate::renderer::{self, DEPTH_FORMAT, RenderStats, Renderer, Target};
use engine_core::builtin::{DEFAULT_DT, FixedStep};
use engine_core::console::ConsoleLayers;
use engine_core::scene::SceneId;
use engine_core::ui::{
    CLOSE_ACTION, CloseNotice, UiButton, UiClip, UiNode, UiOnCanvas, UiRotate, WindowBackground,
    WindowControl, hit_turned,
};
use engine_core::{Diagnostic, Errors, Sim};
use engine_host::time::Instant;
use std::collections::BTreeSet;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;
use winit::application::ApplicationHandler;
use winit::event::{DeviceEvent, DeviceId, ElementState, MouseButton, MouseScrollDelta, WindowEvent};
/// The event loop [`run_windowed_on`] takes (an Android app builds it from its activity).
pub use winit::event_loop::EventLoop;
use winit::event_loop::{ActiveEventLoop, ControlFlow};
use winit::keyboard::{Key, ModifiersState, NamedKey, PhysicalKey};
use winit::window::{CursorGrabMode, Fullscreen, Window, WindowId};

/// How finished frames reach the screen (decision 0170).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Present {
    /// Wait for the display refresh (no tearing; the default).
    #[default]
    Vsync,
    /// Newest frame wins at each refresh (no tearing, lower latency, more GPU work). Falls
    /// back to `Vsync` where the driver lacks it.
    Mailbox,
    /// Show frames as soon as they are done (tearing, lowest latency). Falls back to
    /// `Mailbox`, then `Vsync`.
    Immediate,
}

impl Present {
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "vsync" => Some(Self::Vsync),
            "mailbox" => Some(Self::Mailbox),
            "immediate" => Some(Self::Immediate),
            _ => None,
        }
    }
}

/// The first mode of the preference order for `want` that the surface supports.
pub fn choose_present(supported: &[wgpu::PresentMode], want: Present) -> wgpu::PresentMode {
    use wgpu::PresentMode as M;
    let order: &[M] = match want {
        Present::Vsync => &[M::Fifo],
        Present::Mailbox => &[M::Mailbox, M::Fifo],
        Present::Immediate => &[M::Immediate, M::Mailbox, M::Fifo],
    };
    order
        .iter()
        .copied()
        .find(|m| supported.contains(m))
        .unwrap_or(M::Fifo)
}

/// Options for [`run_windowed`].
pub struct WindowOptions {
    pub title: String,
    pub width: u32,
    pub height: u32,
    pub camera: Option<u64>,
    pub sample_count: u32,
    /// Close the window after this many ticks (for scripted checks). `None` runs until closed.
    pub max_ticks: Option<u64>,
    pub base_dir: PathBuf,
    /// How frames reach the screen.
    pub present: Present,
    /// Frames the GPU may queue ahead of the display: 1 is the lowest input latency, 2 the
    /// default, 3 the smoothest under uneven load.
    pub frame_latency: u32,
    /// Most frames per second. With vsync it only acts below the display's rate
    /// (decision 0421).
    pub fps_cap: Option<f64>,
    /// Automatic render scale that holds a target frame time (decision 0421); `None`: off.
    pub auto_scale: Option<crate::frame_pacing::AutoScaleSettings>,
    /// Start in borderless fullscreen.
    pub fullscreen: bool,
    /// F11 and Alt+Enter toggle borderless fullscreen (those keys are then not passed on).
    pub fullscreen_keys: bool,
    /// Escape closes the window. A game with its own pause menu turns this off and binds
    /// `key:Escape`.
    pub escape_exits: bool,
    /// Hide and lock the cursor while the window has focus (mouse look). A scene's
    /// `WindowControl` resource overrides it (decision 0174).
    pub grab_cursor: bool,
    /// Keep simulating while minimized or hidden (no frames are drawn then). On by default;
    /// a scene's `WindowBackground` can still ask to stop (decision 0970). False stops every
    /// scene.
    pub run_in_background: bool,
    /// Close after this much wall time (scripted checks on real screens).
    pub max_seconds: Option<f64>,
    /// F3 shows and hides the development overlay (decision 0634); off in packaged games.
    pub dev_overlay: bool,
    /// Start with the development overlay shown (needs `dev_overlay`).
    pub overlay_shown: bool,
    /// The game's icon and splash image (SHP-3, decision 0614).
    pub face: crate::face::Face,
    /// Show the engine's start card before the first tick (decision 0940); packaged games
    /// turn it on unless they turned it off.
    pub title_card: bool,
}

impl WindowOptions {
    /// A 1280x720 window with 4x MSAA, vsync and every option at its default.
    pub fn new(title: impl Into<String>, base_dir: PathBuf) -> Self {
        Self {
            title: title.into(),
            width: 1280,
            height: 720,
            camera: None,
            sample_count: 4,
            max_ticks: None,
            base_dir,
            present: Present::Vsync,
            frame_latency: 2,
            fps_cap: None,
            auto_scale: None,
            fullscreen: false,
            fullscreen_keys: true,
            escape_exits: true,
            grab_cursor: false,
            run_in_background: true,
            max_seconds: None,
            dev_overlay: false,
            overlay_shown: false,
            face: crate::face::Face::default(),
            title_card: false,
        }
    }
}

/// What [`run_windowed`] hands back.
pub struct WindowRun {
    pub sim: Sim,
    pub stats: FrameStats,
}

/// What the window hands back to its caller. Every method has a default that does nothing.
pub trait WindowHooks {
    /// A device input changed (`key:KeyW`, `mouse:Left`; value 1 pressed, 0 released). Queue
    /// it for tick `sim.tick()`, the next tick to run.
    fn device(&mut self, _sim: &mut Sim, _input: &str, _value: f32) {}
    /// An action is set directly (a `UiButton` click sets it to 1, then to 0 one tick later).
    fn action(&mut self, _sim: &mut Sim, _tick: u64, _action: &str, _value: f32) {}
    /// Called once per frame before the simulation catches up (for example to poll gamepads
    /// and queue their inputs). Returns true when it queued input, for the latency numbers.
    fn before_ticks(&mut self, _sim: &mut Sim) -> bool {
        false
    }
    /// Whether the next tick runs now (decision 0817). `due` is what the window's own clock
    /// says, and the default's answer. Hooks that play in a session answer with its host's
    /// frames instead and put the tick's input into `sim`. Asked again until it says no.
    fn run_tick(&mut self, _sim: &mut Sim, due: bool) -> bool {
        due
    }
    /// After each fixed tick, before anything of the next: a frame may run several or none.
    fn tick(&mut self, _sim: &mut Sim) {}
    /// Called once per frame after the simulation caught up (for example to play new sounds).
    fn after_ticks(&mut self, _sim: &mut Sim) {}
    /// The window gained or lost focus. Keys and mouse buttons the window saw held are
    /// already released through [`WindowHooks::device`]; release what else the hooks hold.
    fn focus(&mut self, _sim: &mut Sim, _focused: bool) {}
    /// The window opened a GPU device (again after a lost one): its name and backend.
    fn started(&mut self, _gpu: &str) {}
    /// Something in the scene could not be drawn and the game goes on without it (decision
    /// 0773). Called once per problem; the default writes it to standard error.
    fn problem(&mut self, problem: &Diagnostic) {
        crate::problems::print(std::slice::from_ref(problem));
    }
    /// Text or a caret key for the edited text field (decision 0513). Queue it for tick
    /// `sim.tick()` as a `text` or `edit` input event.
    fn typed(&mut self, _sim: &mut Sim, _typed: &engine_core::text_entry::Typed) {}
    /// Called once per frame instead of [`WindowHooks::before_ticks`] while the start card
    /// shows (decision 0940): read the devices the window does not see (gamepads) and return
    /// true when a button was pressed, which skips the card. Nothing read here reaches the game.
    fn card_pressed(&mut self) -> bool {
        false
    }
}

/// Hooks that do nothing (a plain viewer).
pub struct NoHooks;
impl WindowHooks for NoHooks {}

/// Input name of a key: `key:` plus winit's key code name (`KeyW`, `Space`, `ArrowLeft`).
pub fn key_name(key: PhysicalKey) -> Option<String> {
    match key {
        PhysicalKey::Code(code) => Some(format!("key:{code:?}")),
        PhysicalKey::Unidentified(_) => None,
    }
}

/// Android's Back button as the Escape key (decision 0992): it opens a pause menu bound to
/// `key:Escape`, or closes the game, as Escape does on a desktop. Any other key is left alone.
#[cfg(not(target_arch = "wasm32"))]
fn back_is_escape(logical: &mut Key, physical: &mut PhysicalKey) {
    if *logical == Key::Named(NamedKey::BrowserBack) {
        *logical = Key::Named(NamedKey::Escape);
        *physical = PhysicalKey::Code(winit::keyboard::KeyCode::Escape);
    }
}

/// Pixels of mouse movement per unit of the `axis:MouseX` / `axis:MouseY` value.
pub const MOUSE_PIXELS_PER_UNIT: f32 = 100.0;

/// Mouse movement in pixels as the values of `axis:MouseX` (right is +) and `axis:MouseY`
/// (down is +) for one tick: pixels / [`MOUSE_PIXELS_PER_UNIT`], clamped to -1..1.
pub fn mouse_axes(pixels: (f32, f32)) -> (f32, f32) {
    let f = |p: f32| (p / MOUSE_PIXELS_PER_UNIT).clamp(-1.0, 1.0);
    (f(pixels.0), f(pixels.1))
}

/// Touchpad pixels that count as one wheel notch.
pub const WHEEL_PIXELS_PER_NOTCH: f32 = 40.0;

/// `axis:MouseWheel` for wheel notches since the last tick: up is positive, one notch is 1,
/// clamped to -4..4 so a flung touchpad stays sane.
pub fn wheel_axis(notches: f32) -> f32 {
    notches.clamp(-4.0, 4.0)
}

/// Input name of a mouse button: `mouse:Left`, `mouse:Right`, `mouse:Middle`.
pub fn mouse_name(button: MouseButton) -> Option<&'static str> {
    match button {
        MouseButton::Left => Some("mouse:Left"),
        MouseButton::Right => Some("mouse:Right"),
        MouseButton::Middle => Some("mouse:Middle"),
        _ => None,
    }
}

/// The action of the top-most `UiButton` under screen point (`x`, `y`) on a `w` x `h` screen.
/// Ties on layer go to the higher scene id (drawn later, so on top). With `ScreenUiScale` or a
/// player's `UiPlayerScale` the point is mapped to layout pixels first (decisions 0322, 0522),
/// and a turned node (`UiRotate`, decision 0523) is hit where it is drawn.
pub fn button_at(world: &mut bevy_ecs::world::World, x: f32, y: f32, w: f32, h: f32) -> Option<String> {
    button_top(world, x, y, w, h).map(|(action, ..)| action)
}

/// [`button_at`] with the button's layer and scene id, so a screen widget panel above it can
/// take the click instead (decision 0525). Public for hosts other than the desktop window (a
/// web page's canvas) that decide the same press the same way.
pub fn button_top(
    world: &mut bevy_ecs::world::World,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
) -> Option<(String, i32, u64)> {
    // Buttons on a world canvas take world pointers, not the mouse.
    let cutoff = world.get_resource::<engine_core::ui::ScreenUiCutoff>().copied();
    // A node tied to a camera view (`UiView`, decision 0413) is laid out in that view's
    // rectangle: the point and size are the view's.
    let views: Vec<(u64, engine_core::spatial::ViewRect)> = world
        .try_query::<(&SceneId, &engine_core::spatial::CameraView)>()
        .map(|mut q| q.iter(world).map(|(id, v)| (id.0, v.rect)).collect())
        .unwrap_or_default();
    let scale = world.get_resource::<engine_core::ui::ScreenUiScale>().copied();
    let player = world.get_resource::<engine_core::ui::UiPlayerScale>().copied();
    let space = |view: Option<&engine_core::ui::UiView>| {
        let (ox, oy, w, h) = match view.and_then(|v| views.iter().find(|(id, _)| *id == v.camera)) {
            Some((_, rect)) => {
                let [rx, ry, rw, rh] = crate::camera_views::pixel_rect(*rect, (w as u32, h as u32));
                (rx as f32, ry as f32, rw as f32, rh as f32)
            }
            None => (0.0, 0.0, w, h),
        };
        let k = engine_core::ui::screen_factor(scale.as_ref(), player.as_ref(), w, h);
        ((x - ox) / k, (y - oy) / k, w / k, h / k)
    };
    // A node in a transition is hit where it is drawn (decision 0531).
    let motions = engine_core::ui_motion::motions(world);
    // ...and a mirrored one (a language written right to left, decision 0682) likewise.
    let mirror = world
        .get_resource::<engine_core::strings::Translations>()
        .is_some_and(|t| t.mirror);
    // Off buttons take no clicks (decision 0342).
    let mut q = world.query_filtered::<(
        &SceneId,
        &UiNode,
        &UiButton,
        Option<&UiClip>,
        Option<&UiRotate>,
        Option<&engine_core::ui::UiView>,
    ), (
        bevy_ecs::query::Without<UiOnCanvas>,
        bevy_ecs::query::Without<engine_core::active::Off>,
    )>();
    q.iter(world)
        .filter(|(_, n, ..)| engine_core::ui::ScreenUiCutoff::shows(cutoff.as_ref(), n.layer))
        .filter(|(id, n, _, clip, rotate, view)| {
            let (x, y, w, h) = space(*view);
            let mut n = engine_core::ui_motion::motion_of(&motions, id.0).node(n);
            let mut clip = clip.copied();
            if mirror {
                n = n.mirrored();
                clip = clip.map(|c| c.mirrored());
            }
            hit_turned(&n, clip.as_ref(), *rotate, x, y, w, h)
        })
        .max_by_key(|(id, n, ..)| (n.layer, id.0))
        .map(|(id, n, b, ..)| (b.action.clone(), n.layer, id.0))
}

#[cfg(not(target_arch = "wasm32"))]
struct Running {
    window: Arc<Window>,
    surface: wgpu::Surface<'static>,
    config: wgpu::SurfaceConfiguration,
    gpu: Gpu,
    renderer: Renderer,
    msaa: Option<wgpu::TextureView>,
    depth: wgpu::TextureView,
    vsync: bool,
    refresh: Option<f64>,
    /// Camera shots the game asks for (decision 0286).
    shots: crate::shots::ShotDraws,
    /// Camera views, camera images and render layers (decisions 0413 and 0414).
    cameras: crate::camera_views::CameraViews,
    /// Tells when the device is lost (decision 0613).
    watch: crate::device_lost::DeviceWatch,
}

#[cfg(not(target_arch = "wasm32"))]
struct App<'h> {
    sim: Sim,
    hooks: &'h mut dyn WindowHooks,
    cursor: (f32, f32),
    /// The screen widget panel the left button is held on (decision 0525).
    press: crate::screen_pointer::ScreenPress,
    /// Pointer values last sent to the simulation (decision 0512).
    feed: crate::screen_pointer::PointerFeed,
    /// The cursor, the window size, focus or the lock changed since the pointer was sent.
    pointer_dirty: bool,
    /// The cursor is over the window (between `CursorEntered` and `CursorLeft`).
    cursor_in: bool,
    /// Mouse movement in pixels since it was last fed to the simulation (only while focused).
    mouse: (f32, f32),
    /// Wheel notches (up positive) since they were last fed to the simulation.
    wheel: f32,
    focused: bool,
    /// The cursor is hidden and locked right now.
    locked: bool,
    /// Minimized or fully hidden: no frames are drawn.
    hidden: bool,
    /// The OS said the window is fully covered (`Occluded`).
    occluded: bool,
    /// The window has zero width or height (minimized on some platforms).
    zero_size: bool,
    modifiers: ModifiersState,
    /// Keys and mouse buttons currently held, released on focus loss.
    held: BTreeSet<String>,
    opts: WindowOptions,
    running: Option<Running>,
    error: Option<Errors>,
    last: Option<Instant>,
    /// Tick accumulator and the placements of the tick before (decision 0410).
    pace: Pacer,
    started: Instant,
    last_present: Option<Instant>,
    /// When the oldest input not yet simulated reached the window.
    pending_input: Option<Instant>,
    /// Earliest start of the next frame under `fps_cap`.
    next_frame: Option<Instant>,
    /// The game was told of a close and has until then to close itself (decision 0917).
    close_by: Option<Instant>,
    /// The frame cap, the automatic render scale and the late-frame count (decision 0421).
    pacing: crate::frame_pacing::FramePacing,
    /// New GPU devices opened after a lost one.
    rebuilds: u32,
    presented: u64,
    stats: FrameStats,
    /// The development overlay is shown (decision 0634), and whether it started the profile.
    overlay: bool,
    overlay_profile: bool,
    /// Draw calls of the last frame drawn with one camera.
    draw_calls: u32,
    /// The next scene loading off the frame (decision 0552).
    loading: crate::loading::SceneLoading,
    /// The loading card as one picture (decision 0919), painted per loading and window size:
    /// the loading it was painted for and the picture. `None` while nothing loads.
    loading_picture: Option<(u32, crate::loading::LoadingPicture)>,
    /// What could not be drawn and was told already (decision 0773).
    problems: crate::Problems,
    /// Text fields: typed text, caret keys, the input method and the clipboard (0513, 0514).
    text_keys: crate::text_keys::TextKeys,
    /// Fingers on the window, turned into `touch.*` actions (decision 0591).
    gestures: engine_core::touch::Gestures,
    /// The finger that also acts as the mouse (the first one down while none was), so a tap
    /// presses a `UiButton` as a click does (decision 0592).
    primary_touch: Option<u64>,
    /// The window has been open once: the splash is not shown again after a suspend.
    opened: bool,
    /// The OS took the surface away (decision 0592): no frames until it gives one back.
    suspended: bool,
    /// The start card while it shows (decision 0940); `None` once it is done or when off.
    card: Option<Card>,
}

/// The start card's timer and, once the window has a GPU, its picture.
#[cfg(not(target_arch = "wasm32"))]
struct Card {
    timer: crate::title_card::CardTimer,
    picture: Option<crate::title_card::CardPicture>,
}

/// Frames at the start of a run left out of the frame numbers (pipeline compiles, first
/// model uploads, the window manager's first resizes).
pub const WARMUP_FRAMES: u64 = 30;

/// Opens a window and runs the simulation until the window closes (or `max_ticks`,
/// `max_seconds`). Returns the simulation and the frame numbers. A web page runs its own
/// loop (`engine-web`), so this is for desktop builds.
#[cfg(not(target_arch = "wasm32"))]
pub fn run_windowed(sim: Sim, opts: WindowOptions, hooks: &mut dyn WindowHooks) -> Result<WindowRun, Errors> {
    let event_loop = EventLoop::new().map_err(|e| {
        Errors::from(Diagnostic::error(
            renderer::codes::SURFACE,
            format!("cannot create event loop: {e}"),
        ))
    })?;
    run_windowed_on(event_loop, sim, opts, hooks)
}

/// [`run_windowed`] on an event loop the platform made: an Android app builds its loop from
/// the activity it was started with (decision 0592); everywhere else `run_windowed` makes one.
#[cfg(not(target_arch = "wasm32"))]
pub fn run_windowed_on(
    event_loop: EventLoop<()>,
    mut sim: Sim,
    opts: WindowOptions,
    hooks: &mut dyn WindowHooks,
) -> Result<WindowRun, Errors> {
    let surface_err = |msg: String| Errors::from(Diagnostic::error(renderer::codes::SURFACE, msg));
    // Scene changes load while frames go on (decision 0552).
    sim.hold_scene_changes(true);
    let pacing = crate::frame_pacing::FramePacing::new(opts.fps_cap, opts.auto_scale);
    let mut app = App {
        sim,
        hooks,
        cursor: (0.0, 0.0),
        press: crate::screen_pointer::ScreenPress::default(),
        feed: crate::screen_pointer::PointerFeed::default(),
        pointer_dirty: true,
        cursor_in: false,
        mouse: (0.0, 0.0),
        wheel: 0.0,
        focused: true,
        locked: false,
        hidden: false,
        occluded: false,
        zero_size: false,
        modifiers: ModifiersState::empty(),
        held: BTreeSet::new(),
        opts,
        running: None,
        error: None,
        last: None,
        pace: Pacer::new(),
        started: Instant::now(),
        last_present: None,
        pending_input: None,
        next_frame: None,
        close_by: None,
        pacing,
        rebuilds: 0,
        presented: 0,
        stats: FrameStats::default(),
        overlay: false,
        overlay_profile: false,
        draw_calls: 0,
        loading: crate::loading::SceneLoading::new(),
        loading_picture: None,
        problems: crate::Problems::default(),
        text_keys: crate::text_keys::TextKeys::default(),
        gestures: engine_core::touch::Gestures::default(),
        primary_touch: None,
        opened: false,
        suspended: false,
        card: None,
    };
    if app.opts.title_card {
        app.card = Some(Card {
            timer: crate::title_card::CardTimer::new(),
            picture: None,
        });
    }
    if app.opts.dev_overlay && app.opts.overlay_shown {
        app.toggle_overlay();
    }
    event_loop
        .run_app(&mut app)
        .map_err(|e| surface_err(format!("event loop failed: {e}")))?;
    // A change still loading when the window closed ends here, as it would have headless
    // (decision 0918): its thread ends.
    app.loading.finish(&mut app.sim);
    app.sim.hold_scene_changes(false);
    match app.error {
        Some(e) => Err(e),
        None => Ok(WindowRun {
            sim: app.sim,
            stats: app.stats,
        }),
    }
}

/// Snaps a measured frame time to the display refresh when it is within 5% of it, so timer
/// noise around a refresh equal to the tick rate does not alternate 0- and 2-tick frames
/// (decision 0171). Only used while presenting with vsync.
pub fn snap_to_refresh(elapsed: f64, refresh_hz: Option<f64>) -> f64 {
    match refresh_hz {
        Some(hz) if hz > 0.0 => {
            let period = 1.0 / hz;
            if (elapsed - period).abs() < period * 0.05 {
                period
            } else {
                elapsed
            }
        }
        _ => elapsed,
    }
}

/// The multisampled color (when `samples` > 1) and depth attachments for a surface of this size.
pub fn attachments(
    device: &wgpu::Device,
    config: &wgpu::SurfaceConfiguration,
    samples: u32,
) -> (Option<wgpu::TextureView>, wgpu::TextureView) {
    let make = |format, samples| {
        device
            .create_texture(&wgpu::TextureDescriptor {
                label: Some("window attachment"),
                size: wgpu::Extent3d {
                    width: config.width,
                    height: config.height,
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
    };
    (
        (samples > 1).then(|| make(config.format, samples)),
        make(DEPTH_FORMAT, samples),
    )
}

#[cfg(not(target_arch = "wasm32"))]
impl App<'_> {
    /// Opens the window (or keeps `window`, after a lost device) and its GPU side.
    fn start(
        &mut self,
        event_loop: &ActiveEventLoop,
        window: Option<Arc<Window>>,
    ) -> Result<Running, Errors> {
        let surface_err = |msg: String| Errors::from(Diagnostic::error(renderer::codes::SURFACE, msg));
        // The splash shows once, when the window first opens, not after a lost device or a
        // suspend.
        let first_open = !self.opened;
        self.opened = true;
        let window = match window {
            Some(w) => w,
            None => {
                let mut attrs = Window::default_attributes()
                    .with_title(self.opts.title.clone())
                    .with_inner_size(winit::dpi::PhysicalSize::new(self.opts.width, self.opts.height));
                if let Some(path) = &self.opts.face.icon {
                    // A bad icon file never stops the game: the default icon stays.
                    match crate::face::window_icon(path) {
                        Ok(icon) => attrs = attrs.with_window_icon(Some(icon)),
                        Err(e) => eprintln!("window icon: {e}"),
                    }
                }
                if self.opts.fullscreen {
                    attrs = attrs.with_fullscreen(Some(Fullscreen::Borderless(None)));
                }
                Arc::new(
                    event_loop
                        .create_window(attrs)
                        .map_err(|e| surface_err(format!("cannot open window: {e}")))?,
                )
            }
        };
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle_from_env());
        let surface = instance
            .create_surface(Arc::clone(&window))
            .map_err(|e| surface_err(format!("cannot create surface: {e}")))?;
        let gpu = Gpu::new(instance, Some(&surface))?;
        let watch = crate::device_lost::DeviceWatch::new(&gpu.device);
        self.hooks.started(&gpu.describe());
        let size = window.inner_size();
        let mut config = surface
            .get_default_config(&gpu.adapter, size.width.max(1), size.height.max(1))
            .ok_or_else(|| surface_err("the GPU cannot present to this window".into()))?;
        // Prefer an sRGB format so shader output (linear) is encoded correctly.
        let caps = surface.get_capabilities(&gpu.adapter);
        if let Some(f) = caps.formats.iter().find(|f| f.is_srgb()) {
            config.format = *f;
        }
        config.present_mode = choose_present(&caps.present_modes, self.opts.present);
        config.desired_maximum_frame_latency = self.opts.frame_latency.clamp(1, 3);
        surface.configure(&gpu.device, &config);
        if let (true, Some(path)) = (first_open, &self.opts.face.splash)
            && let Err(e) = crate::face::draw_splash(&gpu, &surface, &config, path)
        {
            eprintln!("splash: {e}");
        }
        let mut renderer = Renderer::new(
            &gpu.device,
            &gpu.queue,
            config.format,
            self.opts.sample_count,
            self.opts.base_dir.clone(),
        );
        // Models first seen mid-game decode in the background, not in the frame (decision 0068).
        renderer.set_streaming(true);
        let (msaa, depth) = attachments(&gpu.device, &config, self.opts.sample_count);
        let refresh = window
            .current_monitor()
            .and_then(|m| m.refresh_rate_millihertz())
            .map(|mhz| f64::from(mhz) / 1000.0);
        let vsync = matches!(
            config.present_mode,
            wgpu::PresentMode::Fifo | wgpu::PresentMode::FifoRelaxed
        );
        self.stats.present_mode = format!("{:?}", config.present_mode).to_lowercase();
        self.stats.frame_latency = config.desired_maximum_frame_latency;
        self.stats.refresh_hz = refresh;
        self.pacing.display(vsync, refresh);
        self.stats.size = (config.width, config.height);
        self.stats.fullscreen = self.opts.fullscreen;
        let shots = crate::shots::ShotDraws::for_renderer(&renderer);
        let mut cameras = crate::camera_views::CameraViews::for_renderer(&renderer);
        // A camera chosen on the command line is drawn alone.
        cameras.set_views_on(self.opts.camera.is_none());
        Ok(Running {
            window,
            surface,
            config,
            gpu,
            renderer,
            msaa,
            depth,
            vsync,
            refresh,
            shots,
            cameras,
            watch,
        })
    }

    /// The device was lost: keep the window, drop the rest and open a new device, or stop
    /// with a clear message after [`crate::device_lost::MAX_REBUILDS`] (decision 0613).
    fn rebuild(&mut self, event_loop: &ActiveEventLoop, reason: &str) {
        // The window is shared with the old surface (an `Arc`); the surface and device go.
        let window = self.running.take().map(|r| r.window);
        // The card's picture lived on the lost device.
        if let Some(c) = self.card.as_mut() {
            c.picture = None;
        }
        self.rebuilds += 1;
        if self.rebuilds > crate::device_lost::MAX_REBUILDS {
            return self.fail(event_loop, crate::device_lost::gave_up(reason, None));
        }
        match self.start(event_loop, window) {
            Ok(r) => {
                self.running = Some(r);
                self.sync_cursor();
            }
            Err(e) => self.fail(event_loop, crate::device_lost::gave_up(reason, Some(&e))),
        }
    }

    fn fail(&mut self, event_loop: &ActiveEventLoop, e: Errors) {
        self.error = Some(e);
        event_loop.exit();
    }

    /// Runs the fixed ticks that real time owes; returns how many ran, or `None` when the run
    /// is over (`max_ticks`).
    fn advance(&mut self, now: Instant) -> Option<u32> {
        if let Some(last) = self.last {
            let mut elapsed = (now - last).as_secs_f64();
            if let Some(r) = self.running.as_ref()
                && r.vsync
                && !self.hidden
            {
                elapsed = snap_to_refresh(elapsed, r.refresh);
            }
            // Real time times `TimeControl.scale` (decision 0340); capped at 8 ticks.
            self.pace.add(elapsed, &self.sim.world);
        }
        self.last = Some(now);
        let mut ran = 0;
        let mut moved = false;
        loop {
            // A tick asked for a scene change, or a world is being built (a save load): no
            // tick runs until it is in place (decisions 0552 and 0918).
            if self.sim.held_scene_change().is_some() || self.sim.building() {
                break;
            }
            let due = self.pace.due(&self.sim.world);
            if self.opts.max_ticks.is_some_and(|m| self.sim.tick() >= m) {
                if due {
                    return None;
                }
                break;
            }
            if !self.hooks.run_tick(&mut self.sim, due) {
                if due {
                    self.pace.hold(&self.sim.world);
                }
                break;
            }
            // Mouse movement since the last tick drives the mouse axes for one tick.
            if self.mouse != (0.0, 0.0) {
                let (x, y) = mouse_axes(self.mouse);
                self.hooks.device(&mut self.sim, "axis:MouseX", x);
                self.hooks.device(&mut self.sim, "axis:MouseY", y);
                self.mouse = (0.0, 0.0);
                moved = true;
            }
            // Wheel notches since the last tick drive `axis:MouseWheel` for one tick (0175).
            let wheeled = self.wheel != 0.0;
            if wheeled {
                self.hooks
                    .device(&mut self.sim, "axis:MouseWheel", wheel_axis(self.wheel));
                self.wheel = 0.0;
            }
            if due {
                self.pace.step(&mut self.sim);
            } else {
                self.pace.step_early(&mut self.sim);
            }
            self.hooks.tick(&mut self.sim);
            ran += 1;
            if moved {
                self.hooks.device(&mut self.sim, "axis:MouseX", 0.0);
                self.hooks.device(&mut self.sim, "axis:MouseY", 0.0);
                moved = false;
            }
            if wheeled {
                self.hooks.device(&mut self.sim, "axis:MouseWheel", 0.0);
            }
        }
        Some(ran)
    }

    /// Shows or hides the development overlay (decision 0634). Showing it starts a profile
    /// when none records; hiding it stops the profile it started.
    fn toggle_overlay(&mut self) {
        self.overlay = !self.overlay;
        let recording = self
            .sim
            .profile()
            .is_some_and(engine_core::profile::Profiler::is_on);
        if self.overlay && !recording {
            self.sim
                .profile_start(engine_core::profile::ProfileSettings::default());
            self.overlay_profile = true;
        } else if !self.overlay && self.overlay_profile {
            self.sim.profile_stop();
            self.overlay_profile = false;
        }
    }

    fn timed_out(&self) -> bool {
        self.opts
            .max_seconds
            .is_some_and(|s| self.started.elapsed().as_secs_f64() >= s)
    }

    fn frame(&mut self, event_loop: &ActiveEventLoop) {
        let start = Instant::now();
        if self.timed_out() {
            return event_loop.exit();
        }
        if let Some(reason) = self.running.as_ref().and_then(|r| r.watch.lost()) {
            return self.rebuild(event_loop, &reason);
        }
        let carding = self.card.is_some();
        if carding {
            if self.hooks.card_pressed() {
                self.skip_card();
            }
        } else if self.hooks.before_ticks(&mut self.sim) {
            self.pending_input.get_or_insert(start);
        }
        self.feed_pointer();
        // The start card (decision 0940): no tick runs while it shows. It holds while models
        // of the first frame still load (the frame is prepared underneath), so it covers that
        // wait.
        let ready = self.presented > 0
            && self
                .running
                .as_ref()
                .is_some_and(|r| r.renderer.models_loading() == 0);
        let look = self.card.as_mut().and_then(|c| c.timer.look(start, ready));
        if carding && look.is_none() {
            // Done: its GPU side goes, and the time it showed is not owed to the simulation.
            // Mouse movement and wheel notches made under the card go too, so a mouse-look
            // game does not turn on its first tick.
            self.card = None;
            self.pace.reset();
            self.last = None;
            self.mouse = (0.0, 0.0);
            self.wheel = 0.0;
        }
        let ran = if look.is_some() || self.loading.busy() {
            0
        } else {
            let Some(ran) = self.advance(start) else {
                return event_loop.exit();
            };
            ran
        };
        // The next scene loads off the frame; no tick runs until it is there (decision 0552).
        let models_loading = self.running.as_ref().map_or(0, |r| r.renderer.models_loading());
        let loaded = self.loading.update(&mut self.sim, models_loading) == crate::loading::LoadStep::Done;
        if loaded {
            // Loading time is not owed to the simulation.
            self.pace.reset();
            self.last = None;
        }
        self.stats.ticks(ran);
        let input_at = if ran > 0 { self.pending_input.take() } else { None };
        self.hooks.after_ticks(&mut self.sim);
        if self.apply_control(event_loop) {
            return;
        }

        // Blended between the last two ticks under `FrameInterpolation` (decision 0410).
        let mut frame = self.pace.extract_for(&self.sim.world, self.opts.camera);
        self.pacing.apply(&mut frame);
        if self.overlay {
            let numbers = crate::dev_overlay::OverlayNumbers {
                draw_calls: self.draw_calls,
                heap_bytes: engine_host::alloc::stats().live_bytes,
            };
            frame
                .ui
                .extend(crate::dev_overlay::draws(self.sim.profile(), numbers));
        }
        let Some(r) = self.running.as_mut() else { return };
        if loaded {
            // What the old scene drew and the new one does not goes (decision 0553).
            r.renderer.trim(&frame);
        }
        // While a scene loads the card covers the window, and the world is drawn only on the
        // loading's last frame, under the card, once all it draws is on the GPU (decision 0919).
        let busy = self.loading.busy();
        let world = self.loading.draw_world();
        let cam = match self.problems.camera(pick_camera(&frame, self.opts.camera)) {
            Ok((c, new)) => {
                new.iter().for_each(|d| self.hooks.problem(d));
                c
            }
            Err(e) => return self.fail(event_loop, e),
        };
        crate::console_layers::apply(
            &mut frame,
            &self.sim.world,
            &cam,
            (r.config.width, r.config.height),
        );
        // Camera shots (decision 0286): finished read-backs go to the game, new ones are drawn
        // after the screen's views in the same frame.
        r.shots.collect(&r.gpu.device, &mut self.sim.world);
        let c = cam.camera.clear_color;
        let screen = (r.config.width, r.config.height);
        let room = r.cameras.shot_room(&frame, Some(&cam));
        if world {
            r.shots.plan(
                &r.gpu.device,
                &mut self.sim.world,
                ([c.r, c.g, c.b, c.a], screen),
                room,
            );
        }
        // Several cameras, camera images or render layers (decisions 0413 and 0414).
        let shot_count = r.shots.views().len();
        let layout = world
            && r.cameras
                .begin(&r.gpu, &mut r.renderer, &frame, Some(&cam), (screen, shot_count));
        // A loading frame uploads and builds for a few milliseconds only (decision 0919).
        let (found, left) = if busy {
            r.renderer.prepare_step(&frame)
        } else {
            (r.renderer.prepare(&frame), 0)
        };
        match self.problems.sift(found) {
            Ok(new) => new.iter().for_each(|d| self.hooks.problem(d)),
            Err(e) => return self.fail(event_loop, e),
        }
        self.loading.prepared(left);
        let texture = match r.surface.get_current_texture() {
            wgpu::CurrentSurfaceTexture::Success(t) | wgpu::CurrentSurfaceTexture::Suboptimal(t) => t,
            wgpu::CurrentSurfaceTexture::Outdated => {
                r.surface.configure(&r.gpu.device, &r.config);
                self.stats.skipped += 1;
                return;
            }
            // The window is gone (destroyed from outside): configuring again would fail.
            wgpu::CurrentSurfaceTexture::Lost => return event_loop.exit(),
            _ => {
                // Timeout or occluded: skip this frame.
                self.stats.skipped += 1;
                return;
            }
        };
        let view = texture.texture.create_view(&Default::default());
        let target = Target {
            color: r.msaa.as_ref().unwrap_or(&view),
            resolve: r.msaa.as_ref().map(|_| &view),
            depth: &r.depth,
            width: r.config.width,
            height: r.config.height,
        };
        let mut encoder = r.gpu.device.create_command_encoder(&Default::default());
        let shot_views = r.shots.views();
        let shot_pairs: Vec<(View, &Target)> = shot_views.iter().map(|(v, t)| (*v, t)).collect();
        if !world {
            // Only the card this frame.
        } else if layout {
            r.cameras.record(
                &mut r.renderer,
                &frame,
                Some(&cam),
                (&target, &shot_pairs),
                &mut encoder,
            );
            r.cameras.finish(&mut r.renderer, &frame);
        } else {
            let mut views = vec![(cam.view(r.config.width as f32 / r.config.height as f32), &target)];
            views.extend(shot_pairs.iter().copied());
            self.draw_calls = r
                .renderer
                .render_views_ui(&frame, &views, 1, &mut encoder)
                .draw_calls;
        }
        drop(shot_pairs);
        drop(shot_views);
        r.shots.finish(&r.gpu.device, &mut r.renderer, &mut encoder);
        if busy {
            let size = (r.config.width, r.config.height);
            let count = self.loading.count();
            // Painted once per loading, and again after a resize.
            if self
                .loading_picture
                .as_ref()
                .is_none_or(|(n, p)| *n != count || p.size() != size)
            {
                self.loading_picture = None;
                let (card, tip, _) = self.loading.card();
                match crate::loading::LoadingPicture::new(
                    &r.gpu.device,
                    &r.gpu.queue,
                    r.config.format,
                    size,
                    (card, tip),
                    &self.opts.base_dir,
                ) {
                    Ok(p) => self.loading_picture = Some((count, p)),
                    Err(e) => eprintln!("loading card: {e}"),
                }
            }
            if let Some((_, p)) = self.loading_picture.as_mut() {
                p.draw(&r.gpu.queue, &mut encoder, &view, self.loading.card().2);
            }
        } else {
            self.loading_picture = None;
        }
        if let (Some(look), Some(card)) = (look, self.card.as_mut()) {
            let size = (r.config.width, r.config.height);
            // Painted for the window's size: again after a resize.
            if card.picture.as_ref().is_none_or(|p| p.size() != size) {
                card.picture = None;
                match crate::title_card::CardPicture::new(&r.gpu.device, &r.gpu.queue, r.config.format, size)
                {
                    Ok(p) => card.picture = Some(p),
                    Err(e) => eprintln!("start card: {e}"),
                }
            }
            if let Some(p) = &card.picture {
                p.draw(&r.gpu.queue, &mut encoder, &view, look, false);
            }
        }
        self.stats.late_pipelines = r.renderer.late_pipelines();
        self.stats.late_fonts = r.renderer.late_fonts();
        r.gpu.queue.submit([encoder.finish()]);
        r.shots.submitted();
        r.window.pre_present_notify();
        r.gpu.queue.present(texture);
        let done = Instant::now();
        let ms = |d: Duration| d.as_secs_f64() * 1000.0;
        self.presented += 1;
        // The first frames compile pipelines and load models: counted apart (decision 0173).
        if self.presented > WARMUP_FRAMES {
            self.stats.cpu.add(ms(done - start));
            if let Some(at) = input_at {
                self.stats.input_latency.add(ms(done - at));
            }
            if let Some(prev) = self.last_present {
                self.stats.interval.add(ms(done - prev));
            }
        } else {
            self.stats.warmup_ms += ms(done - start);
        }
        self.last_present = Some(done);
        // Frames go into a recording profile (overlay graph, trace file, frame hitches).
        let (draw_calls, tick) = (self.draw_calls, self.sim.tick());
        if let Some(p) = self.sim.profile_mut().filter(|p| p.is_on()) {
            p.frame(ms(done - start), draw_calls, ran, tick);
        }
        let counted = self.presented > WARMUP_FRAMES;
        self.next_frame = self.pacing.presented(start, done, counted, &mut self.stats);
    }

    fn input_now(&mut self) {
        self.pending_input.get_or_insert_with(Instant::now);
    }

    /// The player pressed something while the start card shows: it fades out (decision 0940).
    fn skip_card(&mut self) {
        if let Some(c) = self.card.as_mut() {
            c.timer.skip();
        }
    }

    fn device(&mut self, name: &str, pressed: bool) {
        let changed = if pressed {
            self.held.insert(name.to_string())
        } else {
            self.held.remove(name)
        };
        if changed {
            self.hooks
                .device(&mut self.sim, name, if pressed { 1.0 } else { 0.0 });
            self.input_now();
        }
    }

    /// The cursor and the window size, for the screen panel pointer; None before the window
    /// opened.
    fn window_point(&self) -> Option<(f32, f32, f32, f32)> {
        let r = self.running.as_ref()?;
        Some((
            self.cursor.0,
            self.cursor.1,
            r.config.width as f32,
            r.config.height as f32,
        ))
    }

    /// Sets `actions` at the next tick to run plus `later` (decision 0525).
    fn screen_actions(&mut self, later: u64, actions: &[(&'static str, f32)]) {
        if actions.is_empty() {
            return;
        }
        let tick = self.sim.tick() + later;
        for (name, value) in actions {
            self.hooks.action(&mut self.sim, tick, name, *value);
        }
        if later == 0 {
            self.feed.note(actions);
        }
        self.input_now();
    }

    /// Sends the pointer, the window's aspect and what is hovered when one of them may have
    /// changed (decision 0512): once per frame at most, at the next tick to run.
    fn feed_pointer(&mut self) {
        if !self.pointer_dirty {
            return;
        }
        self.pointer_dirty = false;
        let Some(at) = self.window_point() else {
            return;
        };
        let inside = self.cursor_in && self.focused && !self.locked;
        let (x, y, w, h) = at;
        let button = if inside {
            button_top(&mut self.sim.world, x, y, w, h).map(|(_, layer, id)| (layer, id))
        } else {
            None
        };
        let actions = self.feed.frame(&self.sim.world, &self.press, at, inside, button);
        if !actions.is_empty() {
            let tick = self.sim.tick();
            for (name, value) in &actions {
                self.hooks.action(&mut self.sim, tick, name, *value);
            }
            self.input_now();
        }
    }

    /// A mouse button went down or up; the left one also presses screen buttons and panels.
    fn mouse_button(&mut self, button: MouseButton, pressed: bool) {
        let Some(name) = mouse_name(button) else {
            return;
        };
        self.device(name, pressed);
        // A locked cursor has no screen position: clicks are not button presses.
        if pressed
            && button == MouseButton::Left
            && !self.locked
            && let Some(r) = self.running.as_ref()
        {
            let (w, h) = (r.config.width as f32, r.config.height as f32);
            let (x, y) = self.cursor;
            let hit_button = button_top(&mut self.sim.world, x, y, w, h);
            let top = hit_button.as_ref().map(|(_, layer, id)| (*layer, *id));
            // A screen widget panel above the button takes the press (0525).
            if let Some(down) = self.press.press(&self.sim.world, (x, y, w, h), top) {
                self.screen_actions(0, &down);
            } else if let Some((action, ..)) = hit_button {
                let tick = self.sim.tick();
                self.hooks.action(&mut self.sim, tick, &action, 1.0);
                self.hooks.action(&mut self.sim, tick + 1, &action, 0.0);
            }
        }
        if !pressed && button == MouseButton::Left {
            let up = self.press.release();
            self.screen_actions(0, &up);
            // Hover over panels starts again where the press ended.
            self.pointer_dirty = true;
        }
    }

    /// A finger landed, moved, lifted or was cancelled (decisions 0591, 0592): `touch.*`
    /// actions for the game, and the first finger down also moves the cursor and holds the
    /// left button, so screen buttons and panels work by touch as by mouse.
    fn touch(&mut self, t: winit::event::Touch) {
        use engine_core::touch::Phase;
        use winit::event::TouchPhase;
        let Some((w, h)) = self
            .running
            .as_ref()
            .map(|r| (r.config.width as f32, r.config.height as f32))
        else {
            return;
        };
        let phase = match t.phase {
            TouchPhase::Started => Phase::Down,
            TouchPhase::Moved => Phase::Move,
            TouchPhase::Ended => Phase::Up,
            TouchPhase::Cancelled => Phase::Cancel,
        };
        let (x, y) = (t.location.x as f32, t.location.y as f32);
        let (now, next) = self.gestures.event(self.sim.tick(), t.id, phase, x, y, w, h);
        self.screen_actions(0, &now);
        self.screen_actions(1, &next);
        if phase == Phase::Down && self.primary_touch.is_none() {
            self.primary_touch = Some(t.id);
        }
        if self.primary_touch != Some(t.id) {
            return;
        }
        self.cursor = (x, y);
        self.cursor_in = true;
        self.pointer_dirty = true;
        match phase {
            Phase::Down => self.mouse_button(MouseButton::Left, true),
            Phase::Move => {
                if self.press.node.is_some()
                    && let Some(at) = self.window_point()
                {
                    let moved = self.press.moved(&self.sim.world, at);
                    self.screen_actions(0, &moved);
                }
            }
            Phase::Up | Phase::Cancel => {
                self.primary_touch = None;
                self.mouse_button(MouseButton::Left, false);
            }
        }
    }

    /// Every finger lifts (the surface went away): the game sees them end, not stay down.
    fn release_touches(&mut self) {
        let now = self.gestures.cancel_all(self.sim.tick());
        self.screen_actions(0, &now);
        if self.primary_touch.take().is_some() {
            self.mouse_button(MouseButton::Left, false);
        }
    }

    fn set_focus(&mut self, focused: bool) {
        self.focused = focused;
        self.pointer_dirty = true;
        self.mouse = (0.0, 0.0);
        self.wheel = 0.0;
        if !focused {
            self.stats.focus_losses += 1;
            // Keys released while another window had focus never arrive: release them now.
            for name in std::mem::take(&mut self.held) {
                self.hooks.device(&mut self.sim, &name, 0.0);
            }
            let up = self.press.release();
            self.screen_actions(0, &up);
        }
        self.hooks.focus(&mut self.sim, focused);
        // A focus change is an input like any other, so it is recorded and replays exactly.
        self.hooks
            .device(&mut self.sim, FOCUS_INPUT, if focused { 1.0 } else { 0.0 });
        self.input_now();
        self.sync_cursor();
    }

    /// The close button or the system asked to close (decision 0917). A scene with a
    /// `CloseNotice` hears it as the recorded action `window.close` and closes itself with
    /// `WindowControl.close`; the window closes anyway when the wait passes or on a second
    /// ask. Any other scene closes at once.
    fn close_requested(&mut self, event_loop: &ActiveEventLoop) {
        // Under the start card no tick has run: nothing to save, and no tick to answer with.
        if self.card.is_some() {
            return event_loop.exit();
        }
        let wait = CloseNotice::wait(self.sim.world.get_resource::<CloseNotice>());
        match (wait, self.close_by) {
            (Some(wait), None) => {
                self.close_by = Some(Instant::now() + wait);
                let tick = self.sim.tick();
                self.hooks.action(&mut self.sim, tick, CLOSE_ACTION, 1.0);
                self.input_now();
            }
            _ => event_loop.exit(),
        }
    }

    /// Applies the scene's `WindowControl`: the cursor lock it asks for, and a close request.
    /// Returns true when the window is closing.
    fn apply_control(&mut self, event_loop: &ActiveEventLoop) -> bool {
        let control = self.sim.world.get_resource::<WindowControl>().copied();
        if control.is_some_and(|c| c.close) {
            event_loop.exit();
            return true;
        }
        self.sync_cursor();
        if let Some(r) = &self.running {
            self.text_keys.sync(&self.sim.world, &r.window);
        }
        false
    }

    /// Locks or frees the cursor when what is wanted differs from what is applied.
    fn sync_cursor(&mut self) {
        let control = self.sim.world.get_resource::<WindowControl>();
        let want = cursor_locked(control, self.opts.grab_cursor, self.focused);
        if want != self.locked
            && let Some(r) = &self.running
        {
            grab(&r.window, want);
            self.locked = want;
            self.pointer_dirty = true;
        }
    }

    fn toggle_fullscreen(&mut self) {
        if let Some(r) = &self.running {
            let on = r.window.fullscreen().is_none();
            r.window
                .set_fullscreen(on.then_some(Fullscreen::Borderless(None)));
            self.stats.fullscreen = on;
        }
    }

    fn set_hidden(&mut self, hidden: bool) {
        if hidden != self.hidden {
            self.hidden = hidden;
            self.pacing.pause();
        }
    }

    /// Whether the game stops while hidden (decision 0970). Asked every time, because a
    /// scene change or the game itself can change the answer.
    fn stops_when_hidden(&self) -> bool {
        !self.opts.run_in_background
            || self
                .sim
                .world
                .get_resource::<WindowBackground>()
                .is_some_and(|b| b.pause)
    }

    /// The ticks of one loop turn with nothing drawn; false when the run is over.
    fn hidden_turn(&mut self, event_loop: &ActiveEventLoop) -> bool {
        self.hooks.before_ticks(&mut self.sim);
        // A scene change is read and installed here, or no tick would run until the window
        // is seen again. Its models are waited for then, by the frames that ask for them.
        if self.loading.update_unseen(&mut self.sim) {
            self.pace.reset();
            self.last = None;
        }
        if self.advance(Instant::now()).is_none() {
            event_loop.exit();
            return false;
        }
        self.hooks.after_ticks(&mut self.sim);
        !self.apply_control(event_loop)
    }
}

/// Input name of the window's focus: 1 while focused, 0 after focus is lost (decision 0174).
pub const FOCUS_INPUT: &str = "window:Focus";

/// Whether the cursor should be hidden and locked: the scene's `WindowControl` decides when
/// it has one, else the window option; never while another window has focus.
pub fn cursor_locked(control: Option<&WindowControl>, option: bool, focused: bool) -> bool {
    focused && control.map_or(option, |c| c.lock_cursor)
}

#[cfg(not(target_arch = "wasm32"))]
/// Hides and locks (or confines, where locking is unsupported) the cursor, or frees it.
fn grab(window: &Window, on: bool) {
    if on {
        let _ = window
            .set_cursor_grab(CursorGrabMode::Locked)
            .or_else(|_| window.set_cursor_grab(CursorGrabMode::Confined));
    } else {
        let _ = window.set_cursor_grab(CursorGrabMode::None);
    }
    window.set_cursor_visible(!on);
}

#[cfg(not(target_arch = "wasm32"))]
impl ApplicationHandler for App<'_> {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.running.is_none() {
            match self.start(event_loop, None) {
                Ok(r) => {
                    self.running = Some(r);
                    self.apply_control(event_loop);
                    if std::mem::take(&mut self.suspended) {
                        self.stats.suspends += 1;
                    }
                }
                Err(e) => self.fail(event_loop, e),
            }
        }
    }

    /// The OS took the surface away (Android sends this when the app leaves the screen;
    /// decision 0592). The window, surface, GPU device and renderer go, because the surface
    /// cannot outlive the native window and the renderer's textures belong to the device; the
    /// simulation stays, so `resumed` opens them again and play goes on from the same tick.
    /// Models upload again as they are drawn. The clock stops: no ticks are owed for the time
    /// away, as when a web page is hidden.
    fn suspended(&mut self, _event_loop: &ActiveEventLoop) {
        self.release_touches();
        self.set_focus(false);
        if self.running.take().is_some() {
            self.suspended = true;
        }
        self.last = None;
        self.next_frame = None;
        // What was said about the old window is not true of the next one: winit reports a size of
        // 0 when Android has no window, and nothing need report the new size, so the game would
        // stay asleep after coming back.
        self.zero_size = false;
        self.occluded = false;
    }

    fn window_event(&mut self, event_loop: &ActiveEventLoop, _id: WindowId, event: WindowEvent) {
        match event {
            WindowEvent::CloseRequested => self.close_requested(event_loop),
            WindowEvent::Destroyed => event_loop.exit(),
            WindowEvent::ModifiersChanged(m) => self.modifiers = m.state(),
            WindowEvent::Resized(size) => {
                self.zero_size = size.width == 0 || size.height == 0;
                if let Some(r) = self.running.as_mut()
                    && size.width > 0
                    && size.height > 0
                    && (size.width, size.height) != (r.config.width, r.config.height)
                {
                    r.config.width = size.width;
                    r.config.height = size.height;
                    r.surface.configure(&r.gpu.device, &r.config);
                    (r.msaa, r.depth) = attachments(&r.gpu.device, &r.config, self.opts.sample_count);
                    self.stats.resizes += 1;
                    self.stats.size = (size.width, size.height);
                    self.pointer_dirty = true;
                }
            }
            WindowEvent::Occluded(hidden) => self.occluded = hidden,
            WindowEvent::KeyboardInput { mut event, .. } => {
                if cfg!(target_os = "android") {
                    back_is_escape(&mut event.logical_key, &mut event.physical_key);
                }
                let pressed = event.state == ElementState::Pressed;
                // Any key skips the start card and goes no further, Escape too (decision 0940).
                if self.card.is_some() {
                    if pressed && !event.repeat {
                        self.skip_card();
                    }
                    return;
                }
                if pressed && self.opts.escape_exits && event.logical_key == Key::Named(NamedKey::Escape) {
                    return event_loop.exit();
                }
                let toggle = event.logical_key == Key::Named(NamedKey::F11)
                    || (self.modifiers.alt_key() && event.logical_key == Key::Named(NamedKey::Enter));
                if self.opts.fullscreen_keys && toggle {
                    if pressed && !event.repeat {
                        self.toggle_fullscreen();
                    }
                    return;
                }
                if self.opts.dev_overlay && event.logical_key == Key::Named(NamedKey::F3) {
                    if pressed && !event.repeat {
                        self.toggle_overlay();
                    }
                    return;
                }
                // While a text field is edited, keys that type or move the caret are text and
                // edit events instead of device inputs (decision 0513); key repeats type too.
                if let Some(typed) = self.text_keys.key(&event, self.modifiers) {
                    for t in &typed {
                        self.hooks.typed(&mut self.sim, t);
                    }
                    self.input_now();
                    return;
                }
                if !event.repeat
                    && let Some(name) = key_name(event.physical_key)
                {
                    // The development console (decision 0638) opens on an action the window
                    // sets, so a recording replays it; Backquote is then not a game key.
                    if self.sim.world.contains_resource::<ConsoleLayers>() {
                        let action = match name.as_str() {
                            "key:Backquote" => Some("console"),
                            "key:Escape" => Some("console_close"),
                            _ => None,
                        };
                        if let Some(action) = action {
                            let tick = self.sim.tick();
                            self.hooks
                                .action(&mut self.sim, tick, action, if pressed { 1.0 } else { 0.0 });
                            self.input_now();
                            if action == "console" {
                                return;
                            }
                        }
                    }
                    self.device(&name, pressed);
                }
            }
            WindowEvent::Ime(ime) => {
                if let Some(t) = self.text_keys.ime(&ime) {
                    self.hooks.typed(&mut self.sim, &t);
                    self.input_now();
                }
            }
            WindowEvent::Focused(focused) => self.set_focus(focused),
            WindowEvent::CursorEntered { .. } => {
                self.cursor_in = true;
                self.pointer_dirty = true;
            }
            WindowEvent::CursorLeft { .. } => {
                self.cursor_in = false;
                self.pointer_dirty = true;
            }
            WindowEvent::CursorMoved { position, .. } => {
                self.cursor = (position.x as f32, position.y as f32);
                // Some platforms send no `CursorEntered` for a cursor already over a new window.
                self.cursor_in = true;
                self.pointer_dirty = true;
                if self.press.node.is_some()
                    && let Some(at) = self.window_point()
                {
                    let moved = self.press.moved(&self.sim.world, at);
                    self.screen_actions(0, &moved);
                }
            }
            WindowEvent::MouseWheel { delta, .. } if self.focused => {
                self.wheel += match delta {
                    MouseScrollDelta::LineDelta(_, y) => y,
                    MouseScrollDelta::PixelDelta(p) => p.y as f32 / WHEEL_PIXELS_PER_NOTCH,
                };
                if !self.locked
                    && let Some(at) = self.window_point()
                {
                    let notches = match delta {
                        MouseScrollDelta::LineDelta(_, y) => y,
                        MouseScrollDelta::PixelDelta(p) => p.y as f32 / WHEEL_PIXELS_PER_NOTCH,
                    };
                    let (now, next) = self.press.wheel(&self.sim.world, at, wheel_axis(notches));
                    self.screen_actions(0, &now);
                    self.screen_actions(1, &next);
                }
                self.input_now();
            }
            // A click or a touch skips the start card and goes no further (decision 0940).
            WindowEvent::MouseInput { state, .. } if self.card.is_some() => {
                if state == ElementState::Pressed {
                    self.skip_card();
                }
            }
            WindowEvent::Touch(touch) if self.card.is_some() => {
                if touch.phase == winit::event::TouchPhase::Started {
                    self.skip_card();
                }
            }
            WindowEvent::MouseInput { state, button, .. } => {
                self.mouse_button(button, state == ElementState::Pressed);
            }
            WindowEvent::Touch(touch) => self.touch(touch),
            WindowEvent::RedrawRequested if !self.hidden => self.frame(event_loop),
            _ => {}
        }
    }

    fn device_event(&mut self, _event_loop: &ActiveEventLoop, _device: DeviceId, event: DeviceEvent) {
        if let DeviceEvent::MouseMotion { delta } = event
            && self.focused
        {
            self.mouse.0 += delta.0 as f32;
            self.mouse.1 += delta.1 as f32;
            self.input_now();
        }
    }

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        if self.running.is_none() {
            return;
        }
        if self.timed_out() || self.close_by.is_some_and(|t| Instant::now() >= t) {
            return event_loop.exit();
        }
        // Windows reports minimizing neither as a zero size nor as `Occluded`: ask the window.
        let minimized = self
            .running
            .as_ref()
            .and_then(|r| r.window.is_minimized())
            .unwrap_or(false);
        self.set_hidden(minimized || self.occluded || self.zero_size);
        if self.hidden {
            // Nothing to draw: sleep between ticks. A game that asked to stop still ticks
            // while it has a close to answer (it may be saving). No tick runs under the
            // start card, hidden or not (decision 0940).
            let stops = self.stops_when_hidden();
            if (!stops || self.close_by.is_some()) && self.card.is_none() {
                if !self.hidden_turn(event_loop) {
                    return;
                }
                let dt = self
                    .sim
                    .world
                    .get_resource::<FixedStep>()
                    .map_or(DEFAULT_DT, |s| s.dt);
                event_loop.set_control_flow(ControlFlow::WaitUntil(
                    Instant::now() + Duration::from_secs_f32(dt),
                ));
            } else {
                // Stopped: the time spent here is not owed on return.
                self.last = None;
                self.pace.reset();
                // No event may ever come: a bounded run still wakes to end.
                let end = self
                    .opts
                    .max_seconds
                    .map(|s| self.started + Duration::from_secs_f64(s.max(0.0)));
                event_loop.set_control_flow(end.map_or(ControlFlow::Wait, ControlFlow::WaitUntil));
            }
            return;
        }
        if let Some(next) = self.next_frame {
            // Sleep towards the capped frame's start and spin the last stretch (decision 0421).
            match self.pacing.wait(Instant::now(), next) {
                crate::frame_pacing::Wait::Go => {}
                crate::frame_pacing::Wait::Sleep => {
                    event_loop.set_control_flow(ControlFlow::WaitUntil(self.pacing.wake(next)));
                    return;
                }
                crate::frame_pacing::Wait::Spin => crate::frame_pacing::spin_until(next),
            }
        }
        event_loop.set_control_flow(ControlFlow::Poll);
        if let Some(r) = &self.running {
            r.window.request_redraw();
        }
    }
}

/// A window's GPU side: surface, renderer and attachments. Used by windowed tools (the scene
/// editor) so each only handles its own events; the game window keeps its own play-feel setup.
pub struct Presenter {
    pub window: Arc<Window>,
    surface: wgpu::Surface<'static>,
    config: wgpu::SurfaceConfiguration,
    pub gpu: Gpu,
    pub renderer: Renderer,
    sample_count: u32,
    msaa: Option<wgpu::TextureView>,
    depth: wgpu::TextureView,
    lost: bool,
    problems: crate::Problems,
}

impl Presenter {
    /// Sets up the GPU for `window`: an sRGB surface with vsync, a renderer that streams
    /// models first seen mid-game (decision 0068), and the attachments.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn new(window: Arc<Window>, sample_count: u32, base_dir: PathBuf) -> Result<Self, Errors> {
        let surface_err = |msg: String| Errors::from(Diagnostic::error(renderer::codes::SURFACE, msg));
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle_from_env());
        let surface = instance
            .create_surface(Arc::clone(&window))
            .map_err(|e| surface_err(format!("cannot create surface: {e}")))?;
        let gpu = Gpu::new(instance, Some(&surface))?;
        let size = window.inner_size();
        let mut config = surface
            .get_default_config(&gpu.adapter, size.width.max(1), size.height.max(1))
            .ok_or_else(|| surface_err("the GPU cannot present to this window".into()))?;
        // Prefer an sRGB format so shader output (linear) is encoded correctly.
        let caps = surface.get_capabilities(&gpu.adapter);
        if let Some(f) = caps.formats.iter().find(|f| f.is_srgb()) {
            config.format = *f;
        }
        config.present_mode = wgpu::PresentMode::AutoVsync;
        surface.configure(&gpu.device, &config);
        let mut renderer = Renderer::new(&gpu.device, &gpu.queue, config.format, sample_count, base_dir);
        renderer.set_streaming(true);
        let (msaa, depth) = attachments(&gpu.device, &config, sample_count);
        Ok(Self {
            window,
            surface,
            config,
            gpu,
            renderer,
            sample_count,
            msaa,
            depth,
            lost: false,
            problems: crate::Problems::default(),
        })
    }

    /// The surface was lost (the window was destroyed from outside): close the event loop.
    pub fn lost(&self) -> bool {
        self.lost
    }

    /// Surface size in pixels.
    pub fn size(&self) -> (u32, u32) {
        (self.config.width, self.config.height)
    }

    /// Follows a window resize (zero sizes, as when minimized, are ignored).
    pub fn resize(&mut self, width: u32, height: u32) {
        if width > 0 && height > 0 {
            self.config.width = width;
            self.config.height = height;
            self.surface.configure(&self.gpu.device, &self.config);
            (self.msaa, self.depth) = attachments(&self.gpu.device, &self.config, self.sample_count);
        }
    }

    /// Prepares, renders and presents one frame from `view`. A frame the surface cannot take
    /// right now (outdated, timeout, occluded) is skipped and returns `Ok(None)`.
    pub fn draw(&mut self, frame: &FrameData, view: &View) -> Result<Option<RenderStats>, Errors> {
        let found = self.renderer.prepare(frame);
        crate::problems::print(&self.problems.sift(found)?);
        let texture = match self.surface.get_current_texture() {
            wgpu::CurrentSurfaceTexture::Success(t) | wgpu::CurrentSurfaceTexture::Suboptimal(t) => t,
            wgpu::CurrentSurfaceTexture::Outdated => {
                self.surface.configure(&self.gpu.device, &self.config);
                return Ok(None);
            }
            // The window is gone (closed from outside): configuring again would fail.
            wgpu::CurrentSurfaceTexture::Lost => {
                self.lost = true;
                return Ok(None);
            }
            _ => return Ok(None), // timeout or occluded: skip this frame
        };
        let target_view = texture.texture.create_view(&Default::default());
        let target = Target {
            color: self.msaa.as_ref().unwrap_or(&target_view),
            resolve: self.msaa.as_ref().map(|_| &target_view),
            depth: &self.depth,
            width: self.config.width,
            height: self.config.height,
        };
        let mut encoder = self.gpu.device.create_command_encoder(&Default::default());
        let stats = self.renderer.render(frame, view, &target, &mut encoder);
        self.gpu.queue.submit([encoder.finish()]);
        self.window.pre_present_notify();
        self.gpu.queue.present(texture);
        Ok(Some(stats))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use bevy_ecs::world::World;
    use engine_core::spatial::Vec2;
    use engine_core::ui::Anchor;
    use winit::keyboard::KeyCode;

    /// Decision 0992: only Android's Back turns into Escape.
    #[test]
    fn back_reads_as_escape() {
        let mut key = (
            Key::Named(NamedKey::BrowserBack),
            PhysicalKey::Code(KeyCode::BrowserBack),
        );
        back_is_escape(&mut key.0, &mut key.1);
        assert_eq!(key.0, Key::Named(NamedKey::Escape));
        assert_eq!(key_name(key.1).as_deref(), Some("key:Escape"));
        let mut other = (Key::Named(NamedKey::Enter), PhysicalKey::Code(KeyCode::Enter));
        back_is_escape(&mut other.0, &mut other.1);
        assert_eq!(key_name(other.1).as_deref(), Some("key:Enter"));
    }

    #[test]
    fn the_scene_decides_the_cursor_lock_but_never_without_focus() {
        let lock = WindowControl {
            lock_cursor: true,
            close: false,
        };
        let free = WindowControl::default();
        // No resource: the window option decides.
        assert!(cursor_locked(None, true, true));
        assert!(!cursor_locked(None, false, true));
        // The resource wins over the option, both ways (a pause menu frees the mouse).
        assert!(cursor_locked(Some(&lock), false, true));
        assert!(!cursor_locked(Some(&free), true, true));
        // Another window has focus: never locked.
        assert!(!cursor_locked(Some(&lock), true, false));
        assert!(!cursor_locked(None, true, false));
    }

    #[test]
    fn device_names_match_the_action_map_format() {
        assert_eq!(
            key_name(PhysicalKey::Code(KeyCode::KeyW)).as_deref(),
            Some("key:KeyW")
        );
        assert_eq!(
            key_name(PhysicalKey::Code(KeyCode::Space)).as_deref(),
            Some("key:Space")
        );
        assert_eq!(
            key_name(PhysicalKey::Code(KeyCode::ArrowLeft)).as_deref(),
            Some("key:ArrowLeft")
        );
        assert_eq!(mouse_name(MouseButton::Left), Some("mouse:Left"));
        assert_eq!(mouse_axes((50.0, -250.0)), (0.5, -1.0));
        assert_eq!(mouse_name(MouseButton::Back), None);
    }

    #[test]
    fn present_modes_fall_back_in_order() {
        use wgpu::PresentMode as M;
        let all = [M::Fifo, M::Mailbox, M::Immediate];
        assert_eq!(choose_present(&all, Present::Vsync), M::Fifo);
        assert_eq!(choose_present(&all, Present::Mailbox), M::Mailbox);
        assert_eq!(choose_present(&all, Present::Immediate), M::Immediate);
        assert_eq!(
            choose_present(&[M::Fifo, M::Mailbox], Present::Immediate),
            M::Mailbox
        );
        assert_eq!(
            choose_present(&[M::Fifo, M::Immediate], Present::Mailbox),
            M::Fifo
        );
        assert_eq!(choose_present(&[], Present::Immediate), M::Fifo);
        assert_eq!(Present::parse("mailbox"), Some(Present::Mailbox));
        assert_eq!(Present::parse("fast"), None);
    }

    #[test]
    fn frame_times_snap_to_the_refresh_only_when_close() {
        let p60 = 1.0 / 60.0;
        assert_eq!(snap_to_refresh(p60 * 1.03, Some(60.0)), p60);
        assert_eq!(snap_to_refresh(p60 * 0.97, Some(60.0)), p60);
        assert_eq!(snap_to_refresh(p60 * 1.2, Some(60.0)), p60 * 1.2);
        assert_eq!(
            snap_to_refresh(p60 * 2.0, Some(60.0)),
            p60 * 2.0,
            "a missed refresh stays missed"
        );
        assert_eq!(snap_to_refresh(0.0071, None), 0.0071);
    }

    fn button(world: &mut World, id: u64, offset: (f32, f32), layer: i32, action: &str) {
        world.spawn((
            SceneId(id),
            UiNode {
                anchor: Anchor::TopLeft,
                offset: Vec2 {
                    x: offset.0,
                    y: offset.1,
                },
                size: Vec2 { x: 100.0, y: 40.0 },
                layer,
            },
            UiButton {
                action: action.into(),
            },
        ));
    }

    #[test]
    fn clicks_hit_the_top_most_button() {
        let mut world = World::new();
        button(&mut world, 1, (10.0, 10.0), 0, "start");
        button(&mut world, 2, (60.0, 30.0), 1, "options");
        button(&mut world, 3, (300.0, 300.0), 0, "quit");
        let at = |w: &mut World, x, y| button_at(w, x, y, 800.0, 600.0);
        assert_eq!(at(&mut world, 20.0, 20.0).as_deref(), Some("start"));
        assert_eq!(at(&mut world, 80.0, 40.0).as_deref(), Some("options"));
        assert_eq!(at(&mut world, 350.0, 320.0).as_deref(), Some("quit"));
        assert_eq!(at(&mut world, 5.0, 5.0), None);
        assert_eq!(at(&mut world, 110.0, 10.0), None, "right edge is exclusive");
    }

    #[test]
    fn buttons_under_the_cutoff_layer_take_no_clicks() {
        let mut world = World::new();
        button(&mut world, 1, (10.0, 10.0), 0, "start");
        button(&mut world, 2, (10.0, 10.0), 5, "overlay");
        let at = |w: &mut World| button_at(w, 20.0, 20.0, 800.0, 600.0);
        assert_eq!(at(&mut world).as_deref(), Some("overlay"));
        world.insert_resource(engine_core::ui::ScreenUiCutoff {
            on: true,
            min_layer: 10,
        });
        assert_eq!(at(&mut world), None);
        world.insert_resource(engine_core::ui::ScreenUiCutoff {
            on: false,
            min_layer: 10,
        });
        assert_eq!(
            at(&mut world).as_deref(),
            Some("overlay"),
            "off: everything takes clicks"
        );
    }

    #[test]
    fn a_clipped_button_takes_clicks_only_inside_its_clip() {
        let mut world = World::new();
        button(&mut world, 1, (10.0, 10.0), 0, "card");
        let mut q = world.query::<(bevy_ecs::entity::Entity, &UiButton)>();
        let card = q.iter(&world).map(|(e, _)| e).next().unwrap();
        world.entity_mut(card).insert(engine_core::ui::UiClip {
            anchor: Anchor::TopLeft,
            offset: Vec2 { x: 60.0, y: 0.0 },
            size: Vec2 { x: 200.0, y: 200.0 },
        });
        assert_eq!(button_at(&mut world, 20.0, 20.0, 800.0, 600.0), None);
        assert_eq!(
            button_at(&mut world, 80.0, 20.0, 800.0, 600.0).as_deref(),
            Some("card")
        );
    }

    #[test]
    fn clicks_follow_the_ui_scale() {
        let mut world = World::new();
        // 100 x 40 at (10, 10) in an 800 x 600 layout.
        button(&mut world, 1, (10.0, 10.0), 0, "start");
        world.insert_resource(engine_core::ui::ScreenUiScale {
            reference: Vec2 { x: 800.0, y: 600.0 },
            mode: engine_core::ui::UiScaleMode::Expand,
            match_height: 0.0,
        });
        // On a window twice as big the button covers (20, 20) to (220, 100).
        assert_eq!(
            button_at(&mut world, 200.0, 90.0, 1600.0, 1200.0).as_deref(),
            Some("start")
        );
        assert_eq!(button_at(&mut world, 200.0, 110.0, 1600.0, 1200.0), None);
        assert_eq!(button_at(&mut world, 15.0, 15.0, 1600.0, 1200.0), None);
        assert_eq!(button_at(&mut world, 230.0, 30.0, 1600.0, 1200.0), None);
    }

    #[test]
    fn clicks_follow_the_player_scale_and_turned_buttons() {
        let mut world = World::new();
        // 100 x 40 at (10, 10), turned a quarter about its centre (60, 30): it stands 40 x 100.
        button(&mut world, 1, (10.0, 10.0), 0, "dial");
        let mut q = world.query::<(bevy_ecs::entity::Entity, &UiButton)>();
        let dial = q.iter(&world).map(|(e, _)| e).next().unwrap();
        world.entity_mut(dial).insert(engine_core::ui::UiRotate {
            degrees: 90.0,
            pivot: Vec2 { x: 0.5, y: 0.5 },
        });
        assert_eq!(
            button_at(&mut world, 100.0, 30.0, 800.0, 600.0),
            None,
            "the old right end"
        );
        assert_eq!(
            button_at(&mut world, 60.0, 70.0, 800.0, 600.0).as_deref(),
            Some("dial")
        );
        // A player's scale of 2 doubles it about the layout origin: centre (120, 60).
        world.insert_resource(engine_core::ui::UiPlayerScale { scale: 2.0 });
        assert_eq!(
            button_at(&mut world, 120.0, 140.0, 800.0, 600.0).as_deref(),
            Some("dial")
        );
        assert_eq!(button_at(&mut world, 200.0, 60.0, 800.0, 600.0), None);
    }

    #[test]
    fn wheel_notches_are_clamped() {
        assert_eq!(wheel_axis(1.0), 1.0);
        assert_eq!(wheel_axis(-12.0), -4.0);
    }
}
