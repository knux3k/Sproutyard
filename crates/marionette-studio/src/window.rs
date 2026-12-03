//! The studio window: winit events go to egui (and to the game while it plays under the
//! pointer); each frame polls the agent, steps the simulation, draws the UI and applies the
//! person's actions through the host.
//!
//! Ownership: `App` owns the [`Studio`], the egui context and, once the window exists, the
//! GPU side (`Gfx`). The host is borrowed (`&mut dyn StudioHost`) for the whole run.

use crate::paint::{Out, Painter, UiFrame, surface_error};
use crate::studio::{Studio, StudioHost};
use crate::theme;
use crate::ui::{self, Action};
use marionette_core::Errors;
use marionette_core::builtin::{DEFAULT_DT, FixedStep};
use marionette_render::gpu::Gpu;
use marionette_render::window::key_name;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Instant;
use winit::application::ApplicationHandler;
use winit::event::{ElementState, WindowEvent};
use winit::event_loop::{ActiveEventLoop, EventLoop};
use winit::window::{Window, WindowId};

pub struct StudioOptions {
    pub title: String,
    pub width: u32,
    pub height: u32,
    pub sample_count: u32,
    pub base_dir: PathBuf,
    /// Close after this many frames (scripted checks); `None` runs until closed.
    pub max_frames: Option<u64>,
}

/// Opens the studio and runs until the window closes. Returns the studio's last state.
pub fn run(studio: Studio, opts: StudioOptions, host: &mut dyn StudioHost) -> Result<Studio, Errors> {
    let event_loop = EventLoop::new().map_err(|e| surface_error(format!("cannot create event loop: {e}")))?;
    let ctx = egui::Context::default();
    ctx.set_fonts(theme::fonts());
    let mut app = App {
        studio,
        host,
        opts,
        ctx,
        gfx: None,
        error: None,
        applied_dark: None,
        game_keys: false,
        clock: Clock::default(),
        frames: 0,
    };
    event_loop
        .run_app(&mut app)
        .map_err(|e| surface_error(format!("event loop failed: {e}")))?;
    match app.error {
        Some(e) => Err(e),
        None => Ok(app.studio),
    }
}

struct Gfx {
    window: Arc<Window>,
    surface: wgpu::Surface<'static>,
    config: wgpu::SurfaceConfiguration,
    gpu: Gpu,
    painter: Painter,
    input: egui_winit::State,
}

struct App<'h> {
    studio: Studio,
    host: &'h mut dyn StudioHost,
    opts: StudioOptions,
    ctx: egui::Context,
    gfx: Option<Gfx>,
    error: Option<Errors>,
    applied_dark: Option<bool>,
    /// Last frame said keys go to the game (playing, pointer over it, no text field).
    game_keys: bool,
    clock: Clock,
    frames: u64,
}

/// Real time to fixed ticks, as in the game window and the editor.
#[derive(Default)]
pub struct Clock {
    last: Option<Instant>,
    accumulator: f64,
    fps_window: (f64, u32),
}

impl Clock {
    /// Steps the simulation to catch up with real time while playing; updates the fps.
    pub fn advance(&mut self, studio: &mut Studio, host: &mut dyn StudioHost) {
        let now = Instant::now();
        let dt_real = self.last.map_or(0.0, |l| (now - l).as_secs_f64());
        self.last = Some(now);
        self.fps_window.0 += dt_real;
        self.fps_window.1 += 1;
        if self.fps_window.0 >= 0.5 {
            studio.fps = (self.fps_window.1 as f64 / self.fps_window.0) as f32;
            self.fps_window = (0.0, 0);
        }
        let e = &mut studio.editor;
        // Playing shows the game through its own camera, as a player sees it.
        e.game_view = e.playing;
        if !e.playing {
            self.accumulator = 0.0;
            return;
        }
        let dt = e
            .sim
            .world
            .get_resource::<FixedStep>()
            .map_or(DEFAULT_DT, |s| s.dt) as f64;
        self.accumulator = (self.accumulator + dt_real).min(dt * 8.0);
        while self.accumulator >= dt {
            e.sim.step();
            self.accumulator -= dt;
        }
        host.after_ticks(&mut e.sim);
    }
}

/// Applies what the person did this frame.
pub fn apply(studio: &mut Studio, host: &mut dyn StudioHost, actions: Vec<Action>) {
    for a in actions {
        match a {
            Action::Send(text) => studio.send(host, &text),
            Action::Keep(id) => studio.keep(id),
            Action::Undo(id) => studio.undo(host, id),
            Action::Fix(detail) => studio.fix(host, &detail),
            Action::Stop => studio.stop(host),
            Action::Check => studio.last_check = Some(host.check()),
        }
    }
}

impl App<'_> {
    fn frame(&mut self, event_loop: &ActiveEventLoop) {
        self.studio.poll(&mut *self.host);
        self.clock.advance(&mut self.studio, &mut *self.host);
        let Some(g) = self.gfx.as_mut() else { return };
        if self.applied_dark != Some(self.studio.dark) {
            theme::apply(&self.ctx, self.studio.dark);
            self.applied_dark = Some(self.studio.dark);
        }
        let raw = g.input.take_egui_input(&g.window);
        let game = g.painter.game_texture();
        let agent = self.host.agent_name().to_string(); // the UI closure cannot borrow the host
        let studio = &mut self.studio;
        let mut drawn = ui::Frame0::default();
        let full = self
            .ctx
            .run_ui(raw, |ui| drawn = ui::draw(ui, studio, game, &agent));
        g.input.handle_platform_output(&g.window, full.platform_output);
        self.game_keys = drawn.game_keys;
        apply(&mut self.studio, &mut *self.host, drawn.actions);

        let ppp = full.pixels_per_point;
        let r = drawn.game_rect;
        let game_px = (
            (r.width() * ppp).round().max(0.0) as u32,
            (r.height() * ppp).round().max(0.0) as u32,
        );
        let texture = match g.surface.get_current_texture() {
            wgpu::CurrentSurfaceTexture::Success(t) | wgpu::CurrentSurfaceTexture::Suboptimal(t) => t,
            wgpu::CurrentSurfaceTexture::Outdated => {
                g.surface.configure(&g.gpu.device, &g.config);
                return;
            }
            wgpu::CurrentSurfaceTexture::Lost => {
                event_loop.exit();
                return;
            }
            _ => return,
        };
        let view = texture.texture.create_view(&Default::default());
        let clear = theme::tokens(self.studio.dark).bg;
        let painted = g.painter.paint(
            &g.gpu,
            &self.studio,
            game_px,
            &self.ctx,
            UiFrame {
                shapes: full.shapes,
                textures: full.textures_delta,
                pixels_per_point: ppp,
            },
            Out {
                view: &view,
                size: (g.config.width, g.config.height),
                clear,
            },
        );
        g.window.pre_present_notify();
        g.gpu.queue.present(texture);
        if let Err(e) = painted {
            // A scene that cannot draw (missing model) is shown as a problem, not a crash.
            self.studio.editor.message = e.to_string().lines().next().unwrap_or("").to_string();
        }
        self.frames += 1;
        if self.opts.max_frames.is_some_and(|m| self.frames >= m) {
            event_loop.exit();
        }
    }
}

/// Picks a plain (not sRGB) surface format when offered: egui writes gamma-encoded colors.
fn ui_format(caps: &wgpu::SurfaceCapabilities, fallback: wgpu::TextureFormat) -> wgpu::TextureFormat {
    caps.formats
        .iter()
        .copied()
        .find(|f| {
            matches!(
                f,
                wgpu::TextureFormat::Bgra8Unorm | wgpu::TextureFormat::Rgba8Unorm
            )
        })
        .unwrap_or(fallback)
}

impl ApplicationHandler for App<'_> {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.gfx.is_some() {
            return;
        }
        let attrs = Window::default_attributes()
            // winit takes the title by value; the options stay for later frames.
            .with_title(self.opts.title.clone())
            .with_min_inner_size(winit::dpi::LogicalSize::new(900, 600))
            .with_inner_size(winit::dpi::PhysicalSize::new(self.opts.width, self.opts.height));
        let made = (|| -> Result<Gfx, Errors> {
            let window = Arc::new(
                event_loop
                    .create_window(attrs)
                    .map_err(|e| surface_error(format!("cannot open window: {e}")))?,
            );
            let instance =
                wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle_from_env());
            let surface = instance
                .create_surface(Arc::clone(&window))
                .map_err(|e| surface_error(format!("cannot create surface: {e}")))?;
            let gpu = Gpu::new(instance, Some(&surface))?;
            let size = window.inner_size();
            let mut config = surface
                .get_default_config(&gpu.adapter, size.width.max(1), size.height.max(1))
                .ok_or_else(|| surface_error("the GPU cannot present to this window".into()))?;
            config.format = ui_format(&surface.get_capabilities(&gpu.adapter), config.format);
            config.present_mode = wgpu::PresentMode::AutoVsync;
            surface.configure(&gpu.device, &config);
            let painter = Painter::new(
                &gpu,
                config.format,
                self.opts.sample_count,
                // The renderer keeps its own path to resolve assets.
                self.opts.base_dir.clone(),
            );
            let input = egui_winit::State::new(
                self.ctx.clone(), // egui contexts are reference counted; this is a count bump
                egui::ViewportId::ROOT,
                &window,
                Some(window.scale_factor() as f32),
                None,
                Some(gpu.device.limits().max_texture_dimension_2d as usize),
            );
            Ok(Gfx {
                window,
                surface,
                config,
                gpu,
                painter,
                input,
            })
        })();
        match made {
            Ok(g) => self.gfx = Some(g),
            Err(e) => {
                self.error = Some(e);
                event_loop.exit();
            }
        }
    }

    fn window_event(&mut self, event_loop: &ActiveEventLoop, _id: WindowId, event: WindowEvent) {
        let Some(g) = self.gfx.as_mut() else { return };
        match &event {
            WindowEvent::CloseRequested | WindowEvent::Destroyed => {
                event_loop.exit();
                return;
            }
            WindowEvent::Resized(size) if size.width > 0 && size.height > 0 => {
                g.config.width = size.width;
                g.config.height = size.height;
                g.surface.configure(&g.gpu.device, &g.config);
            }
            WindowEvent::RedrawRequested => {
                self.frame(event_loop);
                return;
            }
            WindowEvent::KeyboardInput { event: k, .. } if self.game_keys => {
                // While the game plays under the pointer, keys drive it (not the chat).
                if !k.repeat
                    && let Some(name) = key_name(k.physical_key)
                {
                    let v = if k.state == ElementState::Pressed {
                        1.0
                    } else {
                        0.0
                    };
                    self.host.device(&mut self.studio.editor.sim, &name, v);
                }
                return;
            }
            _ => {}
        }
        let _ = g.input.on_window_event(&g.window, &event);
    }

    fn about_to_wait(&mut self, _event_loop: &ActiveEventLoop) {
        if let Some(g) = &self.gfx {
            g.window.request_redraw();
        }
    }
}
