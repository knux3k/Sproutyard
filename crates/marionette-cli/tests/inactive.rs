//! Decision 0342 through operations: `Inactive` is edited like any component on a live
//! session, the edit reaches the script hooks, `observe_tree` and `observe_query` flag off
//! entities, and the derived `Off` is never a scene type.

use marionette_agent::Agent;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

const BLINKER: &str = r#"
export function start(self: Entity) { self.state.offs = 0; self.state.ons = 0; self.state.turns = 0; }
export function onDisable(self: Entity) { self.state.offs += 1; }
export function onEnable(self: Entity) { self.state.ons += 1; }
export function update(self: Entity) { self.state.turns += 1; }
"#;

fn project() -> PathBuf {
    let d = std::env::temp_dir().join(format!("marionette-inactive-ops-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    std::fs::write(d.join("blinker.ts"), BLINKER).unwrap();
    std::fs::write(
        d.join("main.scene.json"),
        r#"{"format":"marionette.scene","version":1,"resources":{},"entities":[
          {"id":1,"name":"parent","components":{}},
          {"id":2,"name":"blinker","components":{"Script":{"path":"blinker.ts"},
            "ChildOf":{"parent":1,"translation":{"x":0,"y":0,"z":0},"rotation":{"x":0,"y":0,"z":0,"w":1},"scale":{"x":1,"y":1,"z":1}}}}]}"#,
    )
    .unwrap();
    d
}

fn call(agent: &mut Agent, op: &str, input: Value) -> Value {
    agent
        .call(op, input.clone())
        .unwrap_or_else(|e| panic!("{op} {input} failed: {e}"))
}

fn state(a: &mut Agent, session: &str) -> Value {
    let e = call(a, "observe_entity", json!({ "session": session, "id": 2 }));
    serde_json::from_str(e["components"]["ScriptState"]["data"].as_str().unwrap()).unwrap()
}

fn flags(a: &mut Agent, session: &str) -> Vec<bool> {
    let t = call(a, "observe_tree", json!({ "session": session }));
    t["entities"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| e["inactive"].as_bool().unwrap_or(false))
        .collect()
}

#[test]
fn switching_a_parent_through_operations_reaches_the_child_script() {
    let d = project();
    let mut a = Agent::new(d, false);
    let s = call(
        &mut a,
        "session_start",
        json!({ "scene": "main.scene.json", "ticks": 3 }),
    );
    let session = s["session"].as_str().unwrap().to_string();
    assert_eq!(flags(&mut a, &session), [false, false]);
    call(
        &mut a,
        "component_set",
        json!({ "session": session, "id": 1, "component": "Inactive", "value": {} }),
    );
    assert_eq!(
        flags(&mut a, &session),
        [true, true],
        "the child is off with its parent"
    );
    let q = call(
        &mut a,
        "observe_query",
        json!({ "session": session, "with": ["Script"] }),
    );
    assert_eq!(q["items"][0]["inactive"], json!(true));
    call(&mut a, "session_step", json!({ "session": session, "ticks": 5 }));
    assert_eq!(
        state(&mut a, &session),
        json!({ "offs": 1, "ons": 0, "turns": 3 })
    );
    call(
        &mut a,
        "component_remove",
        json!({ "session": session, "id": 1, "component": "Inactive" }),
    );
    call(&mut a, "session_step", json!({ "session": session, "ticks": 2 }));
    assert_eq!(
        state(&mut a, &session),
        json!({ "offs": 1, "ons": 1, "turns": 5 })
    );
    assert_eq!(flags(&mut a, &session), [false, false]);
}

#[test]
fn off_is_never_a_scene_type() {
    let registry = marionette_agent::engine::registry();
    assert!(registry.get("Inactive").is_some());
    assert!(registry.get("Off").is_none());
    let docs = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/ai/reference/components.md");
    let text = std::fs::read_to_string(docs).unwrap();
    assert!(text.contains("### `Inactive`"));
    assert!(!text.contains("### `Off`"));
}
