//! Crash folders that replay (decision 0612, package SHP-2). A test game whose module panics
//! when the `boom` action is pressed runs the way a packaged game does (live inputs queued
//! between ticks, the keeper called once per frame); the folder it leaves is replayed by
//! `crash_replay`, which must hit the same panic at the same tick. A folder written on Linux
//! is kept under `tests/fixtures/crash-fuse/` and replayed on every platform CI runs.

#![cfg(feature = "save")]

use bevy_ecs::prelude::*;
use bevy_reflect::Reflect;
use marionette_agent::crash::{CrashInfo, CrashKeeper, KEEP};
use marionette_agent::{Agent, Engine, engine};
use marionette_core::actions::ActionState;
use marionette_core::{Module, Registry, Stage};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

/// The fuse folds every tick's `add` value into `sum`, so a replay that missed an input
/// would panic with another sum (or not at all).
#[derive(Component, Reflect, Debug, Clone, Default, PartialEq)]
pub struct Fuse {
    pub sum: u64,
}

fn fuse_tick(actions: Res<ActionState>, mut fuses: Query<&mut Fuse>) {
    let add = actions.values.get("add").copied().unwrap_or(0.0);
    let boom = actions.values.get("boom").copied().unwrap_or(0.0);
    for mut f in &mut fuses {
        f.sum = f.sum.wrapping_mul(31).wrapping_add(1 + (add * 7.0) as u64) % 1_000_000_007;
        if boom > 0.0 {
            // The planted crash this test is about.
            #[allow(clippy::panic)]
            {
                panic!("fuse blew at sum {}", f.sum);
            }
        }
    }
}

struct FuseModule;

impl Module for FuseModule {
    fn name(&self) -> &'static str {
        "fuse"
    }
    fn register(&self, registry: &mut Registry) {
        registry.register_component::<Fuse>();
    }
    fn add_systems(&self, schedule: &mut Schedule) {
        schedule.add_systems(fuse_tick.in_set(Stage::Logic));
    }
}

fn fuse_engine() -> Engine {
    Engine::builder().module(FuseModule).build().expect("engine")
}

const SCENE: &str = "fuse.scene.json";

/// A game folder with the fuse scene and its action map.
fn game_dir(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("marionette-crash-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).expect("temp dir");
    let scene = json!({
        "format": "marionette.scene", "version": 1,
        "resources": { "InputConfig": { "action_map": "fuse.actions.json" } },
        "entities": [ { "id": 1, "name": "fuse", "components": { "Fuse": { "sum": 0 } } } ]
    });
    std::fs::write(d.join(SCENE), serde_json::to_string_pretty(&scene).unwrap()).unwrap();
    let map = json!({
        "format": "marionette.input-map", "version": 1,
        "actions": {
            "add": { "bindings": [ { "input": "key:KeyA" } ] },
            "boom": { "bindings": [ { "input": "key:KeyB" } ] }
        }
    });
    std::fs::write(
        d.join("fuse.actions.json"),
        serde_json::to_string_pretty(&map).unwrap(),
    )
    .unwrap();
    d
}

/// Key changes the "player" makes: (tick, key, value). `KeyB` at 237 blows the fuse.
const PRESSES: &[(u64, &str, f32)] = &[
    (10, "key:KeyA", 1.0),
    (31, "key:KeyA", 0.0),
    (120, "key:KeyA", 1.0),
    (161, "key:KeyA", 0.0),
    (200, "key:KeyA", 1.0),
    (237, "key:KeyB", 1.0),
];

/// Plays the game like the window does (4 ticks a frame) until it panics; writes the crash
/// folder. Returns the folder, the tick being stepped when it panicked, and the message.
fn crash_once(game: &Path, crashes: &Path) -> (PathBuf, u64, String) {
    let engine = fuse_engine();
    marionette_agent::crash::catch_panics();
    let mut sim = engine.load_file(&game.join(SCENE), SCENE, 7).expect("scene");
    let info = CrashInfo::new("fuse", Some(3), b"{\"manifest\":true}", SCENE, 7);
    let mut keeper = CrashKeeper::new(&engine, crashes, &game.join("logs"), info).expect("keeper");
    keeper.set_every(50);
    keeper.set_gpu("Test Adapter (Vulkan)");
    let reporter = keeper.reporter();
    let mut next = 0;
    let (tick, note) = 'run: loop {
        for _ in 0..4 {
            let tick = sim.tick();
            while next < PRESSES.len() && PRESSES[next].0 == tick {
                let (_, key, value) = PRESSES[next];
                engine::queue_live(&mut sim, tick, key, false, value).expect("queue");
                keeper.input(tick, key, false, value);
                next += 1;
            }
            let stepped = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| sim.step()));
            if stepped.is_err() {
                let note = marionette_agent::crash::take_panic().expect("the hook noted the panic");
                break 'run (tick, note);
            }
        }
        keeper.after_ticks(&mut sim, &[]);
    };
    // The window run unwinds here: the keeper's writer finishes its snapshot as it drops.
    drop(keeper);
    let folder = reporter
        .write("panic", &note.message, note.location.as_deref())
        .expect("folder");
    (folder, tick, note.message)
}

fn call(agent: &mut Agent, op: &str, input: Value) -> Value {
    agent
        .call(op, input.clone())
        .unwrap_or_else(|e| panic!("{op} {input}: {}", serde_json::to_string(&e).unwrap()))
}

#[test]
fn a_crash_folder_replays_to_the_same_panic_at_the_same_tick() {
    let game = game_dir("replay");
    let crashes = game.join("crashes");
    let (folder, tick, message) = crash_once(&game, &crashes);
    assert!(message.starts_with("fuse blew at sum "), "{message}");
    for f in ["crash.json", "inputs.json", "log.txt", "snapshot.msave"] {
        assert!(folder.join(f).is_file(), "{f} missing");
    }
    let crash: Value =
        serde_json::from_str(&std::fs::read_to_string(folder.join("crash.json")).unwrap()).unwrap();
    assert_eq!(crash["kind"], "panic");
    assert_eq!(crash["info"]["gpu"], "Test Adapter (Vulkan)");
    let snap = crash["snapshot_tick"].as_u64().expect("a snapshot was written");
    assert!(snap > 0 && snap <= tick, "snapshot {snap}, crash {tick}");

    let mut agent = Agent::with_engine(&game, true, fuse_engine());
    let out = call(
        &mut agent,
        "crash_replay",
        json!({ "folder": folder.display().to_string() }),
    );
    assert_eq!(out["reproduced"], true, "{out}");
    assert_eq!(out["tick"], tick, "{out}");
    assert_eq!(out["error"], message.as_str(), "{out}");
    assert!(
        out["location"].as_str().unwrap_or("").contains("crash_replay.rs"),
        "{out}"
    );
    assert!(
        out.to_string().len() < 2048,
        "bounded output: {}",
        out.to_string().len()
    );
    // The snapshot is a save slot, so the state tools read the folder as it is.
    let hashes = call(
        &mut agent,
        "state_hashes",
        json!({ "save": "snapshot", "dir": folder.display().to_string() }),
    );
    assert_eq!(hashes["tick"], crash["snapshot_tick"], "{hashes}");

    // Without its inputs the same folder does not reach the panic.
    std::fs::write(
        folder.join("inputs.json"),
        "{\"format\":\"marionette.input-events\",\"version\":1,\"events\":[]}",
    )
    .unwrap();
    let out = call(
        &mut agent,
        "crash_replay",
        json!({ "folder": folder.display().to_string() }),
    );
    assert_eq!(out["reproduced"], false, "{out}");
    let _ = std::fs::remove_dir_all(&game);
}

#[test]
fn a_crash_folder_holds_no_absolute_path_or_name() {
    let game = game_dir("private");
    let crashes = game.join("crashes");
    let (folder, _, _) = crash_once(&game, &crashes);
    let mut words = marionette_host::private_words();
    words.push(game.display().to_string());
    for entry in std::fs::read_dir(&folder).unwrap() {
        let path = entry.unwrap().path();
        let text = String::from_utf8_lossy(&std::fs::read(&path).unwrap()).into_owned();
        for w in &words {
            assert!(!text.contains(w.as_str()), "{} holds `{w}`", path.display());
        }
        let scrubbed = marionette_host::scrub_with(&text, &[]);
        assert_eq!(scrubbed, text, "{} holds an absolute path", path.display());
    }
    let _ = std::fs::remove_dir_all(&game);
}

#[test]
fn folders_and_logs_stay_bounded_after_1000_runs() {
    let game = game_dir("bounds");
    let crashes = game.join("crashes");
    let logs = game.join("logs");
    let engine = fuse_engine();
    for i in 0..1000 {
        let info = CrashInfo::new("fuse", None, b"{}", SCENE, 1);
        let mut keeper = CrashKeeper::new(&engine, &crashes, &logs, info).expect("keeper");
        keeper.log(&format!("run {i} {}", "x".repeat(900)));
        let reporter = keeper.reporter();
        drop(keeper);
        reporter
            .write("error", "the window could not open", None)
            .expect("folder");
    }
    let folders = std::fs::read_dir(&crashes)
        .unwrap()
        .filter(|e| {
            e.as_ref()
                .unwrap()
                .file_name()
                .to_string_lossy()
                .starts_with("crash-")
        })
        .count();
    assert_eq!(folders, KEEP);
    let files: Vec<_> = std::fs::read_dir(&logs).unwrap().map(|e| e.unwrap()).collect();
    assert_eq!(files.len(), 2, "log and one older log");
    for f in files {
        assert!(f.metadata().unwrap().len() <= marionette_host::RollingLog::MAX_BYTES);
    }
    let _ = std::fs::remove_dir_all(&game);
}

/// The folder in `tests/fixtures/crash-fuse/` was written on Linux; every CI platform must
/// replay it to the same panic. Regenerate with `MARIONETTE_BLESS=1` after a change to the
/// fuse game or the save format.
#[test]
fn a_folder_from_another_platform_replays() {
    let fixture = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/crash-fuse");
    let game = game_dir("fixture");
    if std::env::var_os("MARIONETTE_BLESS").is_some() {
        let (folder, _, _) = crash_once(&game, &game.join("crashes"));
        let _ = std::fs::remove_dir_all(&fixture);
        std::fs::create_dir_all(&fixture).unwrap();
        for f in ["crash.json", "inputs.json", "log.txt", "snapshot.msave"] {
            std::fs::copy(folder.join(f), fixture.join(f)).unwrap();
        }
    }
    let mut agent = Agent::with_engine(&game, true, fuse_engine());
    let out = call(
        &mut agent,
        "crash_replay",
        json!({ "folder": fixture.display().to_string() }),
    );
    assert_eq!(out["reproduced"], true, "{out}");
    assert_eq!(out["expected"]["platform"], "linux-x86_64", "{out}");
    assert_eq!(out["tick"], 237, "{out}");
    let _ = std::fs::remove_dir_all(&game);
}
