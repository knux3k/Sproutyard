//! State diff and first-different-tick search (decision 0637, package TLS-5), proved on a
//! planted fault: a module that folds a hash map's iteration order into a component.

use bevy_ecs::prelude::*;
use bevy_reflect::Reflect;
use marionette_agent::{Agent, Engine};
use marionette_core::{Module, Registry, Stage};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::path::PathBuf;

/// The tick on which the planted fault fires: the bug shows from the 6th step on.
const FAULT_STEP: u32 = 6;

#[derive(Component, Reflect, Debug, Clone, Default, PartialEq)]
pub struct Bag {
    pub steps: u32,
    pub acc: u64,
}

fn bag_tick(mut bags: Query<&mut Bag>) {
    for mut bag in &mut bags {
        bag.steps += 1;
        if bag.steps == FAULT_STEP {
            // The planted fault: a hash map's order differs from one map to the next.
            let map: HashMap<u64, u64> = (0..16).map(|k| (k, k * k)).collect();
            for k in map.keys() {
                bag.acc = bag.acc.wrapping_mul(1_000_003).wrapping_add(*k);
            }
        }
    }
}

struct HashBag;

impl Module for HashBag {
    fn name(&self) -> &'static str {
        "hashbag"
    }
    fn register(&self, registry: &mut Registry) {
        registry.register_component::<Bag>();
    }
    fn add_systems(&self, schedule: &mut Schedule) {
        schedule.add_systems(bag_tick.in_set(Stage::Logic));
    }
}

fn dir(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("marionette-statediff-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).expect("temp dir");
    d
}

fn call(agent: &mut Agent, op: &str, input: Value) -> Value {
    agent
        .call(op, input.clone())
        .unwrap_or_else(|e| panic!("{op} {input}: {}", serde_json::to_string(&e).unwrap()))
}

fn scene(entities: &[Value]) -> String {
    json!({ "format": "marionette.scene", "version": 1, "entities": entities }).to_string()
}

#[test]
fn a_hash_map_in_a_module_is_found_with_its_tick_and_component() {
    let d = dir("bag");
    let bag = json!({ "id": 1, "name": "bag", "components": { "Bag": { "steps": 0, "acc": 0 } } });
    std::fs::write(d.join("bag.scene.json"), scene(&[bag])).expect("write scene");
    let engine = Engine::builder().module(HashBag).build().expect("engine");
    let mut agent = Agent::with_engine(&d, false, engine);
    let run = json!({ "scene": "bag.scene.json", "seed": 1 });
    let out = call(
        &mut agent,
        "state_bisect",
        json!({ "a": run, "b": run, "ticks": 40 }),
    );
    assert_eq!(out["differ"], true, "{out}");
    assert_eq!(out["first_tick"], FAULT_STEP, "{out}");
    assert_eq!(out["last_equal_tick"], FAULT_STEP - 1, "{out}");
    let first = &out["diff"]["diff"]["differences"][0];
    assert_eq!(
        (first["component"].as_str(), first["field"].as_str()),
        (Some("Bag"), Some("/acc"))
    );
    assert_eq!(out["diff"]["owners"]["Bag"], "hashbag");
    assert!(
        out["ticks_run"].as_u64().unwrap_or(u64::MAX) < 120,
        "the search stays near the run length: {out}"
    );
    assert!(
        serde_json::to_string(&out).unwrap().len() < 2048,
        "bounded output"
    );
}

#[test]
fn runs_that_agree_report_no_difference_and_leave_sessions_alone() {
    let ex = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../examples");
    let mut agent = Agent::new(ex, false);
    let run = json!({ "scene": "drift.scene.json", "seed": 1 });
    let out = call(
        &mut agent,
        "state_bisect",
        json!({ "a": run, "b": run, "ticks": 50 }),
    );
    assert_eq!(out["differ"], false, "{out}");

    // A different seed already differs at the start (the generator state): tick 0, no search.
    let other = json!({ "scene": "drift.scene.json", "seed": 2 });
    let out = call(
        &mut agent,
        "state_bisect",
        json!({ "a": run, "b": other, "ticks": 50 }),
    );
    assert_eq!(out["differ"], true, "{out}");
    assert_eq!(out["first_tick"], 0, "{out}");
    assert_eq!(out["diff"]["diff"]["differences"][0]["field"], "/rng", "{out}");

    // Starting from a live session does not move it.
    let s = call(
        &mut agent,
        "session_start",
        json!({ "scene": "drift.scene.json", "seed": 1, "ticks": 10 }),
    );
    let before = s["state_hash"].clone();
    let from = json!({ "session": s["session"] });
    let out = call(
        &mut agent,
        "state_bisect",
        json!({ "a": from, "b": from, "ticks": 20 }),
    );
    assert_eq!(out["differ"], false, "{out}");
    let after = call(
        &mut agent,
        "session_step",
        json!({ "session": s["session"], "ticks": 0 }),
    );
    assert_eq!(before, after["state_hash"]);
}

#[test]
fn hashes_and_diff_name_the_type_that_differs() {
    let ex = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../examples");
    let mut agent = Agent::new(ex, false);
    let s = call(
        &mut agent,
        "session_start",
        json!({ "scene": "drift.scene.json", "seed": 1 }),
    );
    let id = s["session"].clone();
    call(
        &mut agent,
        "session_snapshot",
        json!({ "session": id, "name": "t0" }),
    );
    call(&mut agent, "session_step", json!({ "session": id, "ticks": 5 }));
    let now = call(&mut agent, "state_hashes", json!({ "session": id }));
    let then = call(
        &mut agent,
        "state_hashes",
        json!({ "session": id, "snapshot": "t0" }),
    );
    let name = |v: &Value, n: &str| {
        v["types"]
            .as_array()
            .and_then(|t| t.iter().find(|x| x["name"] == n))
            .cloned()
    };
    assert_ne!(
        name(&now, "Position").map(|x| x["hash"].clone()),
        name(&then, "Position").map(|x| x["hash"].clone())
    );
    let d = call(
        &mut agent,
        "state_diff",
        json!({ "a": { "session": id, "snapshot": "t0" }, "b": { "session": id }, "limit": 3 }),
    );
    assert_eq!(d["diff"]["equal"], false);
    assert_eq!(d["diff"]["differences"].as_array().map(Vec::len), Some(3));
    assert_eq!(d["owners"]["Position"], "core");
    // Same state against itself is equal.
    let same = call(
        &mut agent,
        "state_diff",
        json!({ "a": { "session": id }, "b": { "session": id } }),
    );
    assert_eq!(same["diff"]["equal"], true);
}

#[test]
fn two_ten_thousand_entity_scenes_diff_within_the_stated_time() {
    let d = dir("big");
    let make = |shift: f64| -> String {
        let ents: Vec<Value> = (1..=10_000u64)
            .map(|i| {
                let x = if i % 1000 == 0 { shift } else { 0.0 };
                json!({ "id": i, "components": { "Position": { "x": x + i as f64, "y": 0.0, "z": 0.0 } } })
            })
            .collect();
        scene(&ents)
    };
    std::fs::write(d.join("a.scene.json"), make(0.0)).expect("write a");
    std::fs::write(d.join("b.scene.json"), make(0.5)).expect("write b");
    let mut agent = Agent::new(&d, false);
    let t = std::time::Instant::now();
    let out = call(
        &mut agent,
        "state_diff",
        json!({ "a": { "scene": "a.scene.json" }, "b": { "scene": "b.scene.json" }, "limit": 5 }),
    );
    let ms = t.elapsed().as_millis();
    assert_eq!(out["diff"]["total"], 10);
    assert_eq!(out["diff"]["per_type"]["Position"]["instances"], 10);
    // The stated time is 2 s for a debug build on a shared runner; release is far below.
    assert!(ms < 2000, "10,000 entities took {ms} ms");
    eprintln!("state_diff of two 10,000-entity scenes: {ms} ms (debug)");
}
