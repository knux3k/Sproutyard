//! Player settings and quality presets (decisions 0610 and 0611, roadmap SHP-1), end to end:
//! - the options screen of `examples/settings.scene.json` lowers quality and music volume through
//!   its setting buttons; the file keeps both, and a second process (a restart) reads them back;
//! - the run's recording replays to the same hash without any settings file;
//! - a bad value in the file falls back to its default with one log line;
//! - the lowest and highest presets give the same state hash and different pictures (reference
//!   images, skipped without a GPU unless `SPROUTYARD_REQUIRE_GPU=1`);
//! - a settings volume lowers the offline mix;
//! - input options (decision 0689): a toggled tap is held in the recording, default options
//!   record what no options record, every option replays to the same hash, and a slowed game
//!   replays to the same hash.

use engine_agent::{Agent, engine};
use engine_render::assets::{decode_png, encode_png};
use engine_render::compare::{REFERENCE_THRESHOLD, diff, within_reference_tolerance};
use engine_render::{Gpu, Offscreen, extract};
use engine_settings::HostSettings;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::process::Command;

const SCENE: &str = "examples/settings.scene.json";

fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn tmp(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("sproutyard-settings-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn call(agent: &mut Agent, op: &str, input: Value) -> Value {
    agent
        .call(op, input.clone())
        .unwrap_or_else(|e| panic!("{op} {input} failed: {e}"))
}

fn s(p: &Path) -> String {
    p.display().to_string()
}

/// Clicks as the window sends them: the button's action for one tick.
fn clicks(list: &[(u64, &str)]) -> Value {
    let e: Vec<Value> = list
        .iter()
        .flat_map(|(t, a)| {
            [
                json!({ "tick": t, "action": a, "value": 1.0 }),
                json!({ "tick": t + 1, "action": a, "value": 0.0 }),
            ]
        })
        .collect();
    json!({ "format": "marionette.input-events", "version": 1, "events": e })
}

/// Ticks at which `action` changed to `value` in a recording file.
fn changes(path: &Path, action: &str, value: f64) -> Vec<u64> {
    let v: Value = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
    v["events"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|e| e["action"] == action && e["value"].as_f64() == Some(value))
        .map(|e| e["tick"].as_u64().unwrap())
        .collect()
}

/// The second press lands on the tick that answers the first (a dragged slider does this).
#[test]
fn a_change_asked_on_the_answer_tick_is_applied_too() {
    let dir = tmp("back-to-back");
    let file = dir.join("settings.json");
    let input = dir.join("clicks.inputs.json");
    std::fs::write(
        &input,
        clicks(&[(3, "options_low"), (4, "options_music_half")]).to_string(),
    )
    .unwrap();
    call(
        &mut Agent::new(repo(), false),
        "scene_run",
        json!({ "scene": SCENE, "ticks": 12, "input": s(&input), "settings": s(&file) }),
    );
    let saved: Value = serde_json::from_str(&std::fs::read_to_string(&file).unwrap()).unwrap();
    assert_eq!(saved["values"], json!({ "quality": "low", "volume.music": 0.5 }));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn the_options_screen_changes_quality_and_volume_and_a_restart_keeps_them() {
    let dir = tmp("ui");
    let file = dir.join("player").join("settings.json");
    let input = dir.join("clicks.inputs.json");
    let rec = dir.join("rec.inputs.json");
    std::fs::write(
        &input,
        clicks(&[(3, "options_low"), (10, "options_music_half")]).to_string(),
    )
    .unwrap();
    let mut a = Agent::new(repo(), false);
    let run = call(
        &mut a,
        "scene_run",
        json!({ "scene": SCENE, "ticks": 30, "input": s(&input), "record": s(&rec), "settings": s(&file) }),
    );
    assert_eq!(run["setting"]["key"], "volume.music", "{run}");
    assert_eq!(run["setting"]["answer"], 1.0, "{run}");
    assert!(run.get("problems").is_none(), "{run}");
    // Pressed on ticks 3 and 10, answered on the next tick; the values came with the answers.
    assert_eq!(changes(&rec, "settings.set", 1.0), [4, 11]);
    assert_eq!(changes(&rec, "settings.value", 0.5), [11]);
    let saved: Value = serde_json::from_str(&std::fs::read_to_string(&file).unwrap()).unwrap();
    assert_eq!(saved["format"], "marionette.settings");
    assert_eq!(saved["values"], json!({ "quality": "low", "volume.music": 0.5 }));

    // The request was emptied on the answer's tick, in the hashed state.
    let mut sim = a.load_sim(SCENE, 0).unwrap();
    engine::feed_file(&mut sim, &rec, "rec").unwrap();
    sim.run(12);
    assert!(
        sim.world
            .resource::<engine_settings::SettingsRequest>()
            .key
            .is_empty()
    );

    // The recording replays to the same hash with no settings file at all.
    let replay = call(
        &mut a,
        "scene_run",
        json!({ "scene": SCENE, "ticks": 30, "input": s(&rec) }),
    );
    assert_eq!(replay["state_hash"], run["state_hash"]);

    // A restart: a new process reads the file back, and a host over it opens low.
    let out = Command::new(env!("CARGO_BIN_EXE_sproutyard"))
        .current_dir(repo())
        .args([
            "--json",
            "op",
            "settings_get",
            &json!({ "settings": s(&file) }).to_string(),
        ])
        .output()
        .unwrap();
    let v: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(v["result"]["values"]["quality"], "low", "{v}");
    assert_eq!(v["result"]["values"]["volume.music"], 0.5, "{v}");
    let host = HostSettings::for_project(Some(file.clone()), &repo());
    assert_eq!(host.window().msaa, 1);
    assert!(host.volumes().contains(&("music".to_string(), 0.5)));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_bad_value_in_the_file_is_replaced_by_its_default_with_one_line() {
    let dir = tmp("bad");
    let file = dir.join("settings.json");
    std::fs::write(
        &file,
        r#"{"format":"marionette.settings","version":1,"values":{"quality":"ultra","ui_scale":1.25}}"#,
    )
    .unwrap();
    let mut a = Agent::new(repo(), false);
    let got = call(
        &mut a,
        "settings_get",
        json!({ "settings": s(&file), "keys": ["quality"] }),
    );
    assert_eq!(got["values"]["quality"], "high");
    assert_eq!(got["values"]["ui_scale"], 1.25);
    assert_eq!(got["problems"].as_array().unwrap().len(), 1, "{got}");
    assert_eq!(got["keys"][0]["choices"], json!(["low", "medium", "high"]));
    let run = call(
        &mut a,
        "scene_run",
        json!({ "scene": SCENE, "ticks": 2, "settings": s(&file) }),
    );
    assert_eq!(run["problems"].as_array().unwrap().len(), 1, "{run}");
    // The operations refuse what the file would not keep.
    for (values, code) in [
        (json!({ "quality": "ultra" }), "settings.bad_value"),
        (json!({ "volume.music": 2 }), "settings.bad_value"),
        (json!({ "fov": 90 }), "settings.unknown_key"),
    ] {
        let e = a
            .call("settings_set", json!({ "settings": s(&file), "values": values }))
            .unwrap_err();
        assert_eq!(e.0[0].code, code, "{values}");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

const OPTIONS_SCENE: &str = "examples/input-options.scene.json";

/// Device events as the window sends them: `(tick, input, value)`.
fn devices(list: &[(u64, &str, f64)]) -> Value {
    let e: Vec<Value> = list
        .iter()
        .map(|(t, i, v)| json!({ "tick": t, "input": i, "value": v }))
        .collect();
    json!({ "format": "marionette.input-events", "version": 1, "events": e })
}

/// Every input option on (decision 0689).
fn every_option() -> Value {
    json!({ "input.toggle": "*", "input.press_for_hold": true, "input.dead_zone": 0.5,
            "input.sensitivity": 3, "input.swap_sticks": true, "input.one_hand": "left" })
}

#[test]
fn with_toggle_one_tap_holds_and_every_option_replays_to_the_same_hash() {
    let dir = tmp("toggle");
    let (toggle, all) = (dir.join("toggle.json"), dir.join("all.json"));
    let (input, rec) = (dir.join("taps.inputs.json"), dir.join("rec.inputs.json"));
    std::fs::write(
        &input,
        devices(&[(2, "key:KeyC", 1.0), (4, "key:KeyC", 0.0), (6, "key:KeyD", 1.0)]).to_string(),
    )
    .unwrap();
    let mut a = Agent::new(repo(), false);
    call(
        &mut a,
        "settings_set",
        json!({ "settings": s(&toggle), "values": { "input.toggle": "crouch" } }),
    );
    call(
        &mut a,
        "settings_set",
        json!({ "settings": s(&all), "values": every_option() }),
    );
    let run = call(
        &mut a,
        "scene_run",
        json!({ "scene": OPTIONS_SCENE, "ticks": 30, "input": s(&input), "record": s(&rec), "settings": s(&toggle) }),
    );
    // One tap: pressed at tick 2 and still held in the recording after the key came up.
    assert_eq!(changes(&rec, "crouch", 1.0), [2]);
    assert!(changes(&rec, "crouch", 0.0).is_empty(), "never released");
    assert_eq!(changes(&rec, "move_x", 1.0), [6]);
    // The options are not in the hash: the recording replays to the same hash with no
    // settings and with every option on.
    for settings in [None, Some(&all)] {
        let mut replay = json!({ "scene": OPTIONS_SCENE, "ticks": 30, "input": s(&rec) });
        if let Some(f) = settings {
            replay["settings"] = json!(s(f));
        }
        let replay = call(&mut a, "scene_run", replay);
        assert_eq!(replay["state_hash"], run["state_hash"], "{settings:?}");
    }
    // With no device input, every option on hashes as no options at all.
    let plain = call(
        &mut a,
        "scene_run",
        json!({ "scene": OPTIONS_SCENE, "ticks": 30 }),
    );
    let options = call(
        &mut a,
        "scene_run",
        json!({ "scene": OPTIONS_SCENE, "ticks": 30, "settings": s(&all) }),
    );
    assert_eq!(options["state_hash"], plain["state_hash"]);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn default_input_options_give_the_recordings_of_today() {
    let dir = tmp("defaults");
    let file = dir.join("settings.json");
    let input = dir.join("play.inputs.json");
    std::fs::write(
        &input,
        devices(&[
            (1, "key:KeyC", 1.0),
            (3, "key:KeyC", 0.0),
            (4, "key:KeyE", 1.0),
            (5, "axis:LeftStickX", 0.1),
            (6, "axis:LeftStickX", 0.7),
            (7, "axis:MouseX", 0.4),
            (8, "axis:MouseX", 0.0),
            (25, "key:KeyE", 0.0),
        ])
        .to_string(),
    )
    .unwrap();
    let mut a = Agent::new(repo(), false);
    // Every input key written at its default.
    call(
        &mut a,
        "settings_set",
        json!({ "settings": s(&file), "values": { "input.toggle": "", "input.press_for_hold": false,
            "input.dead_zone": 0, "input.sensitivity": 1, "input.swap_sticks": false,
            "input.one_hand": "off", "game_speed": 1 } }),
    );
    let mut texts = Vec::new();
    for settings in [None, Some(&file)] {
        let rec = dir.join(format!("rec-{}.inputs.json", texts.len()));
        let mut run = json!({ "scene": OPTIONS_SCENE, "ticks": 30, "input": s(&input), "record": s(&rec) });
        if let Some(f) = settings {
            run["settings"] = json!(s(f));
        }
        let out = call(&mut a, "scene_run", run);
        texts.push((std::fs::read_to_string(&rec).unwrap(), out["state_hash"].clone()));
    }
    assert_eq!(texts[0], texts[1]);
    assert_eq!(changes(&dir.join("rec-0.inputs.json"), "use", 1.0), [19]);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_slowed_game_replays_to_the_same_hash() {
    let dir = tmp("speed");
    let file = dir.join("settings.json");
    let rec = dir.join("rec.inputs.json");
    let mut a = Agent::new(repo(), false);
    call(
        &mut a,
        "settings_set",
        json!({ "settings": s(&file), "values": { "game_speed": 0.5 } }),
    );
    let run = call(
        &mut a,
        "scene_run",
        json!({ "scene": OPTIONS_SCENE, "ticks": 60, "record": s(&rec), "settings": s(&file) }),
    );
    // The speed entered as recorded input on the first tick and drove CORE-1's scale.
    assert_eq!(changes(&rec, "time.speed", 0.5), [0]);
    let mut sim = a.load_sim(OPTIONS_SCENE, 0).unwrap();
    engine::feed_file(&mut sim, &rec, "rec").unwrap();
    sim.run(60);
    assert_eq!(sim.world.resource::<engine_core::time::TimeControl>().scale, 0.5);
    let replay = call(
        &mut a,
        "scene_run",
        json!({ "scene": OPTIONS_SCENE, "ticks": 60, "input": s(&rec) }),
    );
    assert_eq!(replay["state_hash"], run["state_hash"]);
    // A game that does not allow it gets no speed: nothing is recorded.
    let other = dir.join("other.inputs.json");
    call(
        &mut a,
        "scene_run",
        json!({ "scene": SCENE, "ticks": 5, "record": s(&other), "settings": s(&file) }),
    );
    assert!(changes(&other, "time.speed", 0.5).is_empty());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_settings_volume_lowers_the_offline_mix() {
    let dir = tmp("volume");
    let file = dir.join("settings.json");
    let mut a = Agent::new(repo(), false);
    let render = |a: &mut Agent, settings: Option<&Path>| {
        let mut input = json!({ "scene": "examples/blend-and-sound.scene.json", "seed": 1, "ticks": 120 });
        if let Some(f) = settings {
            input["settings"] = json!(s(f));
        }
        call(a, "audio_render", input)
    };
    let full = render(&mut a, None);
    call(
        &mut a,
        "settings_set",
        json!({ "settings": s(&file), "values": { "volume.master": 0.5 } }),
    );
    let half = render(&mut a, Some(&file));
    let rms = |r: &Value| r["report"]["left"]["rms"].as_f64().unwrap();
    let ratio = rms(&half) / rms(&full);
    assert!((ratio - 0.5).abs() < 0.02, "rms ratio {ratio}: {full} {half}");
    // Defaults change nothing: the same bytes as without a file.
    call(
        &mut a,
        "settings_set",
        json!({ "settings": s(&file), "values": { "volume.master": 1 } }),
    );
    assert_eq!(render(&mut a, Some(&file))["hash"], full["hash"]);
    let _ = std::fs::remove_dir_all(&dir);
}

fn gpu() -> Option<Gpu> {
    match Gpu::headless() {
        Ok(g) => Some(g),
        Err(e) if std::env::var("SPROUTYARD_REQUIRE_GPU").as_deref() != Ok("1") => {
            eprintln!("skipping GPU test: {e}");
            None
        }
        Err(e) => panic!("GPU required but unavailable: {e}"),
    }
}

/// The scene after 30 ticks of `clicks` with a host on `quality` (None: no host): its hash
/// and its picture at 320x180.
fn frame(gpu: &Gpu, quality: Option<&str>) -> (String, Vec<u8>) {
    let mut sim = engine::load_file(&repo().join(SCENE), SCENE, 1).unwrap();
    let mut events = Vec::new();
    for t in [5, 6] {
        events.push(engine_input::InputEvent {
            tick: t,
            input: Some("key:KeyW".into()),
            action: None,
            value: if t == 5 { 1.0 } else { 0.0 },
            ..engine_input::InputEvent::default()
        });
    }
    engine_input::feed(&mut sim.world, &events).unwrap();
    let mut msaa = 4;
    if let Some(q) = quality {
        let mut host = HostSettings::open(None, Vec::new());
        host.settings.set("quality", &json!(q)).unwrap();
        host.attach(&mut sim.world);
        msaa = host.window().msaa;
        // The highest preset leaves the scene's looks as made: nothing to lay over them.
        let laid = sim
            .world
            .contains_resource::<engine_core::quality::QualityOverrides>();
        assert_eq!(laid, q != "high");
    }
    sim.run(30);
    let mut off = Offscreen::new(gpu, 320, 180, msaa, repo().join("examples"));
    off.render(gpu, &extract(&sim.world), None).unwrap();
    (sim.state_hash(), off.read_pixels(gpu).unwrap())
}

fn matches_reference(pixels: &[u8], name: &str) {
    let path = repo().join("examples/reference").join(name);
    if std::env::var("SPROUTYARD_UPDATE_REFERENCES").as_deref() == Ok("1") {
        std::fs::write(&path, encode_png(320, 180, pixels)).unwrap();
    }
    let expected = decode_png(&std::fs::read(&path).unwrap()).unwrap();
    let d = diff(pixels, &expected.rgba, REFERENCE_THRESHOLD);
    assert!(within_reference_tolerance(&d), "{name}: {d:?}");
}

#[test]
fn presets_keep_the_hash_and_change_the_picture() {
    let Some(gpu) = gpu() else { return };
    let (plain_hash, plain) = frame(&gpu, None);
    let (low_hash, low) = frame(&gpu, Some("low"));
    let (high_hash, high) = frame(&gpu, Some("high"));
    assert_eq!(low_hash, plain_hash);
    assert_eq!(high_hash, plain_hash);
    // The text differs (`{setting:quality}` is drawn only with a host), not the looks.
    assert!(plain != high);
    matches_reference(&low, "settings-low.png");
    matches_reference(&high, "settings-high.png");
    let d = diff(&low, &high, REFERENCE_THRESHOLD);
    assert!(d.over_threshold > 0.002, "the presets look different: {d:?}");
}

/// The packaged smoke run's settings part: the test's own CLI binary stands in for the
/// packaged one (the build itself is covered by the `package` workflow).
#[cfg(feature = "package")]
#[test]
fn the_packaged_smoke_run_keeps_settings_across_runs() {
    let dir = tmp("package");
    let bin = Path::new(env!("CARGO_BIN_EXE_sproutyard"))
        .file_name()
        .unwrap()
        .to_str()
        .unwrap()
        .to_string();
    std::fs::copy(env!("CARGO_BIN_EXE_sproutyard"), dir.join(&bin)).unwrap();
    assert_eq!(engine_package::smoke_settings(&dir, &bin).unwrap(), "passed");
    let _ = std::fs::remove_dir_all(&dir);
}
