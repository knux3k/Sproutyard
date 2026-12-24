//! A game's own components and events (package SCR-5, decisions 0365 to 0367), through the
//! operation table on the sample project `examples/game-data` (`Health` and `Pickup` in its
//! `components.json`): validation errors, queries, save and restore, typings, and an event
//! heard by two listeners in id order one tick after it was emitted.
#![cfg(feature = "script")]

use engine_agent::Agent;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

const SCENE: &str = "scenes/pickups.scene.json";

fn sample() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/game-data")
}

fn call(agent: &mut Agent, op: &str, input: Value) -> Value {
    agent
        .call(op, input.clone())
        .unwrap_or_else(|e| panic!("{op} {input} failed: {e}"))
}

/// A copy of the sample project in a temp folder, for tests that write.
fn copy(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("sproutyard-game-data-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    for f in [
        "marionette.json",
        "components.json",
        "scenes/pickups.scene.json",
        "scenes/collector.ts",
        "scenes/tally.ts",
    ] {
        let to = d.join(f);
        std::fs::create_dir_all(to.parent().unwrap()).unwrap();
        std::fs::copy(sample().join(f), to).unwrap();
    }
    d
}

fn codes(e: &engine_core::Errors) -> Vec<&'static str> {
    let mut c: Vec<&str> = e.0.iter().map(|d| d.code).collect();
    c.sort_unstable();
    c
}

#[test]
fn bad_values_and_bad_declarations_are_named_with_their_file() {
    let d = copy("errors");
    let mut a = Agent::new(&d, false);
    let text = std::fs::read_to_string(d.join(SCENE)).unwrap();
    let bad = text
        .replacen("\"hp\": 4", "\"hp\": 4.5", 1)
        .replacen("\"kind\": \"coin\"", "\"kind\": \"coin\", \"weight\": 2", 1)
        .replacen(
            "\"chain\": [\n            2\n          ]",
            "\"chain\": [\n            99\n          ]",
            1,
        );
    std::fs::write(d.join(SCENE), bad).unwrap();
    let e = a.call("scene_validate", json!({ "scene": SCENE })).unwrap_err();
    assert_eq!(
        codes(&e),
        vec!["scene.dangling_ref", "scene.field_type", "scene.unknown_field"],
        "{e}"
    );
    assert!(
        e.0.iter().all(|d| d.line.is_some() && d.component.is_some()),
        "{e}"
    );
    // An edit through an operation is checked the same way.
    std::fs::write(d.join(SCENE), &text).unwrap();
    let e = a
        .call(
            "entity_create",
            json!({ "scene": SCENE, "components": { "Health": { "hp": "full" } } }),
        )
        .unwrap_err();
    assert_eq!(codes(&e), vec!["scene.field_type"], "{e}");
    let made = call(
        &mut a,
        "entity_create",
        json!({ "scene": SCENE, "components": { "Health": { "hp": 2 } } }),
    );
    assert_eq!(made["id"], 13, "{made}");
    let written = std::fs::read_to_string(d.join(SCENE)).unwrap();
    assert!(
        written.contains("\"hp\": 2,\n          \"max\": 10,"),
        "defaults written"
    );
    // A declaration that shadows an engine type, and one with an unknown type.
    std::fs::write(
        d.join("components.json"),
        r#"{ "version": 1, "components": { "Transform": { "fields": {} }, "Health": { "fields": { "hp": { "type": "int" } } } } }"#,
    )
    .unwrap();
    let e = a.call("scene_validate", json!({ "scene": SCENE })).unwrap_err();
    assert_eq!(codes(&e), vec!["components.shadows", "components.type"], "{e}");
    assert!(
        e.0.iter()
            .all(|d| d.file.as_deref().is_some_and(|f| f.ends_with("components.json"))),
        "{e}"
    );
    let e = a
        .call("scene_run", json!({ "scene": SCENE, "ticks": 1 }))
        .unwrap_err();
    assert!(codes(&e).contains(&"components.shadows"), "{e}");
    let _ = std::fs::remove_dir_all(&d);
}

#[test]
fn queries_filter_on_declared_components() {
    let mut a = Agent::new(sample(), true);
    // Ticks 5 and 15: the collector takes pickups 2 and 3.
    let q = call(
        &mut a,
        "observe_query",
        json!({ "scene": SCENE, "ticks": 20, "with": ["Pickup"],
            "where": [{ "path": "Pickup.owner", "op": "eq", "value": 1 }], "select": ["Pickup"] }),
    );
    let ids: Vec<u64> = q["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|i| i["id"].as_u64().unwrap())
        .collect();
    assert_eq!(ids, vec![2, 3], "{q}");
    assert_eq!(q["items"][1]["values"]["Pickup"]["chain"], json!([2]));
    // Healed by 1 and by 3 from 4, capped at `max`.
    let h = call(
        &mut a,
        "observe_query",
        json!({ "scene": SCENE, "ticks": 20, "with": ["Health"], "select": ["Health"] }),
    );
    assert_eq!(h["total"], 2);
    assert_eq!(
        h["items"][0]["values"]["Health"],
        json!({ "hp": 8, "max": 10, "regen": 0.0 })
    );
    // Unknown names are still refused.
    assert!(
        a.call("observe_query", json!({ "scene": SCENE, "with": ["Helth"] }))
            .is_err()
    );
    // Listed apart by `project_schema`, with their schemas on request.
    let s = call(&mut a, "project_schema", json!({ "types": ["Pickup"] }));
    assert_eq!(s["game"], json!(["Health", "Pickup"]));
    assert_eq!(s["defs"]["Pickup"]["properties"]["chain"]["type"], "array");
    assert!(!s.to_string().contains("GameData"), "{s}");
}

#[test]
fn a_save_restores_declared_components_and_runs_on_alike() {
    let d = copy("save");
    let mut a = Agent::new(&d, false);
    let s = call(
        &mut a,
        "session_start",
        json!({ "scene": SCENE, "seed": 1, "ticks": 12 }),
    );
    let session = s["session"].as_str().unwrap().to_string();
    call(&mut a, "save_write", json!({ "session": session, "slot": "one" }));
    let later = call(&mut a, "session_step", json!({ "session": session, "ticks": 40 }));
    let loaded = call(&mut a, "save_load", json!({ "session": session, "slot": "one" }));
    assert_eq!(loaded["tick"], 12);
    let again = call(&mut a, "session_step", json!({ "session": session, "ticks": 40 }));
    assert_eq!(again["state_hash"], later["state_hash"]);
    let slot = std::fs::read_to_string(d.join("saves/one.save.json"))
        .or_else(|_| {
            std::fs::read_dir(d.join("saves"))
                .unwrap()
                .flatten()
                .find(|e| e.file_name().to_string_lossy().starts_with("one"))
                .map(|e| std::fs::read_to_string(e.path()).unwrap_or_default())
                .ok_or(())
        })
        .unwrap_or_default();
    assert!(
        !slot.contains("GameData"),
        "saves write declared components by name"
    );
    // The same run twice gives the same hash.
    let run = |a: &mut Agent| {
        call(a, "scene_run", json!({ "scene": SCENE, "seed": 1, "ticks": 300 }))["state_hash"].clone()
    };
    assert_eq!(run(&mut a), run(&mut a));
    let _ = std::fs::remove_dir_all(&d);
}

#[test]
fn typings_and_the_script_check_know_declared_components() {
    let d = copy("types");
    let mut a = Agent::new(&d, false);
    call(&mut a, "script_types", json!({}));
    let t = std::fs::read_to_string(d.join("sproutyard.d.ts")).unwrap();
    assert!(t.contains("  Health: Health;\n") && t.contains("  Pickup: Pickup;\n"));
    assert!(
        t.contains("  owner: number | null;\n"),
        "entity fields may be null"
    );
    assert!(t.contains("  chain: Array<number>;\n"));
    assert!(t.contains("onEvent?(self: Entity, event: EngineEvent): void;"));
    assert!(!t.contains("GameData"));
    let c = call(&mut a, "script_check", json!({}));
    assert_eq!(c["ok"], true, "{c}");
    std::fs::write(
        d.join("scenes/collector.ts"),
        "export function update(self: Entity): void { self.get(\"Helth\"); }\n",
    )
    .unwrap();
    let c = call(&mut a, "script_check", json!({}));
    assert_eq!(c["diagnostics"][0]["code"], "script.unknown_component", "{c}");
    assert!(
        c["diagnostics"][0]["fix"]
            .as_str()
            .unwrap_or("")
            .contains("Health"),
        "{c}"
    );
    let _ = std::fs::remove_dir_all(&d);
}

#[test]
fn an_event_reaches_two_listeners_in_id_order_one_tick_later() {
    let mut a = Agent::new(sample(), true);
    let ev = call(&mut a, "observe_events", json!({ "scene": SCENE, "ticks": 7 }));
    let list: Vec<(String, u64, Option<u64>)> = ev["events"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| {
            (
                e["kind"].as_str().unwrap().to_string(),
                e["tick"].as_u64().unwrap(),
                e["entity"].as_u64(),
            )
        })
        .collect();
    assert_eq!(
        list,
        vec![
            ("pickup_taken".to_string(), 5, Some(1)),
            ("heard".to_string(), 6, Some(10)),
            ("heard".to_string(), 6, Some(11)),
        ],
        "{ev}"
    );
    // What each listener kept: one event heard, at tick 6.
    for id in [10, 11] {
        let e = call(
            &mut a,
            "observe_entity",
            json!({ "scene": SCENE, "ticks": 7, "id": id }),
        );
        let state: Value =
            serde_json::from_str(e["components"]["ScriptState"]["data"].as_str().unwrap()).unwrap();
        assert_eq!(state, json!({ "count": 1, "last": 5 }), "{e}");
        assert_eq!(
            e["components"]["EventListen"],
            json!({ "kinds": ["pickup_taken"] })
        );
    }
}

#[test]
fn scripts_spawn_and_set_declared_components() {
    let d = copy("spawn");
    std::fs::write(
        d.join("scenes/collector.ts"),
        r#"export function update(self: Entity): void {
  if (engine.tick !== 1) return;
  const e = engine.spawn({ Health: { hp: 3 } } as any, "spawned");
  if (e.get("Health")!.max !== 10) throw new Error("defaults");
  if (!e.has("Health") || e.has("Pickup")) throw new Error("has");
  const c = engine.clone(e, { Pickup: { kind: "copy" } } as any);
  if (c.get("Health")!.hp !== 3 || c.get("Pickup")!.kind !== "copy") throw new Error("clone");
  let refused = "";
  try { e.set("Health", { hp: "x" } as any); } catch (err) { refused = String(err); }
  if (!refused.includes("script.bad_value")) throw new Error("refusal: " + refused);
  engine.emit("ok", { n: engine.query("Health").length });
}
"#,
    )
    .unwrap();
    let mut a = Agent::new(&d, false);
    let ev = call(&mut a, "observe_events", json!({ "scene": SCENE, "ticks": 3 }));
    let kinds: Vec<&str> = ev["events"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| e["kind"].as_str().unwrap())
        .collect();
    assert!(!kinds.contains(&"script_error"), "{ev}");
    let ok = ev["events"]
        .as_array()
        .unwrap()
        .iter()
        .find(|e| e["kind"] == "ok")
        .unwrap();
    // The collector, the rock, the spawned entity and its clone.
    assert_eq!(ok["detail"]["n"], 4, "{ev}");
    let _ = std::fs::remove_dir_all(&d);
}

/// Decision 0777: a prefab holds declared components, in the scene and when a script spawns it.
#[test]
fn a_script_spawns_a_prefab_with_declared_components() {
    let d = copy("prefab");
    std::fs::write(
        d.join("scenes/rat.prefab.json"),
        r#"{"format":"marionette.prefab","version":1,"entities":[
        {"id":1,"name":"rat","components":{"Health":{"hp":2},"Pickup":{"owner":1}}}]}"#,
    )
    .unwrap();
    let mut scene: Value = serde_json::from_str(&std::fs::read_to_string(d.join(SCENE)).unwrap()).unwrap();
    scene["resources"]["PrefabSet"] = json!({ "files": ["rat.prefab.json"] });
    std::fs::write(d.join(SCENE), scene.to_string()).unwrap();
    std::fs::write(
        d.join("scenes/collector.ts"),
        r#"export function update(self: Entity): void {
  if (engine.tick !== 1) return;
  const e = engine.spawnPrefab("rat.prefab.json")!;
  const h = e.get("Health")!;
  engine.emit("rat", { hp: h.hp, max: h.max, own: e.get("Pickup")!.owner === e.id });
}
"#,
    )
    .unwrap();
    let mut a = Agent::new(&d, false);
    let ev = call(&mut a, "observe_events", json!({ "scene": SCENE, "ticks": 3 }));
    let rat = ev["events"]
        .as_array()
        .unwrap()
        .iter()
        .find(|e| e["kind"] == "rat");
    assert_eq!(
        rat.unwrap_or(&ev)["detail"],
        json!({ "hp": 2, "max": 10, "own": true }),
        "{ev}"
    );
    let _ = std::fs::remove_dir_all(&d);
}

#[test]
fn heard_events_survive_a_snapshot_in_the_same_and_a_fresh_simulation() {
    let p = sample().join(SCENE);
    let load = || engine_agent::engine::load_file(&p, SCENE, 1).unwrap();
    let mut sim = load();
    // Tick 5 emits; the snapshot after it holds what the listeners hear on the next tick.
    sim.run(6);
    let snap = sim.save_state();
    sim.run(50);
    let uninterrupted = sim.state_hash();
    sim.restore(&snap).unwrap();
    sim.run(50);
    assert_eq!(sim.state_hash(), uninterrupted, "restored in the same simulation");
    let mut fresh = load();
    fresh.restore(&snap).unwrap();
    fresh.run(50);
    assert_eq!(
        fresh.state_hash(),
        uninterrupted,
        "restored into a fresh simulation"
    );
}
