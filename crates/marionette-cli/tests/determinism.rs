//! Determinism on every axis (package TLS-12, decisions 0646 and 0647): the source check of
//! the forbidden list in simulation crates, the hash set every build runs, and the report that
//! names the first different tick through `state_bisect`. The matrix of builds and machines
//! itself runs in `.github/workflows/determinism.yml`.

use marionette_agent::Agent;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn tmp(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("marionette-determinism-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn call(agent: &mut Agent, op: &str, input: Value) -> Value {
    match agent.call(op, input) {
        Ok(v) => v,
        Err(e) => panic!("{op}: {e:?}"),
    }
}

#[test]
fn simulation_source_holds_nothing_the_rules_forbid() {
    let mut agent = Agent::new(repo(), true);
    let r = call(&mut agent, "test_determinism_source", json!({"limit": 20}));
    assert!(r["files"].as_u64().unwrap() > 50, "{r}");
    assert_eq!(
        r["ok"], true,
        "forbidden in simulation code (ARCHITECTURE.md, Determinism): {r:#}"
    );
    assert!(
        r.get("stale").is_none(),
        "allow entries that match nothing: {r:#}"
    );
}

#[test]
fn a_planted_standard_library_sin_in_a_system_fails_the_check() {
    let root = tmp("planted");
    let src = root.join("game/src");
    std::fs::create_dir_all(&src).unwrap();
    std::fs::write(
        src.join("spin.rs"),
        "use bevy_ecs::prelude::*;\n\n/// Turns every spinner a little each tick.\n\
         pub fn spin(mut q: Query<&mut Spinner>) {\n    for mut s in &mut q {\n        \
         s.angle += 0.1;\n        s.y = s.angle.sin() * s.radius;\n    }\n}\n",
    )
    .unwrap();
    let config = json!({
        "format": "marionette.determinism-source",
        "dirs": ["game/src"],
        "allow": [],
    });
    std::fs::write(root.join("check.json"), config.to_string()).unwrap();
    let mut agent = Agent::new(&root, true);
    let r = call(
        &mut agent,
        "test_determinism_source",
        json!({"config": "check.json"}),
    );
    assert_eq!(r["ok"], false, "{r}");
    assert_eq!(r["total"], 1, "{r}");
    let f = &r["findings"][0];
    assert_eq!(f["file"], "game/src/spin.rs");
    assert_eq!(f["line"], 7);
    assert_eq!(f["token"], ".sin(");
    assert_eq!(f["class"], "float");

    // Allowed with a reason, it passes; a reason that no longer matches is reported.
    let config = json!({
        "format": "marionette.determinism-source",
        "dirs": ["game/src"],
        "allow": [
            {"file": "game/src/spin.rs", "token": ".sin(", "reason": "a test of the allow list"},
            {"file": "game/src/gone.rs", "token": "HashMap", "reason": "stale"},
        ],
    });
    std::fs::write(root.join("check.json"), config.to_string()).unwrap();
    let r = call(
        &mut agent,
        "test_determinism_source",
        json!({"config": "check.json"}),
    );
    assert_eq!(r["ok"], true, "{r}");
    assert_eq!(r["stale"], json!(["game/src/gone.rs HashMap"]));
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn the_hash_set_runs_and_matches_the_pinned_drift_hash() {
    let dir = tmp("set");
    let out = dir.join("trace.json");
    let mut agent = Agent::new(repo(), false);
    // Every run of the set loads and steps (a short run; the matrix runs 10,000 ticks).
    let r = call(&mut agent, "state_hashset", json!({"ticks": 2}));
    let set: Value =
        serde_json::from_str(&std::fs::read_to_string(repo().join("determinism/hashset.json")).unwrap())
            .unwrap();
    assert_eq!(r["runs"], set["runs"].as_array().unwrap().len(), "{r}");

    // A trace records a hash after every tick and ends on the drift scene's pinned hash.
    let r = call(
        &mut agent,
        "state_hashset",
        json!({"only": ["drift"], "ticks": 1000, "every": 10, "label": "here", "out": out.to_str().unwrap()}),
    );
    assert_eq!(r["ticks"], 1000);
    let trace: Value = serde_json::from_str(&std::fs::read_to_string(&out).unwrap()).unwrap();
    let run = &trace["runs"][0];
    assert_eq!(
        run["hash"],
        "7441258fdf64141911d44e0608c48498897564168684fdd86cd244e149926558"
    );
    assert_eq!(run["hashes"].as_str().unwrap().len(), (1000 / 10 + 1) * 16);
    assert_eq!(trace["label"], "here");
    let _ = std::fs::remove_dir_all(&dir);
}

/// A trace of the drift run whose hashes differ from `tick` on, as another machine that
/// computed something differently would write it.
fn planted_trace(agent: &mut Agent, dir: &Path, every: u64, tick: u64, explain: bool) -> PathBuf {
    let out = dir.join(format!("other-{every}.json"));
    let mut input = json!({"only": ["drift"], "ticks": 200, "every": every, "label": "other", "out": out.to_str().unwrap()});
    if explain {
        input["explain"] = json!({"run": "drift", "tick": tick});
    }
    call(agent, "state_hashset", input);
    let mut trace: Value = serde_json::from_str(&std::fs::read_to_string(&out).unwrap()).unwrap();
    let run = &mut trace["runs"][0];
    let step = run["every"].as_u64().unwrap();
    let hashes = run["hashes"].as_str().unwrap().to_string();
    let changed: String = hashes
        .as_bytes()
        .chunks(16)
        .enumerate()
        .map(|(i, h)| {
            if i as u64 * step >= tick {
                "f".repeat(16)
            } else {
                String::from_utf8(h.to_vec()).unwrap()
            }
        })
        .collect();
    run["hashes"] = json!(changed);
    run["hash"] = json!("f".repeat(64));
    if let Some(snaps) = run.get_mut("snapshots").and_then(Value::as_array_mut) {
        for s in snaps {
            if s["tick"] == tick {
                let mut scene: Value = serde_json::from_str(s["scene"].as_str().unwrap()).unwrap();
                let anchor = scene["entities"]
                    .as_array_mut()
                    .unwrap()
                    .iter_mut()
                    .find(|e| e["name"] == "anchor")
                    .unwrap();
                anchor["components"]["Position"]["x"] = json!(0.5);
                s["scene"] = json!(scene.to_string());
            }
        }
    }
    std::fs::write(&out, trace.to_string()).unwrap();
    out
}

#[test]
fn a_mismatch_report_names_the_first_different_tick_through_state_bisect() {
    let dir = tmp("mismatch");
    let mut agent = Agent::new(repo(), false);

    // Every tick recorded: the exact tick.
    let other = planted_trace(&mut agent, &dir, 1, 137, false);
    let r = call(
        &mut agent,
        "state_hashset",
        json!({"only": ["drift"], "ticks": 200, "against": [other.to_str().unwrap()]}),
    );
    assert_eq!(r["compared"][0]["label"], "other", "{r}");
    assert_eq!(r["compared"][0]["differ"], 1, "{r}");
    let m = &r["mismatches"][0];
    assert_eq!(m["run"], "drift");
    assert_eq!(m["bisect"]["first_tick"], 137, "{r:#}");
    assert_eq!(m["bisect"]["last_equal_tick"], 136, "{r:#}");
    assert!(m["next"].as_str().unwrap().contains("\"tick\": 137"), "{r:#}");

    // Every 10 ticks: a window, and the step that narrows it.
    let other = planted_trace(&mut agent, &dir, 10, 137, false);
    let r = call(
        &mut agent,
        "state_hashset",
        json!({"only": ["drift"], "ticks": 200, "against": [other.to_str().unwrap()]}),
    );
    let b = &r["mismatches"][0]["bisect"];
    assert_eq!(
        (b["last_equal_tick"].as_u64(), b["first_tick"].as_u64()),
        (Some(130), Some(140)),
        "{r:#}"
    );
    assert_eq!(b["recorded_every"], 10);

    // The other build reran with `explain`: the exact tick and the field that differs.
    let other = planted_trace(&mut agent, &dir, 10, 140, true);
    let r = call(
        &mut agent,
        "state_hashset",
        json!({"only": ["drift"], "ticks": 200, "against": [other.to_str().unwrap()]}),
    );
    let m = &r["mismatches"][0];
    assert_eq!(m["bisect"]["first_tick"], 140, "{r:#}");
    assert!(m.get("next").is_none(), "{r:#}");
    let d = &m["bisect"]["diff"]["diff"]["differences"][0];
    assert_eq!(d["component"], "Position", "{r:#}");
    assert_eq!(d["field"], "/x", "{r:#}");
    assert_eq!(d["b"], 0.5, "{r:#}");

    // The same through `state_bisect` directly.
    let r = call(
        &mut agent,
        "state_bisect",
        json!({"a": {"scene": "examples/drift.scene.json", "seed": 1},
               "b": {"trace": other.to_str().unwrap(), "name": "drift"}, "ticks": 200}),
    );
    assert_eq!(r["first_tick"], 140, "{r:#}");
    let _ = std::fs::remove_dir_all(&dir);
}
