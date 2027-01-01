//! `sproutyard`: the single command line tool. Every command accepts `--json`, which
//! prints one JSON object on stdout: `{"ok": true, ...}` or `{"ok": false, "diagnostics": [...]}`.
//! Exit code is 0 on success, 1 on any error.
//!
//! The engine's operations live in `engine-agent`, shared with the MCP server.
//! `sproutyard op <name> '<json>'` runs any of them; the named commands below (`validate`,
//! `run --headless`, `screenshot`, `scene fmt`, `schema`) are shortcuts for the same operations.
//!
//! A game with its own Rust modules or operations makes its own binary with the same commands:
//! `fn main() -> ExitCode { engine_cli::main_with(engine) }` (decision 0062).
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
#![deny(clippy::clone_on_ref_ptr)]

use clap::{Parser, Subcommand};
use engine_agent::{Agent, Engine};
use engine_core::{Diagnostic, Errors};
use serde_json::{Value, json};
use std::process::ExitCode;

#[cfg(feature = "audio")]
mod audio_check;
mod device_check;
#[cfg(feature = "editor")]
mod edit;
mod interview;
#[cfg(feature = "netplay")]
mod netlink;
#[cfg(feature = "netplay")]
mod netplay;
mod packaged;
#[cfg(feature = "netplay")]
mod seat;
// Packages played by a phone app (decision 0592): `engine-android` calls it.
pub mod phone;
mod render;
#[cfg(feature = "netplay")]
mod serve;
mod stability;
#[cfg(feature = "xr")]
mod standin;
#[cfg(feature = "studio")]
mod studio;
mod surface;
#[cfg(feature = "editor")]
mod view;
#[cfg(feature = "xr")]
mod xr;
#[cfg(all(feature = "xr", feature = "studio"))]
mod xr_create;

/// The `sproutyard view` flags (a struct for the reason given at `Command::Studio`).
#[cfg(feature = "editor")]
#[derive(clap::Args, Debug)]
pub struct ViewArgs {
    /// The model, relative to the project root (`--project`).
    pub file: String,
    /// Window size in pixels.
    #[arg(long, default_value = "1280x900")]
    pub size: String,
    /// 1 or 4.
    #[arg(long, default_value_t = 4)]
    pub msaa: u32,
    /// Close after this many frames (for scripted checks).
    #[arg(long)]
    pub frames: Option<u64>,
}

#[derive(Parser)]
#[command(name = engine_core::brand::SLUG, version, about = "Sproutyard game engine CLI")]
struct Cli {
    /// Print a single JSON object on stdout instead of human-readable text.
    #[arg(long, global = true)]
    json: bool,
    /// Project root; relative paths in operations resolve against it.
    #[arg(long, global = true, default_value = ".")]
    project: String,
    /// Refuse every operation that changes files or sessions.
    #[arg(long, global = true)]
    read_only: bool,
    #[command(subcommand)]
    command: Command,
}

#[cfg(feature = "netplay")]
#[derive(Subcommand)]
enum NetRole {
    /// Host a session: gather --wait-for players, run --ticks ticks, wait for everyone to
    /// leave, print the report.
    Host {
        scene: String,
        /// Address to listen on (port 0 picks a free port).
        #[arg(long, default_value = "127.0.0.1:0")]
        bind: String,
        /// Players besides the host to gather before the first tick (later ones join by
        /// snapshot while it runs).
        #[arg(long, default_value_t = 0)]
        wait_for: u8,
        /// Seconds to wait for them.
        #[arg(long, default_value_t = 60.0)]
        wait_s: f64,
        /// Write the address the host listens on to this file (for scripts and tests).
        #[arg(long)]
        addr_file: Option<String>,
        /// Start from this save slot (in --save-dir) instead of the scene's start; the world
        /// starts with no players in it (decision 0814).
        #[arg(long)]
        load: Option<String>,
        /// The folder of --load's slot, relative to the project.
        #[arg(long, default_value = "saves")]
        save_dir: String,
        /// Open a room on this relay (`host:port` of a `sproutyard-relay`): players join by
        /// the code printed on stderr, not by address (decision 0818).
        #[arg(long)]
        relay: Option<String>,
        /// Write the join code to this file, again whenever it changes.
        #[arg(long, requires = "relay")]
        code_file: Option<String>,
        #[command(flatten)]
        session: netplay::SessionFlags,
    },
    /// Join a session and follow it to its last tick.
    Join {
        scene: String,
        /// The host's address, e.g. 127.0.0.1:27015.
        #[arg(long, required_unless_present = "code")]
        host: Option<String>,
        /// The host's join code, instead of its address (with --relay, decision 0818).
        #[arg(long, requires = "relay", conflicts_with = "host")]
        code: Option<String>,
        /// The relay the code is for, as `host:port`.
        #[arg(long, requires = "code")]
        relay: Option<String>,
        #[arg(long, default_value = "0.0.0.0:0")]
        bind: String,
        /// Stop talking at this tick without a goodbye, as a crashed game would.
        #[arg(long)]
        vanish_at: Option<u64>,
        /// Seconds to wait for the host's welcome.
        #[arg(long, default_value_t = 60.0)]
        wait_s: f64,
        #[command(flatten)]
        session: netplay::SessionFlags,
    },
}

#[derive(Subcommand)]
enum Command {
    /// Print the JSON Schema of the scene format and every component and resource.
    Schema,
    /// Check a scene file against the schema.
    Validate { scene: String },
    /// Simulate a scene. With --headless, run N ticks and print a hash of the final state;
    /// otherwise open a window (closes after --ticks if given, or on Escape).
    Run {
        scene: String,
        /// Run without a window.
        #[arg(long)]
        headless: bool,
        /// Ticks to simulate (headless default: 1000; windowed default: until closed).
        #[arg(long)]
        ticks: Option<u64>,
        #[arg(long, default_value_t = 0)]
        seed: u64,
        /// Camera entity id (windowed mode; default: the lowest-id camera).
        #[arg(long)]
        camera: Option<u64>,
        /// Window size, e.g. 1280x720.
        #[arg(long, default_value = "1280x720")]
        size: String,
        /// Scripted input or a recording to replay (`*.inputs.json`).
        #[arg(long)]
        input: Option<String>,
        /// Write every input action change to this file when the run ends (replayable).
        #[arg(long)]
        record: Option<String>,
        /// Windowed mode: do not open the audio device.
        #[arg(long)]
        mute: bool,
        /// Save folder. Turns on autosave (scene `SaveFormat`), `save_request` and
        /// `load_request` events and the slot list; in a window also F5 quick save and F9
        /// quick load (slot `quick`). Replay a recording without it.
        #[arg(long)]
        saves: Option<String>,
        /// The player's bindings file (`marionette.input-bindings`, decision 0510): laid over
        /// the action map, and written when the game asks for a rebind. Headless runs pass
        /// device events of --input through it, so a script can rebind.
        #[arg(long)]
        bindings: Option<String>,
        /// The player's settings file (`marionette.settings`, decision 0611): window, quality,
        /// volumes and UI scale come from it, and it is written when the game asks for a change.
        #[arg(long)]
        settings: Option<String>,
        /// Write a trace file of the run's ticks (and frames) for Perfetto or `chrome://tracing`
        /// (decision 0634): the last 3,600 ticks, at most 8 MB.
        #[arg(long)]
        trace: Option<String>,
        /// Answer the scene's `ask` events (decision 0665): `fallback` (scripted answers) or
        /// `provider` (the project's language provider). Headless default: no answers, as a
        /// replay needs; a window answers a scene with `AskConfig` from the provider.
        #[arg(long)]
        ask: Option<String>,
        #[command(flatten)]
        window: render::WindowFlags,
    },
    /// Open the scene editor window: fly around (right mouse + WASD), click things to inspect
    /// them, play, pause and step, and move, copy or delete entities (written through the
    /// edit operations, with undo). Keys are listed in the window's bottom bar.
    #[cfg(feature = "editor")]
    Edit {
        scene: String,
        #[arg(long, default_value_t = 0)]
        seed: u64,
        /// Window size, e.g. 1600x900.
        #[arg(long, default_value = "1600x900")]
        size: String,
        /// Do not open the audio device.
        #[arg(long)]
        mute: bool,
        /// Close after this many frames (for scripted checks).
        #[arg(long)]
        frames: Option<u64>,
        /// Reload changed asset files (images, models, sounds, fonts, action maps, shaders)
        /// about once a second (decision 0540).
        #[arg(long)]
        watch: bool,
    },
    /// Open one glTF model in the asset bench's studio (decision 0564): drag to turn, wheel to
    /// zoom; 1-6 modes, L detail level, F/S/T/Q shots, R reload; Y approve, N reject, U needs
    /// work. The model reloads when its file changes; `asset_view_control` drives it.
    #[cfg(feature = "editor")]
    View(ViewArgs),
    /// Open Sproutyard Studio (decision 0131): chat with a coding AI on the left, the scene
    /// running on the right. Each AI change shows what moved, the test result, Keep and Undo.
    /// The AI is Claude Code over `sproutyard mcp` unless SPROUTYARD_STUDIO_AI names another.
    // The flags live in their own struct: clap's derive builds every subcommand's arguments
    // in one function, whose debug-build stack frame grows with each inline flag and came
    // within a few KB of the 1 MB Windows main-thread stack. A flattened struct builds its
    // flags in a frame of its own that is gone before the next subcommand.
    #[cfg(feature = "studio")]
    Studio(studio::StudioArgs),
    /// Simulate N ticks, then render one image with no window and save it as PNG.
    Screenshot {
        scene: String,
        #[arg(long, default_value_t = 0)]
        ticks: u64,
        #[arg(long, default_value_t = 0)]
        seed: u64,
        /// Camera entity id (default: the lowest-id camera).
        #[arg(long)]
        camera: Option<u64>,
        /// Image size, e.g. 1280x720.
        #[arg(long, default_value = "1280x720")]
        size: String,
        /// Output PNG path.
        #[arg(long)]
        out: String,
        /// MSAA sample count (1 or 4).
        #[arg(long, default_value_t = 4)]
        msaa: u32,
        /// A player's own UI scale (decision 0522), 0.75 to 2.
        #[arg(long)]
        ui_scale: Option<f32>,
    },
    /// Measure frame time offscreen: each frame runs one tick, renders and waits for the GPU.
    Bench {
        scene: String,
        #[arg(long, default_value_t = 1000)]
        frames: u32,
        #[arg(long, default_value_t = 0)]
        seed: u64,
        #[arg(long)]
        camera: Option<u64>,
        /// Image size per eye (default 1920x1080, or 2160x2160 with --headset).
        #[arg(long)]
        size: Option<String>,
        #[arg(long, default_value_t = 4)]
        msaa: u32,
        /// Views per frame: 2 renders a stereo pair (each eye at --size), as a headset does.
        #[arg(long, default_value_t = 1)]
        eyes: u32,
        /// Emulate a headset: 2 eyes at 2160x2160 each (unless --size), 64 mm apart, and the
        /// head turning +-25 degrees every 2 seconds, so culling and batching see motion.
        #[arg(long)]
        headset: bool,
        /// Untimed ticks (each with a frame) before measuring.
        #[arg(long, default_value_t = 30)]
        warmup: u32,
        /// Draw every instance in every view (frustum culling off), to measure what culling
        /// saves (decision 0080).
        #[arg(long)]
        no_cull: bool,
        /// Frames the GPU may work on while the next one is recorded (1 to 3). 1 waits for the
        /// GPU every frame, so CPU and GPU times add up; 2 overlaps them as a game loop does
        /// (decision 0103).
        #[arg(long, default_value_t = 1)]
        in_flight: usize,
        /// Time each render pass on the GPU (needs timestamp queries; forces --in-flight 1).
        #[arg(long)]
        gpu_passes: bool,
        /// Write a trace file of the measured frames' ticks and frames (decision 0634).
        #[arg(long)]
        trace: Option<String>,
    },
    /// Run a scene on a headset through OpenXR (SteamVR, Monado, ...): both eyes rendered,
    /// head, controllers and hands fed in as input (engine-xr). With --probe, only report
    /// the runtime and headset. Ends when the runtime ends the session, or after --frames or
    /// --ticks.
    #[cfg(feature = "xr")]
    Xr {
        /// Scene file (not needed with --probe).
        scene: Option<String>,
        /// Only check for a runtime and headset.
        #[arg(long)]
        probe: bool,
        #[arg(long, default_value_t = 0)]
        seed: u64,
        /// Camera entity id (default: the lowest-id camera; put it on the tracked head).
        #[arg(long)]
        camera: Option<u64>,
        /// MSAA sample count per eye (1 or 4).
        #[arg(long, default_value_t = 4)]
        msaa: u32,
        /// Stop after this many headset frames.
        #[arg(long)]
        frames: Option<u64>,
        /// Stop after this many ticks.
        #[arg(long)]
        ticks: Option<u64>,
        /// Eye size relative to the runtime's recommendation (0.25 to 2).
        #[arg(long, default_value_t = 1.0)]
        scale: f32,
        /// Scripted input or a recording to replay alongside the headset.
        #[arg(long)]
        input: Option<String>,
        /// Write every input action change (poses included) to this file when the run ends.
        #[arg(long)]
        record: Option<String>,
        /// Do not open the audio device.
        #[arg(long)]
        mute: bool,
        /// List every frame (interval, render CPU time, display periods) in the JSON report.
        #[arg(long)]
        frame_list: bool,
        /// Make things from prompts in the headset (decision 0730): a panel of prompts picked
        /// with the controller lasers; the coding agent (as in `sproutyard studio`, set
        /// SPROUTYARD_STUDIO_AI to use another) edits the scene and the world follows live.
        #[arg(long)]
        create: bool,
        /// Save folder, as in `run`: autosave, save and load requests, the slot list.
        #[arg(long)]
        saves: Option<String>,
        /// The player's bindings file, as in `run`: controller buttons rebind too.
        #[arg(long)]
        bindings: Option<String>,
        /// The player's settings file, as in `run`: quality, volumes, UI scale, language.
        #[arg(long)]
        settings: Option<String>,
        /// With --create: a JSON file holding a list of up to 8 prompts.
        #[arg(long, requires = "create")]
        prompts: Option<String>,
        /// With --create: pick prompt N (from 0) by itself at tick 30, for scripted checks.
        #[arg(long, requires = "create")]
        create_pick: Option<usize>,
        /// Show the engine's start card first, as packaged games do (decision 0940).
        #[arg(long)]
        title_card: bool,
        /// Scripted eyes (a `sproutyard.gaze` file) for a game with an eye gaze function,
        /// instead of the headset's (decision 0990). The player's setting `xr.eye_gaze` still
        /// decides whether the game gets them.
        #[arg(long)]
        gaze: Option<String>,
    },
    /// Play a script into the SteamVR stand-in headset (decision 0910), so a VR game runs on a
    /// PC with SteamVR and no one wearing a headset. The script is an input-events file
    /// (`xr.head.px`, `xr:right/trigger`, ... and `standin.worn`). Start this first, then
    /// SteamVR, then the game (`sproutyard xr`). The driver stays off while this is not running.
    #[cfg(feature = "xr")]
    Standin {
        /// Input-events file with the head and controller poses and buttons.
        script: String,
        /// The driver's port on 127.0.0.1.
        #[arg(long, default_value_t = engine_standin::play::DEFAULT_PORT)]
        port: u16,
        /// Frames sent per second (the driver's display runs at 90 Hz).
        #[arg(long, default_value_t = 90.0)]
        hz: f64,
        /// Seconds to keep the last pose after the script ends.
        #[arg(long, default_value_t = 2.0)]
        hold: f64,
        /// Seconds to wait for the driver (SteamVR start-up) before giving up; the script
        /// starts when the driver first answers.
        #[arg(long, default_value_t = 120.0)]
        wait: f64,
        /// Start at once without waiting for a driver (to check a script).
        #[arg(long, conflicts_with = "wait")]
        no_wait: bool,
    },
    /// One peer of a co-op lockstep session over real UDP, one process per peer (decision
    /// 0565): `netplay host` gathers players and runs the session; `netplay join` follows it.
    /// Every peer plays seeded random input; each prints its state hash at the last tick, so
    /// equal hashes mean the copies stayed in step. The link flags put a bad network (delay,
    /// jitter, loss, duplicates) in front of the peer's own socket.
    #[cfg(feature = "netplay")]
    Netplay {
        #[command(subcommand)]
        role: NetRole,
    },
    /// A dedicated server (decision 0572): hosts a co-op lockstep session from a config file
    /// (scene, port, players), with no player and no window, until Ctrl-C or SIGTERM. Prints a
    /// JSON status line every `status_every_s` seconds and a report on exit.
    #[cfg(feature = "netplay")]
    Serve {
        /// Config file, e.g. server.json: {"scene": "scenes/main.scene.json", "bind":
        /// "0.0.0.0:27015", "players": 2}.
        config: String,
    },
    /// Stability suite (operation `stability_run`): run every game mode with seeded random
    /// input and check no panic, no hang, replay and snapshot determinism, time budgets and
    /// memory growth. Writes `report.json` and, per failure, `<mode>-seed<N>.crash.json` and a
    /// replayable `<mode>-seed<N>.inputs.json` to --out. Exit code 1 if any mode failed.
    Stability {
        /// Suite file.
        #[arg(long, default_value = "stability/suite.json")]
        suite: String,
        /// Only this mode (repeatable).
        #[arg(long = "mode")]
        modes: Vec<String>,
        /// Long soak: long_ticks per mode and 3 seeds (default: fast, for every push).
        #[arg(long)]
        long: bool,
        /// First seed (default: the suite's seed).
        #[arg(long)]
        seed: Option<u64>,
        /// Seeds per mode.
        #[arg(long)]
        seeds: Option<u32>,
        /// Ticks per mode, overriding the suite.
        #[arg(long)]
        ticks: Option<u64>,
        /// Check time budgets even in a debug build.
        #[arg(long)]
        enforce_timing: bool,
        /// Run one share of the modes, `k/n` (modes in suite order, every n-th from the k-th).
        #[arg(long)]
        shard: Option<String>,
        /// Stop starting runs after this many minutes; the rest is listed as skipped and the
        /// report says `complete: false`.
        #[arg(long)]
        time_limit_min: Option<f64>,
        /// Start the mode list this many places further on (the nightly job passes its run
        /// number, so what does not fit one night comes first on another).
        #[arg(long)]
        rotate: Option<u64>,
        /// Test the harness: an `inject` object as JSON (see `stability_run`).
        #[arg(long, hide = true)]
        inject: Option<String>,
        /// Report directory.
        #[arg(long, default_value = "target/stability")]
        out: String,
    },
    /// Check a package on this device (PLT-4): the listed files are there, the entry scene runs
    /// to the same hash twice and in a scenario, and a short seeded stability run (headless
    /// and rendered; no GPU skips the render mode) is clean. Writes one report file to send
    /// back. In a packaged game: `./<game> device-check`. Exit code 1 if any check failed.
    DeviceCheck {
        /// Package folder (default: the folder of this program if it is a package, else --project).
        dir: Option<String>,
        /// Ticks of the determinism and scenario runs.
        #[arg(long, default_value_t = 600)]
        ticks: u64,
        /// Report file.
        #[arg(long, default_value = device_check::REPORT)]
        out: String,
    },
    /// Join the reports of stability shards (every `report.json` below --in) into a table
    /// for a job summary and, when something is red or missing, the text of the nightly issue.
    /// Exit code 1 if red.
    StabilityJoin {
        /// Folder holding the shard reports (searched recursively; the sub-folder names label them).
        #[arg(long = "in")]
        input: String,
        /// Markdown summary file.
        #[arg(long)]
        summary: Option<String>,
        /// Markdown issue text file, written only when the night is red.
        #[arg(long)]
        issue: Option<String>,
        /// How many reports there must be (a shard that never uploaded makes the night red).
        #[arg(long)]
        expect: Option<usize>,
        /// Name of the run, for the issue title and text.
        #[arg(long, default_value = "nightly soak")]
        title: String,
    },
    /// Scene file tools.
    Scene {
        #[command(subcommand)]
        command: SceneCommand,
    },
    /// List operations with their descriptions and JSON Schemas. `--brief` gives operations per
    /// group, and one line each with `--tools`.
    Ops {
        /// No schemas: alone, operations per group; with `--tools`, name, mutating flag and
        /// summary of each, a page at a time (under 2 KB instead of about 300 KB).
        #[arg(long)]
        brief: bool,
        /// Only these groups or operations (as for `mcp --tools`).
        #[arg(long, value_delimiter = ',')]
        tools: Vec<String>,
        /// With `--brief --tools`: where the page starts (`next_offset` of the page before).
        #[arg(long, default_value_t = 0)]
        offset: usize,
    },
    /// Run one operation: `sproutyard op entity_create '{"scene": "...", "components": {...}}'`.
    Op {
        name: String,
        /// Input as a JSON object (default `{}`).
        input: Option<String>,
    },
    /// AI providers: list them, show this project's choices and spending, switch one.
    Provider {
        #[command(subcommand)]
        command: ProviderCommand,
    },
    /// Generate assets from recipes (last step of the asset lookup order): plan, run, list,
    /// and approve an image for a paid 3D model (a person only).
    Generate {
        #[command(subcommand)]
        command: GenerateCommand,
    },
    /// Make a playable game from one idea (operations `game_interview`, `game_brief` and
    /// `game_make`): `sproutyard make "a 3d maze where a moth collects lanterns and avoids bats"`.
    /// On a terminal it first asks the game interview (genre, setting, player, art style, ...);
    /// elsewhere give `--answer id=value` or `--yes`.
    /// The level is proven winnable by the template's autopilot; art not found by the asset
    /// lookup order is drawn as placeholders until generated (`--generate`, or later
    /// `sproutyard generate run` in the game folder and `make --refresh`).
    Make {
        /// The game idea in plain words.
        #[arg(required_unless_present_any = ["brief", "refresh"])]
        prompt: Option<String>,
        /// Game folder (default: the title as a folder name).
        #[arg(long)]
        path: Option<String>,
        /// A brief file (marionette.brief/1) to use instead of the prompt.
        #[arg(long)]
        brief: Option<String>,
        /// A template name (the genre choices of game_interview).
        #[arg(long)]
        template: Option<String>,
        /// 2d or 3d.
        #[arg(long)]
        view: Option<String>,
        /// Generate missing art first, with the game's providers (paid ones need keys).
        #[arg(long)]
        generate: bool,
        /// Re-make the game in --path from its brief.json: new art in, tests re-pinned.
        #[arg(long, requires = "path")]
        refresh: bool,
        /// Answer an interview question up front, e.g. `--answer genre=platformer` (repeatable;
        /// ids and choices from `sproutyard op game_interview '{"prompt": "..."}'`).
        #[arg(long = "answer", value_name = "ID=VALUE")]
        answers: Vec<String>,
        /// Skip the questions still open: they keep the guesses read from the prompt.
        #[arg(long, short = 'y')]
        yes: bool,
    },
    /// Serve operations as MCP tools over stdio (the `core` groups unless `--tools` says
    /// otherwise; every other operation stays callable through `ops_call`).
    Mcp {
        /// Comma-separated operation groups or names to list: `core` (edit, run, observe,
        /// test), a group such as `pool` or `anim`, an operation name, or `all`. Default: `core`.
        #[arg(long, value_delimiter = ',')]
        tools: Vec<String>,
        /// Leave output schemas out of the tool listing (smaller context for the client).
        #[arg(long)]
        lean: bool,
    },
    /// Package a game for players (operation `package_build`, decision 0140): a folder and a
    /// zip per target with the game binary, its runtime files in one pack with prepared
    /// textures, meshes and scripts (decision 0560), licenses and a manifest. The binary plays
    /// the entry scene when started with no arguments.
    #[cfg(feature = "package")]
    Package {
        /// Game folder (holds marionette.json), e.g. games/cloudstep.
        game: Option<String>,
        /// windows-x64, linux-x64, steamdeck, steam-frame or all (repeatable; default: this
        /// machine's own).
        #[arg(long = "target")]
        targets: Vec<String>,
        /// Output folder.
        #[arg(long, default_value = "dist")]
        out: String,
        /// Do not write zips.
        #[arg(long)]
        no_zip: bool,
        /// Do not start the packaged binary for a headless check.
        #[arg(long)]
        no_smoke: bool,
        /// Build a variant from `package.variants` (release, demo, dev...).
        #[arg(long)]
        variant: Option<String>,
        /// Debug build (quick to build, slow to play).
        #[arg(long)]
        debug: bool,
        /// Keep the runtime files loose beside the binary: no pack, nothing prepared.
        #[arg(long)]
        loose: bool,
        /// List targets and what this machine can build (operation `package_targets`).
        #[arg(long)]
        list: bool,
    },
    #[cfg(feature = "audio")]
    /// Play a synth stress test through the real audio device and report glitch counters:
    /// callbacks that ran longer than the audio they made, stream underruns, dropped commands,
    /// stolen voices, clipping. Exit code 1 on any glitch, 2 if there is no audio device.
    AudioCheck {
        /// Seconds to play.
        #[arg(long, default_value_t = 8.0)]
        seconds: f64,
        /// Synth voices sounding at once (notes start at this many per second, each held 1 s).
        #[arg(long, default_value_t = 64)]
        voices: usize,
        /// Stream this WAV or OGG in a loop alongside (default: a generated music file).
        #[arg(long)]
        stream: Option<String>,
    },
    #[cfg(feature = "save")]
    /// Replay a crash folder a packaged game wrote (operation `crash_replay`): load its
    /// snapshot, feed its inputs headless and say whether the same error came back, and at
    /// which tick. Run it from the game folder, or name the scene with --scene.
    Replay {
        /// The crash folder (with `crash.json`).
        folder: String,
        /// Entry scene, relative to --project (default: the one the folder names).
        #[arg(long)]
        scene: Option<String>,
        /// Most ticks to run from the snapshot (default: up to 64 past the last tick reached).
        #[arg(long)]
        ticks: Option<u64>,
    },
    /// Write the generated reference docs (operations, components, CLI help).
    Docs {
        /// Output directory.
        #[arg(long, default_value = "docs/ai/reference")]
        out: String,
        /// Do not write; fail if the committed files differ from what the code generates.
        #[arg(long)]
        check: bool,
    },
}

#[derive(Subcommand)]
enum ProviderCommand {
    /// Every provider, the kinds it offers and whether its key is set (operation `provider_list`).
    List,
    /// Provider and model per kind, readiness, spending and cap (operation `provider_status`).
    Status,
    /// Switch one kind to a provider: `sproutyard provider use image qwen` (operation `provider_use`).
    Use {
        /// language, image or model3d.
        kind: String,
        /// Provider name, e.g. mock, claude, qwen, tripo.
        provider: String,
        /// Model name (default: the provider's default model).
        #[arg(long)]
        model: Option<String>,
    },
}

#[derive(Subcommand)]
enum GenerateCommand {
    /// What a run would do: cache hits, calls, cost, refusals (operation `generate_plan`).
    Plan {
        /// Recipe names (default: all).
        names: Vec<String>,
        #[arg(long, default_value = "assets/generated")]
        dir: String,
    },
    /// Build recipes into assets with provenance (operation `generate_run`).
    Run {
        names: Vec<String>,
        #[arg(long, default_value = "assets/generated")]
        dir: String,
        /// Use cached provider outputs only.
        #[arg(long)]
        offline: bool,
    },
    /// Recipes and the state of their outputs (operation `generate_list`).
    List {
        #[arg(long, default_value = "assets/generated")]
        dir: String,
    },
    /// Approve a generated image so a paid 3D model may be made from it. A person must type
    /// the image's name at an interactive terminal; there is no operation for this. With
    /// `--all`, every reference image under the project that still waits is listed and a
    /// person types `yes` once to approve them all.
    Approve {
        /// The image recipe to approve (not with `--all`).
        #[arg(required_unless_present = "all", conflicts_with = "all")]
        name: Option<String>,
        /// Approve every waiting reference image under the project at once.
        #[arg(long)]
        all: bool,
        #[arg(long, default_value = "assets/generated")]
        dir: String,
    },
}

#[derive(Subcommand)]
enum SceneCommand {
    /// Rewrite a scene file in canonical form.
    Fmt {
        scene: String,
        /// Do not write; fail if the file is not already canonical.
        #[arg(long)]
        check: bool,
    },
    /// Three-way merge of a scene by entity, component and field: the git merge driver
    /// (`%O %A %B`). Writes the result over OURS; exits 1 with each conflict when not clean.
    Merge {
        /// The common ancestor (`%O`).
        base: String,
        /// This branch's file (`%A`), overwritten with the result.
        ours: String,
        /// The other branch's file (`%B`).
        theirs: String,
    },
}

/// The command line definition (commands and flags), for tools and tests that check text
/// against it, such as the skills test.
pub fn command() -> clap::Command {
    use clap::CommandFactory;
    Cli::command()
}

/// The `sproutyard` tool with the built-in engine.
pub fn main() -> ExitCode {
    main_with(Engine::standard())
}

/// The `sproutyard` tool with a game's engine (its own modules and operations added with
/// [`engine_agent::EngineBuilder`]). Every command, the MCP server included, uses it.
pub fn main_with(engine: Engine) -> ExitCode {
    // A packaged game's pack is mounted before anything loads, whatever the command
    // (decision 0560); a damaged one ends the run with its error instead of a half-read game.
    if let Err(e) = packaged::mount_beside_exe() {
        eprintln!("error: {e}");
        return ExitCode::FAILURE;
    }
    // A packaged game started with no arguments plays its entry scene (decision 0140).
    if std::env::args_os().len() == 1
        && let Some(game) = packaged::find()
    {
        #[cfg(feature = "netplay")]
        if game.server {
            return main_with_args(engine, packaged::server_args(&game));
        }
        return packaged::play(&engine, &game);
    }
    // The same binary plays a replay: `<game> --replay <file> [--headless]` (decision 0573).
    let args: Vec<String> = std::env::args().skip(1).collect();
    if let [flag, file, rest @ ..] = args.as_slice()
        && flag == "--replay"
        && matches!(rest, [] | [_])
        && rest.iter().all(|a| a == "--headless")
        && let Some(game) = packaged::find()
    {
        return packaged::replay(&engine, &game, file, !rest.is_empty());
    }
    main_with_args(engine, std::env::args_os().collect())
}

/// [`main_with`] with the arguments given instead of the process's own (the first is the
/// program name). A game's binary uses it for commands of its own that end in an engine
/// command, such as one that writes a scene for a save and then runs it in a window.
pub fn main_with_args(engine: Engine, args: Vec<std::ffi::OsString>) -> ExitCode {
    // Parsing may print help and exit; nothing is held yet at that point.
    let cli = parse_args(args);
    // Tie child processes to this process and remove what crashed engine processes left
    // behind; this process's own run folder is removed on the way out (decision 0032). A
    // panic or kill skips `shutdown`; the next start's sweep covers that.
    engine_host::init();
    let _ = engine_host::run_dir();
    let code = run(cli, engine);
    engine_host::shutdown();
    code
}

/// Parse the command line on a thread with a big stack (decision 0705). In debug builds clap's
/// derived `augment_subcommands` has a stack frame near 900 KB, and Windows gives the main
/// thread 1 MB, so each new flag moved the process closer to a stack overflow. In C terms:
/// the parser's locals live in one huge frame, so it runs on its own `pthread_attr_setstacksize`
/// thread; `Cli` is owned plain data and moves back by value through the join handle.
fn parse_args(args: Vec<std::ffi::OsString>) -> Cli {
    const PARSE_STACK: usize = 16 << 20;
    // Only address space is reserved; pages are touched as used and freed at join.
    let spawned = std::thread::Builder::new()
        .name("cli-parse".into())
        .stack_size(PARSE_STACK)
        .spawn(move || Cli::parse_from(args));
    match spawned {
        Ok(handle) => match handle.join() {
            Ok(cli) => cli,
            // A parser panic already printed its message; end like a usage error.
            Err(_) => std::process::exit(2),
        },
        // No thread: tell the user, since the main stack may be too small for the parser.
        Err(e) => {
            eprintln!("error: cannot start the argument parser thread: {e}");
            std::process::exit(2)
        }
    }
}

fn run(cli: Cli, engine: Engine) -> ExitCode {
    let mut agent = Agent::with_engine(&cli.project, cli.read_only, engine.clone());
    // The agent benchmark counts an agent's calls through this file (decision 0655).
    if let Some(log) = engine_agent::bench::CallLog::from_env() {
        agent.record_calls(log);
    }
    let result = match cli.command {
        Command::Mcp { tools, lean } => {
            let options = engine_agent::mcp::McpOptions { tools, lean };
            return match engine_agent::mcp::serve_stdio(agent, &options) {
                Ok(()) => ExitCode::SUCCESS,
                Err(e) => {
                    eprintln!("{e}");
                    ExitCode::FAILURE
                }
            };
        }
        #[cfg(feature = "audio")]
        Command::AudioCheck {
            seconds,
            voices,
            stream,
        } => {
            return audio_check::run(seconds, voices, stream.as_deref(), cli.json);
        }
        Command::Docs { out, check } => docs(&agent, &out, check),
        #[cfg(feature = "netplay")]
        Command::Serve { config } => {
            serve::run(&agent, std::path::Path::new(&config)).map(|v| merge("serve", v))
        }
        #[cfg(feature = "netplay")]
        Command::Netplay { role } => match role {
            NetRole::Host {
                scene,
                bind,
                wait_for,
                wait_s,
                addr_file,
                load,
                save_dir,
                relay,
                code_file,
                session,
            } => agent.resolve(&save_dir).and_then(|dir| {
                let load = load.map(|slot| netplay::SaveSpot { dir, slot });
                netplay::host(
                    &agent,
                    netplay::HostRun {
                        scene: &scene,
                        bind: &bind,
                        wait_for,
                        wait_s,
                        addr_file: addr_file.as_deref(),
                        flags: &session,
                        serve: None,
                        plays: true,
                        load: load.as_ref(),
                        relay: relay.as_deref(),
                        code_file: code_file.as_deref(),
                    },
                )
            }),
            NetRole::Join {
                scene,
                host,
                code,
                relay,
                bind,
                vanish_at,
                wait_s,
                session,
            } => netplay::join(
                &agent,
                netplay::JoinRun {
                    scene: &scene,
                    // One of the two is there, or the arguments were refused.
                    host: code.or(host).as_deref().unwrap_or_default(),
                    relay: relay.as_deref(),
                    bind: &bind,
                    vanish_at,
                    wait_s,
                    flags: &session,
                },
            ),
        }
        .map(|v| merge("netplay", v)),
        #[cfg(feature = "save")]
        Command::Replay { folder, scene, ticks } => agent
            .call(
                "crash_replay",
                json!({ "folder": folder, "scene": scene, "ticks": ticks }),
            )
            .map(|v| merge("replay", v)),
        #[cfg(feature = "package")]
        Command::Package {
            game,
            targets,
            out,
            no_zip,
            no_smoke,
            variant,
            debug,
            loose,
            list,
        } => match (list, game) {
            (true, game) | (false, game @ None) => agent
                .call("package_targets", json!({ "game": game }))
                .map(|v| merge("package_targets", v)),
            (false, Some(game)) => agent
                .call(
                    "package_build",
                    json!({ "game": game, "targets": targets, "out": out, "archive": !no_zip,
                            "smoke": !no_smoke, "debug": debug, "variant": variant, "loose": loose }),
                )
                .map(|v| merge("package_build", v)),
        },
        Command::Ops { brief, tools, offset } => ops(&agent, brief, &tools, offset),
        Command::Op { name, input } => parse_input(input.as_deref())
            .and_then(|input| agent.call(&name, input))
            .map(|result| json!({ "ok": true, "operation": name, "result": result })),
        Command::Schema => agent
            .call("project_schema", json!({ "full": true }))
            .map(|v| v["schema"].clone()),
        Command::Validate { scene } => agent
            .call("scene_validate", json!({ "scene": scene }))
            .map(|v| merge("validate", v)),
        Command::Run {
            scene,
            headless: true,
            ticks,
            seed,
            input,
            record,
            bindings,
            settings,
            saves,
            trace,
            ask,
            ..
        } => agent
            .call(
                "scene_run",
                json!({ "scene": scene, "seed": seed, "ticks": ticks.unwrap_or(1000),
                        "input": input, "record": record, "bindings": bindings,
                        "settings": settings, "saves": saves, "trace": trace, "ask": ask }),
            )
            .map(|v| merge("run", v)),
        Command::Run {
            scene,
            headless: false,
            ticks,
            seed,
            camera,
            size,
            input,
            record,
            mute,
            saves,
            bindings,
            settings,
            trace,
            ask,
            window,
        } => {
            let scene = in_project(&cli.project, scene);
            let input = input.map(|i| in_project(&cli.project, i));
            window_mods(&agent, &scene, settings.as_deref()).and_then(|_mods| {
                render::windowed(render::WindowedRun {
                    trace: trace.as_deref(),
                    dev_overlay: true,
                    event_loop: None,
                    engine: &engine,
                    path: &scene,
                    ticks,
                    seed,
                    camera,
                    size: &size,
                    input: input.as_deref(),
                    record: record.as_deref(),
                    mute,
                    title: None,
                    saves: saves.as_deref(),
                    crash: None,
                    bindings: bindings.as_deref(),
                    settings: settings.as_deref(),
                    ask: ask.as_deref(),
                    window,
                })
            })
        }
        #[cfg(feature = "editor")]
        Command::Edit {
            scene,
            seed,
            size,
            mute,
            frames,
            watch,
        } => render::parse_size(&size).and_then(|(width, height)| {
            edit::edit(
                &mut agent,
                edit::EditRun {
                    scene: &scene,
                    seed,
                    width,
                    height,
                    mute,
                    frames,
                    watch,
                },
            )
        }),
        #[cfg(feature = "editor")]
        Command::View(ViewArgs {
            file,
            size,
            msaa,
            frames,
        }) => render::parse_size(&size).and_then(|(width, height)| {
            view::view(
                &agent,
                view::ViewRun {
                    file: &file,
                    width,
                    height,
                    msaa,
                    frames,
                },
            )
        }),
        #[cfg(feature = "studio")]
        Command::Studio(studio::StudioArgs {
            scene,
            seed,
            size,
            mute,
            frames,
            dark,
            light,
            no_live,
            focus,
            tab,
            shot,
            scale,
            ticks,
            demo,
        }) => render::parse_size(&size).and_then(|(width, height)| {
            studio::studio(
                &mut agent,
                studio::StudioRun {
                    scene: &scene,
                    seed,
                    width,
                    height,
                    mute,
                    frames,
                    dark: if dark {
                        Some(true)
                    } else if light {
                        Some(false)
                    } else {
                        None
                    },
                    live: no_live.then_some(false),
                    focus,
                    tab: tab.as_deref(),
                    shot: shot.as_deref(),
                    scale,
                    ticks,
                    demo: demo.as_deref(),
                },
            )
        }),
        Command::Screenshot {
            scene,
            ticks,
            seed,
            camera,
            size,
            out,
            msaa,
            ui_scale,
        } => agent
            .call(
                "observe_screenshot",
                json!({ "scene": scene, "ticks": ticks, "seed": seed, "camera": camera,
                        "size": size, "out": out, "msaa": msaa, "ui_scale": ui_scale }),
            )
            .map(|v| merge("screenshot", v)),
        Command::Bench {
            scene,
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
        } => render::bench(render::BenchOptions {
            engine: &engine,
            trace: trace.as_deref(),
            warmup,
            no_cull,
            in_flight: if gpu_passes { 1 } else { in_flight },
            gpu_passes,
            path: &scene,
            frames,
            seed,
            camera,
            size: size
                .as_deref()
                .unwrap_or(if headset { "2160x2160" } else { "1920x1080" }),
            msaa,
            eyes: if headset { 2 } else { eyes },
            headset,
        }),
        #[cfg(feature = "xr")]
        Command::Xr { probe: true, .. } => xr::probe(),
        #[cfg(feature = "xr")]
        Command::Xr {
            scene,
            seed,
            camera,
            msaa,
            frames,
            ticks,
            scale,
            input,
            record,
            mute,
            frame_list,
            create,
            saves,
            bindings,
            settings,
            prompts,
            create_pick,
            title_card,
            gaze,
            ..
        } => match scene {
            None => Err(engine_core::Diagnostic::error(
                "cli.no_scene",
                "sproutyard xr needs a scene (or --probe)",
            )
            .into()),
            Some(scene) => xr::run(xr::XrRun {
                engine: &engine,
                path: &scene,
                seed,
                camera,
                msaa,
                frames,
                ticks,
                scale,
                input: input.as_deref(),
                record: record.as_deref(),
                mute,
                frame_list,
                create: create.then_some(xr::Create {
                    prompts: prompts.as_deref(),
                    pick: create_pick,
                }),
                saves: saves.as_deref(),
                bindings: bindings.as_deref(),
                settings: settings.as_deref(),
                crash: None,
                title_card,
                gaze: gaze.as_deref(),
            }),
        },
        #[cfg(feature = "xr")]
        Command::Standin {
            script,
            port,
            hz,
            hold,
            wait,
            no_wait,
        } => standin::run(&script, port, hz, hold, (!no_wait).then_some(wait)),
        Command::Stability {
            suite,
            modes,
            long,
            seed,
            seeds,
            ticks,
            enforce_timing,
            shard,
            time_limit_min,
            rotate,
            inject,
            out,
        } => {
            let inject: Option<serde_json::Value> = inject.and_then(|t| serde_json::from_str(&t).ok());
            // The report file is rewritten after every run, so a cancelled job leaves one.
            let progress = std::fs::create_dir_all(&out)
                .is_ok()
                .then(|| format!("{out}/report.json"));
            let input = json!({ "suite": suite, "modes": modes, "length": if long { "long" } else { "fast" },
                                "seed": seed, "seeds": seeds, "ticks": ticks,
                                "enforce_timing": enforce_timing.then_some(true),
                                "shard": shard, "rotate": rotate, "inject": inject,
                                "time_limit_s": time_limit_min.map(|m| m * 60.0),
                                "progress_file": progress });
            let report = agent
                .call("stability_run", input)
                .and_then(|v| stability::write(&out, v));
            // A hung worker thread may still be running: report, then end the process.
            let code = match &report {
                Ok(v) if v["passed"] == true => 0,
                _ => 1,
            };
            let _ = print_result(cli.json, report);
            std::process::exit(code);
        }
        Command::DeviceCheck { dir, ticks, out } => {
            let dir = dir
                .map(std::path::PathBuf::from)
                .or_else(device_check::exe_package_dir)
                .unwrap_or_else(|| std::path::PathBuf::from(&cli.project));
            let mut checker = Agent::with_engine(&dir, false, engine.clone());
            let report = device_check::run(
                &mut checker,
                &device_check::Options {
                    dir: &dir,
                    ticks,
                    out: std::path::Path::new(&out),
                },
            );
            let code = match &report {
                Ok(v) if v["passed"] == true => 0,
                _ => 1,
            };
            let _ = print_result(cli.json, report);
            // A hung stability worker may still be running: end the process (as `stability`).
            std::process::exit(code);
        }
        Command::StabilityJoin {
            input,
            summary,
            issue,
            expect,
            title,
        } => {
            let joined = stability::join(&input, summary.as_deref(), issue.as_deref(), expect, &title);
            let code = match &joined {
                Ok(v) if v["red"] == false => 0,
                _ => 1,
            };
            let _ = print_result(cli.json, joined);
            std::process::exit(code);
        }
        Command::Provider { command } => match command {
            ProviderCommand::List => agent
                .call("provider_list", json!({}))
                .map(|v| merge("provider_list", v)),
            ProviderCommand::Status => agent
                .call("provider_status", json!({}))
                .map(|v| merge("provider_status", v)),
            ProviderCommand::Use {
                kind,
                provider,
                model,
            } => {
                let mut input = json!({ "kind": kind, "provider": provider });
                if let Some(m) = model {
                    input["model"] = json!(m);
                }
                agent
                    .call("provider_use", input)
                    .map(|v| merge("provider_use", v))
            }
        },
        Command::Make {
            prompt,
            path,
            brief,
            template,
            view,
            generate,
            refresh,
            answers,
            yes,
        } => make(
            &mut agent,
            MakeArgs {
                prompt,
                path,
                brief,
                template,
                view,
                generate,
                refresh,
                answers,
                yes,
            },
        ),
        Command::Generate { command } => match command {
            GenerateCommand::Plan { names, dir } => agent
                .call("generate_plan", json!({ "names": names, "dir": dir }))
                .map(|v| merge("generate_plan", v)),
            GenerateCommand::Run { names, dir, offline } => agent
                .call(
                    "generate_run",
                    json!({ "names": names, "dir": dir, "offline": offline }),
                )
                .map(|v| merge("generate_run", v)),
            GenerateCommand::List { dir } => agent
                .call("generate_list", json!({ "dir": dir }))
                .map(|v| merge("generate_list", v)),
            GenerateCommand::Approve { name, all, dir } => match name {
                Some(name) if !all => approve(&cli.project, &name, &dir, cli.read_only),
                _ => approve_all(&cli.project, cli.read_only),
            },
        },
        Command::Scene {
            command: SceneCommand::Fmt { scene, check: false },
        } => agent
            .call("scene_format", json!({ "scene": scene }))
            .map(|v| merge("fmt", v)),
        Command::Scene {
            command: SceneCommand::Fmt { scene, check: true },
        } => agent
            .call("scene_validate", json!({ "scene": scene }))
            .and_then(|v| {
                if v["canonical"] == true {
                    Ok(merge("fmt", json!({ "scene": scene, "changed": false })))
                } else {
                    Err(Diagnostic::error(
                        engine_core::error::codes::SCENE_NOT_CANONICAL,
                        "scene file is not in canonical form",
                    )
                    .file(&scene)
                    .fix(format!("run `sproutyard scene fmt {scene}`"))
                    .into())
                }
            }),
        Command::Scene {
            command: SceneCommand::Merge { base, ours, theirs },
        } => agent
            .call(
                "merge_scene",
                json!({ "base": base, "ours": ours, "theirs": theirs, "keep_ours": true }),
            )
            .and_then(|v| {
                let out: engine_agent::merge::MergeOutput = serde_json::from_value(v.clone())
                    .map_err(|e| Diagnostic::error(engine_agent::codes::INTERNAL, e.to_string()))?;
                let errs = engine_agent::merge::report(&out);
                if errs.0.is_empty() {
                    Ok(merge("merge", v))
                } else {
                    Err(errs)
                }
            }),
    };
    print_result(cli.json, result)
}

/// JSON for stdout: indented for a person at a terminal, one compact line when piped (an
/// agent or a script reads it; indentation only costs tokens there, decision 0061).
fn json_text(value: &Value) -> String {
    use std::io::IsTerminal;
    if std::io::stdout().is_terminal() {
        serde_json::to_string_pretty(value)
    } else {
        serde_json::to_string(value)
    }
    // A `Value` always serializes.
    .unwrap_or_default()
}

fn print_result(json_out: bool, result: Result<Value, Errors>) -> ExitCode {
    match result {
        Ok(value) => {
            let always_json = ["$schema", "operation", "operations"]
                .iter()
                .any(|k| value.get(k).is_some());
            if json_out || always_json {
                println!("{}", json_text(&value));
            } else {
                println!("{}", human(&value));
            }
            ExitCode::SUCCESS
        }
        Err(errors) => {
            if json_out {
                let out = json!({ "ok": false, "diagnostics": errors });
                println!("{}", json_text(&out));
            } else {
                eprintln!("{errors}");
            }
            ExitCode::FAILURE
        }
    }
}

/// Generated reference files: (file name, contents).
/// The CLI reference text and a fresh command for the surface file. Built on a thread with a
/// big stack: in debug builds clap's derived `Cli::command()` has a frame near 900 KB and
/// Windows gives the main thread 1 MB, the same limit as in [`parse_args`] (decision 0705). A
/// docs run that overflowed there died with no output. Both values are owned plain data and
/// move back by value through the join handle.
fn cli_reference() -> (String, clap::Command) {
    use clap::CommandFactory;
    const BUILD_STACK: usize = 16 << 20;
    let build = || {
        let fence = "```";
        let mut cli = String::from(
            "# CLI reference\n\nGENERATED by `sproutyard docs` from the CLI definition. Do not edit by hand.\n\n",
        );
        let mut cmd = Cli::command();
        cli.push_str(&format!("{fence}text\n{}\n{fence}\n\n", cmd.render_long_help()));
        for sub in cmd.get_subcommands_mut() {
            let name = sub.get_name().to_string();
            cli.push_str(&format!(
                "## `sproutyard {name}`\n\n{fence}text\n{}\n{fence}\n\n",
                sub.render_long_help()
            ));
        }
        (cli, Cli::command())
    };
    let spawned = std::thread::Builder::new()
        .name("cli-reference".into())
        .stack_size(BUILD_STACK)
        .spawn(build);
    match spawned.map(|h| h.join()) {
        Ok(Ok(both)) => both,
        // No thread, or it panicked: build here, as before (the main stack may be too small).
        _ => build(),
    }
}

fn generated(agent: &Agent) -> Vec<(&'static str, String)> {
    let (cli, surface_cmd) = cli_reference();
    // Files of parts left out of this build (cargo features) are not written.
    vec![
        ("operations.md", engine_agent::docs::operations(agent)),
        ("components.md", engine_agent::docs::components(agent)),
        #[cfg(feature = "port")]
        ("porting-map.md", engine_agent::docs::porting_map()),
        ("cli.md", cli.replace("sproutyard.exe", "sproutyard")),
        #[cfg(feature = "script")]
        ("sproutyard.d.ts", engine_agent::docs::script_typings(agent)),
        #[cfg(feature = "jobs-ts")]
        ("jobs.d.ts", engine_agent::docs::job_typings()),
        // Error codes are read from the sources under the working directory (the
        // repository root, where the docs command runs).
        (
            "surface.txt",
            surface::surface(agent, &surface_cmd, std::path::Path::new(".")),
        ),
    ]
}

/// Refuses a surface file that breaks the compatibility promise (decision 0695): an entry of
/// the committed `surface.txt` that is gone or changed with no row in `../MIGRATIONS.md`.
fn surface_check(dir: &std::path::Path, files: &[(&'static str, String)]) -> Result<(), Errors> {
    let Some((_, new)) = files.iter().find(|(name, _)| *name == "surface.txt") else {
        return Ok(());
    };
    let Ok(old) = std::fs::read_to_string(dir.join("surface.txt")) else {
        return Ok(());
    };
    let table = dir
        .parent()
        .and_then(|p| std::fs::read_to_string(p.join("MIGRATIONS.md")).ok())
        .unwrap_or_default();
    let breaks = engine_agent::docs::surface_breaks(&old.replace("\r\n", "\n"), new, &table);
    if breaks.is_empty() {
        return Ok(());
    }
    let shown: Vec<&str> = breaks.iter().take(20).map(String::as_str).collect();
    let more = breaks.len().saturating_sub(shown.len());
    Err(Diagnostic::error(
        "docs.surface_break",
        format!(
            "{} promised entries break without a migration: {}{}",
            breaks.len(),
            shown.join("; "),
            if more > 0 {
                format!("; and {more} more")
            } else {
                String::new()
            }
        ),
    )
    .fix(
        "keep the old name, or add a row per entry to docs/ai/MIGRATIONS.md plus a CHANGELOG.md line \
         (docs/ai/COMPATIBILITY.md, \"Changing a stable name\")",
    )
    .into())
}

fn docs(agent: &Agent, out: &str, check: bool) -> Result<Value, Errors> {
    let dir = std::path::Path::new(out);
    let files = generated(agent);
    surface_check(dir, &files)?;
    let mut changed = Vec::new();
    for (name, text) in files {
        let path = dir.join(name);
        let current = std::fs::read_to_string(&path)
            .unwrap_or_default()
            .replace("\r\n", "\n");
        if current == text {
            continue;
        }
        changed.push(path.to_string_lossy().replace('\\', "/"));
        if !check {
            std::fs::create_dir_all(dir)
                .and_then(|_| std::fs::write(&path, &text))
                .map_err(|e| {
                    Errors::from(Diagnostic::error(
                        engine_core::error::codes::IO_WRITE,
                        format!("cannot write {}: {e}", path.display()),
                    ))
                })?;
        }
    }
    if check && !changed.is_empty() {
        return Err(Diagnostic::error(
            "docs.stale",
            format!("generated docs are out of date: {}", changed.join(", ")),
        )
        .fix("run `sproutyard docs` and commit the result")
        .into());
    }
    Ok(json!({ "ok": true, "command": "docs", "changed": changed }))
}

#[cfg(not(feature = "generate"))]
fn approve(_: &str, _: &str, _: &str, _: bool) -> Result<Value, Errors> {
    approve_all("", false)
}

#[cfg(not(feature = "generate"))]
fn approve_all(_: &str, _: bool) -> Result<Value, Errors> {
    Err(Diagnostic::error(
        engine_agent::codes::UNKNOWN_OPERATION,
        "this build has no generation (cargo feature `generate`)",
    )
    .into())
}

/// `sproutyard ops`: the operation table, whole or brief, optionally only some groups. The
/// brief listing is paged (package AI-11, `engine_agent::listing::brief`).
fn ops(agent: &Agent, brief: bool, tools: &[String], offset: usize) -> Result<Value, Errors> {
    if brief {
        let listing = engine_agent::listing::brief(agent, tools, offset)?;
        let mut out = json!({ "ok": true });
        if let (Some(o), Value::Object(fields)) = (out.as_object_mut(), json!(listing)) {
            o.extend(fields);
        }
        return Ok(out);
    }
    let selected = engine_agent::mcp::select_operations(agent, tools)
        .map_err(|e| Errors::from(Diagnostic::error(engine_agent::codes::BAD_INPUT, e)))?;
    let list: Vec<Value> = agent
        .operations()
        .filter(|o| selected.contains(&o.name))
        .map(|o| json!(o))
        .collect();
    Ok(json!({ "ok": true, "operations": list }))
}

/// Lays the mods a windowed run's settings file enables (decision 0619) for as long as the
/// returned guard lives; refused mods are told on stderr.
fn window_mods(
    agent: &Agent,
    scene: &str,
    settings: Option<&str>,
) -> Result<Option<engine_agent::mods::RunMods>, Errors> {
    let Some(file) = settings else {
        return Ok(None);
    };
    let mods = engine_agent::mods::lay_for_scene(agent, scene, &agent.resolve(file)?)?;
    for p in &mods.problems {
        eprintln!("{p}");
    }
    Ok(Some(mods))
}

/// A windowed run reads its files itself, not through an operation, so it has to apply
/// `--project` here to agree with the headless run. A path that is not in the project is kept
/// as given: it may be written from the current folder.
fn in_project(project: &str, path: String) -> String {
    let joined = std::path::Path::new(project).join(&path);
    if project != "." && joined.is_file() {
        joined.to_string_lossy().into_owned()
    } else {
        path
    }
}

fn parse_input(input: Option<&str>) -> Result<Value, Errors> {
    match input {
        None => Ok(json!({})),
        Some(text) => serde_json::from_str(text).map_err(|e| {
            Diagnostic::error(
                engine_agent::codes::BAD_INPUT,
                format!("input is not valid JSON: {e}"),
            )
            .at(Some(e.line()), Some(e.column()))
            .fix("pass one JSON object, quoted for your shell")
            .into()
        }),
    }
}

/// `sproutyard generate approve`: a person looks at the image and types its name.
#[cfg(feature = "generate")]
fn approve(project: &str, name: &str, dir: &str, read_only: bool) -> Result<Value, Errors> {
    use engine_generate::approval;
    use std::io::{BufRead, IsTerminal, Write};
    if read_only {
        return Err(Diagnostic::error(
            engine_agent::codes::READ_ONLY,
            "approving writes a file and --read-only is set",
        )
        .into());
    }
    let root = std::path::Path::new(project);
    let target = engine_generate::Target {
        root,
        dir,
        names: &[],
    };
    let (path, file, sha) = engine_generate::approvable(&target, name)?;
    let interactive = std::io::stdin().is_terminal() && std::io::stderr().is_terminal();
    let mut confirmed = false;
    if interactive {
        eprintln!(
            "Approve {} (sha256 {}) so a paid 3D model may be made from it?",
            path.display(),
            &sha[..16]
        );
        eprint!("Look at the image first. Type its name ({name}) to approve: ");
        let _ = std::io::stderr().flush();
        let mut line = String::new();
        let _ = std::io::stdin().lock().read_line(&mut line);
        confirmed = line.trim() == name;
    }
    if !confirmed && interactive {
        return Err(Diagnostic::error(
            engine_generate::codes::APPROVAL_NEEDS_PERSON,
            "not approved: the typed name did not match",
        )
        .into());
    }
    approval::approve_by_person(&root.join(dir), name, &file, &sha, confirmed)?;
    Ok(merge(
        "generate_approve",
        json!({ "name": name, "file": file, "sha256": sha, "approval": format!("{name}{}", approval::SUFFIX) }),
    ))
}

/// `sproutyard generate approve --all`: lists every waiting reference image and approves them
/// all after a person types `yes` at an interactive terminal.
#[cfg(feature = "generate")]
fn approve_all(project: &str, read_only: bool) -> Result<Value, Errors> {
    use engine_generate::approval;
    use std::io::{BufRead, IsTerminal, Write};
    if read_only {
        return Err(Diagnostic::error(
            engine_agent::codes::READ_ONLY,
            "approving writes files and --read-only is set",
        )
        .into());
    }
    let root = std::path::Path::new(project);
    let pending = engine_generate::pending_approvals(root)?;
    if pending.is_empty() {
        return Ok(merge("generate_approve", json!({ "approved": [] })));
    }
    let interactive = std::io::stdin().is_terminal() && std::io::stderr().is_terminal();
    let mut confirmed = false;
    if interactive {
        eprintln!("These images wait for approval; each lets a paid 3D model be made from it:");
        for p in &pending {
            eprintln!("  {}/{}  (sha256 {})", p.dir, p.file, &p.sha256[..16]);
        }
        eprint!("Look at them first. Type yes to approve all {}: ", pending.len());
        let _ = std::io::stderr().flush();
        let mut line = String::new();
        let _ = std::io::stdin().lock().read_line(&mut line);
        confirmed = line.trim().eq_ignore_ascii_case("yes");
        if !confirmed {
            return Err(Diagnostic::error(
                engine_generate::codes::APPROVAL_NEEDS_PERSON,
                "not approved: the answer was not yes",
            )
            .into());
        }
    }
    for p in &pending {
        approval::approve_by_person(&root.join(&p.dir), &p.name, &p.file, &p.sha256, confirmed)?;
    }
    Ok(merge("generate_approve", json!({ "approved": pending })))
}

/// `{"ok": true, "command": ..., ...operation output}` for the shortcut commands.
/// The `sproutyard make` flags, owned by the command and moved into [`make`].
struct MakeArgs {
    prompt: Option<String>,
    path: Option<String>,
    brief: Option<String>,
    template: Option<String>,
    view: Option<String>,
    generate: bool,
    refresh: bool,
    answers: Vec<String>,
    yes: bool,
}

/// `sproutyard make`: the interview (prompt only), a brief from the prompt (or file), then
/// `game_make`.
fn make(agent: &mut Agent, args: MakeArgs) -> Result<Value, Errors> {
    let mut input = json!({ "generate": args.generate, "refresh": args.refresh });
    let mut ask = json!({});
    if let Some(file) = args.brief {
        let text = std::fs::read_to_string(&file)
            .map_err(|e| Errors::from(Diagnostic::error("io.read", format!("cannot read {file}: {e}"))))?;
        let b: Value = serde_json::from_str(&text).map_err(|e| {
            Errors::from(Diagnostic::error("agent.bad_input", format!("{file}: {e}")).file(file.clone()))
        })?;
        ask["brief"] = b;
    } else if let Some(p) = args.prompt {
        ask["prompt"] = json!(p);
    }
    if let Some(t) = args.template {
        ask["template"] = json!(t);
    }
    if let Some(v) = args.view {
        ask["view"] = json!(v);
    }
    if !args.refresh && ask.get("brief").is_none() && ask.get("prompt").is_some() {
        let (answers, skip) = interview_answers(agent, &ask, &args.answers, args.yes)?;
        ask["answers"] = Value::Object(answers);
        input["skip_interview"] = json!(skip);
    }
    let path = match args.path {
        Some(p) => p,
        None => {
            let b = agent.call("game_brief", ask.clone())?;
            slug(b["brief"]["title"].as_str().unwrap_or("game"))
        }
    };
    input["path"] = json!(path);
    if (!args.refresh || ask.get("brief").is_some())
        && let Value::Object(m) = ask
        && let Some(fields) = input.as_object_mut()
    {
        fields.extend(m);
    }
    agent.call("game_make", input).map(|v| merge("make", v))
}

/// The interview answers for a prompt-only make, and whether the person chose to skip the
/// open questions (`--yes`, or Enter on a terminal). Off a terminal, a make with no answers and
/// no `--yes` is refused with the questions listed, so a script or agent cannot skip the
/// interview by accident.
fn interview_answers(
    agent: &mut Agent,
    ask: &Value,
    pairs: &[String],
    yes: bool,
) -> Result<(serde_json::Map<String, Value>, bool), Errors> {
    use std::io::IsTerminal;
    let mut answers =
        interview::parse_pairs(pairs).map_err(|m| Errors::from(Diagnostic::error("agent.bad_input", m)))?;
    if yes {
        return Ok((answers, true));
    }
    let mut query = json!({ "prompt": ask["prompt"], "answers": answers });
    for k in ["template", "view"] {
        if let Some(v) = ask.get(k) {
            // A short string; `ask` keeps its own copy for game_brief and game_make.
            query[k] = v.clone();
        }
    }
    let iv = agent.call("game_interview", query)?;
    let open: &[Value] = iv["questions"].as_array().map_or(&[], Vec::as_slice);
    if open.is_empty() {
        return Ok((answers, false));
    }
    if std::io::stdin().is_terminal() && std::io::stderr().is_terminal() {
        let mut err = std::io::stderr();
        for n in iv["notes"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
        {
            eprintln!("note: {n}");
        }
        let replies = interview::ask(open, &mut std::io::stdin().lock(), &mut err)
            .map_err(|e| Errors::from(Diagnostic::error("io.read", format!("interview: {e}"))))?;
        answers.extend(replies);
        // The person saw every question; the ones left blank keep their guesses.
        return Ok((answers, true));
    }
    if !answers.is_empty() {
        return Ok((answers, false));
    }
    let list: Vec<String> = open
        .iter()
        .map(|q| {
            let choices: Vec<&str> = q["choices"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|c| c["value"].as_str())
                .collect();
            let id = q["id"].as_str().unwrap_or("");
            let guess = q["guess"].as_str().unwrap_or("");
            if choices.is_empty() && guess.is_empty() {
                id.to_string()
            } else if choices.is_empty() {
                format!("{id} (guess: {guess})")
            } else {
                format!("{id} ({})", choices.join("|"))
            }
        })
        .collect();
    Err(Diagnostic::error(
        "starter.interview_needed",
        format!("ask the person about the game first: {}", list.join("; ")),
    )
    .fix("pass --answer id=value for what the person said, or --yes if they asked to build without questions")
    .into())
}

/// A folder name from a title: lowercase letters and digits joined by `-`.
fn slug(title: &str) -> String {
    let s: String = title
        .to_lowercase()
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect();
    let s = s
        .split('-')
        .filter(|w| !w.is_empty())
        .collect::<Vec<_>>()
        .join("-");
    if s.is_empty() { "game".into() } else { s }
}

fn merge(command: &str, v: Value) -> Value {
    let mut out = json!({ "ok": true, "command": command });
    if let (Value::Object(o), Value::Object(m)) = (&mut out, v) {
        o.extend(m);
    }
    out
}

/// Short human text for a successful result.
fn human(value: &Value) -> String {
    let s = |k: &str| {
        value
            .get(k)
            .map(|v| v.to_string().trim_matches('"').to_string())
            .unwrap_or_default()
    };
    match value.get("command").and_then(Value::as_str) {
        Some("validate") => format!("ok: {} ({} entities)", s("scene"), s("entities")),
        Some("run") => s("state_hash"),
        Some("serve") => format!(
            "server stopped by {} at tick {}",
            s("stopped_by"),
            s("final_tick")
        ),
        Some("netplay") => format!("{} tick {} {}", s("role"), s("final_tick"), s("final_hash")),
        Some("screenshot") => format!(
            "wrote {} ({}x{}, state {})",
            s("path"),
            s("width"),
            s("height"),
            s("state_hash")
        ),
        Some("bench") => format!(
            "{} at {}x{} x{} eyes: avg {} ms, p99 {} ms, worst {} ms over {} frames \
             (median sim {} / extract {} / record {} / gpu wait {} ms; {} draw calls, {} instances, {} triangles)",
            s("gpu"),
            s("width"),
            s("height"),
            s("eyes"),
            s("avg_ms"),
            s("p99_ms"),
            s("max_ms"),
            s("frames"),
            value["phases_p50_ms"]["sim"],
            value["phases_p50_ms"]["extract"],
            value["phases_p50_ms"]["record"],
            value["phases_p50_ms"]["gpu_wait"],
            value["render"]["draw_calls"],
            value["render"]["instances"],
            value["render"]["triangles"]
        ),
        Some("stability") => stability::human(value),
        Some("device_check") => device_check::human(value),
        Some("stability_join") => stability::join_human(value),
        Some("make") => {
            let placeholders: Vec<&str> = value["assets"]
                .as_array()
                .into_iter()
                .flatten()
                .filter(|a| a["source"] == "placeholder")
                .filter_map(|a| a["slot"].as_str())
                .collect();
            let art = if placeholders.is_empty() {
                "all art in place".to_string()
            } else {
                format!(
                    "placeholders for {} (run `sproutyard generate run` in {}, then `sproutyard make --refresh --path {}`)",
                    placeholders.join(", "),
                    s("path"),
                    s("path")
                )
            };
            let wishes = value["wishes"]
                .as_str()
                .map(|w| format!("\nstill to build (asked for in the interview): {w}"))
                .unwrap_or_default();
            format!(
                "made \"{}\" ({} {}) in {}: the autopilot wins in {} s (seed {}); tests {} passed, {} failed; {}.\nplay: sproutyard run scenes/main.scene.json --project {}{wishes}",
                s("title"),
                value["view"].as_str().unwrap_or(""),
                value["template"].as_str().unwrap_or(""),
                s("path"),
                value["autoplay"]["seconds"],
                value["autoplay"]["seed"],
                s("tests_passed"),
                s("tests_failed"),
                art,
                s("path")
            )
        }
        Some("fmt") if value["changed"] == json!(true) => format!("formatted {}", s("scene")),
        Some("fmt") => format!("already canonical: {}", s("scene")),
        Some("provider_use") => format!(
            "{} now uses {} (model {}; was {}); readiness: {}",
            s("kind"),
            s("provider"),
            s("model"),
            value["previous"]["provider"].as_str().unwrap_or(""),
            s("readiness")
        ),
        Some("generate_plan") => value["steps"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|st| {
                let blocked = st["blocked"]["message"]
                    .as_str()
                    .map(|m| format!(" ({m})"))
                    .unwrap_or_default();
                format!(
                    "{}: {} via {} {}, est ${}{}",
                    st["name"].as_str().unwrap_or(""),
                    st["status"].as_str().unwrap_or(""),
                    st["provider"].as_str().unwrap_or(""),
                    st["model"].as_str().unwrap_or(""),
                    st["estimate_usd"],
                    blocked
                )
            })
            .chain([format!(
                "total est ${}; spent ${} of cap ${}",
                s("total_estimate_usd"),
                s("spent_usd"),
                value["cap"]["usd"]
            )])
            .collect::<Vec<_>>()
            .join("\n"),
        Some("generate_run") => value["built"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|b| {
                format!(
                    "{}: {} ({})",
                    b["name"].as_str().unwrap_or(""),
                    b["file"].as_str().unwrap_or(""),
                    b["how"].as_str().unwrap_or("")
                )
            })
            .chain(value["blocked"].as_array().into_iter().flatten().map(|b| {
                format!(
                    "{}: refused: {}",
                    b["name"].as_str().unwrap_or(""),
                    b["problem"]["message"].as_str().unwrap_or("")
                )
            }))
            .chain([format!("{} calls, ${} spent now", s("calls"), s("cost_usd"))])
            .collect::<Vec<_>>()
            .join("\n"),
        Some("generate_list") => value["recipes"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|r| {
                format!(
                    "{}: {} {}",
                    r["name"].as_str().unwrap_or(""),
                    r["output"].as_str().unwrap_or(""),
                    r["state"].as_str().unwrap_or("")
                )
            })
            .collect::<Vec<_>>()
            .join("\n"),
        Some("generate_approve") => format!("approved {}", s("file")),
        Some("provider_status") => value["kinds"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|k| {
                format!(
                    "{}: {} ({}), {}",
                    k["kind"].as_str().unwrap_or(""),
                    k["provider"].as_str().unwrap_or(""),
                    k["model"].as_str().unwrap_or(""),
                    k["readiness"].as_str().unwrap_or("")
                )
            })
            .chain([format!(
                "spent ${} of cap ${} ({})",
                s("spent_usd"),
                value["cap"]["usd"],
                value["cap"]["source"].as_str().unwrap_or("")
            )])
            .collect::<Vec<_>>()
            .join("\n"),
        Some("provider_list") => value["providers"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|p| {
                format!(
                    "{}: {} [{}]",
                    p["name"].as_str().unwrap_or(""),
                    p["kinds"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter_map(Value::as_str)
                        .collect::<Vec<_>>()
                        .join(", "),
                    p["readiness"].as_str().unwrap_or("")
                )
            })
            .collect::<Vec<_>>()
            .join("\n"),
        _ => value.to_string(),
    }
}

#[cfg(test)]
mod in_project_tests {
    use super::in_project;

    #[test]
    fn a_path_is_found_in_the_project_first() {
        let root = env!("CARGO_MANIFEST_DIR");
        let found = in_project(root, "Cargo.toml".into());
        assert_eq!(
            std::path::Path::new(&found),
            std::path::Path::new(root).join("Cargo.toml")
        );
        assert_eq!(in_project(root, "no-such.json".into()), "no-such.json");
        assert_eq!(in_project(".", "Cargo.toml".into()), "Cargo.toml");
    }
}
