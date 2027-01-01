//! CLI commands that use the renderer directly: bench and the windowed run.
//! (Screenshots go through the shared `observe_screenshot` operation.)

use engine_agent::{Engine, engine};
use engine_core::{Diagnostic, Errors, Sim};
use engine_render::window::{Present, WindowHooks, WindowOptions, run_windowed};
use engine_render::{Gpu, Offscreen, extract, extract_for};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::time::Instant;

pub(crate) fn parse_size(size: &str) -> Result<(u32, u32), Errors> {
    let parsed = size
        .split_once(['x', 'X'])
        .and_then(|(w, h)| Some((w.trim().parse::<u32>().ok()?, h.trim().parse::<u32>().ok()?)))
        .filter(|&(w, h)| (1..=8192).contains(&w) && (1..=8192).contains(&h));
    parsed.ok_or_else(|| {
        Diagnostic::error("cli.bad_size", format!("invalid size `{size}`"))
            .fix("use WIDTHxHEIGHT with each side 1..8192, e.g. 1280x720")
            .into()
    })
}

fn check_msaa(msaa: u32) -> Result<(), Errors> {
    if matches!(msaa, 1 | 4) {
        Ok(())
    } else {
        Err(
            Diagnostic::error("cli.bad_msaa", format!("unsupported MSAA sample count {msaa}"))
                .fix("use --msaa 1 or --msaa 4 (the counts every WebGPU device supports)")
                .into(),
        )
    }
}

/// Directory that relative asset paths in the scene are resolved against.
fn scene_dir(path: &str) -> PathBuf {
    Path::new(path)
        .parent()
        .map(Path::to_path_buf)
        .unwrap_or_default()
}

/// Loads a scene with the running engine's modules, as `scene_run` does.
fn load(engine: &Engine, path: &str, seed: u64) -> Result<Sim, Errors> {
    engine.load_file(Path::new(path), path, seed)
}

/// Typical interpupillary distance in meters, for the stereo benchmark.
const IPD_M: f32 = 0.064;

/// Options of `sproutyard bench`.
pub struct BenchOptions<'a> {
    pub engine: &'a Engine,
    pub path: &'a str,
    pub frames: u32,
    pub seed: u64,
    pub camera: Option<u64>,
    pub size: &'a str,
    pub msaa: u32,
    pub eyes: u32,
    pub headset: bool,
    pub warmup: u32,
    pub no_cull: bool,
    /// Frames in flight (decision 0103).
    pub in_flight: usize,
    /// GPU time per pass.
    pub gpu_passes: bool,
    /// Trace file of the measured frames (decision 0634).
    pub trace: Option<&'a str>,
}

/// Head turn for headset emulation: yaw in radians at frame `i` (90 Hz, 2 s period).
/// Measurement only; the simulation never sees it.
fn head_yaw(i: u32) -> f32 {
    let t = i as f32 / 90.0;
    25f32.to_radians() * (t * std::f32::consts::PI).sin()
}

pub fn bench(o: BenchOptions) -> Result<Value, Errors> {
    let BenchOptions {
        engine: o_engine,
        path,
        frames,
        seed,
        camera,
        size,
        msaa,
        eyes,
        headset,
        warmup,
        no_cull,
        in_flight,
        gpu_passes,
        trace,
    } = o;
    let (width, height) = parse_size(size)?;
    check_msaa(msaa)?;
    if frames == 0 {
        return Err(Diagnostic::error("cli.bad_frames", "--frames must be at least 1").into());
    }
    if !(1..=engine_render::MAX_VIEWS as u32).contains(&eyes) {
        return Err(Diagnostic::error(
            "cli.bad_eyes",
            format!("--eyes must be 1..{}", engine_render::MAX_VIEWS),
        )
        .fix("use --eyes 2 for a stereo headset")
        .into());
    }
    let mut sim = load(o_engine, path, seed)?;
    let gpu = Gpu::headless()?;
    let mut offscreen = Offscreen::new(&gpu, width, height, msaa, scene_dir(path));
    offscreen.set_culling(!no_cull);
    let gpu_passes = gpu_passes && offscreen.renderer.set_pass_timing(true);
    // Both eyes in one pass where the device allows it (decision 0285).
    let single_pass = offscreen.default_single_pass_stereo(&gpu, eyes);
    // Warm-up: load assets, compile pipelines, settle clocks. Not measured.
    for _ in 0..warmup {
        sim.step();
        offscreen
            .render_eyes(&gpu, &extract_for(&sim.world, camera), camera, eyes, IPD_M)
            .map_err(|e| e.with_file(path))?;
    }
    if trace.is_some() {
        sim.profile_start(trace_settings());
    }
    let n = frames as usize;
    let (mut times, mut sims, mut extracts, mut records, mut waits) = (
        Vec::with_capacity(n),
        Vec::with_capacity(n),
        Vec::with_capacity(n),
        Vec::with_capacity(n),
        Vec::with_capacity(n),
    );
    offscreen.set_frames_in_flight(&gpu, in_flight)?;
    // GPU milliseconds per pass label, one entry per frame (labels repeat, e.g. per cascade).
    let mut passes: std::collections::BTreeMap<&'static str, Vec<f64>> = std::collections::BTreeMap::new();
    let mut stats = engine_render::RenderStats::default();
    let ms = |d: std::time::Duration| d.as_secs_f64() * 1000.0;
    for i in 0..frames {
        let start = Instant::now();
        sim.step();
        let stepped = Instant::now();
        let mut frame = extract_for(&sim.world, camera);
        if headset {
            let turn = glam::Mat4::from_rotation_y(head_yaw(i));
            for c in &mut frame.cameras {
                c.world *= turn;
            }
        }
        let extracted = Instant::now();
        stats = offscreen.render_eyes(&gpu, &frame, camera, eyes, IPD_M)?;
        times.push(ms(start.elapsed()));
        sims.push(ms(stepped - start));
        extracts.push(ms(extracted - stepped));
        records.push(offscreen.last_timing.record_ms);
        waits.push(offscreen.last_timing.gpu_wait_ms);
        for (label, ms) in &offscreen.last_passes {
            passes.entry(label).or_default().push(*ms);
        }
        let (frame_ms, tick) = (ms(start.elapsed()), sim.tick());
        if let Some(p) = sim.profile_mut() {
            p.frame(frame_ms, stats.draw_calls, 1, tick);
        }
    }
    if let Some(out) = trace {
        write_trace(&sim, out)?;
    }
    // Every frame still in flight finishes before the numbers are final.
    offscreen.set_frames_in_flight(&gpu, 1)?;
    let round = |x: f64| (x * 1000.0).round() / 1000.0;
    let pct = |v: &[f64], p: f64| {
        let mut sorted = v.to_vec();
        sorted.sort_by(f64::total_cmp);
        round(sorted[((sorted.len() as f64 - 1.0) * p).round() as usize])
    };
    let avg = times.iter().sum::<f64>() / times.len() as f64;
    let gpu_pass_p50: serde_json::Map<String, Value> = passes
        .iter()
        .map(|(label, v)| ((*label).to_string(), json!(pct(v, 0.5))))
        .collect();
    let max = times.iter().copied().fold(0.0, f64::max);
    const BUDGET_MS: f64 = 1000.0 / 90.0;
    Ok(json!({
        "ok": true,
        "command": "bench",
        "file": path,
        "gpu": gpu.describe(),
        "width": width,
        "height": height,
        "msaa": msaa,
        "eyes": eyes,
        "headset": headset,
        "single_pass_stereo": single_pass,
        "culling": !no_cull,
        "in_flight": in_flight.clamp(1, 3),
        "gpu_passes_p50_ms": if gpu_passes { Value::Object(gpu_pass_p50) } else { Value::Null },
        "frames": frames,
        "avg_ms": round(avg),
        "p50_ms": pct(&times, 0.5),
        "p99_ms": pct(&times, 0.99),
        "max_ms": round(max),
        "phases_p50_ms": {
            "sim": pct(&sims, 0.5),
            "extract": pct(&extracts, 0.5),
            "record": pct(&records, 0.5),
            "gpu_wait": pct(&waits, 0.5),
        },
        "render": stats,
        "trace": trace,
        "budget_ms": round(BUDGET_MS),
        "within_budget": max <= BUDGET_MS,
        "method": if in_flight <= 1 {
            "offscreen; per frame: 1 sim tick + extract + render all eyes + wait for GPU idle (serialized, so conservative)"
        } else {
            "offscreen; per frame: 1 sim tick + extract + render all eyes + wait for the frame in_flight-1 back (CPU and GPU overlap)"
        },
    }))
}

/// Live input and sound for the window. Input problems are kept and reported at the end.
pub(crate) struct Live {
    record: bool,
    /// `--watch`: reloads changed asset files (decision 0540).
    watch: Option<engine_agent::assets_reload::LiveWatch>,
    player: Option<engine::SoundPlayer>,
    /// The player's bindings and rebind captures (decision 0510).
    bindings: engine_input::host::HostBindings,
    /// The player's settings (decision 0611): quality, UI scale, labels, volumes, requests.
    settings: engine_settings::HostSettings,
    /// The settings generation whose volumes the sound player has.
    volumes_at: Option<u64>,
    problems: Vec<String>,
    /// When the player last followed the world (real time, for Doppler velocities).
    last_audio: Option<std::time::Instant>,
    #[cfg(feature = "gamepad")]
    pads: Option<engine_gamepad::Gamepads>,
    /// Local players on pads (decision 0515); 0 keeps one shared player.
    #[cfg(feature = "gamepad")]
    pad_players: u8,
    /// Event-log position up to which rumble events were handed to the pads.
    #[cfg(feature = "gamepad")]
    rumble_at: u64,
    #[cfg(feature = "save")]
    saves: Option<Saves>,
    /// Packaged games: what a crash folder needs (decision 0612).
    pub(crate) crash: Option<crate::packaged::Crash>,
    /// The newest `ReportRequest.serial` answered with a report folder (decision 0578).
    report_seen: u64,
    /// Answers to the game's asks of a model (decision 0665), when it opted in.
    asks: Option<engine_agent::ask_host::Asks>,
    /// Keys and buttons pressed while a load's world is built (decision 0919), fed once it is
    /// in place, as they would reach a world loaded in place. At most [`HELD_INPUT`].
    #[cfg(feature = "save")]
    held_input: Vec<(String, f32)>,
    /// The game's session with other machines, when it has a session function (0817).
    #[cfg(feature = "netplay")]
    seat: Option<crate::seat::Seat>,
}

/// Most device changes kept while a load's world is built; later ones are dropped.
#[cfg(feature = "save")]
const HELD_INPUT: usize = 256;

/// Saving in the window (decisions 0076 and 0370): autosave, `save_request` and
/// `load_request` events, the slot list, F5 and F9.
#[cfg(feature = "save")]
struct Saves {
    host: engine_save::SaveHost,
    /// An F9 load is being built (decision 0919): its answer says whether it failed.
    quick_pending: bool,
}

#[cfg(feature = "save")]
impl Saves {
    const QUICK: &str = "quick";

    fn new(engine: &Engine, sim: &Sim, dir: &str, live: bool) -> Result<Self, Errors> {
        let registry = std::sync::Arc::new(engine_core::module::registry_with(&engine.modules()));
        // Writes stay on the writer thread: the slot actions arrive when a write finishes,
        // and the recording keeps the tick they arrived at.
        let mut host = engine_save::SaveHost::open(dir, sim, registry, false)?;
        if live {
            host.allow_deletes();
        }
        // The window and the headset keep drawing while a load's world is built (decision
        // 0918); they run no tick meanwhile.
        host.hold_loads(true);
        Ok(Self {
            host,
            quick_pending: false,
        })
    }

    fn quick_save(&mut self, sim: &mut Sim) -> Result<(), Errors> {
        self.host.save(sim, Self::QUICK, "Quick save")
    }

    /// Returns the input events to queue.
    fn quick_load(&mut self, sim: &mut Sim) -> Result<Vec<engine_input::InputEvent>, Errors> {
        let events = self.host.load(sim, Some(Self::QUICK));
        // Read and built on the build thread (decision 0919): the answer comes later.
        if self.host.loading() {
            self.quick_pending = true;
            return Ok(events);
        }
        match self.host.last_load.as_ref().and_then(|l| l.error.as_deref()) {
            Some(e) => Err(Diagnostic::error("cli.quick_load", format!("F9: {e}")).into()),
            None => Ok(events),
        }
    }

    /// Queues requested and due saves, honours a load request and refreshes the slot list;
    /// returns the input events to queue.
    fn after_ticks(&mut self, sim: &mut Sim) -> Vec<engine_input::InputEvent> {
        let events = self.host.after_step(sim);
        if self.quick_pending && !self.host.loading() {
            self.quick_pending = false;
            let failed = self.host.last_load.as_ref().and_then(|l| l.error.clone()); // one short message
            if let Some(e) = failed
                && self.host.problems.len() < engine_save::SaveHost::PROBLEMS
            {
                self.host.problems.push(format!("F9: {e}"));
            }
        }
        events
    }

    /// Whether a load's world is being built.
    fn loading(&self) -> bool {
        self.host.loading()
    }

    fn take_problems(&mut self) -> Vec<String> {
        std::mem::take(&mut self.host.problems)
    }

    fn finish(self) -> Value {
        self.host.finish()
    }
}

/// What [`Live::open`] needs beside the loaded simulation.
pub(crate) struct LiveSetup<'a> {
    pub engine: &'a Engine,
    pub path: &'a str,
    /// The save folder; `None` keeps no saves.
    pub saves: Option<&'a str>,
    /// The player's bindings file; `None` keeps rebinds for this run only.
    pub bindings: Option<&'a str>,
    pub settings: engine_settings::HostSettings,
    pub ask: Option<&'a str>,
    pub crash: Option<crate::packaged::Crash>,
    pub mute: bool,
    pub watch: bool,
    /// Whether someone asked for the input recording.
    pub record: bool,
    /// Fed from an input file (a recording): saves are never deleted (decision 0916).
    pub replaying: bool,
}

impl Live {
    /// Everything a player's run does between ticks, for the window and the headset alike:
    /// lays the player's bindings and settings over `sim` and opens saves, asks and sound.
    pub(crate) fn open(setup: LiveSetup, sim: &mut Sim) -> Result<Self, Errors> {
        let LiveSetup {
            engine,
            path,
            saves,
            bindings,
            settings,
            ask,
            crash,
            mute,
            watch,
            record,
            replaying,
        } = setup;
        engine_input::keep_recording(&mut sim.world, record);
        // Only a save host asks whether the run is live.
        #[cfg(not(feature = "save"))]
        let _ = replaying;
        #[cfg(not(feature = "save"))]
        if saves.is_some() {
            let _ = engine;
            return Err(Diagnostic::error("cli.no_saves", "this build has no save games")
                .fix("build with the `save` feature")
                .into());
        }
        let mut host = engine_input::host::HostBindings::new(bindings.map(PathBuf::from));
        host.attach(&mut sim.world);
        settings.attach(&mut sim.world);
        let asks = |mode| engine_agent::ask_host::Asks::open(&project_of(path), mode);
        let mut live = Self {
            record,
            bindings: host,
            settings,
            volumes_at: None,
            watch: watch.then(|| engine_agent::assets_reload::LiveWatch::new(Path::new(path))),
            player: None,
            problems: Vec::new(),
            last_audio: None,
            #[cfg(feature = "gamepad")]
            pads: None,
            #[cfg(feature = "gamepad")]
            pad_players: 0,
            #[cfg(feature = "gamepad")]
            rumble_at: 0,
            #[cfg(feature = "save")]
            saves: match saves {
                Some(dir) => Some(Saves::new(engine, sim, dir, !replaying)?),
                None => None,
            },
            crash,
            // A scene that starts with requests already counted asks for nothing yet.
            report_seen: sim
                .world
                .get_resource::<engine_core::ui::ReportRequest>()
                .map_or(0, |r| r.serial),
            asks: match ask {
                Some(m) => Some(asks(engine_agent::ask_host::mode(m)?)?),
                None if engine_agent::ask_host::opted_in(sim) => {
                    Some(asks(engine_agent::ask_host::Mode::Provider)?)
                }
                None => None,
            },
            #[cfg(feature = "save")]
            held_input: Vec::new(),
            #[cfg(feature = "netplay")]
            seat: engine.sessions().map(crate::seat::Seat::new),
        };
        if !mute {
            match engine::SoundPlayer::with_buffer(scene_dir(path), live.settings.sound_buffer()) {
                Ok(p) => live.player = Some(p),
                Err(m) => live.problems.push(m),
            }
        }
        Ok(live)
    }

    #[cfg(feature = "gamepad")]
    fn open_pads(&mut self, sim: &Sim, players: u8) {
        self.pad_players = players.min(4);
        self.rumble_at = sim
            .world
            .get_resource::<engine_core::module::EventLog>()
            .map_or(0, |l| l.end());
        match engine_gamepad::Gamepads::new() {
            Ok(mut p) => {
                p.set_players(self.pad_players);
                self.pads = Some(p);
            }
            Err(m) => self.problems.push(m),
        }
    }

    /// Whether the player's settings let the game use eye gaze (decision 0990).
    #[cfg(feature = "xr")]
    pub(crate) fn eye_gaze_on(&self) -> bool {
        self.settings.eye_gaze()
    }

    /// Tells once what the game's gaze function asked for and did not get (decision 0990).
    #[cfg(feature = "xr")]
    pub(crate) fn gaze_refused(&mut self, d: &Diagnostic) {
        if !self.problems.contains(&d.message) {
            eprintln!("{d}");
            self.problems.push(d.message.clone()); // the report outlives this frame
        }
    }

    /// Queues events a runner made itself (a headset's poses): fed, and kept for a crash folder.
    #[cfg(feature = "xr")]
    pub(crate) fn queue(&mut self, sim: &mut Sim, events: &[engine_input::InputEvent]) -> Result<(), Errors> {
        if self.give(sim, events)?
            && let Some(c) = self.crash.as_mut()
        {
            for e in events {
                c.event(e.clone()); // the folder outlives this frame's list
            }
        }
        Ok(())
    }

    /// The head's pose as drawn, for 3D sound.
    #[cfg(feature = "xr")]
    pub(crate) fn set_head(&mut self, position: [f32; 3], rotation: [f32; 4]) {
        if let Some(p) = self.player.as_mut() {
            p.set_head(Some((position, rotation)));
        }
    }

    /// Ends the run: waits for saves and answers still being written, and adds what they, the
    /// last rebind and setting, and the problems were to the report.
    pub(crate) fn finish(mut self, out: &mut Value) {
        #[cfg(feature = "netplay")]
        if let Some(s) = self.seat.take() {
            out["session"] = s.finish();
        }
        if let Some(a) = self.asks.take() {
            out["ask"] = a.finish();
        }
        #[cfg(feature = "save")]
        if let Some(s) = self.saves.take() {
            out["saves"] = s.finish();
        }
        if let Some(r) = &self.bindings.last {
            out["last_rebind"] =
                json!({ "action": r.action, "answer": r.answer, "input": r.input, "other": r.other });
        }
        if let Some(c) = &self.settings.last {
            out["last_setting"] = json!({ "key": c.key, "value": c.value, "answer": c.answer });
        }
        self.problems.append(&mut self.bindings.problems);
        self.problems.append(&mut self.settings.problems);
        out["problems"] = json!(self.problems);
    }

    fn note(&mut self, r: Result<(), Errors>) {
        if let Err(e) = r
            && self.problems.len() < 20
        {
            self.problems.push(e.to_string());
        }
    }
}

#[cfg(feature = "gamepad")]
impl Live {
    /// Hands the rumble requests a frame's ticks logged to the pads (decision 0515). The log
    /// is the only source, so a replay of the run asks for the same shaking.
    fn apply_rumble(&mut self, sim: &Sim) {
        let Some(log) = sim.world.get_resource::<engine_core::module::EventLog>() else {
            return;
        };
        if log.end() < self.rumble_at {
            // A loaded save or a new scene started a shorter log.
            self.rumble_at = log.end();
        }
        let wanted: Vec<(u32, f32, f32, f32)> = log
            .since(self.rumble_at)
            .filter(|e| e.kind == engine_input::RUMBLE_EVENT)
            .map(|e| {
                let n = |k: &str| e.detail[k].as_f64().unwrap_or(0.0) as f32;
                (
                    e.detail["player"].as_u64().unwrap_or(0) as u32,
                    n("low"),
                    n("high"),
                    n("seconds"),
                )
            })
            .collect();
        self.rumble_at = log.end();
        let Some(pads) = self.pads.as_mut() else {
            return;
        };
        for (player, low, high, seconds) in wanted {
            if let Err(m) = pads.rumble(player, low, high, seconds)
                && self.problems.len() < 20
                && !self.problems.contains(&m)
            {
                self.problems.push(m);
            }
        }
    }
}

/// The direct actions that tell a game about the pads (decision 0515), as (action, value):
/// `pads.connected` (pads plugged in now) after any change, and with local players
/// `pads.joined` (slots taken) and `p<slot>.connected` (1 when a pad took the slot, 0 when
/// its pad went away). Recorded like any action, so a replay shows the same.
#[cfg(feature = "gamepad")]
fn pad_report(
    notices: &[engine_gamepad::Notice],
    connected: usize,
    joined: usize,
    players: bool,
) -> Vec<(String, f32)> {
    use engine_gamepad::Notice;
    if notices.is_empty() {
        return Vec::new();
    }
    let mut out = vec![("pads.connected".to_string(), connected as f32)];
    if players {
        out.push(("pads.joined".to_string(), joined as f32));
        for n in notices {
            match n {
                Notice::Joined { slot, .. } => out.push((format!("p{slot}.connected"), 1.0)),
                Notice::Left { slot, .. } => out.push((format!("p{slot}.connected"), 0.0)),
                _ => {}
            }
        }
    }
    out
}

impl Live {
    /// Queues input events: into the simulation (true), or in a session as this player's own,
    /// which never touch the shared world of themselves (false, decision 0817). Everything
    /// this machine feeds goes through here.
    fn give(&mut self, sim: &mut Sim, events: &[engine_input::InputEvent]) -> Result<bool, Errors> {
        #[cfg(feature = "netplay")]
        if let Some(s) = self.seat.as_mut()
            && s.session.feed(sim, events)?
        {
            return Ok(false);
        }
        engine_input::feed(&mut sim.world, events).map(|()| true)
    }

    /// Queues one directly set action.
    fn give_action(&mut self, sim: &mut Sim, tick: u64, action: &str, value: f32) -> Result<bool, Errors> {
        let event = engine_input::InputEvent {
            tick,
            action: Some(action.to_string()),
            value,
            ..engine_input::InputEvent::default()
        };
        self.give(sim, &[event])
    }

    /// Whether the world this machine shows is shared with others.
    fn is_shared(&self) -> bool {
        #[cfg(feature = "netplay")]
        if let Some(s) = &self.seat {
            return s.session.phase() == engine_net::SessionPhase::Playing;
        }
        false
    }

    /// Whether another machine owns the world this one shows.
    #[cfg(feature = "save")]
    fn is_guest(&self) -> bool {
        #[cfg(feature = "netplay")]
        if let Some(s) = &self.seat {
            return self.is_shared() && !s.session.hosts();
        }
        false
    }

    /// Feeds one device change through the player's bindings at the current tick.
    fn feed_device(&mut self, sim: &mut Sim, input: &str, value: f32) {
        let tick = sim.tick();
        let events = self.bindings.device(&mut sim.world, tick, input, value);
        let r = self.give(sim, &events);
        if matches!(r, Ok(true))
            && let Some(c) = self.crash.as_mut()
        {
            for e in &events {
                match (&e.input, &e.action) {
                    (Some(name), _) => c.input(e.tick, name, false, e.value),
                    (_, Some(name)) => c.input(e.tick, name, true, e.value),
                    _ => {}
                }
            }
        }
        self.note(r.map(|_| ()));
    }
}

impl WindowHooks for Live {
    #[cfg(feature = "netplay")]
    fn run_tick(&mut self, sim: &mut Sim, due: bool) -> bool {
        match self.seat.as_mut() {
            Some(s) => s.run_tick(sim, due),
            None => due,
        }
    }
    #[cfg(feature = "netplay")]
    fn tick(&mut self, sim: &mut Sim) {
        if let Some(s) = self.seat.as_mut() {
            s.tick(sim);
        }
    }
    fn device(&mut self, sim: &mut Sim, input: &str, value: f32) {
        #[cfg(feature = "save")]
        let guest = self.is_guest();
        #[cfg(feature = "save")]
        if value > 0.0
            && let Some(saves) = self.saves.as_mut()
        {
            let r = match input {
                "key:F5" => saves.quick_save(sim).map(|()| Vec::new()),
                "key:F9" if guest => {
                    Err(Diagnostic::error("cli.quick_load", "F9: only the host loads").into())
                }
                "key:F9" => saves.quick_load(sim),
                _ => Ok(Vec::new()),
            };
            let r = r.and_then(|events| self.give(sim, &events));
            self.note(r.map(|_| ()));
        }
        // While a load's world is built the running world is about to go (decision 0919):
        // what is pressed now reaches the loaded one, at its tick, as after a load in place.
        #[cfg(feature = "save")]
        if self.saves.as_ref().is_some_and(Saves::loading) {
            if self.held_input.len() < HELD_INPUT {
                self.held_input.push((input.to_string(), value));
            }
            return;
        }
        self.feed_device(sim, input, value);
    }
    fn action(&mut self, sim: &mut Sim, tick: u64, action: &str, value: f32) {
        let r = self.give_action(sim, tick, action, value);
        if matches!(r, Ok(true))
            && let Some(c) = self.crash.as_mut()
        {
            c.input(tick, action, true, value);
        }
        self.note(r.map(|_| ()));
    }
    fn typed(&mut self, sim: &mut Sim, typed: &engine_core::text_entry::Typed) {
        let tick = sim.tick();
        let event = match typed {
            engine_core::text_entry::Typed::Text(t) => engine_input::InputEvent::text(tick, t),
            engine_core::text_entry::Typed::Edit(e) => engine_input::InputEvent::edit(tick, *e),
        };
        let r = self.give(sim, std::slice::from_ref(&event));
        if matches!(r, Ok(true))
            && let Some(c) = self.crash.as_mut()
        {
            c.event(event);
        }
        self.note(r.map(|_| ()));
    }
    fn problem(&mut self, problem: &engine_core::Diagnostic) {
        // Past the cap of the other problems: the renderer tells each once, and at most
        // `engine_render::MOST_TOLD`.
        self.problems.push(problem.to_string());
    }
    fn started(&mut self, gpu: &str) {
        if let Some(c) = self.crash.as_mut() {
            c.set_gpu(gpu);
        }
    }
    fn before_ticks(&mut self, sim: &mut Sim) -> bool {
        if let Some(w) = self.watch.as_mut() {
            for m in w.poll(sim) {
                if self.problems.len() < 20 && !self.problems.contains(&m) {
                    self.problems.push(m);
                }
            }
        }
        #[cfg(feature = "gamepad")]
        if let Some(pads) = self.pads.as_mut() {
            let inputs = if self.pad_players > 0 {
                pads.poll_players()
            } else {
                pads.poll()
            };
            let notices = pads.take_notices();
            let (connected, joined) = (pads.count(), pads.joined());
            for (name, value) in &inputs {
                self.device(sim, name, *value);
            }
            let changed = !notices.is_empty();
            for (name, value) in pad_report(&notices, connected, joined, self.pad_players > 0) {
                let r = self.give_action(sim, sim.tick(), &name, value);
                self.note(r.map(|_| ()));
            }
            return !inputs.is_empty() || changed;
        }
        let _ = sim;
        false
    }
    /// A pad button pressed while the start card shows skips it (decision 0940); what the
    /// pads read then is dropped, so the press does not reach the game.
    #[cfg(feature = "gamepad")]
    fn card_pressed(&mut self) -> bool {
        self.pads.as_mut().is_some_and(|pads| {
            pads.poll()
                .iter()
                .any(|(name, value)| name.starts_with("pad:") && *value >= 0.5)
        })
    }
    #[cfg(feature = "gamepad")]
    fn focus(&mut self, sim: &mut Sim, focused: bool) {
        if !focused && let Some(pads) = self.pads.as_mut() {
            let released = if self.pad_players > 0 {
                pads.release_all_players()
            } else {
                pads.release_all()
            };
            for (name, value) in released {
                self.device(sim, &name, value);
            }
        }
    }
    fn after_ticks(&mut self, sim: &mut Sim) {
        #[cfg(feature = "netplay")]
        if let Some(s) = self.seat.as_mut() {
            s.frame(sim);
        }
        // A session keeps none: it must not grow in the world a joiner gets.
        if !self.is_shared() {
            engine_input::keep_recording(&mut sim.world, self.record);
        }
        #[cfg(feature = "gamepad")]
        self.apply_rumble(sim);
        let tick = sim.tick();
        let mut answers = self.bindings.poll(&mut sim.world, tick);
        answers.extend(self.settings.poll(&mut sim.world, tick));
        if let Some(asks) = self.asks.as_mut() {
            match asks.answers(sim) {
                Ok(a) => answers.extend(a),
                Err(e) => self.note(Err(e)),
            }
        }
        #[cfg(feature = "save")]
        let guest = self.is_guest();
        #[cfg(feature = "save")]
        if guest {
            if let Some(saves) = self.saves.as_mut() {
                saves.host.pass(sim);
            }
        } else if let Some(saves) = self.saves.as_mut() {
            answers.extend(saves.after_ticks(sim));
            for m in saves.take_problems() {
                if self.problems.len() < 20 {
                    self.problems.push(m);
                }
            }
        }
        if !answers.is_empty() {
            let r = self.give(sim, &answers);
            // The answers are input like any other: a crash or report folder must have them.
            if matches!(r, Ok(true))
                && let Some(c) = self.crash.as_mut()
            {
                for e in &answers {
                    if let Some(name) = &e.action {
                        c.input(e.tick, name, true, e.value);
                    }
                }
            }
            self.note(r.map(|_| ()));
        }
        // Keys pressed while a load was built, now that its world is in place (decision 0919).
        #[cfg(feature = "save")]
        if !self.held_input.is_empty() && !self.saves.as_ref().is_some_and(Saves::loading) {
            for (input, value) in std::mem::take(&mut self.held_input) {
                self.feed_device(sim, &input, value);
            }
        }
        if let Some(p) = self.player.as_mut() {
            if self.volumes_at != Some(self.settings.generation) {
                self.volumes_at = Some(self.settings.generation);
                for (bus, volume) in self.settings.volumes() {
                    p.set_bus_volume(&bus, volume);
                }
                #[cfg(feature = "audio")]
                p.set_direction(
                    engine::SoundDirection::from_name(self.settings.sound_direction()).unwrap_or_default(),
                );
            }
            let now = std::time::Instant::now();
            let dt = self.last_audio.map_or(0.0, |t| (now - t).as_secs_f32());
            self.last_audio = Some(now);
            let problems = p.frame(&mut sim.world, dt);
            for m in problems {
                if self.problems.len() < 20 && !self.problems.contains(&m) {
                    self.problems.push(m);
                }
            }
        }
        if let Some(c) = self.crash.as_mut() {
            c.after_ticks(sim, &self.problems);
            // A rising serial is a request; a lower one is a loaded save going back.
            let request = sim
                .world
                .get_resource::<engine_core::ui::ReportRequest>()
                .map(|r| (r.serial, r.note.clone())); // a short note, read once per request
            if let Some((serial, note)) = request
                && serial != self.report_seen
            {
                let asked = serial > self.report_seen;
                self.report_seen = serial;
                if asked && let Err(e) = c.report(sim, &note) {
                    self.problems.push(format!("problem report not written: {e}"));
                }
            }
        }
    }
}

/// Play-feel flags of a windowed run (decisions 0170 to 0173).
#[derive(clap::Args, Debug, Clone, Default)]
pub struct WindowFlags {
    /// Windowed mode: vsync (default), mailbox or immediate; falls back when unsupported.
    #[arg(long, default_value = "vsync")]
    pub present: String,
    /// Windowed mode: frames queued ahead of the display, 1 (lowest latency) to 3.
    #[arg(long, default_value_t = 2)]
    pub frame_latency: u32,
    /// Windowed mode: most frames per second (with vsync: only below the display's rate).
    #[arg(long)]
    pub fps_cap: Option<f64>,
    /// Windowed mode: start in borderless fullscreen (F11 or Alt+Enter toggles).
    #[arg(long)]
    pub fullscreen: bool,
    /// Windowed mode: Escape goes to the game instead of closing the window.
    #[arg(long)]
    pub keep_escape: bool,
    /// Windowed mode: show the engine's start card first, as packaged games do.
    #[arg(long)]
    pub title_card: bool,
    /// Windowed mode: hide and lock the cursor while focused (mouse look).
    #[arg(long)]
    pub grab_cursor: bool,
    /// Windowed mode: the default now (decision 0970), still accepted. A game keeps
    /// simulating while minimized unless its scene's `WindowBackground` asks to stop.
    #[arg(long)]
    pub run_in_background: bool,
    /// Windowed mode: close after this many seconds.
    #[arg(long)]
    pub seconds: Option<f64>,
    /// Windowed mode: also write the frame numbers to this JSON file.
    #[arg(long)]
    pub frame_stats: Option<String>,
    /// Windowed mode: the window's title (default `Sproutyard - <scene>`).
    #[arg(long)]
    pub title: Option<String>,
    /// The game's icon and splash image: set by a packaged game from its manifest (SHP-3).
    #[arg(skip)]
    // Boxed: two paths inline would tip clippy's large-variant lint on the CLI's `Command`.
    pub face: Option<Box<engine_render::face::Face>>,
    /// Windowed mode: the player's own UI scale (decision 0522), multiplying the scene's
    /// `ScreenUiScale`; kept between 0.75 and 2. Presentation only: never in the state hash.
    #[arg(long)]
    pub ui_scale: Option<f32>,
    /// Windowed mode: reload changed asset files (images, models, sounds, fonts, action maps,
    /// shaders) while running, about once a second (decision 0540). Not in packaged games.
    #[arg(long)]
    pub watch: bool,
    /// Windowed mode: start with the development overlay shown (frame graph, tick time, draw
    /// calls, heap; F3 toggles it; decision 0634).
    #[arg(long)]
    pub overlay: bool,
    /// Windowed mode: local players on gamepads (decision 0515), 0 to 4. With 2 or more each
    /// pad joins a slot by its first button press and drives the actions `p<slot>.<action>`;
    /// 0 (default) feeds every pad into the plain actions.
    #[arg(long, default_value_t = 0)]
    pub pad_players: u8,
}

/// Options of the windowed run beyond the shared ones.
pub struct WindowedRun<'a> {
    pub engine: &'a Engine,
    pub path: &'a str,
    pub ticks: Option<u64>,
    pub seed: u64,
    pub camera: Option<u64>,
    pub size: &'a str,
    pub input: Option<&'a str>,
    pub record: Option<&'a str>,
    pub mute: bool,
    /// Window title (default `Sproutyard - <scene>`); packaged games use the game's title.
    pub title: Option<&'a str>,
    /// Save folder (autosave, F5 and F9); `None` saves nothing.
    pub saves: Option<&'a str>,
    /// Crash folders (packaged games; decision 0612); `None` keeps nothing.
    pub crash: Option<crate::packaged::Crash>,
    /// The player's bindings file (decision 0510); `None` keeps rebinds for this run only.
    pub bindings: Option<&'a str>,
    /// The player's settings file (decision 0611); `None` uses the defaults and keeps changes
    /// for this run only.
    pub settings: Option<&'a str>,
    /// How asks are answered (decision 0665): `fallback` or `provider`; `None` answers a
    /// scene with `AskConfig` from the project's provider.
    pub ask: Option<&'a str>,
    pub window: WindowFlags,
    /// Trace file of the run (decision 0634).
    pub trace: Option<&'a str>,
    /// F3 shows the development overlay (decision 0634); packaged games leave it off.
    pub dev_overlay: bool,
    /// The event loop to open the window on; `None` makes one. An Android app passes the
    /// loop built from its activity (decision 0592).
    pub event_loop: Option<engine_render::window::EventLoop<()>>,
}

/// The folder of the game a scene belongs to: the nearest folder above it with a
/// `marionette.json` (its `"settings"` declares the game's own keys), else the scene's folder.
pub(crate) fn project_of(scene: &str) -> PathBuf {
    let dir = scene_dir(scene);
    dir.ancestors()
        .find(|d| d.join("marionette.json").is_file())
        .map_or(dir.clone(), Path::to_path_buf)
}

/// Fixed size of the first-run hardware check's offscreen test (decision 0622).
const CHECK_SIZE: (u32, u32) = (1280, 720);
/// Frames drawn before timing starts, and the most frames and seconds timed per preset.
const CHECK_WARMUP: u32 = 3;
const CHECK_FRAMES: usize = 90;
const CHECK_SECONDS: f64 = 0.6;

/// Draws the game's first scene offscreen at the fixed size with the overrides of preset
/// `name`, one frame at a time with the GPU idle between frames (so the time is the
/// slowest of CPU and GPU, not their overlap), and returns the frame times in milliseconds.
/// `None` when the scene or the device cannot draw: the check then waits for the next start.
fn hardware_frames(engine: &Engine, gpu: &Gpu, path: &str, name: &str) -> Option<Vec<f32>> {
    let overrides = engine_core::quality::QualityOverrides::preset(name)?;
    let mut sim = load(engine, path, 0).ok()?;
    if overrides.is_none() {
        sim.world
            .remove_resource::<engine_core::quality::QualityOverrides>();
    } else {
        sim.world.insert_resource(overrides);
    }
    let mut offscreen = Offscreen::new(gpu, CHECK_SIZE.0, CHECK_SIZE.1, overrides.msaa, scene_dir(path));
    let mut draw = |sim: &mut Sim| {
        sim.step();
        offscreen
            .render_eyes(gpu, &extract(&sim.world), None, 1, IPD_M)
            .is_ok()
    };
    for _ in 0..CHECK_WARMUP {
        if !draw(&mut sim) {
            return None;
        }
    }
    let start = Instant::now();
    let mut times = Vec::with_capacity(CHECK_FRAMES);
    while times.len() < CHECK_FRAMES && start.elapsed().as_secs_f64() < CHECK_SECONDS {
        let frame = Instant::now();
        if !draw(&mut sim) {
            return None;
        }
        times.push(frame.elapsed().as_secs_f64() as f32 * 1000.0);
    }
    Some(times)
}

/// The first-run hardware check (decision 0622): once per player, only for a window with a
/// settings file, and never when the run is bounded by `--ticks` (tests, scripted runs).
fn first_run_check(
    engine: &Engine,
    settings: &mut engine_settings::HostSettings,
    path: &str,
    bounded: bool,
) -> Option<&'static str> {
    if bounded || !settings.needs_hardware_check() {
        return None;
    }
    let gpu = Gpu::headless().ok()?;
    settings.first_run_check(|name| hardware_frames(engine, &gpu, path, name))
}

pub fn windowed(run: WindowedRun) -> Result<Value, Errors> {
    let WindowedRun {
        engine: o_engine,
        path,
        ticks,
        seed,
        camera,
        size,
        input,
        record,
        mute,
        title,
        saves,
        crash,
        bindings,
        settings,
        ask,
        window: flags,
        trace,
        dev_overlay,
        event_loop,
    } = run;
    let mut settings_host =
        engine_settings::HostSettings::for_project(settings.map(PathBuf::from), &project_of(path));
    let checked = first_run_check(o_engine, &mut settings_host, path, ticks.is_some());
    // `--ui-scale` wins over the file for this run (kept in its range, not written).
    if let Some(scale) = flags.ui_scale {
        let scale = scale.clamp(
            engine_core::ui::UiPlayerScale::MIN,
            engine_core::ui::UiPlayerScale::MAX,
        );
        let _ = settings_host.settings.set("ui_scale", &json!(scale));
    }
    // With a settings file, the window opens as the player left it (decision 0611);
    // `--fullscreen` still forces full screen.
    let choice = settings.map(|_| settings_host.window());
    let present_name = choice
        .as_ref()
        .map_or(flags.present.as_str(), |c| c.present.as_str());
    let present = Present::parse(present_name).ok_or_else(|| {
        Errors::from(Diagnostic::error(
            "cli.bad_present",
            format!("--present must be vsync, mailbox or immediate, not {present_name}"),
        ))
    })?;
    let (width, height) = match choice.as_ref().and_then(|c| c.size) {
        Some(s) => s,
        None => parse_size(size)?,
    };
    let mut sim = load(o_engine, path, seed)?;
    if let Some(f) = input {
        engine::feed_file(&mut sim, Path::new(f), f)?;
    }
    let mut live = Live::open(
        LiveSetup {
            engine: o_engine,
            path,
            saves,
            bindings,
            settings: settings_host,
            ask,
            crash,
            mute,
            watch: flags.watch,
            record: record.is_some(),
            replaying: input.is_some(),
        },
        &mut sim,
    )?;
    #[cfg(feature = "gamepad")]
    live.open_pads(&sim, flags.pad_players);
    let mut opts = WindowOptions::new(
        title
            .or(flags.title.as_deref())
            .map_or_else(|| format!("Sproutyard - {path}"), str::to_string),
        scene_dir(path),
    );
    opts.width = width;
    opts.height = height;
    opts.camera = camera;
    opts.max_ticks = ticks;
    opts.present = present;
    opts.frame_latency = flags.frame_latency;
    opts.fps_cap = flags.fps_cap;
    opts.fullscreen = flags.fullscreen;
    if let Some(c) = &choice {
        opts.fps_cap = c.fps_cap.or(flags.fps_cap);
        opts.auto_scale = c
            .auto_scale
            .map(|a| engine_render::frame_pacing::AutoScaleSettings {
                min: a.min,
                max: a.max,
                target_fps: a.fps,
            });
        opts.fullscreen |= c.fullscreen;
        opts.sample_count = c.msaa;
    }
    opts.escape_exits = !flags.keep_escape;
    opts.title_card = flags.title_card;
    opts.grab_cursor = flags.grab_cursor;
    opts.max_seconds = flags.seconds;
    opts.dev_overlay = dev_overlay;
    opts.overlay_shown = dev_overlay && flags.overlay;
    if let Some(face) = &flags.face {
        opts.face = (**face).clone();
    }
    if trace.is_some() {
        sim.profile_start(trace_settings());
    }
    // Saves made while frames are drawn go to the writer thread; the queue is flushed before
    // the run returns, so the frame that closes the window still saves (decision 0708).
    // `Jobs::later` work goes to the background as well (decision 0716).
    let done = while_drawn(|| match event_loop {
        Some(l) => engine_render::window::run_windowed_on(l, sim, opts, &mut live),
        None => run_windowed(sim, opts, &mut live),
    });
    let done = done.map_err(|e| e.with_file(path))?;
    let mut sim = done.sim;
    let frames = done.stats.summary();
    if let Some(out) = trace {
        write_trace(&sim, out)?;
    }
    if let Some(out) = &flags.frame_stats {
        let text = serde_json::to_string_pretty(&frames).unwrap_or_default();
        std::fs::write(out, text + "\n").map_err(|e| {
            Errors::from(Diagnostic::error(
                "cli.write_failed",
                format!("cannot write {out}: {e}"),
            ))
        })?;
    }
    let recorded = match record {
        Some(out) => Some(engine::save_recording(&sim, Path::new(out), out)?),
        None => None,
    };
    let mut out = json!({
        "ok": true,
        "command": "run",
        "file": path,
        "windowed": true,
        "ticks": sim.tick(),
        "seed": seed,
        "state_hash": sim.state_hash(),
        "frames": frames,
        "first_run_quality": checked,
    });
    if let Some(n) = recorded {
        out["recorded_events"] = json!(n);
    }
    live.finish(&mut out);
    Ok(out)
}

/// A trace run keeps the most ticks a profile may hold (decision 0634).
fn trace_settings() -> engine_core::profile::ProfileSettings {
    engine_core::profile::ProfileSettings {
        ring: engine_core::profile::RING_MAX,
        ..Default::default()
    }
}

/// Writes the profile of `sim` as a trace-event file at `out`.
fn write_trace(sim: &Sim, out: &str) -> Result<(), Errors> {
    let Some(p) = sim.profile() else { return Ok(()) };
    std::fs::write(out, p.trace_json()).map_err(|e| {
        Errors::from(Diagnostic::error(
            "cli.write_failed",
            format!("cannot write {out}: {e}"),
        ))
    })
}

/// Runs `f` (a run that draws frames) with background writes and background `Jobs::later`
/// work on, and turns both off again after (decisions 0708, 0716).
pub fn while_drawn<T>(f: impl FnOnce() -> T) -> T {
    engine_host::set_background_writes(true);
    engine_jobs::set_background_work(true);
    let out = f();
    engine_jobs::set_background_work(false);
    engine_host::set_background_writes(false);
    out
}

#[cfg(test)]
mod hardware_tests {
    use super::*;

    /// The real offscreen test draws a scene at every preset and is skipped for a bounded run
    /// and after the first run. Skipped without a GPU unless `SPROUTYARD_REQUIRE_GPU=1`.
    #[test]
    fn the_first_run_check_draws_once_and_stores_a_preset() -> Result<(), Box<dyn std::error::Error>> {
        let gpu = match Gpu::headless() {
            Ok(g) => g,
            Err(e) if std::env::var("SPROUTYARD_REQUIRE_GPU").as_deref() != Ok("1") => {
                eprintln!("skipping GPU test: {e}");
                return Ok(());
            }
            Err(e) => return Err(format!("GPU required but unavailable: {e}").into()),
        };
        let scene = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/settings.scene.json");
        let path = scene.display().to_string();
        let engine = Engine::standard();
        for name in engine_core::quality::PRESETS {
            let times = hardware_frames(&engine, &gpu, &path, name).ok_or("no frames")?;
            assert!(!times.is_empty(), "{name} drew no frame");
            assert!(times.iter().all(|t| t.is_finite() && *t > 0.0));
        }
        let dir = engine_host::temp_dir("first-run-check")?;
        let file = dir.path().join(engine_settings::FILE_NAME);
        let mut host = engine_settings::HostSettings::open(Some(file.clone()), Vec::new());
        assert_eq!(
            first_run_check(&engine, &mut host, &path, true),
            None,
            "bounded run"
        );
        let picked = first_run_check(&engine, &mut host, &path, false).ok_or("no preset")?;
        assert_eq!(host.settings.text("quality"), picked);
        assert_eq!(
            first_run_check(&engine, &mut host, &path, false),
            None,
            "only once"
        );
        let again = engine_settings::HostSettings::open(Some(file), Vec::new());
        assert_eq!(again.settings.text("quality"), picked);
        Ok(())
    }
}
