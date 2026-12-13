//! Hostile input for operation input (TLS-8, decision 0642): the scene-editing operations
//! get the arguments of the shipped examples with values changed to the worst ones. An
//! operation answers with errors; it never panics (`Agent::call` says so) and stays bounded.
//!
//! Only operations that edit or check a scene in the agent's own folder run here. Operations
//! that start programs, generate assets or need a window are not fuzzed (see the package's
//! Unchecked line). The agent's folder is three levels deep in the temp folder, so a path
//! like `../../x` that an operation failed to refuse would still stay inside it.
#[path = "../../../tools/hostile/hostile.rs"]
mod hostile;

use engine_agent::Agent;
use serde_json::{Value, json};

const ALLOWED: [&str; 14] = [
    "entity_create",
    "resource_set",
    "scene_create",
    "scene_validate",
    "component_set",
    "weather_set",
    "fluid_create",
    "fluid_edit",
    "anim_play",
    "anim_space",
    "anim_overlay",
    "terrain_create",
    "terrain_edit",
    "blockout_add",
];

/// Each allowed operation of the examples, a few of each, as `{"op", "input"}` documents on
/// one scene file name.
fn corpus() -> Vec<Vec<u8>> {
    let mut out = Vec::new();
    let mut per_op = std::collections::BTreeMap::<String, usize>::new();
    let mut files: Vec<_> = std::fs::read_dir(concat!(env!("CARGO_MANIFEST_DIR"), "/../../examples"))
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.to_string_lossy().ends_with(".ops.json"))
        .collect();
    files.sort();
    for f in files {
        let v: Value = serde_json::from_slice(&std::fs::read(&f).unwrap()).unwrap();
        for op in v["ops"].as_array().cloned().unwrap_or_default() {
            let name = op["op"].as_str().unwrap_or_default().to_string();
            let n = per_op.entry(name.clone()).or_default();
            if !ALLOWED.contains(&name.as_str()) || *n >= 6 {
                continue;
            }
            *n += 1;
            let mut input = op["input"].clone();
            if input.get("scene").is_some() {
                input["scene"] = json!("hostile.scene.json");
            }
            let doc = serde_json::to_vec(&json!({ "op": name, "input": input })).unwrap();
            if doc.len() < 8_000 {
                out.push(doc);
            }
        }
    }
    out
}

fn fresh_agent(root: &std::path::Path) -> Agent {
    let _ = std::fs::remove_file(root.join("hostile.scene.json"));
    let mut a = Agent::new(root, false);
    a.call("scene_create", json!({ "scene": "hostile.scene.json" }))
        .expect("the scene starts");
    a
}

#[test]
fn operation_input_never_panics() {
    let corpus = corpus();
    assert!(corpus.len() > 20, "the examples give seeds: {}", corpus.len());
    let dir = engine_host::temp_dir("hostile-ops").unwrap();
    let root = dir.path().join("a").join("b").join("root");
    std::fs::create_dir_all(&root).unwrap();
    let mut agent = fresh_agent(&root);
    let mut n = 0u32;
    let mut accepted = 0u32;
    hostile::run_json("agent-operations", &corpus, 1 << 15, |t| {
        // A new agent now and then: the scene a case builds on is not the one a thousand
        // edits left, and the agent's own caches stay small.
        n += 1;
        if n.is_multiple_of(200) {
            agent = fresh_agent(&root);
        }
        let Ok(doc) = serde_json::from_str::<Value>(t) else {
            return;
        };
        let (Some(op), input) = (doc.get("op").and_then(Value::as_str), doc.get("input")) else {
            return;
        };
        if agent.call(op, input.cloned().unwrap_or(Value::Null)).is_ok() {
            accepted += 1;
        }
    });
    // The cases reach the operations: a share of them are accepted, not all refused early.
    assert!(accepted > 20, "only {accepted} cases were accepted");
    // Nothing left the folder: the only entries beside `root` are the ones made here.
    let siblings = std::fs::read_dir(dir.path().join("a").join("b")).unwrap().count();
    assert_eq!(siblings, 1, "an operation wrote outside the agent's folder");
    assert_eq!(std::fs::read_dir(dir.path().join("a")).unwrap().count(), 1);
}
