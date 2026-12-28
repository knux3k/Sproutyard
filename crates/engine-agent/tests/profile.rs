//! `observe_profile` (decision 0633) through the agent: a planted slow script is named first
//! on a scene run and on a live session, answers stay under 2 KB, the session's state hash
//! does not move, and `trace` writes a trace-event file that parses.

use engine_agent::Agent;
use serde_json::{Value, json};

/// A busy loop of about a million steps per tick: far the slowest thing in the scene.
const SLOW: &str = "export function update(self: Entity): void {\n  let x = 0;\n  for (let i = 0; i < 1000000; i++) { x = (x + i) % 7; }\n  if (x < 0) engine.log(\"never\");\n}\n";

fn project() -> (engine_host::TempDir, Agent) {
    let dir = engine_host::temp_dir("profile").unwrap();
    let root = dir.path().to_path_buf();
    std::fs::write(root.join("slow.ts"), SLOW).unwrap();
    let scene = json!({ "format": "marionette.scene", "version": 1, "entities": [
        { "id": 1, "name": "busy", "components": {
            "Position": { "x": 0, "y": 0, "z": 0 }, "Script": { "path": "slow.ts" } } },
        { "id": 2, "name": "drifter", "components": {
            "Position": { "x": 0, "y": 0, "z": 0 }, "Velocity": { "x": 1, "y": 0, "z": 0 } } }
    ] });
    std::fs::write(root.join("main.scene.json"), scene.to_string()).unwrap();
    let agent = Agent::new(root, false);
    (dir, agent)
}

fn call(agent: &mut Agent, op: &str, input: Value) -> Value {
    agent.call(op, input).unwrap_or_else(|e| panic!("{op}: {e:?}"))
}

fn small(v: &Value) {
    let bytes = v.to_string().len();
    assert!(bytes < 2048, "{bytes} bytes: {v}");
}

#[test]
fn a_planted_slow_script_is_named_first_on_a_scene_run() {
    let (_dir, mut agent) = project();
    let out = call(
        &mut agent,
        "observe_profile",
        json!({ "scene": "main.scene.json", "ticks": 6, "trace": ".sproutyard/traces/run.json" }),
    );
    small(&out);
    assert_eq!(out["ticks"], 6, "{out}");
    let first = out["top_systems"][0]["name"].as_str().unwrap();
    assert!(first.starts_with("script:script#"), "{out}");
    // One stall of the machine can put another system on top of a single tick (56 ms in an idle
    // physics system on a hosted runner), so most of the worst ticks must name the script first.
    let worst = out["worst_ticks"].as_array().unwrap();
    let named = worst.iter().filter(|t| t["slow"][0]["name"] == first).count();
    assert!(worst.len() == 3 && named >= 2, "{out}");
    let script = out["stages"]
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["stage"] == "script")
        .unwrap();
    assert!(script["share"].as_f64().unwrap() > 0.5, "{out}");
    // The trace file parses and holds every tick.
    let text = std::fs::read_to_string(agent.root().join(".sproutyard/traces/run.json")).unwrap();
    let trace: Value = serde_json::from_str(&text).unwrap();
    let ticks = trace["traceEvents"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|e| e["cat"] == "tick")
        .count();
    assert_eq!(ticks, 6);
}

#[test]
fn a_session_records_only_while_asked_and_keeps_its_hash() {
    let (_dir, mut agent) = project();
    let s = call(
        &mut agent,
        "session_start",
        json!({ "scene": "main.scene.json", "seed": 3 }),
    );
    let id = s["session"].as_str().unwrap().to_string();
    call(&mut agent, "session_step", json!({ "session": id, "ticks": 2 }));
    // Nothing recorded before `start`.
    let none = call(&mut agent, "observe_profile", json!({ "session": id }));
    assert_eq!(
        (none["recording"].as_bool(), none["ticks"].as_u64()),
        (Some(false), Some(0)),
        "{none}"
    );
    let on = call(
        &mut agent,
        "observe_profile",
        json!({ "session": id, "start": true, "budget_ms": 0.001 }),
    );
    assert_eq!(on["recording"], true);
    call(&mut agent, "session_step", json!({ "session": id, "ticks": 5 }));
    let out = call(&mut agent, "observe_profile", json!({ "session": id, "top": 3 }));
    small(&out);
    assert_eq!(
        (out["from_tick"].as_u64(), out["to_tick"].as_u64()),
        (Some(3), Some(7)),
        "{out}"
    );
    assert!(
        out["top_systems"][0]["name"]
            .as_str()
            .unwrap()
            .starts_with("script:script#")
    );
    assert_eq!(out["top_systems"].as_array().unwrap().len(), 3);
    // Every tick passed the tiny budget: the newest four are kept as hitches.
    assert_eq!(out["hitches"].as_array().unwrap().len(), 4, "{out}");
    assert_eq!(out["hitches"][3]["tick"], 7);
    // A range.
    let one = call(
        &mut agent,
        "observe_profile",
        json!({ "session": id, "from_tick": 5, "to_tick": 5 }),
    );
    assert_eq!(one["ticks"], 1);
    // Stop; the hash equals a session that never profiled.
    let off = call(
        &mut agent,
        "observe_profile",
        json!({ "session": id, "start": false }),
    );
    assert_eq!(off["recording"], false);
    let a = call(&mut agent, "session_step", json!({ "session": id, "ticks": 1 }));
    let s2 = call(
        &mut agent,
        "session_start",
        json!({ "scene": "main.scene.json", "seed": 3 }),
    );
    let id2 = s2["session"].as_str().unwrap().to_string();
    let b = call(&mut agent, "session_step", json!({ "session": id2, "ticks": 8 }));
    assert_eq!((&a["tick"], &a["state_hash"]), (&b["tick"], &b["state_hash"]));
    // A scene run with `trace` writes the same kind of file.
    let run = call(
        &mut agent,
        "scene_run",
        json!({ "scene": "main.scene.json", "ticks": 3, "trace": ".sproutyard/traces/scene_run.json" }),
    );
    assert!(run["state_hash"].is_string());
    assert!(agent.root().join(".sproutyard/traces/scene_run.json").exists());
}
