//! Kits (roadmap AI-5, decisions 0661 and 0662): the compiled-in file lists match `kits/` on
//! disk, every `kit.json` is short, and a new project gets both shipped kits by operation,
//! passes their scenario tests, keeps an edited kit file across an update, and keeps the
//! pickups count across a save and a load.

#![cfg(feature = "script")]

use engine_agent::Agent;
use engine_agent::kits::{ALL, NEW_SUFFIX};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn gpu_required() -> bool {
    std::env::var("SPROUTYARD_REQUIRE_GPU").as_deref() == Ok("1")
}

fn temp_dir(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("sproutyard-kits-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn call(agent: &mut Agent, op: &str, input: Value) -> Value {
    agent
        .call(op, input.clone())
        .unwrap_or_else(|e| panic!("{op} {input}: {}", serde_json::to_string(&e).unwrap()))
}

fn files_under(dir: &Path, base: &Path, out: &mut Vec<String>) {
    for e in std::fs::read_dir(dir).unwrap() {
        let p = e.unwrap().path();
        if p.is_dir() {
            files_under(&p, base, out);
        } else {
            out.push(p.strip_prefix(base).unwrap().to_string_lossy().replace('\\', "/"));
        }
    }
}

#[test]
fn compiled_in_kits_match_the_kits_folder() {
    let mut on_disk: Vec<String> = std::fs::read_dir(repo().join("kits"))
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.is_dir())
        .map(|p| p.file_name().unwrap().to_string_lossy().into_owned())
        .collect();
    on_disk.sort();
    let names: Vec<&str> = ALL.iter().map(|k| k.name).collect();
    assert_eq!(
        names, on_disk,
        "every folder under kits/ is listed in kits::ALL, sorted"
    );
    for kit in ALL {
        let dir = repo().join("kits").join(kit.name);
        let mut files = Vec::new();
        files_under(&dir, &dir, &mut files);
        files.retain(|f| f != "kit.json");
        files.sort();
        let listed: Vec<&str> = kit.files.iter().map(|f| f.path).collect();
        assert_eq!(
            listed, files,
            "kit `{}`: kits::ALL lists exactly its files",
            kit.name
        );
        // Area rule (roadmap kits.md): an agent can use a kit after reading under 1.5 KB.
        assert!(
            kit.manifest.len() <= 1536,
            "{}: kit.json is {} bytes",
            kit.name,
            kit.manifest.len()
        );
        let m = kit.manifest_json();
        assert_eq!(m["format"], "marionette.kit");
        assert_eq!(m["name"], kit.name);
        assert!(kit.version() >= 1);
        for key in ["purpose", "parameters", "example", "events", "needs", "cost"] {
            assert!(!m[key].is_null(), "{}: kit.json has `{key}`", kit.name);
        }
        // Scripts and prefabs live in the kit's home, so their paths work from `scenes/`.
        for f in kit.files {
            let home = format!("scenes/kits/{}/", kit.name);
            let ok = f.path.starts_with(&home)
                || (f.path.starts_with("scenes/kit-") && f.path.ends_with(".scene.json"))
                || f.path.starts_with("tests/kit-");
            assert!(ok, "{}: `{}` is outside the kit's places", kit.name, f.path);
        }
    }
}

#[test]
fn kit_list_is_small() {
    let mut agent = Agent::new(repo(), true);
    // Paged by bytes (AI-11): every page fits in 2 KB and the pages together list every kit.
    let mut seen = 0;
    let mut offset = Some(0);
    while let Some(o) = offset {
        let list = call(&mut agent, "kit_list", json!({ "offset": o }));
        let text = serde_json::to_string(&list).unwrap();
        assert!(text.len() < 2048, "kit_list is {} bytes", text.len());
        assert_eq!(list["total"], ALL.len());
        seen += list["kits"].as_array().unwrap().len();
        offset = list["next_offset"].as_u64().map(|n| n as usize);
    }
    assert_eq!(seen, ALL.len());
    let info = call(&mut agent, "kit_info", json!({ "name": "health" }));
    assert_eq!(info["files"][0], "scenes/kits/health/kit.json");
    let err = agent.call("kit_info", json!({ "name": "nope" })).unwrap_err();
    assert_eq!(err.0[0].code, "kit.unknown");
}

/// Runs every scenario test of the project; without a GPU (and unless one is required) the
/// image checks are left out and the rest still runs.
fn run_tests(agent: &mut Agent, root: &Path) -> Vec<Value> {
    let gpu = engine_render::Gpu::headless().is_ok();
    assert!(
        gpu || !gpu_required(),
        "SPROUTYARD_REQUIRE_GPU=1 but no GPU adapter"
    );
    let mut files = Vec::new();
    files_under(&root.join("tests"), root, &mut files);
    files.retain(|f| f.ends_with(".test.json"));
    files.sort();
    let mut out = Vec::new();
    for f in files {
        let mut scenario: Value =
            serde_json::from_str(&std::fs::read_to_string(root.join(&f)).unwrap()).unwrap();
        if !gpu {
            eprintln!("{f}: no GPU, image check skipped");
            scenario.as_object_mut().unwrap().remove("image");
        }
        let r = call(agent, "test_run", json!({ "scenario": scenario }));
        let result = &r["results"][0];
        assert_eq!(result["passed"], true, "{f}: {result}");
        out.push(result.clone());
    }
    out
}

#[test]
fn a_new_project_gets_every_kit_and_their_tests_pass() {
    let root = temp_dir("new");
    let mut agent = Agent::new(&root, false);
    call(&mut agent, "project_init", json!({ "path": "game" }));
    let game = root.join("game");
    let mut agent = Agent::new(&game, false);
    for name in [
        "checkpoints",
        "enemies",
        "grid",
        "health",
        "locomotion",
        "menus",
        "pickups",
        "platformer",
        "scoreboard",
        "spawners",
        "topdown",
        "weapons",
    ] {
        let out = call(&mut agent, "kit_add", json!({ "name": name }));
        assert!(out["kept"].as_array().unwrap().is_empty(), "{out}");
        assert!(game.join(format!("scenes/kits/{name}/kit.json")).is_file());
    }
    let results = run_tests(&mut agent, &game);
    assert_eq!(
        results.len(),
        1 + 25 + 9,
        "the project's own test, twenty-five of the other kits and nine of the platformer kit"
    );
    let valid = call(&mut agent, "project_validate", json!({}));
    assert_eq!(valid["ok"], true, "{valid}");
    let list = call(&mut agent, "kit_list", json!({}));
    assert_eq!(list["kits"][0]["added"], 1);

    // The game edits one kit file; adding the kit again keeps the edit.
    let edited = "scenes/kits/health/health_body.ts";
    let mut text = std::fs::read_to_string(game.join(edited)).unwrap();
    text.push_str("// the game's own change\n");
    std::fs::write(game.join(edited), &text).unwrap();
    let st = call(&mut agent, "kit_status", json!({ "name": "health" }));
    assert_eq!(st["kits"][0]["name"], "health", "{st}");
    let row = st["kits"][0]["files"]
        .as_array()
        .unwrap()
        .iter()
        .find(|f| f["path"] == edited)
        .unwrap()
        .clone();
    assert_eq!(row["state"], "edited", "{st}");
    let again = call(&mut agent, "kit_add", json!({ "name": "health" }));
    assert!(again["written"].as_array().unwrap().is_empty(), "{again}");
    assert_eq!(std::fs::read_to_string(game.join(edited)).unwrap(), text);
    assert!(
        !game.join(format!("{edited}{NEW_SUFFIX}")).exists(),
        "same kit version: nothing beside"
    );
    let st = call(&mut agent, "kit_status", json!({}));
    let health = st["kits"]
        .as_array()
        .unwrap()
        .iter()
        .find(|k| k["name"] == "health")
        .unwrap();
    let states: Vec<&str> = health["files"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| f["state"].as_str().unwrap())
        .collect();
    assert_eq!(states.iter().filter(|s| **s == "edited").count(), 1, "{st}");
    // A deleted kit file comes back on the next add.
    std::fs::remove_file(game.join("scenes/kits/health/hazard.ts")).unwrap();
    let again = call(&mut agent, "kit_add", json!({ "name": "health" }));
    assert_eq!(again["written"], json!(["scenes/kits/health/hazard.ts"]));
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn adding_a_kit_needs_a_project() {
    let root = temp_dir("noproject");
    let mut agent = Agent::new(&root, false);
    let err = agent.call("kit_add", json!({ "name": "health" })).unwrap_err();
    assert_eq!(err.0[0].code, "kit.no_project");
    let _ = std::fs::remove_dir_all(&root);
}

#[cfg(feature = "save")]
#[test]
fn collected_items_count_the_same_after_save_and_load() {
    let root = temp_dir("save");
    let mut agent = Agent::new(&root, false);
    call(&mut agent, "project_init", json!({ "path": "game" }));
    let game = root.join("game");
    let mut agent = Agent::new(&game, false);
    call(&mut agent, "kit_add", json!({ "name": "pickups" }));
    let scene = "scenes/kit-pickups.scene.json";
    let saves = root.join("saves").to_string_lossy().into_owned();
    let a = call(
        &mut agent,
        "session_start",
        json!({ "scene": scene, "seed": 1, "ticks": 70 }),
    )["session"]
        .as_str()
        .unwrap()
        .to_string();
    let player = |agent: &mut Agent, s: &str| {
        let e = call(agent, "observe_entity", json!({ "session": s, "id": 20 }));
        let state: Value =
            serde_json::from_str(e["components"]["ScriptState"]["data"].as_str().unwrap()).unwrap();
        state["inventory"]["items"].clone()
    };
    let hud = |agent: &mut Agent, s: &str| {
        call(agent, "observe_entity", json!({ "session": s, "id": 14 }))["components"]["UiText"]["text"]
            .clone()
    };
    assert_eq!(
        player(&mut agent, &a),
        json!({ "coin": 2 }),
        "two coins taken, the key spent on the door"
    );
    call(
        &mut agent,
        "save_write",
        json!({ "session": a, "slot": "kit", "dir": saves }),
    );
    let b = call(&mut agent, "session_start", json!({ "scene": scene, "seed": 1 }))["session"]
        .as_str()
        .unwrap()
        .to_string();
    let l = call(
        &mut agent,
        "save_load",
        json!({ "session": b, "slot": "kit", "dir": saves }),
    );
    assert_eq!(l["exact"], true, "{l}");
    assert_eq!(player(&mut agent, &b), json!({ "coin": 2 }));
    assert_eq!(hud(&mut agent, &b), "Coins 2");
    let ha = call(&mut agent, "session_step", json!({ "session": a, "ticks": 30 }))["state_hash"].clone();
    let hb = call(&mut agent, "session_step", json!({ "session": b, "ticks": 30 }))["state_hash"].clone();
    assert_eq!(ha, hb);
    let _ = std::fs::remove_dir_all(&root);
}

/// Grid kit (KIT-18): after every move of a recorded 13-move match, taking back the moves
/// that followed gives exactly the state of a run that stopped at that move (same tick count,
/// so the whole state hash is equal, not only the content hash).
#[test]
fn grid_undo_returns_the_hash_of_each_earlier_position() {
    // The last key press of each move of `kits/grid/tests/kit-grid-match.inputs.json`.
    const MOVE_ENDS: [u64; 13] = [15, 36, 63, 93, 117, 147, 165, 183, 201, 219, 237, 255, 279];
    let dir = repo().join("kits/grid");
    let mut agent = Agent::new(&dir, true);
    let file: Value =
        serde_json::from_str(&std::fs::read_to_string(dir.join("tests/kit-grid-match.inputs.json")).unwrap())
            .unwrap();
    let all = file["events"].as_array().unwrap().clone();
    let run = |agent: &mut Agent, events: Vec<Value>| {
        let r = call(
            agent,
            "scene_run",
            json!({ "scene": "scenes/kit-grid.scene.json", "seed": 1, "ticks": 400, "events": events }),
        );
        r["state_hash"].as_str().unwrap().to_string()
    };
    let mut seen = std::collections::HashSet::new();
    for k in 0..=13usize {
        // A: the first k moves, then quiet.
        let upto = if k == 0 { 0 } else { MOVE_ENDS[k - 1] + 1 };
        let a: Vec<Value> = all
            .iter()
            .filter(|e| k > 0 && e["tick"].as_u64().unwrap() <= upto)
            .cloned()
            .collect();
        // B: the whole match, then 13 - k undo presses (key U, every third tick).
        let mut b = all.clone();
        for j in 0..(13 - k) as u64 {
            let t = 300 + 3 * j;
            b.push(json!({ "tick": t, "input": "key:KeyU", "value": 1.0 }));
            b.push(json!({ "tick": t + 1, "input": "key:KeyU", "value": 0.0 }));
        }
        let (ha, hb) = (run(&mut agent, a), run(&mut agent, b));
        assert_eq!(ha, hb, "after undoing back to move {k}");
        assert!(seen.insert(ha), "position {k} looks like an earlier one");
    }
}
