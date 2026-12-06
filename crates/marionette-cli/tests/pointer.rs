//! The pointer in the world (decision 0512, roadmap INP-2), end to end through the operations:
//! - a script clicks cubes through `engine.pointer`, `engine.screenRay` and `engine.raycast`
//!   from recorded input, and finds a cube on the screen with `engine.worldToScreen`;
//! - the window's pointer feed at two window sizes gives the same events, and so the same
//!   hash, and the run's recording replays to it;
//! - a split-screen view takes the pointer inside its rectangle.
#![cfg(feature = "script")]

use marionette_agent::Agent;
use marionette_render::screen_pointer::{PointerFeed, ScreenPress};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

const SCRIPT: &str = r#"export function update(self: Entity): void {
  const p = engine.pointer;
  if (engine.justPressed("click") && p.inside) {
    const ray = engine.screenRay(p.x, p.y);
    const hit = ray ? engine.raycast(ray.origin, ray.direction, 100) : null;
    const name = hit ? hit.entity.name : null;
    self.state.clicked = [...(self.state.clicked ?? []), name];
    engine.emit("clicked", { name, x: p.x, y: p.y, aspect: engine.screen.aspect });
  }
  if (engine.tick === 2) {
    engine.emit("screen", { right: engine.worldToScreen({ x: 3, y: 0, z: 0 }), pointer: p });
  }
}
"#;

fn call(agent: &mut Agent, op: &str, input: Value) -> Value {
    agent
        .call(op, input.clone())
        .unwrap_or_else(|e| panic!("{op} {input} failed: {e}"))
}

fn xform(x: f64, y: f64, z: f64) -> Value {
    json!({ "translation": { "x": x, "y": y, "z": z }, "rotation": { "x": 0, "y": 0, "z": 0, "w": 1 },
            "scale": { "x": 1, "y": 1, "z": 1 } })
}

fn cube(id: u64, name: &str, x: f64) -> Value {
    json!({ "id": id, "name": name, "components": {
        "Transform": xform(x, 0.0, 0.0),
        "Collider": { "shape": { "Cuboid": { "half_extents": { "x": 1, "y": 1, "z": 1 } } },
                      "friction": 0.5, "restitution": 0.0, "density": 1.0, "sensor": false } } })
}

fn camera(id: u64, x: f64, view: Option<Value>) -> Value {
    let mut c = json!({ "id": id, "name": format!("camera-{id}"), "components": {
        "Camera": { "clear_color": { "r": 0, "g": 0, "b": 0, "a": 1 },
                    "projection": { "Perspective": { "fov_y_degrees": 60.0, "near": 0.1, "far": 100.0 } } },
        "Transform": xform(x, 0.0, 10.0) } });
    if let Some(v) = view {
        c["components"]["CameraView"] = v;
    }
    c
}

/// A project: a camera at z = 10 looking down -Z, cubes `left` (x = -3) and `right` (x = 3),
/// and a clicker running the script. `cameras` replaces the one camera.
fn project(tag: &str, cameras: Vec<Value>) -> PathBuf {
    let d = std::env::temp_dir().join(format!("marionette-pointer-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    std::fs::write(d.join("click.ts"), SCRIPT).unwrap();
    let map = json!({ "format": "marionette.input-map", "version": 1,
                      "actions": { "click": { "bindings": [ { "input": "mouse:Left" } ] } } });
    std::fs::write(d.join("click.actions.json"), map.to_string()).unwrap();
    let mut entities = vec![
        cube(3, "left", -3.0),
        cube(4, "right", 3.0),
        json!({ "id": 10, "name": "clicker", "components": { "Script": { "path": "click.ts" } } }),
    ];
    entities.extend(cameras);
    let scene = json!({
        "format": "marionette.scene", "version": 1,
        "resources": {
            "FixedStep": { "dt": 0.016666668 },
            "InputConfig": { "action_map": "click.actions.json" },
            "PhysicsSettings": { "gravity": { "x": 0.0, "y": 0.0, "z": 0.0 }, "mode": "Dim3" }
        },
        "entities": entities
    });
    std::fs::write(
        d.join("click.scene.json"),
        serde_json::to_string_pretty(&scene).unwrap(),
    )
    .unwrap();
    d
}

/// What the window sends for a cursor at fractions (`fx`, `fy`) of a `w` x `h` window at each
/// tick, through the same `PointerFeed` the window uses, then clicks at the given ticks.
fn window_events(w: f32, h: f32, moves: &[(u64, f32, f32)], clicks: &[u64]) -> Value {
    let world = bevy_ecs::world::World::new();
    let mut feed = PointerFeed::default();
    let press = ScreenPress::default();
    let mut events = Vec::new();
    for (tick, fx, fy) in moves {
        for (name, value) in feed.frame(&world, &press, (fx * w, fy * h, w, h), true, None) {
            events.push(json!({ "tick": tick, "action": name, "value": value }));
        }
    }
    for tick in clicks {
        events.push(json!({ "tick": tick, "input": "mouse:Left", "value": 1.0 }));
        events.push(json!({ "tick": tick + 1, "input": "mouse:Left", "value": 0.0 }));
    }
    events.sort_by_key(|e| e["tick"].as_u64());
    json!({ "format": "marionette.input-events", "version": 1, "events": events })
}

/// Runs the scene with `input` for 40 ticks: the state hash and the script's events of `kind`,
/// writing the run's recording to `record` when given.
fn run(d: &Path, input: &str, record: Option<&str>, kind: &str) -> (String, Vec<Value>) {
    let mut a = Agent::new(d, false);
    let s = call(
        &mut a,
        "session_start",
        json!({ "scene": "click.scene.json", "seed": 1, "ticks": 40, "input": input }),
    );
    let id = s["session"].as_str().unwrap().to_string();
    let errors = call(
        &mut a,
        "observe_events",
        json!({ "session": id, "kind": "script_error" }),
    );
    assert_eq!(errors["events"], json!([]), "script errors");
    if let Some(path) = record {
        call(
            &mut a,
            "session_record_save",
            json!({ "session": id, "path": path }),
        );
    }
    let got = call(
        &mut a,
        "observe_events",
        json!({ "session": id, "kind": kind, "limit": 100 }),
    )["events"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| e["detail"].clone())
        .collect();
    (s["state_hash"].as_str().unwrap().to_string(), got)
}

#[test]
fn a_script_clicks_cubes_through_the_pointer_and_another_window_size_gives_the_same_hash() {
    let d = project("click", vec![camera(1, 0.0, None)]);
    // Where `right` shows: worldToScreen with the window's 2:1 aspect.
    let screen = window_events(1200.0, 600.0, &[(1, 0.5, 0.5)], &[]);
    std::fs::write(d.join("probe.inputs.json"), screen.to_string()).unwrap();
    let (_, shown) = run(&d, "probe.inputs.json", None, "screen");
    let right = &shown[0]["right"];
    let rx = right["x"].as_f64().unwrap() as f32;
    // tan(30 degrees) * 10 m * 2 = 11.55 m half width: 3 m right is 0.630 across.
    assert!((rx - 0.6299).abs() < 1e-3, "{shown:?}");
    assert!((right["y"].as_f64().unwrap() - 0.5).abs() < 1e-6 && right["inFront"] == true);
    assert_eq!(shown[0]["pointer"]["inside"], true);

    // Click right, then left (mirrored), then the empty middle; two window sizes, one aspect.
    let moves = [(1, rx, 0.5), (12, 1.0 - rx, 0.5), (24, 0.5, 0.9)];
    let clicks = [5, 16, 28];
    let mut hashes = Vec::new();
    for (i, (w, h)) in [(1200.0, 600.0), (600.0, 300.0)].into_iter().enumerate() {
        let file = format!("window{i}.inputs.json");
        std::fs::write(d.join(&file), window_events(w, h, &moves, &clicks).to_string()).unwrap();
        let rec = format!("rec{i}.inputs.json");
        let (hash, clicked) = run(&d, &file, Some(&rec), "clicked");
        let names: Vec<&Value> = clicked.iter().map(|c| &c["name"]).collect();
        assert_eq!(
            names,
            [&json!("right"), &json!("left"), &Value::Null],
            "{clicked:?}"
        );
        assert!((clicked[0]["aspect"].as_f64().unwrap() - 2.0).abs() < 1e-6);
        // The recording alone replays to the same hash.
        let (again, _) = run(&d, &rec, None, "clicked");
        assert_eq!(again, hash, "replay of {rec}");
        hashes.push(hash);
    }
    assert_eq!(hashes[0], hashes[1], "same recording at another window size");
    let _ = std::fs::remove_dir_all(&d);
}

#[test]
fn a_split_screen_view_takes_the_pointer_inside_its_rectangle() {
    // Two views side by side, each camera 6 m apart; the right view's camera is over `right`.
    let half = |x: f64| json!({ "order": 0, "rect": { "x": x, "y": 0.0, "width": 0.5, "height": 1.0 } });
    let d = project(
        "split",
        vec![camera(1, -3.0, Some(half(0.0))), camera(2, 3.0, Some(half(0.5)))],
    );
    // The centre of each half looks straight at the cube under its camera.
    let moves = [(1, 0.75, 0.5), (12, 0.25, 0.5)];
    std::fs::write(
        d.join("split.inputs.json"),
        window_events(1600.0, 450.0, &moves, &[5, 16]).to_string(),
    )
    .unwrap();
    let (_, clicked) = run(&d, "split.inputs.json", None, "clicked");
    let names: Vec<&Value> = clicked.iter().map(|c| &c["name"]).collect();
    assert_eq!(names, [&json!("right"), &json!("left")], "{clicked:?}");
    let _ = std::fs::remove_dir_all(&d);
}
