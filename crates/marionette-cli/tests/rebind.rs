//! Player bindings and rebinding (decision 0510, roadmap INP-1), end to end:
//! - a scripted device run rebinds `jump` to K through the game's `RebindRequest`, and the
//!   next run (the real binary with `--bindings`) jumps on K and no longer on Space;
//! - a recording made before the rebind replays to the same hash after it;
//! - conflicts give `input.bind_conflict`, swap and reset work through the operations;
//! - the prompts of `examples/rebind.scene.json` change with the binding (reference images,
//!   skipped without a GPU unless `MARIONETTE_REQUIRE_GPU=1`).

use marionette_agent::{Agent, engine};
use marionette_render::assets::{decode_png, encode_png};
use marionette_render::compare::{REFERENCE_THRESHOLD, diff, within_reference_tolerance};
use marionette_render::{Gpu, Offscreen, extract};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::process::Command;

const SCENE: &str = "rebind.scene.json";
const MAP: &str = "rebind.actions.json";

fn examples() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples")
}

/// A project folder with copies of the example scene and its action map.
fn project(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("marionette-rebind-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    for f in [SCENE, MAP] {
        std::fs::copy(examples().join(f), d.join(f)).unwrap();
    }
    d
}

fn call(agent: &mut Agent, op: &str, input: Value) -> Value {
    agent
        .call(op, input.clone())
        .unwrap_or_else(|e| panic!("{op} {input} failed: {e}"))
}

fn events(list: &[(u64, &str, f32)]) -> Value {
    let e: Vec<Value> = list
        .iter()
        .map(|(t, i, v)| json!({ "tick": t, "input": i, "value": v }))
        .collect();
    json!({ "format": "marionette.input-events", "version": 1, "events": e })
}

fn write_json(path: &Path, v: &Value) {
    std::fs::write(path, serde_json::to_string_pretty(v).unwrap()).unwrap();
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

#[test]
fn a_scripted_device_rebinds_jump_and_the_next_run_uses_the_new_key() {
    let dir = project("device");
    let mut a = Agent::new(&dir, false);
    // The game's menu asks for a new jump key; a copy of the scene carries the request.
    std::fs::copy(dir.join(SCENE), dir.join("menu.scene.json")).unwrap();
    call(
        &mut a,
        "resource_set",
        json!({ "scene": "menu.scene.json", "resource": "RebindRequest",
                "value": { "action": "jump", "slot": 0, "swap": false, "reset": false } }),
    );
    // Before the rebind: Space jumps; record it for the replay check below.
    write_json(
        &dir.join("space.inputs.json"),
        &events(&[(4, "key:Space", 1.0), (5, "key:Space", 0.0)]),
    );
    let before = call(
        &mut a,
        "scene_run",
        json!({ "scene": SCENE, "ticks": 30, "input": "space.inputs.json", "record": "before.inputs.json" }),
    );
    assert_eq!(changes(&dir.join("before.inputs.json"), "jump", 1.0), [4]);

    // The scripted device: K is taken by the capture at tick 5, then jumps at tick 20; Space
    // no longer jumps at tick 30.
    write_json(
        &dir.join("device.inputs.json"),
        &events(&[
            (5, "key:KeyK", 1.0),
            (6, "key:KeyK", 0.0),
            (20, "key:KeyK", 1.0),
            (21, "key:KeyK", 0.0),
            (30, "key:Space", 1.0),
            (31, "key:Space", 0.0),
        ]),
    );
    let r = call(
        &mut a,
        "scene_run",
        json!({ "scene": "menu.scene.json", "ticks": 40, "input": "device.inputs.json",
                "record": "device-rec.inputs.json", "bindings": "player/input-bindings.json" }),
    );
    assert_eq!(r["rebind"]["answer"], 1.0, "{r}");
    assert_eq!(r["rebind"]["input"], "key:KeyK", "{r}");
    let rec = dir.join("device-rec.inputs.json");
    assert_eq!(
        changes(&rec, "jump", 1.0),
        [20],
        "the capture took the first K press"
    );
    assert_eq!(changes(&rec, "input.rebind", 1.0), [5]);
    let file: Value =
        serde_json::from_str(&std::fs::read_to_string(dir.join("player/input-bindings.json")).unwrap())
            .unwrap();
    assert_eq!(file["format"], "marionette.input-bindings");
    assert_eq!(file["actions"]["jump"]["bindings"][0]["input"], "key:KeyK");
    assert_eq!(file["actions"]["jump"]["bindings"][1]["input"], "pad:South");
    // The request was emptied on the answer's tick, in the hashed state.
    let mut sim = a.load_sim("menu.scene.json", 0).unwrap();
    engine::feed_file(&mut sim, &rec, "device-rec.inputs.json").unwrap();
    sim.run(6);
    let req = sim.world.resource::<marionette_input::RebindRequest>();
    assert!(req.action.is_empty(), "{req:?}");

    // The device run replays from its recording alone (no bindings, no host).
    let replay = call(
        &mut a,
        "scene_run",
        json!({ "scene": "menu.scene.json", "ticks": 40, "input": "device-rec.inputs.json" }),
    );
    assert_eq!(replay["state_hash"], r["state_hash"]);

    // The next run, through the real binary: K jumps, Space does not.
    let presses = events(&[
        (3, "key:KeyK", 1.0),
        (4, "key:KeyK", 0.0),
        (8, "key:Space", 1.0),
        (9, "key:Space", 0.0),
    ]);
    write_json(&dir.join("next.inputs.json"), &presses);
    let out = Command::new(env!("CARGO_BIN_EXE_marionette"))
        .current_dir(&dir)
        .args([
            "--json",
            "run",
            SCENE,
            "--headless",
            "--ticks",
            "12",
            "--input",
            "next.inputs.json",
            "--record",
            "next-rec.inputs.json",
            "--bindings",
            "player/input-bindings.json",
        ])
        .output()
        .unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stdout));
    assert_eq!(changes(&dir.join("next-rec.inputs.json"), "jump", 1.0), [3]);
    // Without --bindings the shipped map holds: Space jumps, K does nothing.
    call(
        &mut a,
        "scene_run",
        json!({ "scene": SCENE, "ticks": 12, "input": "next.inputs.json", "record": "shipped-rec.inputs.json" }),
    );
    assert_eq!(changes(&dir.join("shipped-rec.inputs.json"), "jump", 1.0), [8]);

    // A recording made before the rebind replays to the same hash after it, bindings or not.
    for bindings in [Value::Null, json!("player/input-bindings.json")] {
        let again = call(
            &mut a,
            "scene_run",
            json!({ "scene": SCENE, "ticks": 30, "input": "before.inputs.json", "bindings": bindings }),
        );
        assert_eq!(again["state_hash"], before["state_hash"]);
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn conflicts_swaps_and_resets_through_the_operations() {
    let dir = project("ops");
    let mut a = Agent::new(&dir, false);
    let b = "input-bindings.json";
    let e = a
        .call(
            "input_rebind",
            json!({ "scene": SCENE, "bindings": b, "action": "fire", "input": "key:Space" }),
        )
        .unwrap_err();
    assert_eq!(e.0[0].code, "input.bind_conflict", "{e}");
    assert!(e.0[0].message.contains("`jump`"), "{e}");
    assert!(!dir.join(b).exists(), "a refusal writes nothing");
    // Another action set does not conflict: `menu_back` also has Space.
    let r = call(
        &mut a,
        "input_rebind",
        json!({ "scene": SCENE, "bindings": b, "action": "fire", "input": "key:KeyF" }),
    );
    assert_eq!(r["answer"], 1.0);
    let r = call(
        &mut a,
        "input_rebind",
        json!({ "scene": SCENE, "bindings": b, "action": "jump", "input": "key:KeyF", "swap": true }),
    );
    assert_eq!(
        (r["answer"].as_f64(), r["other"].as_str()),
        (Some(2.0), Some("fire"))
    );
    let shown = call(
        &mut a,
        "input_bindings",
        json!({ "scene": SCENE, "bindings": b, "actions": ["jump", "fire", "quick_save", "use"] }),
    );
    let label = |name: &str| {
        shown["actions"]
            .as_array()
            .unwrap()
            .iter()
            .find(|x| x["action"] == name)
            .map(|x| x["label"].as_str().unwrap().to_string())
            .unwrap()
    };
    assert_eq!(label("jump"), "F");
    assert_eq!(label("fire"), "SPACE", "fire took jump's old key");
    assert_eq!(label("quick_save"), "CTRL+S");
    assert_eq!(label("use"), "HOLD E");
    let pad = call(
        &mut a,
        "input_bindings",
        json!({ "scene": SCENE, "bindings": b, "device": "pad", "actions": ["jump"] }),
    );
    assert_eq!(pad["actions"][0]["label"], "A");
    let e = a
        .call(
            "input_rebind",
            json!({ "scene": SCENE, "bindings": b, "action": "fly", "input": "key:KeyG" }),
        )
        .unwrap_err();
    assert_eq!(e.0[0].code, "input.bind_unknown_action");
    let r = call(
        &mut a,
        "input_bindings_reset",
        json!({ "scene": SCENE, "bindings": b, "action": "*" }),
    );
    assert_eq!(r["answer"], 3.0);
    let shown = call(
        &mut a,
        "input_bindings",
        json!({ "scene": SCENE, "bindings": b, "actions": ["jump"] }),
    );
    assert_eq!(shown["actions"][0]["label"], "SPACE");
    assert_eq!(shown["actions"][0]["changed"], false);
    // A broken player file is an error for the operations (a window reports it and plays on).
    std::fs::write(dir.join(b), "{").unwrap();
    let e = a
        .call("input_bindings", json!({ "scene": SCENE, "bindings": b }))
        .unwrap_err();
    assert_eq!(e.0[0].code, "input.bindings");
    let _ = std::fs::remove_dir_all(&dir);
}

fn gpu() -> Option<Gpu> {
    match Gpu::headless() {
        Ok(g) => Some(g),
        Err(e) if std::env::var("MARIONETTE_REQUIRE_GPU").as_deref() != Ok("1") => {
            eprintln!("skipping GPU test: {e}");
            None
        }
        Err(e) => panic!("GPU required but unavailable: {e}"),
    }
}

/// The scene's first frame with a host over `bindings` (as a window shows it).
fn render(gpu: &Gpu, dir: &Path, bindings: Option<&str>) -> Vec<u8> {
    let mut sim = engine::load_file(&dir.join(SCENE), SCENE, 1).unwrap();
    let mut host = marionette_input::host::HostBindings::new(bindings.map(|b| dir.join(b)));
    host.attach(&mut sim.world);
    assert!(host.problems.is_empty(), "{:?}", host.problems);
    sim.run(1);
    let mut off = Offscreen::new(gpu, 320, 180, 4, dir.to_path_buf());
    off.render(gpu, &extract(&sim.world), None).unwrap();
    off.read_pixels(gpu).unwrap()
}

fn matches_reference(pixels: &[u8], name: &str) {
    let path = examples().join("reference").join(name);
    if std::env::var("MARIONETTE_UPDATE_REFERENCES").as_deref() == Ok("1") {
        std::fs::write(&path, encode_png(320, 180, pixels)).unwrap();
    }
    let expected = decode_png(&std::fs::read(&path).unwrap()).unwrap();
    let d = diff(pixels, &expected.rgba, REFERENCE_THRESHOLD);
    assert!(within_reference_tolerance(&d), "{name}: {d:?}");
}

#[test]
fn prompts_change_with_the_binding() {
    let Some(gpu) = gpu() else { return };
    let dir = project("prompts");
    let shipped = render(&gpu, &dir, None);
    matches_reference(&shipped, "rebind.png");
    let mut a = Agent::new(&dir, false);
    let b = "input-bindings.json";
    call(
        &mut a,
        "input_rebind",
        json!({ "scene": SCENE, "bindings": b, "action": "jump", "input": "key:KeyK" }),
    );
    call(
        &mut a,
        "input_rebind",
        json!({ "scene": SCENE, "bindings": b, "action": "fire", "input": "key:KeyL" }),
    );
    let rebound = render(&gpu, &dir, Some(b));
    matches_reference(&rebound, "rebind-rebound.png");
    let changed = diff(&shipped, &rebound, REFERENCE_THRESHOLD);
    assert!(
        changed.over_threshold > 0.0005,
        "the two prompts changed: {changed:?}"
    );
    // The tokens draw exactly what the labels say: the same scene with the text written out.
    let text = std::fs::read_to_string(dir.join(SCENE)).unwrap();
    let written = text
        .replace("{bind:jump}", "K")
        .replace("{bind:fire}", "L")
        .replace("{bind:use}", "HOLD E")
        .replace("{bind:quick_save}", "CTRL+S");
    std::fs::write(dir.join(SCENE), written).unwrap();
    assert!(
        render(&gpu, &dir, None) == rebound,
        "tokens and written text draw the same pixels"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

/// The packaged smoke run's bindings half: the test's own CLI binary stands in for the
/// packaged one (the build itself is covered by the `package` workflow).
#[cfg(feature = "package")]
#[test]
fn the_packaged_smoke_run_keeps_bindings_across_runs() {
    let dir = project("package");
    std::fs::copy(examples().join("ui.scene.json"), dir.join("ui.scene.json")).unwrap();
    let bin = Path::new(env!("CARGO_BIN_EXE_marionette"))
        .file_name()
        .unwrap()
        .to_str()
        .unwrap()
        .to_string();
    std::fs::copy(env!("CARGO_BIN_EXE_marionette"), dir.join(&bin)).unwrap();
    assert_eq!(
        marionette_package::smoke_bindings(&dir, &bin, SCENE).unwrap(),
        "passed"
    );
    // A game without an action map has nothing to keep.
    assert_eq!(
        marionette_package::smoke_bindings(&dir, &bin, "ui.scene.json").unwrap(),
        "passed"
    );
    let _ = std::fs::remove_dir_all(&dir);
}
