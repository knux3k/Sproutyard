//! `sproutyard view <file>`: one model in the studio of `asset_view`, in a window (package
//! AST-16, decision 0564). Drag with the left mouse button to turn, the wheel to zoom; modes,
//! shots, detail levels and verdicts are on keys (`engine_agent::asset_view::Viewer::key`).
//! The model reloads when its file changes; an agent sets and reads what the window shows
//! with `asset_view_control`.
//!
//! Ownership: the window loop borrows the CLI's `Agent` for the run and owns the `Viewer`
//! (studio world and state) and the `Presenter` (window, GPU device, renderer). All drawing
//! state lives in the presenter; the viewer only holds the scene.

use engine_agent::Agent;
use engine_agent::asset_view::Viewer;
use engine_core::{Diagnostic, Errors};
use engine_render::extract;
use engine_render::window::Presenter;
use serde_json::{Value, json};
use std::sync::Arc;
use winit::application::ApplicationHandler;
use winit::event::{DeviceEvent, DeviceId, ElementState, MouseButton, MouseScrollDelta, WindowEvent};
use winit::event_loop::{ActiveEventLoop, EventLoop};
use winit::keyboard::PhysicalKey;
use winit::window::{Window, WindowId};

/// Options of `sproutyard view`.
pub struct ViewRun<'a> {
    pub file: &'a str,
    pub width: u32,
    pub height: u32,
    pub msaa: u32,
    /// Close after this many frames (scripted checks on real screens).
    pub frames: Option<u64>,
}

struct App<'a> {
    agent: &'a Agent,
    viewer: Viewer,
    opts: ViewRun<'a>,
    presenter: Option<Presenter>,
    error: Option<Errors>,
    dragging: bool,
    mouse: (f32, f32),
    frames: u64,
    verdicts: Vec<Value>,
}

fn surface_error(m: String) -> Errors {
    Errors::from(Diagnostic::error(engine_render::renderer::codes::SURFACE, m))
}

impl App<'_> {
    fn frame(&mut self, event_loop: &ActiveEventLoop) {
        self.viewer.poll(self.agent);
        let (dx, dy) = std::mem::take(&mut self.mouse);
        if self.dragging && (dx != 0.0 || dy != 0.0) {
            self.viewer.drag(dx, dy);
        }
        let debug = self.viewer.debug_view();
        let Some(p) = self.presenter.as_mut() else { return };
        let mut frame = extract(&self.viewer.sim().world);
        if debug.is_some() {
            engine_render::DebugView::strip(&mut frame);
        }
        if let Err(e) = p.renderer.set_debug_view(debug) {
            // A device without line drawing cannot show the wireframe: say so and stay lit.
            self.error = Some(surface_error(format!("this view is not available here: {e}")));
            let _ = p.renderer.set_debug_view(None);
        }
        let (w, h) = p.size();
        let Some(cam) = frame.cameras.first() else { return };
        let view = cam.view(w as f32 / h.max(1) as f32);
        match p.draw(&frame, &view) {
            Err(e) => {
                self.error = Some(e);
                event_loop.exit();
            }
            Ok(_) if p.lost() => event_loop.exit(),
            Ok(_) => {}
        }
        self.frames += 1;
        if self.opts.frames.is_some_and(|m| self.frames >= m) {
            event_loop.exit();
        }
    }
}

impl ApplicationHandler for App<'_> {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.presenter.is_some() {
            return;
        }
        let title = format!("{} - sproutyard view", self.opts.file);
        let attrs = Window::default_attributes()
            .with_title(title)
            .with_inner_size(winit::dpi::PhysicalSize::new(self.opts.width, self.opts.height));
        let made = event_loop
            .create_window(attrs)
            .map_err(|e| surface_error(format!("cannot open window: {e}")))
            .and_then(|w| Presenter::new(Arc::new(w), self.opts.msaa, self.agent.root().to_path_buf()));
        match made {
            Ok(p) => self.presenter = Some(p),
            Err(e) => {
                self.error = Some(e);
                event_loop.exit();
            }
        }
    }

    fn window_event(&mut self, event_loop: &ActiveEventLoop, _id: WindowId, event: WindowEvent) {
        match event {
            WindowEvent::CloseRequested | WindowEvent::Destroyed => event_loop.exit(),
            WindowEvent::Resized(size) => {
                if let Some(p) = self.presenter.as_mut() {
                    p.resize(size.width, size.height);
                }
            }
            WindowEvent::Focused(false) => self.dragging = false,
            WindowEvent::KeyboardInput { event, .. } => {
                let PhysicalKey::Code(code) = event.physical_key else {
                    return;
                };
                if event.state != ElementState::Pressed {
                    return;
                }
                if code == winit::keyboard::KeyCode::Escape {
                    return event_loop.exit();
                }
                // Verdict keys act once per press, never on key repeat.
                let name = format!("{code:?}");
                let verdict_key = matches!(name.as_str(), "KeyY" | "KeyN" | "KeyU");
                if event.repeat && verdict_key {
                    return;
                }
                match self.viewer.key(self.agent, &name) {
                    Ok(Some(row)) => {
                        // A person pressed it: keep a line for the run's report.
                        self.verdicts
                            .push(json!({"verdict": row.verdict, "version": self.viewer.state().version}));
                    }
                    Ok(None) => {}
                    Err(e) => self.error = Some(e),
                }
            }
            WindowEvent::MouseWheel { delta, .. } => {
                let steps = match delta {
                    MouseScrollDelta::LineDelta(_, y) => y,
                    MouseScrollDelta::PixelDelta(p) => p.y as f32 / 40.0,
                };
                self.viewer.scroll(steps);
            }
            WindowEvent::MouseInput { state, button, .. } => {
                if button == MouseButton::Left {
                    self.dragging = state == ElementState::Pressed;
                }
            }
            WindowEvent::RedrawRequested => self.frame(event_loop),
            _ => {}
        }
    }

    fn device_event(&mut self, _event_loop: &ActiveEventLoop, _device: DeviceId, event: DeviceEvent) {
        if let DeviceEvent::MouseMotion { delta } = event
            && self.dragging
        {
            self.mouse.0 += delta.0 as f32;
            self.mouse.1 += delta.1 as f32;
        }
    }

    fn about_to_wait(&mut self, _event_loop: &ActiveEventLoop) {
        if let Some(p) = &self.presenter {
            p.window.request_redraw();
        }
    }
}

/// Opens the window and runs until it is closed. Reports what it last showed and the verdicts
/// given.
pub fn view(agent: &Agent, opts: ViewRun<'_>) -> Result<Value, Errors> {
    let viewer = Viewer::open(agent, opts.file)?;
    let event_loop = EventLoop::new().map_err(|e| surface_error(format!("cannot create event loop: {e}")))?;
    let mut app = App {
        agent,
        viewer,
        opts,
        presenter: None,
        error: None,
        dragging: false,
        mouse: (0.0, 0.0),
        frames: 0,
        verdicts: Vec::new(),
    };
    event_loop
        .run_app(&mut app)
        .map_err(|e| surface_error(format!("event loop failed: {e}")))?;
    let state = app.viewer.state().clone();
    match app.error {
        Some(e) if app.frames == 0 => Err(e),
        problem => Ok(json!({
            "command": "view",
            "model": state.model,
            "version": state.version,
            "mode": state.mode,
            "frames": app.frames,
            "verdicts": app.verdicts,
            "problem": problem.map(|e| e.to_string()),
        })),
    }
}
