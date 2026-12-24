//! A game playing on a page's canvas (PLT-2 stage two, decision 0589): the simulation paced
//! by the page's animation frames, drawn through WebGPU by the engine's own renderer, with
//! keys and mouse buttons queued as recorded input exactly as the desktop window queues them.
//!
//! Saves (decision 0755) go to the page's save folder in memory ([`page_saves`]): the page
//! fills it from the browser's storage before the game starts and copies what changed back
//! after each frame.
//!
//! Ownership: a [`Player`] owns the simulation, the GPU device, the canvas surface, the
//! renderer and the save host; the page holds the one `Player` (through the wasm-bindgen
//! wrapper) and calls [`Player::frame`] from `requestAnimationFrame`. Nothing is shared
//! between threads (a page has one); the save folder is a handle the host and the page share.

use std::path::Path;

use engine_core::Sim;
use engine_render::gpu::pick_camera;
use engine_render::renderer::Target;
use engine_render::screen_pointer::{PointerFeed, ScreenPress};
use engine_render::{Gpu, Pacer, Renderer};
use engine_save::{MemoryFolder, SaveHost, SaveStore};

/// What a page needs to run a game: the simulation and everything that draws it.
pub struct Player {
    sim: Sim,
    pace: Pacer,
    gpu: Gpu,
    surface: wgpu::Surface<'static>,
    config: wgpu::SurfaceConfiguration,
    renderer: Renderer,
    msaa: Option<wgpu::TextureView>,
    depth: wgpu::TextureView,
    /// The page's clock at the last frame, in milliseconds.
    last_ms: Option<f64>,
    frames: u64,
    /// What could not be drawn and was told already (decision 0773).
    problems: engine_render::Problems,
    /// Whether the page asked for the input recording.
    record: bool,
    /// Sound, once the page allows it: a browser starts audio only after a click or a key.
    sound: Option<engine_audio::Player>,
    /// The pointer actions last sent and the screen panel a left press holds (decisions 0512,
    /// 0525), as the desktop window keeps them.
    feed: PointerFeed,
    press: ScreenPress,
    /// The cursor in canvas pixels, and whether it is over the canvas with the page focused.
    cursor: (f32, f32),
    inside: bool,
    pointer_dirty: bool,
    /// Fingers on the canvas, turned into `touch.*` actions (decision 0591).
    gestures: engine_core::touch::Gestures,
    /// Saves, loads and the slot list, in the page's save folder.
    saves: SaveHost,
}

thread_local! {
    /// The page's save folder: one per page, shared by the game and the page's storage code.
    static PAGE_SAVES: MemoryFolder = MemoryFolder::new();
}

/// A handle to the page's save folder (the same folder every time).
pub fn page_saves() -> MemoryFolder {
    // A handle (an `Arc`), not the files: the store and the page share one table.
    PAGE_SAVES.with(MemoryFolder::clone)
}

/// One sample: the canvas is small and a software adapter is slow with more (decision 0589).
const SAMPLES: u32 = 1;

impl Player {
    /// Loads `scene` (relative to the mounted game) and opens WebGPU on `canvas`.
    pub async fn start(canvas: web_sys::HtmlCanvasElement, scene: &str, seed: u64) -> Result<Self, String> {
        let root = Path::new(crate::GAME_ROOT);
        let mut sim = crate::load(root, scene, seed)?;
        let saves = crate::saves(SaveStore::in_memory(page_saves()), &mut sim)?;
        let (width, height) = (canvas.width().max(1), canvas.height().max(1));
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor {
            backends: wgpu::Backends::BROWSER_WEBGPU,
            ..wgpu::InstanceDescriptor::new_without_display_handle()
        });
        let surface = instance
            .create_surface(wgpu::SurfaceTarget::Canvas(canvas))
            .map_err(|e| format!("cannot draw on the canvas: {e}"))?;
        let gpu = Gpu::request(instance, Some(&surface))
            .await
            .map_err(|e| e.to_string())?;
        let mut config = surface
            .get_default_config(&gpu.adapter, width, height)
            .ok_or("this browser's WebGPU cannot draw on the canvas")?;
        // Shaders write linear colour: an sRGB view of the canvas encodes it, as on desktop.
        let srgb = config.format.add_srgb_suffix();
        if srgb != config.format {
            config.view_formats = vec![srgb];
        }
        surface.configure(&gpu.device, &config);
        let scene_dir = root
            .join(scene)
            .parent()
            .map_or_else(|| root.to_path_buf(), Path::to_path_buf);
        let mut renderer = Renderer::new(&gpu.device, &gpu.queue, srgb, SAMPLES, scene_dir);
        renderer.set_streaming(true);
        let (msaa, depth) = engine_render::window::attachments(&gpu.device, &config, SAMPLES);
        Ok(Self {
            sim,
            pace: Pacer::new(),
            gpu,
            surface,
            config,
            renderer,
            msaa,
            depth,
            last_ms: None,
            frames: 0,
            problems: engine_render::Problems::default(),
            record: false,
            sound: None,
            feed: PointerFeed::default(),
            press: ScreenPress::default(),
            cursor: (0.0, 0.0),
            inside: false,
            pointer_dirty: true,
            gestures: engine_core::touch::Gestures::default(),
            saves,
        })
    }

    /// Starts sound. Call it from a click or key handler: browsers refuse audio before the
    /// person has done something on the page. Calling it again does nothing.
    pub fn enable_sound(&mut self) -> Result<(), String> {
        if self.sound.is_none() {
            let dir = self
                .sim
                .world
                .get_resource::<engine_core::module::SceneDir>()
                .map(|d| d.0.clone()) // the player keeps its own base folder: one short path
                .unwrap_or_default();
            self.sound = Some(engine_audio::Player::new(dir)?);
        }
        Ok(())
    }

    /// A key or button changed (`key:KeyW`, `mouse:Left`; 1 pressed, 0 released): queued for
    /// the next tick as a recorded input, so a recording of a page replays on desktop.
    pub fn device(&mut self, input: &str, value: f32) -> Result<(), String> {
        let event = engine_input::InputEvent {
            tick: self.sim.tick(),
            input: Some(input.to_string()),
            value,
            ..engine_input::InputEvent::default()
        };
        engine_input::feed(&mut self.sim.world, &[event]).map_err(|e| e.to_string())
    }

    /// The cursor moved to canvas pixel (`x`, `y`), or left the canvas (`inside` false). The
    /// pointer actions are sent once per frame, only when they changed; a drag on a held
    /// screen panel is sent now.
    pub fn pointer(&mut self, x: f32, y: f32, inside: bool) -> Result<(), String> {
        self.cursor = (x, y);
        self.inside = inside;
        self.pointer_dirty = true;
        let moved = self.press.moved(&self.sim.world, self.screen());
        self.queue_actions(0, &moved)
    }

    /// The left button went down (`down`) or up at the cursor: a screen widget panel there
    /// takes the press, otherwise the top-most `UiButton` gets its action for one tick, as in
    /// the desktop window. The `mouse:Left` device input is sent separately by [`Self::device`].
    pub fn left(&mut self, down: bool) -> Result<(), String> {
        if !down {
            let up = self.press.release();
            self.pointer_dirty = true;
            return self.queue_actions(0, &up);
        }
        let (x, y, w, h) = self.screen();
        let hit = engine_render::window::button_top(&mut self.sim.world, x, y, w, h);
        let top = hit.as_ref().map(|(_, layer, id)| (*layer, *id));
        if let Some(down) = self.press.press(&self.sim.world, (x, y, w, h), top) {
            return self.queue_actions(0, &down);
        }
        match hit {
            Some((action, ..)) => {
                let tick = self.sim.tick();
                self.queue(tick, &action, 1.0)?;
                self.queue(tick + 1, &action, 0.0)
            }
            None => Ok(()),
        }
    }

    /// Finger `id` landed (`phase` 0), moved (1), lifted (2) or was cancelled (3) at canvas
    /// pixel (`x`, `y`): queued as `touch.*` actions (decision 0591). The browser also turns a
    /// tap into mouse events, so a tap on a `UiButton` presses it through [`Self::left`].
    pub fn touch(&mut self, id: u64, phase: u8, x: f32, y: f32) -> Result<(), String> {
        use engine_core::touch::Phase;
        let phase = match phase {
            0 => Phase::Down,
            1 => Phase::Move,
            2 => Phase::Up,
            _ => Phase::Cancel,
        };
        let (w, h) = (self.config.width as f32, self.config.height as f32);
        let (now, next) = self.gestures.event(self.sim.tick(), id, phase, x, y, w, h);
        self.queue_actions(0, &now)?;
        self.queue_actions(1, &next)
    }

    /// The page is shown again after being hidden: the time away is not caught up.
    pub fn resume(&mut self) {
        self.last_ms = None;
    }

    /// The cursor and canvas size, as the pointer functions take them.
    fn screen(&self) -> (f32, f32, f32, f32) {
        (
            self.cursor.0,
            self.cursor.1,
            self.config.width as f32,
            self.config.height as f32,
        )
    }

    /// Queues a directly set action (not a device input) at `tick`: recorded by name.
    fn queue(&mut self, tick: u64, action: &str, value: f32) -> Result<(), String> {
        let event = engine_input::InputEvent {
            tick,
            action: Some(action.to_string()),
            value,
            ..engine_input::InputEvent::default()
        };
        engine_input::feed(&mut self.sim.world, &[event]).map_err(|e| e.to_string())
    }

    /// Queues screen pointer actions `later` ticks from now; those sent now are remembered so
    /// the per-frame pointer feed does not send them again.
    fn queue_actions(&mut self, later: u64, actions: &[(&'static str, f32)]) -> Result<(), String> {
        let tick = self.sim.tick() + later;
        for (name, value) in actions {
            self.queue(tick, name, *value)?;
        }
        if later == 0 {
            self.feed.note(actions);
        }
        Ok(())
    }

    /// Sends the pointer, the canvas aspect and the hover when they may have changed.
    fn feed_pointer(&mut self) -> Result<(), String> {
        if !self.pointer_dirty {
            return Ok(());
        }
        self.pointer_dirty = false;
        let (x, y, w, h) = self.screen();
        let button = if self.inside {
            engine_render::window::button_top(&mut self.sim.world, x, y, w, h)
                .map(|(_, layer, id)| (layer, id))
        } else {
            None
        };
        let actions = self
            .feed
            .frame(&self.sim.world, &self.press, (x, y, w, h), self.inside, button);
        let tick = self.sim.tick();
        for (name, value) in &actions {
            self.queue(tick, name, *value)?;
        }
        Ok(())
    }

    /// Runs the ticks the time since the last frame owes (capped as on desktop), then draws.
    /// Returns how many ticks ran.
    pub fn frame(&mut self, now_ms: f64) -> Result<u32, String> {
        let elapsed = self
            .last_ms
            .map_or(0.0, |last| ((now_ms - last) / 1000.0).max(0.0));
        if self.last_ms.is_some() {
            self.pace.add(elapsed, &self.sim.world);
        }
        self.last_ms = Some(now_ms);
        self.feed_pointer()?;
        let mut ran = 0;
        while self.pace.due(&self.sim.world) {
            self.step_once()?;
            ran += 1;
        }
        if let Some(sound) = self.sound.as_mut() {
            for problem in sound.frame(&mut self.sim.world, elapsed as f32) {
                web_sys::console::warn_1(&problem.into());
            }
        }
        self.draw()?;
        Ok(ran)
    }

    /// Runs exactly `ticks` ticks and draws once: for tests, which must not depend on the clock.
    pub fn step(&mut self, ticks: u64) -> Result<(), String> {
        for _ in 0..ticks {
            self.step_once()?;
        }
        self.draw()
    }

    /// Runs exactly `ticks` ticks (no drawing) and returns a `width` by `height` picture of
    /// the scene then, drawn offscreen as [`crate::picture`] draws it natively: the browser
    /// test compares the two.
    pub async fn capture(&mut self, ticks: u64, width: u32, height: u32) -> Result<Vec<u8>, String> {
        for _ in 0..ticks {
            self.step_once()?;
        }
        crate::picture(&self.gpu, &self.sim, width, height).await
    }

    /// One tick, then what it asked of the save host: saves written to the page's folder, a
    /// load, and the slot actions, queued for the next tick as recorded input.
    fn step_once(&mut self) -> Result<(), String> {
        engine_input::keep_recording(&mut self.sim.world, self.record);
        self.pace.step(&mut self.sim);
        let events = self.saves.after_step(&mut self.sim);
        if !events.is_empty() {
            engine_input::feed(&mut self.sim.world, &events).map_err(|e| e.to_string())?;
        }
        for problem in self.saves.problems.drain(..) {
            web_sys::console::warn_1(&problem.into());
        }
        Ok(())
    }

    /// The save slots as a menu shows them (JSON of `SaveSlots`).
    pub fn slots(&self) -> String {
        self.sim
            .world
            .get_resource::<engine_save::SaveSlots>()
            .and_then(|s| serde_json::to_string(s).ok())
            .unwrap_or_else(|| "{\"slots\":[]}".to_string())
    }

    /// Follows a canvas resize.
    pub fn resize(&mut self, width: u32, height: u32) {
        if width > 0 && height > 0 {
            self.config.width = width;
            self.config.height = height;
            self.surface.configure(&self.gpu.device, &self.config);
            (self.msaa, self.depth) =
                engine_render::window::attachments(&self.gpu.device, &self.config, SAMPLES);
            self.pointer_dirty = true;
        }
    }

    /// Records the inputs from now on, for [`Player::recording`]. Off at the start: a player's
    /// page would keep every pointer move of the session.
    pub fn record(&mut self) {
        self.record = true;
        engine_input::keep_recording(&mut self.sim.world, true);
    }

    /// The input recording since [`Player::record`] (`*.inputs.json` text): what the page's keys and buttons
    /// queued, which replays to the same state natively.
    pub fn recording(&self) -> String {
        engine_input::recording(&self.sim.world).to_text()
    }

    /// Sounds started since sound was enabled (0 without sound).
    pub fn sounds_started(&self) -> u64 {
        self.sound.as_ref().map_or(0, |s| s.voice_stats().started)
    }

    pub fn state_hash(&mut self) -> String {
        self.sim.state_hash()
    }

    pub fn tick(&self) -> u64 {
        self.sim.tick()
    }

    pub fn frames(&self) -> u64 {
        self.frames
    }

    fn draw(&mut self) -> Result<(), String> {
        let frame = self.pace.extract(&self.sim.world);
        let (cam, lost) = self
            .problems
            .camera(pick_camera(&frame, None))
            .map_err(|e| e.to_string())?;
        let found = self.renderer.prepare(&frame);
        let found = self.problems.sift(found).map_err(|e| e.to_string())?;
        for problem in lost.iter().chain(&found) {
            web_sys::console::warn_1(&problem.to_string().into());
        }
        let texture = match self.surface.get_current_texture() {
            wgpu::CurrentSurfaceTexture::Success(t) | wgpu::CurrentSurfaceTexture::Suboptimal(t) => t,
            wgpu::CurrentSurfaceTexture::Outdated => {
                self.surface.configure(&self.gpu.device, &self.config);
                return Ok(());
            }
            _ => return Ok(()), // lost, timeout or hidden: skip this frame
        };
        let view_format = self.config.format.add_srgb_suffix();
        let target_view = texture.texture.create_view(&wgpu::TextureViewDescriptor {
            format: Some(view_format),
            ..Default::default()
        });
        let target = Target {
            color: self.msaa.as_ref().unwrap_or(&target_view),
            resolve: self.msaa.as_ref().map(|_| &target_view),
            depth: &self.depth,
            width: self.config.width,
            height: self.config.height,
        };
        let aspect = self.config.width as f32 / self.config.height as f32;
        let mut encoder = self.gpu.device.create_command_encoder(&Default::default());
        self.renderer
            .render_views_ui(&frame, &[(cam.view(aspect), &target)], 1, &mut encoder);
        self.gpu.queue.submit([encoder.finish()]);
        self.gpu.queue.present(texture);
        self.frames += 1;
        Ok(())
    }
}
