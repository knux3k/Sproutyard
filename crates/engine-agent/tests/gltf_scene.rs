//! Package AST-5 (decisions 0548, 0549): `gltf_instantiate` turns the sample level file into
//! a prefab and a linked copy; after the file changes, running it again rewrites the prefab,
//! keeps every node's entity, keeps what the copy owns, adds and removes what the file
//! gained and lost. Plain entities, the light rule and the refusals are checked too.

use engine_agent::Agent;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

const SCENE: &str = "scenes/l.scene.json";

fn dir(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("sproutyard-gltf-scene-{}-{tag}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(d.join("scenes/art")).unwrap();
    let kit = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/assets/level-kit.gltf");
    std::fs::copy(kit, d.join("scenes/art/level.gltf")).unwrap();
    d
}

fn call(agent: &mut Agent, op: &str, input: Value) -> Value {
    agent.call(op, input).unwrap_or_else(|e| panic!("{op}: {e}"))
}

fn scene(d: &Path, file: &str) -> Vec<Value> {
    let v: Value = serde_json::from_str(&std::fs::read_to_string(d.join(file)).unwrap()).unwrap();
    v["entities"].as_array().unwrap().clone()
}

fn named<'a>(entities: &'a [Value], name: &str) -> Option<&'a Value> {
    entities.iter().find(|e| e["name"] == name)
}

fn gltf(d: &Path) -> Value {
    serde_json::from_str(&std::fs::read_to_string(d.join("scenes/art/level.gltf")).unwrap()).unwrap()
}

fn put_gltf(d: &Path, v: &Value) {
    std::fs::write(d.join("scenes/art/level.gltf"), v.to_string()).unwrap();
}

#[test]
fn a_changed_file_updates_the_copy_and_keeps_its_overrides() {
    let d = dir("rerun");
    let mut a = Agent::new(&d, false);
    call(&mut a, "scene_create", json!({ "scene": SCENE }));
    let out = call(
        &mut a,
        "gltf_instantiate",
        json!({ "scene": SCENE, "file": "art/level.gltf" }),
    );
    assert_eq!(out["action"], "placed", "{out}");
    assert_eq!(out["prefab"], "art/level.prefab.json");
    assert_eq!(out["count"], 16, "a root and fifteen nodes");
    assert_eq!(
        out["made"],
        json!({ "nodes": 15, "meshes": 9, "lights": 3, "cameras": 1, "colliders": 8 })
    );
    assert!(d.join("scenes/art/level.prefab.json").exists());

    let first = scene(&d, SCENE);
    let floor = named(&first, "Floor-col").unwrap();
    assert_eq!(
        floor["components"]["Model"]["asset"],
        "art/level.gltf#Floor-col#only"
    );
    assert_eq!(
        floor["components"]["Collider"]["shape"]["TriMesh"]["model"],
        "art/level.gltf#Floor-col#only"
    );
    assert_eq!(floor["components"]["RigidBody"]["kind"], "Fixed");
    let goal = named(&first, "Goal-sensor").unwrap();
    assert_eq!(goal["components"]["Collider"]["sensor"], true);
    assert!(goal["components"].get("Model").is_none(), "a sensor is not drawn");
    let crate_ = named(&first, "Crate").unwrap();
    assert!(
        crate_["components"]["Collider"]["shape"].get("Cuboid").is_some(),
        "extras ask for a box"
    );
    let cap = named(&first, "Pillar_Cap").unwrap();
    let pillar = named(&first, "Pillar").unwrap();
    assert_eq!(cap["components"]["ChildOf"]["parent"], pillar["id"]);
    let lamp = named(&first, "Lamp").unwrap();
    assert_eq!(lamp["components"]["PointLight"]["intensity"], 2.8, "70 cd / 25");
    let lamp_id = lamp["id"].as_u64().unwrap();
    let sun = named(&first, "Sun").unwrap();
    assert!(
        sun["components"]["DirectionalLight"]["direction"]["y"]
            .as_f64()
            .unwrap()
            < -0.5
    );
    let overview = named(&first, "Overview").unwrap();
    let fov = overview["components"]["Camera"]["projection"]["Perspective"]["fov_y_degrees"]
        .as_f64()
        .unwrap();
    assert!((fov - 0.9f64.to_degrees()).abs() < 1e-3);

    // The copy owns its lamp's brightness from now on.
    let mut light = lamp["components"]["PointLight"].clone();
    light["intensity"] = json!(9.0);
    call(
        &mut a,
        "component_set",
        json!({ "scene": SCENE, "id": lamp_id, "component": "PointLight", "value": light }),
    );

    // The file changes: the ramp moves, the crate goes, a bench comes, the lamp gets brighter.
    let mut g = gltf(&d);
    g["nodes"][1]["translation"] = json!([0, 0, -7]);
    let top = g["scenes"][0]["nodes"].as_array_mut().unwrap();
    top.retain(|n| *n != 8);
    top.push(json!(15));
    g["nodes"]
        .as_array_mut()
        .unwrap()
        .push(json!({ "name": "Bench", "mesh": 2, "translation": [-2, 0.25, 1] }));
    g["extensions"]["KHR_lights_punctual"]["lights"][0]["intensity"] = json!(100);
    put_gltf(&d, &g);

    let out = call(
        &mut a,
        "gltf_instantiate",
        json!({ "scene": SCENE, "file": "art/level.gltf" }),
    );
    assert_eq!(out["action"], "synced", "{out}");
    assert_eq!(out["count"], 1);
    let [_, added, removed] = [0, 1, 2].map(|i| out["synced"][i].as_u64().unwrap());
    assert_eq!((added, removed), (1, 1), "{out}");

    let second = scene(&d, SCENE);
    assert!(named(&second, "Crate").is_none());
    assert!(named(&second, "Bench").is_some());
    assert_eq!(
        named(&second, "Floor-col").unwrap()["id"],
        floor["id"],
        "a node keeps its entity"
    );
    let ramp = named(&second, "Ramp-convcol").unwrap();
    assert_eq!(ramp["components"]["ChildOf"]["translation"]["z"], -7.0);
    let lamp = named(&second, "Lamp").unwrap();
    assert_eq!(lamp["id"], lamp_id);
    assert_eq!(
        lamp["components"]["PointLight"]["intensity"], 9.0,
        "what the copy owns stays"
    );

    // Nothing changed: nothing to sync.
    let out = call(
        &mut a,
        "gltf_instantiate",
        json!({ "scene": SCENE, "file": "art/level.gltf" }),
    );
    assert_eq!(out["synced"], json!([0, 0, 0]), "{out}");
    assert_eq!(scene(&d, SCENE), second);
}

#[test]
fn plain_entities_light_scale_and_refusals() {
    let d = dir("plain");
    let mut a = Agent::new(&d, false);
    call(&mut a, "scene_create", json!({ "scene": SCENE }));
    let out = call(
        &mut a,
        "gltf_instantiate",
        json!({ "scene": SCENE, "file": "art/level.gltf", "entities": true, "light_scale": 2.0,
                "name": "level" }),
    );
    assert_eq!(out["action"], "placed");
    assert!(out.get("prefab").is_none());
    assert!(!d.join("scenes/art/level.prefab.json").exists());
    let all = scene(&d, SCENE);
    assert!(all.iter().all(|e| e["components"].get("PrefabLink").is_none()));
    assert!(named(&all, "level").is_some());
    let lamp = named(&all, "Lamp").unwrap();
    assert_eq!(lamp["components"]["PointLight"]["intensity"], 5.6);

    // Not a glTF file, a piece, and a prefab this operation did not make.
    for file in ["art/level.png", "art/level.gltf#Crate"] {
        let e = a
            .call("gltf_instantiate", json!({ "scene": SCENE, "file": file }))
            .unwrap_err();
        assert_eq!(e.0[0].code, "agent.bad_input", "{file}");
    }
    let crate_id = named(&all, "Crate").unwrap()["id"].as_u64().unwrap();
    call(
        &mut a,
        "prefab_create",
        json!({ "scene": SCENE, "root": crate_id, "file": "art/crate.prefab.json" }),
    );
    std::fs::write(
        d.join("scenes/art/crate.prefab.json"),
        std::fs::read_to_string(d.join("scenes/art/crate.prefab.json"))
            .unwrap()
            .replace("art/level.gltf#Crate#only", "primitive:cube"),
    )
    .unwrap();
    let e = a
        .call(
            "gltf_instantiate",
            json!({ "scene": SCENE, "file": "art/level.gltf", "prefab": "art/crate.prefab.json" }),
        )
        .unwrap_err();
    assert_eq!(e.0[0].code, "agent.exists", "{e}");
}
