//! Prefab files and linked copies through the operations (decisions 0345 to 0347): create, place
//! 100 copies, change the file, sync; owned components stay; apply; nesting; status; tree view;
//! project_validate; and the state hash of copies against the same scene without markers.

use engine_agent::Agent;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

const SCENE: &str = "scenes/p.scene.json";

fn dir(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("sproutyard-prefabs-{}-{tag}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn call(agent: &mut Agent, op: &str, input: Value) -> Value {
    agent.call(op, input).unwrap_or_else(|e| panic!("{op}: {e}"))
}

fn at(x: f64, z: f64) -> Value {
    json!({ "translation": { "x": x, "y": 0, "z": z }, "rotation": { "x": 0, "y": 0, "z": 0, "w": 1 },
            "scale": { "x": 1, "y": 1, "z": 1 } })
}

fn red(r: f64) -> Value {
    json!({ "base_color": { "r": r, "g": 0.1, "b": 0.1, "a": 1 }, "metallic": 0, "roughness": 0.5 })
}

/// A lamp post: a root with a model, a child light that follows it, and a `Follow` on the child
/// that points at the root (a reference inside the prefab).
fn build(agent: &mut Agent) {
    call(
        agent,
        "scene_create",
        json!({ "scene": SCENE, "template": "basic" }),
    );
    call(
        agent,
        "entity_create",
        json!({ "scene": SCENE, "id": 10, "name": "post", "components": {
            "Transform": at(0.0, 0.0), "Model": { "asset": "primitive:cube" }, "Material": red(0.5),
            "Position": { "x": 0, "y": 0, "z": 0 } } }),
    );
    call(
        agent,
        "entity_create",
        json!({ "scene": SCENE, "id": 11, "name": "lamp", "components": {
            "Transform": at(0.0, 0.0),
            "ChildOf": { "parent": 10, "translation": { "x": 0, "y": 2, "z": 0 },
                         "rotation": { "x": 0, "y": 0, "z": 0, "w": 1 }, "scale": { "x": 1, "y": 1, "z": 1 } },
            "Position": { "x": 0, "y": 2, "z": 0 }, "Velocity": { "x": 0, "y": 0, "z": 0 },
            "Follow": { "target": 10, "gain": 0.5 } } }),
    );
}

fn scene(d: &Path) -> Value {
    serde_json::from_str(&std::fs::read_to_string(d.join(SCENE)).unwrap()).unwrap()
}

fn entity(doc: &Value, id: u64) -> Value {
    doc["entities"]
        .as_array()
        .unwrap()
        .iter()
        .find(|e| e["id"] == id)
        .cloned()
        .unwrap_or(Value::Null)
}

#[test]
fn a_hundred_copies_follow_their_file_and_keep_what_they_own() {
    let d = dir("roundtrip");
    let mut agent = Agent::new(&d, false);
    build(&mut agent);
    let out = call(
        &mut agent,
        "prefab_create",
        json!({ "scene": SCENE, "root": 10, "file": "post.prefab.json" }),
    );
    assert_eq!(out["entities"], 2);
    let file: Value =
        serde_json::from_str(&std::fs::read_to_string(d.join("scenes/post.prefab.json")).unwrap()).unwrap();
    assert_eq!(file["format"], "marionette.prefab");
    assert_eq!(file["entities"][0]["id"], 1);
    assert_eq!(file["entities"][1]["components"]["Follow"]["target"], 1);
    assert!(file["entities"][0]["components"].get("ChildOf").is_none());

    let mut roots = Vec::new();
    for i in 0..100 {
        let out = call(
            &mut agent,
            "prefab_instantiate",
            json!({ "scene": SCENE, "file": "post.prefab.json", "at": at(i as f64, 5.0) }),
        );
        roots.push(out["entities"][0]["id"].as_u64().unwrap());
        // The child's reference moved to this copy's root.
        let child = out["entities"][1]["id"].as_u64().unwrap();
        assert_eq!(
            entity(&scene(&d), child)["components"]["Follow"]["target"],
            roots[i]
        );
    }
    // One copy owns its material.
    call(
        &mut agent,
        "component_set",
        json!({ "scene": SCENE, "id": roots[7], "component": "Material", "value": red(0.9) }),
    );
    let owned = entity(&scene(&d), roots[7]);
    assert_eq!(
        owned["components"]["PrefabLink"]["overrides"],
        json!(["Material"])
    );

    // An owned value is the copy's own, so the copy is still current; `owned` counts it.
    let st = call(
        &mut agent,
        "prefab_status",
        json!({ "scene": SCENE, "limit": 500 }),
    );
    assert_eq!(st["total"], 101);
    assert_eq!(st["stale"], 0);
    let c7 = st["copies"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["root"] == roots[7])
        .unwrap()
        .clone();
    assert_eq!(c7["owned"], 1);
    // The default page stays small.
    let st = call(&mut agent, "prefab_status", json!({ "scene": SCENE }));
    assert!(st.to_string().len() < 2048, "{}", st.to_string().len());

    // Change the file: a new model and an extra entity.
    let mut f = file.clone();
    f["entities"][0]["components"]["Model"] = json!({ "asset": "primitive:sphere" });
    f["entities"][0]["components"]["Material"] = red(0.2);
    f["entities"].as_array_mut().unwrap().push(json!({ "id": 3, "name": "cap", "components": {
        "Transform": at(0.0, 0.0),
        "ChildOf": { "parent": 1, "translation": { "x": 0, "y": 3, "z": 0 },
                     "rotation": { "x": 0, "y": 0, "z": 0, "w": 1 }, "scale": { "x": 1, "y": 1, "z": 1 } } } }));
    std::fs::write(
        d.join("scenes/post.prefab.json"),
        serde_json::to_string_pretty(&f).unwrap(),
    )
    .unwrap();
    let st = call(
        &mut agent,
        "prefab_status",
        json!({ "scene": SCENE, "limit": 500 }),
    );
    assert_eq!(st["stale"], 101);

    let out = call(&mut agent, "prefab_sync", json!({ "scene": SCENE }));
    assert_eq!(out["synced"], 101);
    assert_eq!(out["added"], 101);
    let doc = scene(&d);
    for (i, r) in roots.iter().enumerate() {
        let e = entity(&doc, *r);
        assert_eq!(e["components"]["Model"]["asset"], "primitive:sphere");
        // The root's place is the copy's own.
        assert_eq!(e["components"]["Transform"]["translation"]["x"], i as f64);
        let mat = &e["components"]["Material"]["base_color"]["r"];
        let want = if i == 7 { 0.9 } else { 0.2 };
        assert!((mat.as_f64().unwrap() - want).abs() < 1e-6, "copy {i}: {mat}");
    }
    // Every copy gained a cap that hangs from its own root.
    let caps: Vec<&Value> = doc["entities"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|e| e["name"] == "cap")
        .collect();
    assert_eq!(caps.len(), 101);
    for c in &caps {
        assert_eq!(
            c["components"]["ChildOf"]["parent"],
            c["components"]["PrefabLink"]["root"]
        );
    }
    let st = call(
        &mut agent,
        "prefab_status",
        json!({ "scene": SCENE, "limit": 500 }),
    );
    assert_eq!(st["stale"], 0);
    let v = call(&mut agent, "scene_validate", json!({ "scene": SCENE }));
    assert_eq!(v["canonical"], true, "{v}");
    let all = call(&mut agent, "project_validate", json!({}));
    assert_eq!(all["ok"], true, "{all}");

    // The tree shows one line per copy unless expanded.
    let t = call(
        &mut agent,
        "observe_tree",
        json!({ "scene": SCENE, "limit": 500 }),
    );
    assert_eq!(t["total"], 3 + 101);
    let t = call(
        &mut agent,
        "observe_tree",
        json!({ "scene": SCENE, "limit": 500, "expand": true }),
    );
    assert_eq!(t["total"], 3 + 3 * 101);
}

#[test]
fn apply_writes_a_copy_back_and_other_copies_become_stale() {
    let d = dir("apply");
    let mut agent = Agent::new(&d, false);
    build(&mut agent);
    call(
        &mut agent,
        "prefab_create",
        json!({ "scene": SCENE, "root": 10, "file": "post.prefab.json" }),
    );
    let other = call(
        &mut agent,
        "prefab_instantiate",
        json!({ "scene": SCENE, "file": "post.prefab.json" }),
    );
    let other = other["entities"][0]["id"].as_u64().unwrap();
    call(
        &mut agent,
        "component_set",
        json!({ "scene": SCENE, "id": 10, "component": "Material", "value": red(0.8) }),
    );
    let out = call(&mut agent, "prefab_apply", json!({ "scene": SCENE, "root": 10 }));
    assert_eq!(out["other_copies_stale"], 1);
    let doc = scene(&d);
    assert_eq!(
        entity(&doc, 10)["components"]["PrefabLink"]["overrides"],
        json!([])
    );
    call(
        &mut agent,
        "prefab_sync",
        json!({ "scene": SCENE, "root": other }),
    );
    let doc = scene(&d);
    assert_eq!(
        entity(&doc, other)["components"]["Material"],
        entity(&doc, 10)["components"]["Material"]
    );
    let err = agent
        .call("prefab_apply", json!({ "scene": SCENE, "root": 3 }))
        .unwrap_err();
    assert_eq!(err.0[0].code, "agent.not_found");
}

#[test]
fn nested_prefabs_follow_the_inner_file_and_cycles_are_refused() {
    let d = dir("nested");
    let mut agent = Agent::new(&d, false);
    build(&mut agent);
    call(
        &mut agent,
        "prefab_create",
        json!({ "scene": SCENE, "root": 10, "file": "parts/post.prefab.json" }),
    );
    // A street: a root entity with the post hanging from it.
    call(
        &mut agent,
        "entity_create",
        json!({ "scene": SCENE, "id": 20, "name": "street",
        "components": { "Transform": at(0.0, 0.0) } }),
    );
    call(
        &mut agent,
        "entity_attach",
        json!({ "scene": SCENE, "id": 10, "parent": 20 }),
    );
    // Attaching the post's root added ChildOf, which a root owns anyway.
    call(
        &mut agent,
        "prefab_create",
        json!({ "scene": SCENE, "root": 20, "file": "street.prefab.json" }),
    );
    let street: Value =
        serde_json::from_str(&std::fs::read_to_string(d.join("scenes/street.prefab.json")).unwrap()).unwrap();
    let nested = &street["entities"][1]["components"]["PrefabLink"];
    assert_eq!(nested["prefab"], "parts/post.prefab.json");
    assert_eq!(nested["root"], 2);

    // The inner file changes; a new street copy takes the change through the nesting.
    let p = d.join("scenes/parts/post.prefab.json");
    let mut post: Value = serde_json::from_str(&std::fs::read_to_string(&p).unwrap()).unwrap();
    post["entities"][0]["components"]["Model"] = json!({ "asset": "primitive:sphere" });
    std::fs::write(&p, serde_json::to_string(&post).unwrap()).unwrap();
    let out = call(
        &mut agent,
        "prefab_instantiate",
        json!({ "scene": SCENE, "file": "street.prefab.json", "at": at(9.0, 0.0) }),
    );
    let post_copy = out["entities"]
        .as_array()
        .unwrap()
        .iter()
        .find(|e| e["key"] == 2)
        .unwrap()["id"]
        .as_u64()
        .unwrap();
    assert_eq!(
        entity(&scene(&d), post_copy)["components"]["Model"]["asset"],
        "primitive:sphere"
    );

    // A file that contains itself is refused.
    let mut looped = post.clone();
    looped["entities"][0]["components"]["PrefabLink"] =
        json!({ "prefab": "post.prefab.json", "key": 1, "root": 1, "overrides": [] });
    std::fs::write(&p, serde_json::to_string(&looped).unwrap()).unwrap();
    let err = agent
        .call(
            "prefab_instantiate",
            json!({ "scene": SCENE, "file": "parts/post.prefab.json" }),
        )
        .unwrap_err();
    assert!(err.0.iter().any(|e| e.code == "prefab.cycle"), "{err}");
}

#[test]
fn validate_reports_missing_files_and_refs_outside_are_refused() {
    let d = dir("validate");
    let mut agent = Agent::new(&d, false);
    build(&mut agent);
    // The lamp alone refers to the post, which is not taken.
    let err = agent
        .call(
            "prefab_create",
            json!({ "scene": SCENE, "root": 11, "file": "lamp.prefab.json" }),
        )
        .unwrap_err();
    assert!(err.0.iter().any(|e| e.code == "prefab.outside_ref"), "{err}");
    assert!(!d.join("scenes/lamp.prefab.json").exists());
    call(
        &mut agent,
        "prefab_create",
        json!({ "scene": SCENE, "root": 10, "file": "post.prefab.json" }),
    );
    call(
        &mut agent,
        "resource_set",
        json!({ "scene": SCENE, "resource": "PrefabSet",
        "value": { "files": ["post.prefab.json", "gone.prefab.json"] } }),
    );
    std::fs::rename(
        d.join("scenes/post.prefab.json"),
        d.join("scenes/moved.prefab.json"),
    )
    .unwrap();
    let all = call(&mut agent, "project_validate", json!({}));
    assert_eq!(all["ok"], false);
    let codes: Vec<String> = all["files"]
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|f| {
            f["diagnostics"]
                .as_array()
                .unwrap()
                .iter()
                .map(|d| d["code"].as_str().unwrap().to_string())
        })
        .collect();
    // Two copies' worth of members share one root: one report for the copy, two for the set.
    assert_eq!(
        codes.iter().filter(|c| *c == "prefab.missing_file").count(),
        3,
        "{codes:?}"
    );
    let st = call(&mut agent, "prefab_status", json!({ "scene": SCENE }));
    assert_eq!(st["missing"], 1);
}

/// Markers change nothing while the game runs: the same scene without them gives the same
/// state, apart from the markers.
#[test]
fn copies_simulate_exactly_like_the_same_scene_without_markers() {
    let d = dir("hash");
    let mut agent = Agent::new(&d, false);
    build(&mut agent);
    call(
        &mut agent,
        "prefab_create",
        json!({ "scene": SCENE, "root": 10, "file": "post.prefab.json" }),
    );
    for i in 0..5 {
        call(
            &mut agent,
            "prefab_instantiate",
            json!({ "scene": SCENE, "file": "post.prefab.json", "at": at(i as f64, 1.0) }),
        );
    }
    let mut plain = scene(&d);
    for e in plain["entities"].as_array_mut().unwrap() {
        e["components"].as_object_mut().unwrap().remove("PrefabLink");
    }
    std::fs::write(
        d.join("scenes/plain.scene.json"),
        serde_json::to_string(&plain).unwrap(),
    )
    .unwrap();
    let run = |agent: &mut Agent, s: &str, out: &str| {
        let start = call(agent, "session_start", json!({ "scene": s, "seed": 7 }));
        let sess = start["session"].as_str().unwrap().to_string();
        let hash =
            call(agent, "session_step", json!({ "session": sess, "ticks": 120 }))["state_hash"].clone();
        call(agent, "session_save", json!({ "session": sess, "scene": out }));
        let mut snap: Value = serde_json::from_str(&std::fs::read_to_string(d.join(out)).unwrap()).unwrap();
        for e in snap["entities"].as_array_mut().unwrap() {
            e["components"].as_object_mut().unwrap().remove("PrefabLink");
        }
        (snap, hash)
    };
    let (a, ha) = run(&mut agent, SCENE, "scenes/out-a.scene.json");
    let (b, hb) = run(&mut agent, "scenes/plain.scene.json", "scenes/out-b.scene.json");
    assert_eq!(a, b);
    assert_ne!(ha, hb, "the markers themselves are state");
}

/// A game's own components (its `components.json`, decision 0366) go through the prefab
/// operations like the engine's: create, instantiate, status, sync and apply keep them.
#[test]
fn a_games_own_components_go_through_prefabs() {
    let tmp = engine_host::temp_dir("prefabs-game-components").unwrap();
    let d = tmp.path();
    std::fs::write(
        d.join("marionette.json"),
        r#"{"format":"marionette.project","name":"t","version":1}"#,
    )
    .unwrap();
    std::fs::write(
        d.join("components.json"),
        r#"{ "version": 1, "components": { "Health": { "fields": { "hp": { "type": "integer", "default": 10 } } } } }"#,
    )
    .unwrap();
    let mut agent = Agent::new(d, false);
    call(&mut agent, "scene_create", json!({ "scene": SCENE }));
    call(
        &mut agent,
        "entity_create",
        json!({ "scene": SCENE, "id": 10, "name": "slime", "components": {
            "Transform": at(0.0, 0.0), "Health": { "hp": 3 } } }),
    );
    call(
        &mut agent,
        "prefab_create",
        json!({ "scene": SCENE, "root": 10, "file": "slime.prefab.json" }),
    );
    let out = call(
        &mut agent,
        "prefab_instantiate",
        json!({ "scene": SCENE, "file": "slime.prefab.json", "at": at(2.0, 0.0) }),
    );
    let copy = out["entities"][0]["id"].as_u64().unwrap();
    assert_eq!(entity(&scene(d), copy)["components"]["Health"]["hp"], 3);
    call(&mut agent, "prefab_status", json!({ "scene": SCENE }));
    call(
        &mut agent,
        "component_set",
        json!({ "scene": SCENE, "id": 10, "component": "Health", "value": { "hp": 5 } }),
    );
    call(&mut agent, "prefab_apply", json!({ "scene": SCENE, "root": 10 }));
    call(&mut agent, "prefab_sync", json!({ "scene": SCENE }));
    assert_eq!(entity(&scene(d), copy)["components"]["Health"]["hp"], 5);
}

/// A prefab file is not left behind when the scene edit after it is refused, so the same call
/// works once the scene is fixed; `prefab_apply` puts the old file back the same way.
#[test]
fn a_refused_scene_edit_takes_the_prefab_file_back() {
    let d = dir("refused");
    let mut agent = Agent::new(&d, false);
    build(&mut agent);
    let good = std::fs::read_to_string(d.join(SCENE)).unwrap();
    // Someone else's edit: a component no module knows, so every edit of the scene is refused.
    let broken = |d: &Path| {
        let mut s = scene(d);
        s["entities"][0]["components"]["NoSuchThing"] = json!({});
        std::fs::write(d.join(SCENE), serde_json::to_string_pretty(&s).unwrap()).unwrap();
    };
    broken(&d);
    let make = json!({ "scene": SCENE, "root": 10, "file": "post.prefab.json" });
    assert!(agent.call("prefab_create", make.clone()).is_err());
    assert!(!d.join("scenes/post.prefab.json").exists(), "no file left behind");
    std::fs::write(d.join(SCENE), &good).unwrap();
    call(&mut agent, "prefab_create", make);
    let before = std::fs::read_to_string(d.join("scenes/post.prefab.json")).unwrap();
    call(
        &mut agent,
        "component_set",
        json!({ "scene": SCENE, "id": 10, "component": "Material", "value": red(0.9) }),
    );
    broken(&d);
    assert!(
        agent
            .call("prefab_apply", json!({ "scene": SCENE, "root": 10 }))
            .is_err()
    );
    let after = std::fs::read_to_string(d.join("scenes/post.prefab.json")).unwrap();
    assert_eq!(after, before, "the old file is back");
    let _ = std::fs::remove_dir_all(d);
}
