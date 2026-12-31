//! Plan line 4 proofs through the operation table (the code the CLI and MCP server run):
//! the scripted example is deterministic, a script change shows in a live session in under
//! one second, typings are written, and physics contacts reach script hooks.
#![cfg(feature = "script")]

use engine_agent::Agent;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

/// `examples/scripted.scene.json`, 1,000 ticks, seed 1. A change here changes script
/// results: say so in the commit and in docs/ai/PROOFS.md.
const SCRIPTED_HASH: &str = "4450bc3cb97805f59584f11c13b999a13f8ac42ca67752dc7d1cc247575251d3";

/// `examples/spawner.scene.json`, 1,000 ticks, seed 1: a script drops physics crates with a
/// repeating timer; each crate removes itself after three seconds.
const SPAWNER_HASH: &str = "a04911705b0d9f1ce6b8ebc66858c7054c72aa081cff416e227d881650c4aaa8";

/// `examples/prefab-spawner.scene.json`, 1,000 ticks, seed 1: a script spawns prefab copies
/// (decision 0346) and removes the oldest whole copy once twelve stand.
const PREFAB_SPAWNER_HASH: &str = "9b910ee6c54561d6324319ea3f3b006505ee78059b0de3b08cffe5949cf5b7c8";

fn examples() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples")
}

fn call(agent: &mut Agent, op: &str, input: Value) -> Value {
    agent
        .call(op, input.clone())
        .unwrap_or_else(|e| panic!("{op} {input} failed: {e}"))
}

/// A temporary project holding copies of example files (keeping relative paths).
fn project(tag: &str, files: &[&str]) -> PathBuf {
    let d = std::env::temp_dir().join(format!("sproutyard-script-e2e-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    for f in files {
        let to = d.join(f);
        std::fs::create_dir_all(to.parent().unwrap()).unwrap();
        std::fs::copy(examples().join(f), to).unwrap();
    }
    d
}

#[test]
fn scripted_example_gives_the_same_hash_twice_and_matches_the_recorded_hash() {
    let mut a = Agent::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../.."), false);
    let run = |a: &mut Agent| {
        call(
            a,
            "scene_run",
            json!({ "scene": "examples/scripted.scene.json", "seed": 1, "ticks": 1000 }),
        )["state_hash"]
            .as_str()
            .unwrap()
            .to_string()
    };
    let first = run(&mut a);
    assert_eq!(first, run(&mut a));
    assert_eq!(first, SCRIPTED_HASH);
}

#[test]
fn prefab_spawning_by_script_is_deterministic_and_refuses_files_outside_the_set() {
    let mut a = Agent::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../.."), false);
    let run = |a: &mut Agent| {
        call(
            a,
            "scene_run",
            json!({ "scene": "examples/prefab-spawner.scene.json", "seed": 1, "ticks": 1000 }),
        )["state_hash"]
            .as_str()
            .unwrap()
            .to_string()
    };
    let first = run(&mut a);
    assert_eq!(first, run(&mut a));
    assert_eq!(first, PREFAB_SPAWNER_HASH);
    // Twelve copies stand (two from the file, twelve spawned), each with its lamp.
    let t = call(
        &mut a,
        "observe_tree",
        json!({ "scene": "examples/prefab-spawner.scene.json", "seed": 1, "ticks": 1000, "expand": true, "limit": 500 }),
    );
    let links = t["entities"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|e| {
            e["components"]
                .as_array()
                .unwrap()
                .iter()
                .any(|c| c == "PrefabLink")
        })
        .count();
    assert_eq!(links, 2 * (2 + 12));

    // A file the scene's PrefabSet does not list is refused with the fix in the message.
    let d = project(
        "prefab-set",
        &[
            "prefab-spawner.scene.json",
            "prefabs/beacon.prefab.json",
            "scripts/prefab-spawner.ts",
        ],
    );
    let script = d.join("scripts/prefab-spawner.ts");
    let text = std::fs::read_to_string(&script).unwrap();
    std::fs::write(
        &script,
        text.replace(
            "engine.spawnPrefab(BEACON",
            "engine.spawnPrefab(\"other.prefab.json\"",
        ),
    )
    .unwrap();
    let mut b = Agent::new(&d, false);
    let start = call(
        &mut b,
        "session_start",
        json!({ "scene": "prefab-spawner.scene.json", "seed": 1, "ticks": 30 }),
    );
    let s = start["session"].as_str().unwrap().to_string();
    let l = call(
        &mut b,
        "observe_events",
        json!({ "session": s, "kind": "script_error" }),
    );
    assert!(l.to_string().contains("prefab.not_in_set"), "{l}");
}

#[test]
fn script_change_shows_in_a_live_session_in_under_a_second() {
    let d = project("reload", &["scripted.scene.json", "scripts/bouncer.ts"]);
    let mut a = Agent::new(&d, false);
    let s = call(
        &mut a,
        "session_start",
        json!({ "scene": "scripted.scene.json", "seed": 1, "ticks": 60 }),
    );
    let id = s["session"].as_str().unwrap().to_string();

    // Same session continued without a change, for comparison.
    let mut b = Agent::new(&d, false);
    let base = call(
        &mut b,
        "session_start",
        json!({ "scene": "scripted.scene.json", "seed": 1, "ticks": 61 }),
    );

    let script = d.join("scripts/bouncer.ts");
    let text = std::fs::read_to_string(&script).unwrap();
    std::fs::write(
        &script,
        text.replace("const GRAVITY = 9.8;", "const GRAVITY = -3;"),
    )
    .unwrap();
    let wall = std::time::Instant::now();
    let r = call(&mut a, "script_reload", json!({ "session": id }));
    let stepped = call(&mut a, "session_step", json!({ "session": id, "ticks": 1 }));
    let elapsed = wall.elapsed().as_secs_f64();
    assert!(elapsed < 1.0, "reload + one tick took {elapsed} s");
    assert!(r["ms"].as_f64().unwrap() < 1000.0);
    assert_eq!(r["scripts"], json!(["scripts/bouncer.ts"]));
    assert_eq!(r["tick"], 60, "reload keeps the tick");
    assert_ne!(
        stepped["state_hash"], base["state_hash"],
        "the change shows on the next tick"
    );
    let ball = call(&mut a, "observe_entity", json!({ "session": id, "id": 12 }));
    assert!(
        ball["components"]["Velocity"]["y"].as_f64().unwrap() > 0.0,
        "{ball}"
    );
}

/// A small game whose scripts import helpers (decision 0361): the scene in `scenes/`, the
/// helpers in `lib/`, beside `marionette.json`.
fn imports_game(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("sproutyard-script-e2e-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    let files = [
        (
            "marionette.json",
            r#"{"name": "imports-smoke", "package": {"entry": "scenes/main.scene.json"}}"#,
        ),
        (
            "scenes/main.scene.json",
            r#"{"format":"marionette.scene","version":1,"resources":{},"entities":[
            {"id":1,"name":"a","components":{"Position":{"x":0,"y":0,"z":0},"Script":{"path":"a.ts"}}},
            {"id":2,"name":"b","components":{"Position":{"x":0,"y":0,"z":0},"Script":{"path":"b.ts"}}}]}"#,
        ),
        (
            "scenes/a.ts",
            "import { push } from \"../lib/move\";\nexport function update(self: Entity): void { push(self, 1); }\n",
        ),
        (
            "scenes/b.ts",
            "import { push } from \"../lib/move\";\nexport function update(self: Entity): void { push(self, 2); }\n",
        ),
        (
            "lib/move.ts",
            "import { scale } from \"./scale\";\nexport function push(self: Entity, by: number): void {\n  const p = self.get(\"Position\")!;\n  p.x += scale(by);\n  self.set(\"Position\", p);\n}\n",
        ),
        (
            "lib/scale.ts",
            "export function scale(v: number): number {\n  return v * 0.5;\n}\n",
        ),
    ];
    for (name, text) in files {
        let p = d.join(name);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, text).unwrap();
    }
    d
}

#[test]
fn script_reload_lists_the_scripts_a_changed_helper_reaches() {
    let d = imports_game("imports-reload");
    let mut a = Agent::new(&d, false);
    let s = call(
        &mut a,
        "session_start",
        json!({ "scene": "scenes/main.scene.json", "seed": 1, "ticks": 2 }),
    );
    let id = s["session"].as_str().unwrap().to_string();
    let helper = d.join("lib/scale.ts");
    std::fs::write(
        &helper,
        "export function scale(v: number): number {\n  return v * 3;\n}\n",
    )
    .unwrap();
    let r = call(&mut a, "script_reload", json!({ "session": id }));
    assert_eq!(r["changed"], json!(["../lib/scale.ts"]), "{r}");
    assert_eq!(r["reached"], json!(["a.ts", "b.ts"]), "{r}");
    call(&mut a, "session_step", json!({ "session": id, "ticks": 1 }));
    let e = call(&mut a, "observe_entity", json!({ "session": id, "id": 2 }));
    let x = e["components"]["Position"]["x"].as_f64().unwrap();
    assert!((x - 8.0).abs() < 1e-6, "two ticks of 1, then 6: {x}");
}

/// What `package_build` ships (every file `read_game` lists, plus the engine binary) runs a
/// game whose scripts import helpers. Uses the test's own CLI binary instead of a fresh
/// release build; the build itself is covered by the `package` workflow.
#[cfg(feature = "package")]
#[test]
fn a_packaged_game_with_imports_runs() {
    let game_dir = imports_game("imports-package");
    let game = engine_package::read_game(&game_dir).unwrap();
    let out = std::env::temp_dir().join(format!(
        "sproutyard-script-e2e-imports-packaged-{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&out);
    for f in &game.files {
        let to = out.join(f);
        std::fs::create_dir_all(to.parent().unwrap()).unwrap();
        std::fs::copy(game_dir.join(f), to).unwrap();
    }
    let bin = out.join(Path::new(env!("CARGO_BIN_EXE_sproutyard")).file_name().unwrap());
    std::fs::copy(env!("CARGO_BIN_EXE_sproutyard"), &bin).unwrap();
    let run = std::process::Command::new(&bin)
        .current_dir(&out)
        .args(["--json", "run", &game.entry, "--headless", "--ticks", "60"])
        .output()
        .unwrap();
    let v: Value = serde_json::from_slice(&run.stdout).unwrap_or(Value::Null);
    assert!(
        run.status.success() && v["ok"] == true,
        "packaged files {:?}:\n{}{}",
        game.files,
        String::from_utf8_lossy(&run.stdout),
        String::from_utf8_lossy(&run.stderr)
    );
}

// Script cost and errors (SCR-3, decisions 0363 and 0364).

/// A project whose scripts throw: `a.ts` itself, `b.ts` in an imported helper, `c.ts` with a
/// text that changes every tick. Types sit above the throwing lines, so a JavaScript position
/// would not be the TypeScript one.
fn failing_game(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("sproutyard-script-e2e-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    let files = [
        ("marionette.json", r#"{"name": "failing"}"#),
        (
            "scenes/main.scene.json",
            r#"{"format":"marionette.scene","version":1,"resources":{},"entities":[
            {"id":1,"name":"thrower","components":{"Script":{"path":"a.ts"}}},
            {"id":2,"name":"helped","components":{"Script":{"path":"b.ts"}}},
            {"id":3,"components":{"Script":{"path":"c.ts"}}}]}"#,
        ),
        (
            "scenes/a.ts",
            "type Big = { n: number };\ninterface Unused {\n  x: number;\n}\n\nexport function update(self: Entity): void {\n  const v: Big = { n: 1 };\n  throw new Error(\"boom \" + v.n);\n}\n",
        ),
        (
            "scenes/b.ts",
            "import { explode } from \"../lib/fail\";\nexport function update(self: Entity): void {\n  explode(self);\n}\n",
        ),
        (
            "lib/fail.ts",
            "type Id = number;\n\nexport function explode(self: Entity): void {\n  const id: Id = self.id;\n  self.get(\"NoSuchThing\" as string);\n}\n",
        ),
        (
            "scenes/c.ts",
            "export function update(self: Entity): void {\n  throw new Error(`tick ${engine.tick}`);\n}\n",
        ),
    ];
    for (name, text) in files {
        let p = d.join(name);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, text).unwrap();
    }
    d
}

#[test]
fn script_errors_name_the_typescript_position_and_the_entity_once_with_a_count() {
    let d = failing_game("errors");
    let mut a = Agent::new(&d, false);
    let s = call(
        &mut a,
        "session_start",
        json!({ "scene": "scenes/main.scene.json", "seed": 1, "ticks": 5 }),
    );
    let id = s["session"].as_str().unwrap().to_string();
    let events = call(
        &mut a,
        "observe_events",
        json!({ "session": id, "kind": "script_error", "limit": 100 }),
    )["events"]
        .as_array()
        .unwrap()
        .clone();
    let of = |e: u64| -> Vec<&Value> { events.iter().filter(|v| v["entity"] == e).collect() };
    // The script's own line: line 8 of a.ts (line 4 of its JavaScript); QuickJS places the
    // column on the last expression of the `throw` (`v.n`).
    let thrower = of(1);
    assert_eq!(
        thrower.len(),
        1,
        "a failure that repeats is logged once: {events:?}"
    );
    let t = &thrower[0]["detail"];
    assert_eq!(t["file"], "a.ts", "{t}");
    assert_eq!(
        (t["line"].clone(), t["column"].clone()),
        (json!(8), json!(29)),
        "{t}"
    );
    assert_eq!(t["name"], "thrower");
    assert_eq!(t["script"], "a.ts");
    assert_eq!(t["count"], 5, "five ticks, one event: {t}");
    assert_eq!(t["last_tick"], 4);
    assert!(
        t["message"]
            .as_str()
            .unwrap()
            .starts_with("boom 1\n    at update (a.ts:8:29)"),
        "{t}"
    );
    // An engine call refused inside an imported helper points at the helper's line.
    let helped = of(2);
    assert_eq!(helped.len(), 1, "{events:?}");
    let h = &helped[0]["detail"];
    assert_eq!(h["file"], "../lib/fail.ts", "{h}");
    assert_eq!(
        (h["line"].clone(), h["column"].clone()),
        (json!(5), json!(8)),
        "{h}"
    );
    assert_eq!(h["script"], "b.ts");
    assert!(
        h["message"]
            .as_str()
            .unwrap()
            .contains("script.unknown_component"),
        "{h}"
    );
    // A text that differs every tick is a new error every tick; no name, no `name` field.
    let changing = of(3);
    assert_eq!(changing.len(), 5, "{events:?}");
    assert!(
        changing
            .iter()
            .all(|e| e["detail"]["count"] == 1 && e["detail"].get("name").is_none())
    );
    assert_eq!(changing[0]["detail"]["line"], 2);
}

#[test]
fn observe_stats_lists_script_files_by_time_with_turns_and_pages() {
    let d = imports_game("stats");
    let mut a = Agent::new(&d, false);
    let s = call(
        &mut a,
        "session_start",
        json!({ "scene": "scenes/main.scene.json", "seed": 1, "ticks": 7 }),
    );
    let id = s["session"].as_str().unwrap().to_string();
    // Without the option the output is as before.
    let plain = call(&mut a, "observe_stats", json!({ "session": id }));
    assert!(plain.get("scripts").is_none(), "{plain}");
    let all = call(&mut a, "observe_stats", json!({ "session": id, "scripts": true }))["scripts"].clone();
    assert_eq!(all["total"], 2, "{all}");
    let files = all["files"].as_array().unwrap();
    let names: Vec<&str> = files.iter().map(|f| f["file"].as_str().unwrap()).collect();
    let mut sorted = names.clone();
    sorted.sort();
    assert_eq!(sorted, ["a.ts", "b.ts"]);
    for f in files {
        assert_eq!(f["turns"], 7, "one turn per tick: {f}");
        assert_eq!(f["errors"], 0);
        assert!(f["ms_total"].as_f64().unwrap() >= f["ms_max"].as_f64().unwrap());
    }
    assert!(files[0]["ms_total"].as_f64().unwrap() >= files[1]["ms_total"].as_f64().unwrap());
    let first = call(
        &mut a,
        "observe_stats",
        json!({ "session": id, "scripts": true, "limit": 1 }),
    )["scripts"]
        .clone();
    assert_eq!(first["files"].as_array().unwrap().len(), 1);
    assert_eq!(first["next_offset"], 1);
    let second = call(
        &mut a,
        "observe_stats",
        json!({ "session": id, "scripts": true, "offset": 1, "limit": 1 }),
    )["scripts"]
        .clone();
    assert!(second.get("next_offset").is_none(), "{second}");
}

#[test]
fn script_types_writes_declarations_from_the_schema() {
    let d = project("types", &[]);
    std::fs::create_dir_all(&d).unwrap();
    let mut a = Agent::new(&d, false);
    let r = call(&mut a, "script_types", json!({}));
    assert_eq!(r["path"], "sproutyard.d.ts");
    let text = std::fs::read_to_string(d.join("sproutyard.d.ts")).unwrap();
    assert!(text.contains("interface Components"));
    assert!(text.contains("  CharacterController: CharacterController;"));
    assert!(
        Agent::new(&d, true).call("script_types", json!({})).is_err(),
        "read-only refuses"
    );
}

#[test]
fn physics_contacts_reach_collision_hooks_one_tick_later() {
    let d = project(
        "contacts",
        &[
            "playground3d.scene.json",
            "playground3d.actions.json",
            "playground3d.inputs.json",
        ],
    );
    std::fs::write(
        d.join("hits.ts"),
        r#"export function update(self: Entity): void {}
export function onCollisionEnter(self: Entity, other: Entity): void {
  engine.emit("hit", { other: other.id });
}
"#,
    )
    .unwrap();
    // Attach the script to the player (entity 10).
    let path = d.join("playground3d.scene.json");
    let mut scene: Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    let player = scene["entities"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|e| e["id"] == 10)
        .unwrap();
    player["components"]["Script"] = json!({ "path": "hits.ts" });
    std::fs::write(&path, serde_json::to_string_pretty(&scene).unwrap()).unwrap();

    let mut a = Agent::new(&d, false);
    let s = call(
        &mut a,
        "session_start",
        json!({ "scene": "playground3d.scene.json", "seed": 1, "ticks": 1000, "input": "playground3d.inputs.json" }),
    );
    let id = s["session"].as_str().unwrap().to_string();
    let list = |a: &mut Agent, kind: &str| -> Vec<Value> {
        call(
            a,
            "observe_events",
            json!({ "session": id, "kind": kind, "limit": 100000 }),
        )["events"]
            .as_array()
            .unwrap()
            .clone()
    };
    let started: Vec<(u64, u64)> = list(&mut a, "collision_started")
        .iter()
        .filter_map(|e| {
            let (x, y) = (e["entity"].as_u64()?, e["other"].as_u64()?);
            let other = if x == 10 {
                y
            } else if y == 10 {
                x
            } else {
                return None;
            };
            Some((e["tick"].as_u64()? + 1, other))
        })
        .filter(|(t, _)| *t < 1000)
        .collect();
    let hits: Vec<(u64, u64)> = list(&mut a, "hit")
        .iter()
        .map(|e| {
            (
                e["tick"].as_u64().unwrap(),
                e["detail"]["other"].as_u64().unwrap(),
            )
        })
        .collect();
    assert!(!started.is_empty(), "the player touches something");
    assert_eq!(hits, started);
}

#[test]
fn spawned_crates_get_bodies_land_and_leave_physics_when_destroyed() {
    let mut a = Agent::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../.."), false);
    let run = |a: &mut Agent| {
        call(
            a,
            "scene_run",
            json!({ "scene": "examples/spawner.scene.json", "seed": 1, "ticks": 1000 }),
        )["state_hash"]
            .as_str()
            .unwrap()
            .to_string()
    };
    let first = run(&mut a);
    assert_eq!(first, run(&mut a));
    assert_eq!(first, SPAWNER_HASH);

    let s = call(
        &mut a,
        "session_start",
        json!({ "scene": "examples/spawner.scene.json", "seed": 1, "ticks": 300 }),
    );
    let id = s["session"].as_str().unwrap().to_string();
    let count = |a: &mut Agent, kind: &str| -> usize {
        call(
            a,
            "observe_events",
            json!({ "session": id, "kind": kind, "limit": 100000 }),
        )["events"]
            .as_array()
            .unwrap()
            .len()
    };
    let tree = |a: &mut Agent| -> usize {
        call(a, "observe_tree", json!({ "session": id, "limit": 500 }))["total"]
            .as_u64()
            .unwrap() as usize
    };
    // Mid-run: crates are falling and landing (they got physics bodies when spawned).
    let alive = tree(&mut a) - 4;
    assert!(alive > 5, "{alive} crates alive at tick 300");
    assert!(count(&mut a, "landed") > 5);
    assert_eq!(count(&mut a, "physics_error"), 0);
    assert_eq!(count(&mut a, "script_error"), 0);

    call(&mut a, "session_step", json!({ "session": id, "ticks": 700 }));
    // 40 drops plus 4 copies, each removed after three seconds; nothing is left but the
    // camera, sun, ground and spawner, and rays hit the ground, not a removed crate's body.
    assert_eq!(count(&mut a, "crate_gone"), 44);
    assert_eq!(count(&mut a, "destroyed"), 44);
    assert_eq!(tree(&mut a), 4);
    for x in [-2.0, 0.0, 2.0] {
        let hit = call(
            &mut a,
            "observe_raycast",
            json!({ "session": id, "origin": [x, 5.0, -3.0], "direction": [0.0, -1.0, 0.0] }),
        );
        assert_eq!(hit["hit"]["entity"], 3, "{hit}");
    }
    assert_eq!(count(&mut a, "physics_error"), 0);
    assert_eq!(count(&mut a, "script_error"), 0);

    // Snapshot with crates in flight, bodies spawned by scripts and pending timers; the
    // restored session continues exactly like the uninterrupted one. (The event log is
    // not rewound by a restore, so this uses its own session.)
    let s = call(
        &mut a,
        "session_start",
        json!({ "scene": "examples/spawner.scene.json", "seed": 1, "ticks": 300 }),
    );
    let id = s["session"].as_str().unwrap().to_string();
    call(
        &mut a,
        "session_snapshot",
        json!({ "session": id, "name": "mid" }),
    );
    let straight = call(&mut a, "session_step", json!({ "session": id, "ticks": 200 }))["state_hash"].clone();
    call(
        &mut a,
        "session_restore",
        json!({ "session": id, "snapshot": "mid" }),
    );
    let again = call(&mut a, "session_step", json!({ "session": id, "ticks": 200 }))["state_hash"].clone();
    assert!(straight.is_string());
    assert_eq!(straight, again);
}

// Script API gaps (SCR-1): one test per call, each with a refused value.

fn entity(id: u64, name: &str, comps: Value) -> Value {
    json!({ "id": id, "name": name, "components": comps })
}

fn xform(x: f64, y: f64, z: f64) -> Value {
    json!({ "translation": { "x": x, "y": y, "z": z }, "rotation": { "x": 0, "y": 0, "z": 0, "w": 1 },
            "scale": { "x": 1, "y": 1, "z": 1 } })
}

fn block(half: f64) -> Value {
    json!({ "shape": { "Cuboid": { "half_extents": { "x": half, "y": half, "z": half } } },
            "friction": 0.5, "restitution": 0.0, "density": 1.0, "sensor": false })
}

/// A project with a floor, three static boxes (one on layer 2) and a probe entity running
/// `script`, plus `extra` script files.
fn probe_project(tag: &str, script: &str, extra: &[(&str, &str)]) -> PathBuf {
    let d = std::env::temp_dir().join(format!("sproutyard-script-api-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    std::fs::write(d.join("probe.ts"), script).unwrap();
    for (name, text) in extra {
        std::fs::write(d.join(name), text).unwrap();
    }
    let mut scene = json!({
        "format": "marionette.scene", "version": 1,
        "resources": {
            "FixedStep": { "dt": 0.016666668 },
            "PhysicsSettings": { "gravity": { "x": 0.0, "y": 0.0, "z": 0.0 }, "mode": "Dim3" }
        },
        "entities": [
            entity(3, "floor", json!({ "Transform": xform(0.0, 0.0, 0.0), "Collider": block(0.5) })),
            entity(4, "box", json!({ "Transform": xform(0.0, 3.0, 0.0), "Collider": block(0.5),
                                      "CollisionLayers": { "member": 2, "collides_with": 4294967295u32 } })),
            entity(5, "far", json!({ "Transform": xform(0.0, 6.0, 0.0), "Collider": block(0.5) })),
            entity(10, "probe", json!({ "Transform": xform(5.0, 0.0, 0.0), "Script": { "path": "probe.ts" } })),
        ]
    });
    if extra.iter().any(|(n, _)| *n == "other.ts") {
        let other = entity(11, "other", json!({ "Script": { "path": "other.ts" } }));
        scene["entities"].as_array_mut().unwrap().push(other);
    }
    std::fs::write(
        d.join("probe.scene.json"),
        serde_json::to_string_pretty(&scene).unwrap(),
    )
    .unwrap();
    d
}

/// Runs the probe's scene for `ticks`; returns the session and the `detail` of its `probe`
/// events. Fails on any script error.
fn probe_session(d: &Path, ticks: u64) -> (Agent, String, Vec<Value>) {
    let mut a = Agent::new(d, false);
    let s = call(
        &mut a,
        "session_start",
        json!({ "scene": "probe.scene.json", "seed": 1, "ticks": ticks }),
    );
    let id = s["session"].as_str().unwrap().to_string();
    let errors = call(
        &mut a,
        "observe_events",
        json!({ "session": id, "kind": "script_error" }),
    )["events"]
        .clone();
    assert_eq!(errors, json!([]), "script errors");
    let out = call(
        &mut a,
        "observe_events",
        json!({ "session": id, "kind": "probe", "limit": 1000 }),
    )["events"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| e["detail"].clone())
        .collect();
    (a, id, out)
}

fn probe(tag: &str, script: &str, extra: &[(&str, &str)], ticks: u64) -> Vec<Value> {
    probe_session(&probe_project(tag, script, extra), ticks).2
}

/// A script that runs `body` once, in its second tick (physics has stepped by then), and
/// emits `out`. `refuse(k, f)` records the error code `f` throws under `out[k]`.
fn once(body: &str) -> String {
    format!(
        "export function update(self: Entity): void {{\n  if (engine.tick !== 2) return;\n  const out: Record<string, any> = {{}};\n  const refuse = (k: string, f: () => void) => {{\n    try {{ f(); out[k] = \"allowed\"; }} catch (e) {{ out[k] = String((e as Error).message).split(\":\")[0]; }}\n  }};\n  {body}\n  engine.emit(\"probe\", out);\n}}\n"
    )
}

#[test]
fn set_resource_writes_validates_and_shows_in_the_same_tick() {
    let r = probe(
        "setres",
        &once(
            r#"engine.setResource("WindowControl", { lock_cursor: true, close: false });
  out.after = engine.resource("WindowControl");
  refuse("not_a_resource", () => engine.setResource("Transform" as any, {} as any));
  refuse("wrong_field", () => engine.setResource("WindowControl", { lock_cursor: "yes" } as any));
  refuse("unknown", () => engine.setResource("NoSuchThing" as any, {} as any));"#,
        ),
        &[],
        4,
    );
    assert_eq!(
        r[0],
        json!({ "after": { "lock_cursor": true, "close": false },
                "not_a_resource": "script.unknown_resource", "wrong_field": "script.bad_value",
                "unknown": "script.unknown_resource" })
    );
}

#[test]
fn a_script_changes_scene_and_asks_the_window_to_close() {
    let d = probe_project(
        "scenechange",
        &once(
            r#"engine.setResource("WindowControl", { lock_cursor: false, close: true });
  engine.setResource("SceneChange", { path: "next.scene.json" });"#,
        ),
        &[],
    );
    let next = json!({ "format": "marionette.scene", "version": 1, "resources": {},
                       "entities": [entity(77, "arrived", json!({}))] });
    std::fs::write(d.join("next.scene.json"), next.to_string()).unwrap();
    let mut a = Agent::new(&d, false);
    let s = call(
        &mut a,
        "session_start",
        json!({ "scene": "probe.scene.json", "seed": 1, "ticks": 4 }),
    );
    let id = s["session"].as_str().unwrap();
    let tree = call(&mut a, "observe_tree", json!({ "session": id, "limit": 50 }));
    assert_eq!(tree["total"], 1, "the new scene replaced the old one: {tree}");
    assert_eq!(tree["entities"][0]["id"], 77, "{tree}");
}

#[test]
fn spawn_and_clone_hand_starting_state_to_start() {
    let child = "export function start(self: Entity): void {\n  engine.emit(\"probe\", { name: self.name, hp: self.state.hp, tags: self.state.tags ?? null });\n}\nexport function update(self: Entity): void {}\n";
    let r = probe(
        "spawnstate",
        &once(
            r#"const e = engine.spawn({ Script: { path: "child.ts" } }, "kid", { hp: 7, tags: ["a"] });
  engine.clone(e, {}, "kid2", { hp: 9 });
  refuse("bad_component", () => engine.spawn({ Nope: {} } as any, "x", { a: 1 }));"#,
        ),
        &[("child.ts", child)],
        5,
    );
    let kids: Vec<&Value> = r.iter().filter(|v| v.get("hp").is_some()).collect();
    assert_eq!(kids.len(), 2, "{r:?}");
    assert!(
        kids.contains(&&json!({ "name": "kid", "hp": 7, "tags": ["a"] })),
        "{r:?}"
    );
    assert!(
        kids.contains(&&json!({ "name": "kid2", "hp": 9, "tags": null })),
        "{r:?}"
    );
    assert!(
        r.iter().any(|v| v["bad_component"] == "script.unknown_component"),
        "{r:?}"
    );
}

#[test]
fn patch_merges_objects_and_replaces_everything_else() {
    let r = probe(
        "patch",
        &once(
            r#"self.patch("Transform", { translation: { y: 9 } });
  out.t = self.get("Transform");
  refuse("bad_field", () => self.patch("Transform", { translation: { y: "up" } } as any));
  refuse("no_component", () => self.patch("Camera", {} as any));
  out.after_refusal = self.get("Transform")!.translation.y;"#,
        ),
        &[],
        4,
    );
    assert_eq!(r[0]["t"]["translation"], json!({ "x": 5, "y": 9, "z": 0 }));
    assert_eq!(r[0]["t"]["scale"], json!({ "x": 1, "y": 1, "z": 1 }));
    assert_eq!(r[0]["bad_field"], "script.bad_value");
    assert_eq!(r[0]["no_component"], "script.no_component");
    assert_eq!(r[0]["after_refusal"], 9);
}

#[test]
fn another_entitys_state_reads_and_refuses_writes() {
    let other = "export function start(self: Entity): void {\n  self.state.score = 3;\n  self.state.nested = { n: [1, 2] };\n}\nexport function update(self: Entity): void {}\n";
    let r = probe(
        "readstate",
        &once(
            r#"const o = engine.find("other")!;
  out.score = o.state.score;
  out.nested = o.state.nested;
  refuse("write", () => { o.state.score = 4; });
  refuse("write_nested", () => { o.state.nested.n.push(3); });
  refuse("delete", () => { delete o.state.score; });
  out.after = o.state.score;
  self.state.mine = 1;
  out.mine = self.state.mine;"#,
        ),
        &[("other.ts", other)],
        4,
    );
    assert_eq!(r[0]["score"], 3);
    assert_eq!(r[0]["nested"], json!({ "n": [1, 2] }));
    for k in ["write", "write_nested", "delete"] {
        assert_eq!(r[0][k], "script.read_only_state", "{k}: {:?}", r[0]);
    }
    assert_eq!(r[0]["after"], 3);
    assert_eq!(r[0]["mine"], 1, "self.state stays writable");
}

#[test]
fn overlap_shape_cast_and_ray_all_see_the_physics_world() {
    let r = probe(
        "queries",
        &once(
            r#"const ids = (l: { entity: Entity }[]) => l.map((h) => h.entity.id);
  out.overlap = engine.overlap({ Ball: { radius: 0.6 } }, { x: 0, y: 3, z: 0 }).map((e) => e.id);
  out.overlap_layer = engine.overlap({ Cuboid: { half_extents: [10, 10, 10] } }, { x: 0, y: 3, z: 0 }, { layers: 2 }).map((e) => e.id);
  out.overlap_excl = engine.overlap({ Ball: { radius: 0.6 } }, { x: 0, y: 3, z: 0 }, { exclude: 4 }).map((e) => e.id);
  out.cast = engine.shapeCast({ Ball: { radius: 0.2 } }, { x: 0, y: 10, z: 0 }, { x: 0, y: -1, z: 0 }, 20);
  out.cast_id = out.cast.entity.id;
  out.cast_none = engine.shapeCast({ Ball: { radius: 0.2 } }, { x: 50, y: 10, z: 0 }, { x: 0, y: -1, z: 0 }, 20);
  const all = engine.raycastAll({ x: 0, y: 10, z: 0 }, { x: 0, y: -1, z: 0 }, 100);
  out.all = ids(all);
  out.all_sorted = all.every((h, i) => i === 0 || all[i - 1].distance <= h.distance);
  out.all_short = ids(engine.raycastAll({ x: 0, y: 10, z: 0 }, { x: 0, y: -1, z: 0 }, 5));
  refuse("shape", () => engine.overlap({ Blob: { radius: 1 } } as any, { x: 0, y: 0, z: 0 }));
  refuse("size", () => engine.overlap({ Ball: { radius: -1 } }, { x: 0, y: 0, z: 0 }));
  refuse("cast_nan", () => engine.shapeCast({ Ball: { radius: 1 } }, { x: 0, y: 0, z: 0 }, { x: 0, y: 1, z: 0 }, -1));
  refuse("ray_nan", () => engine.raycastAll({ x: 0, y: NaN, z: 0 }, { x: 0, y: 1, z: 0 }, 5));"#,
        ),
        &[],
        4,
    );
    let r = &r[0];
    assert_eq!(r["overlap"], json!([4]));
    assert_eq!(r["overlap_layer"], json!([4]), "only the box on layer 2");
    assert_eq!(r["overlap_excl"], json!([]));
    assert_eq!(r["cast_id"], 5, "the highest box is hit first from above");
    assert_eq!(r["cast_none"], Value::Null);
    assert_eq!(r["all"], json!([5, 4, 3]));
    assert_eq!(r["all_sorted"], true);
    assert_eq!(r["all_short"], json!([5]));
    for k in ["shape", "size", "cast_nan", "ray_nan"] {
        assert_eq!(r[k], "script.bad_value", "{k}: {r}");
    }
}

/// `script_check` (decision 0368): a fixture folder with one file per problem gives exactly
/// the expected codes, lines and files; `project_validate` reports the same problems.
#[test]
fn script_check_reports_one_code_per_broken_fixture_file() {
    let fixture = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/script_check");
    let mut agent = Agent::new(&fixture, false);
    let out = call(&mut agent, "script_check", json!({ "limit": 100 }));
    let found: Vec<(String, String, u64)> = out["diagnostics"]
        .as_array()
        .unwrap()
        .iter()
        .map(|d| {
            (
                d["file"].as_str().unwrap().to_string(),
                d["code"].as_str().unwrap().to_string(),
                d["line"].as_u64().unwrap_or(0),
            )
        })
        .collect();
    let mut want: Vec<(&str, &str, u64)> = vec![
        ("scripts/component.ts", "script.unknown_component", 2),
        ("scripts/component.ts", "script.unknown_component", 3),
        ("scripts/import.ts", "script.import_missing", 1),
        ("scripts/member.ts", "script.unknown_engine_member", 2),
        ("scripts/no_update.ts", "script.no_update", 0),
        ("scripts/resource.ts", "script.unknown_resource", 2),
        ("scripts/state.ts", "script.module_state", 1),
        ("scripts/syntax.ts", "script.syntax", 2),
    ];
    let mut found_sorted = found.clone();
    found_sorted.sort();
    want.sort();
    let want: Vec<(String, String, u64)> = want
        .into_iter()
        .map(|(f, c, l)| (f.into(), c.into(), l))
        .collect();
    assert_eq!(found_sorted, want, "{out}");
    assert_eq!(out["ok"], false);
    assert_eq!(
        out["files_checked"], 9,
        "eight scripts and the helper they import: {out}"
    );
    assert_eq!(out["types_checked"], false);
    // The nearest name is the fix.
    let first = &out["diagnostics"]
        .as_array()
        .unwrap()
        .iter()
        .find(|d| d["line"] == 2 && d["file"] == "scripts/component.ts")
        .unwrap();
    assert!(first["fix"].as_str().unwrap().contains("Transform"), "{first}");

    // Paging: one at a time, same total.
    let page = call(&mut agent, "script_check", json!({ "limit": 1, "offset": 3 }));
    assert_eq!(page["total"], out["total"]);
    assert_eq!(page["diagnostics"].as_array().unwrap().len(), 1);

    // A named file: checked on its own (a helper is not an entry, an entry must export update).
    let one = call(
        &mut agent,
        "script_check",
        json!({ "files": ["scripts/no_update.ts"] }),
    );
    assert_eq!(one["files_checked"], 1);
    assert_eq!(one["diagnostics"][0]["code"], "script.no_update");
    let helper = call(
        &mut agent,
        "script_check",
        json!({ "files": ["scripts/helper.ts"] }),
    );
    assert_eq!(helper["ok"], true, "{helper}");
    assert_eq!(helper["total"], 0);

    // The cheap checks are part of project_validate.
    let mut all = call(&mut agent, "project_validate", json!({}));
    assert_eq!(all["ok"], false);
    let mut files = all["files"].as_array().unwrap().clone();
    while let Some(next) = all["next_offset"].as_u64() {
        all = call(&mut agent, "project_validate", json!({ "offset": next }));
        files.extend(all["files"].as_array().unwrap().iter().cloned());
    }
    assert_eq!(all["total"], files.len());
    let report = |p: &str| {
        files
            .iter()
            .find(|f| f["path"] == p)
            .unwrap_or_else(|| panic!("{p} in {all}"))
    };
    assert_eq!(
        report("scripts/syntax.ts")["diagnostics"][0]["code"],
        "script.syntax"
    );
    assert_eq!(report("scripts/state.ts")["ok"], true, "a warning does not fail");
    assert!(
        !files.iter().any(|f| f["path"] == "scripts/good.ts"),
        "clean files add no report"
    );
}

/// With `types: true` the result says whether `tsc` ran; when it did, a type error that only
/// `tsc` sees is reported with the file and line.
#[test]
fn script_check_runs_tsc_when_asked_and_says_when_it_did_not() {
    let d = std::env::temp_dir().join(format!("sproutyard-script-check-tsc-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    std::fs::write(
        d.join("marionette.json"),
        r#"{"format":"marionette.project","name":"t","version":1}"#,
    )
    .unwrap();
    std::fs::write(
        d.join("main.scene.json"),
        r#"{"format":"marionette.scene","version":1,"entities":[{"id":1,"name":"a","components":{"Script":{"path":"a.ts"}}}]}"#,
    )
    .unwrap();
    std::fs::write(
        d.join("a.ts"),
        "export function update(self: Entity): void {\n  const n: number = \"x\";\n}\n",
    )
    .unwrap();
    let mut agent = Agent::new(&d, false);
    let plain = call(&mut agent, "script_check", json!({}));
    assert_eq!(
        plain["total"], 0,
        "the cheap checks do not type expressions: {plain}"
    );
    assert!(plain["note"].as_str().unwrap().contains("types: true"));
    let typed = call(&mut agent, "script_check", json!({ "types": true }));
    if typed["types_checked"] == true {
        assert_eq!(typed["diagnostics"][0]["code"], "script.type", "{typed}");
        assert_eq!(typed["diagnostics"][0]["file"], "a.ts");
        assert_eq!(typed["diagnostics"][0]["line"], 2);
        assert_eq!(typed["ok"], false);
    } else {
        assert!(typed["note"].as_str().unwrap().contains("tsc"), "{typed}");
    }
    let _ = std::fs::remove_dir_all(&d);
}

/// The proof games, the scripted examples and the starter templates have nothing to report.
#[test]
fn script_check_is_quiet_on_the_proof_games_and_starter_templates() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    for game in [
        "lantern-keeper",
        "ember-run",
        "cloudstep",
        "crystal-ward",
        "dust-circuit",
        "signal-yard",
        "gearbug-garden",
        "comet-hopper",
        "many-hands",
        "paper-boats",
        "fluid-lab",
    ] {
        let mut agent = Agent::new(root.join("games").join(game), false);
        let out = call(&mut agent, "script_check", json!({ "limit": 100 }));
        assert!(out["files_checked"].as_u64().unwrap() > 0, "{game}: {out}");
        assert_eq!(out["total"], 0, "{game}: {out}");
    }
    let mut examples = Agent::new(root.join("examples"), false);
    let out = call(&mut examples, "script_check", json!({ "limit": 100 }));
    assert!(out["files_checked"].as_u64().unwrap() > 0, "{out}");
    assert_eq!(out["total"], 0, "examples: {out}");

    let tmp = std::env::temp_dir().join(format!("sproutyard-script-check-make-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp);
    std::fs::create_dir_all(&tmp).unwrap();
    std::fs::write(
        tmp.join("marionette.json"),
        r#"{"format":"marionette.project","name":"t","version":1}"#,
    )
    .unwrap();
    let mut agent = Agent::new(&tmp, false);
    for (name, prompt) in [
        (
            "maze",
            "a cozy game where you play as a moth who collects paper lanterns and avoids bats",
        ),
        (
            "platformer",
            "a space platformer, jump over alien slime and collect star crystals",
        ),
    ] {
        call(
            &mut agent,
            "game_make",
            json!({ "path": name, "prompt": prompt, "skip_interview": true }),
        );
        let mut game = Agent::new(tmp.join(name), false);
        let out = call(&mut game, "script_check", json!({}));
        assert!(out["files_checked"].as_u64().unwrap() > 0, "{name}: {out}");
        assert_eq!(out["total"], 0, "{name}: {out}");
        let all = call(&mut game, "project_validate", json!({}));
        assert_eq!(all["ok"], true, "{name}: {all}");
    }
    let _ = std::fs::remove_dir_all(&tmp);
}

/// A project for the save tests (decision 0370): a probe running `script`, an action map (so
/// both a run with a save folder and one without hold `ActionState` from the start) and a
/// `SaveFormat`.
#[cfg(feature = "save")]
fn save_project(tag: &str, script: &str) -> PathBuf {
    let d = probe_project(tag, script, &[]);
    let map = json!({ "format": "marionette.input-map", "version": 1,
                      "actions": { "jump": { "bindings": [ { "input": "key:Space", "scale": 1 } ] } } });
    std::fs::write(d.join("probe.actions.json"), map.to_string()).unwrap();
    let path = d.join("probe.scene.json");
    let mut scene: Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    scene["resources"]["InputConfig"] = json!({ "action_map": "probe.actions.json" });
    scene["resources"]["SaveFormat"] = json!({ "game": "probe", "version": 1, "autosave_every": 0,
                                               "autosave_slots": 3, "migrations": "" });
    std::fs::write(&path, serde_json::to_string_pretty(&scene).unwrap()).unwrap();
    d
}

/// Saves at a checkpoint, changes the world, then loads from the script.
#[cfg(feature = "save")]
const CHECKPOINT_SCRIPT: &str = r#"export function update(self: Entity): void {
  self.state.n = (self.state.n ?? 0) + 1;
  if (engine.tick === 10) engine.save("checkpoint", "Gate");
  if (engine.tick === 20) self.patch("Transform", { translation: { x: 99 } });
  if (engine.tick === 30) engine.load("checkpoint");
  const answer = engine.action("save.load");
  if (answer !== 0) self.patch("Transform", { translation: { y: answer } });
}
"#;

#[cfg(feature = "save")]
#[test]
fn a_script_loads_its_checkpoint_and_the_world_has_the_hash_of_the_save() {
    let d = save_project("saveload", CHECKPOINT_SCRIPT);
    let mut a = Agent::new(&d, false);
    let b = call(
        &mut a,
        "scene_run",
        json!({ "scene": "probe.scene.json", "seed": 1, "ticks": 31, "saves": "saves" }),
    );
    let load = &b["saves"]["load"];
    assert_eq!(load["answer"], 1.0, "{b}");
    assert_eq!(load["slot"], "checkpoint", "{b}");
    let saved_tick = load["loaded"]["tick"].as_u64().unwrap();
    assert!(load["loaded"]["exact"].as_bool().unwrap(), "{b}");
    // The same scene run to the save's tick without any save folder.
    let plain = call(
        &mut a,
        "scene_run",
        json!({ "scene": "probe.scene.json", "seed": 1, "ticks": saved_tick }),
    );
    assert_eq!(
        b["state_hash"], plain["state_hash"],
        "after the load the world is the saved one"
    );
    // A scenario says the same: the load, its event, and the save's hash.
    let r = call(
        &mut a,
        "test_run",
        json!({ "scenario": { "scene": "probe.scene.json", "seed": 1, "ticks": 31, "saves": "saves2",
            "assertions": [ { "state_hash": plain["state_hash"] },
                            { "event": { "kind": "save_loaded", "at_least": 1 } } ] } }),
    );
    assert_eq!(r["passed"], 1, "{r}");
    // The game goes on after the load and sees the answer on the next tick.
    let on = call(
        &mut a,
        "test_run",
        json!({ "scenario": { "scene": "probe.scene.json", "seed": 1, "ticks": 40, "saves": "saves3",
            "assertions": [ { "field": { "entity": 10, "path": "Transform.translation.y", "op": "eq", "value": 1 } },
                            { "field": { "entity": 10, "path": "Transform.translation.x", "op": "eq", "value": 5 } } ] } }),
    );
    assert_eq!(on["passed"], 1, "{on}");
}

#[cfg(feature = "save")]
#[test]
fn a_damaged_slot_answers_with_its_code_and_the_game_goes_on() {
    let d = save_project("savedamaged", CHECKPOINT_SCRIPT);
    std::fs::create_dir_all(d.join("saves")).unwrap();
    std::fs::write(d.join("saves/checkpoint.msave"), "MARIONETTE-SAVE 1\nnot json\n").unwrap();
    // The script's own save at tick 10 would repair the slot: use a script that only loads.
    let script =
        CHECKPOINT_SCRIPT.replace("engine.save(\"checkpoint\", \"Gate\")", "engine.log(\"no save\")");
    std::fs::write(d.join("probe.ts"), script).unwrap();
    let mut a = Agent::new(&d, false);
    let r = call(
        &mut a,
        "scene_run",
        json!({ "scene": "probe.scene.json", "seed": 1, "ticks": 40, "saves": "saves" }),
    );
    let load = &r["saves"]["load"];
    assert_eq!(load["answer"], -2.0, "{r}");
    assert_eq!(load["code"], "save.corrupt", "{r}");
    let t = call(
        &mut a,
        "test_run",
        json!({ "scenario": { "scene": "probe.scene.json", "seed": 1, "ticks": 40, "saves": "saves",
            "assertions": [ { "field": { "entity": 10, "path": "Transform.translation.y", "op": "eq", "value": -2 } },
                            { "field": { "entity": 10, "path": "Transform.translation.x", "op": "eq", "value": 99 } },
                            { "event": { "kind": "save_load_failed", "at_least": 1 } } ] } }),
    );
    assert_eq!(t["passed"], 1, "{t}");
}

#[cfg(feature = "save")]
#[test]
fn a_slot_menu_recording_replays_to_the_same_hash_on_a_machine_with_other_slots() {
    // The menu copies what it may branch on into hashed state every tick.
    let menu = r#"export function update(self: Entity): void {
  self.patch("Transform", { translation: { x: engine.action("save.slots"), y: engine.saveSlot("slot-1"), z: engine.saveSlot("slot-2") } });
}
"#;
    let d = save_project("savemenu", menu);
    // This machine: slot-1 saved, slot-2 damaged.
    std::fs::write(d.join("saver.ts"), "export function update(self: Entity): void {\n  if (engine.tick === 1) engine.save(\"slot-1\", \"Gate\");\n}\n").unwrap();
    let scene_text = std::fs::read_to_string(d.join("probe.scene.json")).unwrap();
    std::fs::write(
        d.join("saver.scene.json"),
        scene_text.replace("probe.ts", "saver.ts"),
    )
    .unwrap();
    let mut a = Agent::new(&d, false);
    call(
        &mut a,
        "scene_run",
        json!({ "scene": "saver.scene.json", "ticks": 3, "saves": "mine" }),
    );
    std::fs::write(d.join("mine/slot-2.msave"), "damaged").unwrap();
    let live = call(
        &mut a,
        "scene_run",
        json!({ "scene": "probe.scene.json", "seed": 1, "ticks": 20, "saves": "mine", "record": "menu.inputs.json" }),
    );
    let t = call(
        &mut a,
        "test_run",
        json!({ "scenario": { "scene": "probe.scene.json", "seed": 1, "ticks": 20, "saves": "mine",
            "assertions": [ { "field": { "entity": 10, "path": "Transform.translation.x", "op": "eq", "value": 1 } },
                            { "field": { "entity": 10, "path": "Transform.translation.y", "op": "eq", "value": 1 } },
                            { "field": { "entity": 10, "path": "Transform.translation.z", "op": "eq", "value": -1 } } ] } }),
    );
    assert_eq!(t["passed"], 1, "the menu saw this machine's slots: {t}");
    // Another machine: other slots. Run live there, the menu sees them and hashes differently...
    std::fs::create_dir_all(d.join("theirs")).unwrap();
    let theirs = call(
        &mut a,
        "scene_run",
        json!({ "scene": "probe.scene.json", "seed": 1, "ticks": 20, "saves": "theirs" }),
    );
    assert_ne!(theirs["state_hash"], live["state_hash"]);
    // ...but the recording replays (without a save folder) to the hash of the session.
    let replay = call(
        &mut a,
        "scene_run",
        json!({ "scene": "probe.scene.json", "seed": 1, "ticks": 20, "input": "menu.inputs.json" }),
    );
    assert_eq!(replay["state_hash"], live["state_hash"], "{replay}");
}

/// Decision 0916: `delete_request` removes that slot's own files and nothing else, refuses a
/// name that is not a slot and a request without one, and a run fed a recording deletes nothing.
#[cfg(feature = "save")]
const DELETE_SCRIPT: &str = r#"export function update(self: Entity): void {
  if (engine.tick === 1) { engine.save("slot-1", "A"); engine.save("slot-2", "B"); }
  if (engine.tick === 5) engine.deleteSave("slot-1");
  if (engine.tick === 6) { engine.deleteSave("../outside"); engine.deleteSave("slot-2/../../outside"); engine.emit("delete_request"); }
  self.patch("Transform", { translation: { x: engine.saveSlot("slot-1"), y: engine.saveSlot("slot-2"), z: engine.action("save.slots") } });
}
"#;

#[cfg(feature = "save")]
#[test]
fn a_delete_request_removes_only_its_own_slot_and_a_replay_deletes_nothing() {
    let d = save_project("savedelete", DELETE_SCRIPT);
    // Files a bad name could reach if it were used as a path.
    std::fs::write(d.join("outside.msave"), "keep").unwrap();
    std::fs::create_dir_all(d.join("saves")).unwrap();
    std::fs::write(d.join("saves/keep.txt"), "keep").unwrap();
    let mut a = Agent::new(&d, false);
    let t = call(
        &mut a,
        "test_run",
        json!({ "scenario": { "scene": "probe.scene.json", "seed": 1, "ticks": 12, "saves": "saves",
            "assertions": [ { "field": { "entity": 10, "path": "Transform.translation.x", "op": "eq", "value": 0 } },
                            { "field": { "entity": 10, "path": "Transform.translation.y", "op": "eq", "value": 1 } },
                            { "field": { "entity": 10, "path": "Transform.translation.z", "op": "eq", "value": 1 } },
                            { "event": { "kind": "save_deleted", "at_least": 1, "at_most": 1 } },
                            { "event": { "kind": "save_delete_failed", "at_least": 3, "at_most": 3 } } ] } }),
    );
    assert_eq!(t["passed"], 1, "{t}");
    assert!(!d.join("saves/slot-1.msave").exists());
    assert!(!d.join("saves/slot-1.msave.bak").exists());
    assert!(d.join("saves/slot-2.msave").exists());
    assert!(d.join("saves/keep.txt").exists());
    assert!(d.join("outside.msave").exists());
    // A recording of a session that deleted: fed back with a save folder, nothing goes.
    let live = call(
        &mut a,
        "scene_run",
        json!({ "scene": "probe.scene.json", "seed": 1, "ticks": 12, "saves": "rec", "record": "delete.inputs.json" }),
    );
    assert_eq!(live["saves"]["deleted"], 1, "{live}");
    std::fs::create_dir_all(d.join("mine")).unwrap();
    std::fs::copy(d.join("saves/slot-2.msave"), d.join("mine/slot-1.msave")).unwrap();
    let replay = call(
        &mut a,
        "scene_run",
        json!({ "scene": "probe.scene.json", "seed": 1, "ticks": 12, "saves": "mine", "input": "delete.inputs.json" }),
    );
    assert_eq!(replay["saves"]["deleted"], 0, "{replay}");
    assert!(
        d.join("mine/slot-1.msave").exists(),
        "a replay deleted a save: {replay}"
    );
    let problems = replay["saves"]["problems"].to_string();
    assert!(problems.contains("not live play"), "{replay}");
}

#[cfg(feature = "save")]
#[test]
fn without_a_save_host_a_load_request_is_only_an_event_headless_and_in_lockstep() {
    let d = save_project("savenohost", CHECKPOINT_SCRIPT);
    let mut a = Agent::new(&d, false);
    let t = call(
        &mut a,
        "test_run",
        json!({ "scenario": { "scene": "probe.scene.json", "seed": 1, "ticks": 40,
            "assertions": [ { "event": { "kind": "load_request", "at_least": 1 } },
                            { "event": { "kind": "save_loaded", "at_most": 0 } },
                            { "field": { "entity": 10, "path": "Transform.translation.x", "op": "eq", "value": 99 } } ] } }),
    );
    assert_eq!(t["passed"], 1, "{t}");
    // Lockstep: no peer hosts saves, so the request changes nothing and every peer agrees.
    let n = call(
        &mut a,
        "net_simulate",
        json!({ "scene": "probe.scene.json", "players": 2, "ticks": 60, "hash_interval": 10 }),
    );
    assert_eq!(n["all_equal"], true, "{n}");
    assert_eq!(n["desyncs"], json!([]), "{n}");
}
