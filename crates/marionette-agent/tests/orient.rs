//! Orientation operations (AI-3, decision 0658): `project_overview`, `scene_summary`,
//! `scene_find` and `observe_describe` stay under 2 KB on a small and on a 10,000-entity
//! scene, answer the same on every run, and `observe_describe` matches fixtures for what is
//! in view, out of view and behind a wall.

use marionette_agent::Agent;
use serde_json::{Value, json};

fn call(agent: &mut Agent, op: &str, input: Value) -> Value {
    agent
        .call(op, input.clone())
        .unwrap_or_else(|e| panic!("{op} {input}: {}", serde_json::to_string(&e).unwrap()))
}

fn transform(x: f64, y: f64, z: f64, sx: f64, sy: f64, sz: f64) -> Value {
    json!({ "translation": { "x": x, "y": y, "z": z },
            "rotation": { "x": 0, "y": 0, "z": 0, "w": 1 },
            "scale": { "x": sx, "y": sy, "z": sz } })
}

fn cube(id: u64, name: &str, at: [f64; 3], scale: [f64; 3]) -> Value {
    json!({ "id": id, "name": name, "components": {
        "Transform": transform(at[0], at[1], at[2], scale[0], scale[1], scale[2]),
        "Model": { "asset": "primitive:cube" } } })
}

/// A project with the `basic` scene (camera 1 at z = 8 looking at the origin, sun 2, ground 3)
/// and these entities added.
fn project(tag: &str, extra: Vec<Value>) -> (marionette_host::TempDir, Agent) {
    let dir = marionette_host::temp_dir(tag).unwrap();
    std::fs::write(
        dir.path().join("marionette.json"),
        r#"{ "format": "marionette.project", "version": 1, "name": "fixture" }"#,
    )
    .unwrap();
    let mut agent = Agent::new(dir.path(), false);
    call(
        &mut agent,
        "scene_create",
        json!({ "scene": "scenes/a.scene.json", "template": "basic" }),
    );
    let path = dir.path().join("scenes/a.scene.json");
    let mut doc: Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    doc["entities"].as_array_mut().unwrap().extend(extra);
    std::fs::write(&path, serde_json::to_string(&doc).unwrap()).unwrap();
    call(
        &mut agent,
        "scene_format",
        json!({ "scene": "scenes/a.scene.json" }),
    );
    (dir, agent)
}

fn size(v: &Value) -> usize {
    serde_json::to_string(v).unwrap().len()
}

fn scene() -> Value {
    json!({ "scene": "scenes/a.scene.json" })
}

fn with(mut base: Value, extra: Value) -> Value {
    for (k, v) in extra.as_object().unwrap() {
        base[k] = v.clone();
    }
    base
}

#[test]
fn describe_matches_fixtures_for_in_view_out_of_view_and_behind_a_wall() {
    let (_dir, mut agent) = project(
        "describe",
        vec![
            // Straight ahead of the camera, nothing in front of it.
            cube(10, "front", [0.0, 1.0, 0.0], [1.0, 1.0, 1.0]),
            // A wall near the camera and a crate right behind it, both on the view axis side.
            cube(11, "wall", [-2.5, 2.5, 4.0], [3.0, 4.0, 0.4]),
            cube(12, "hidden_crate", [-3.0, 1.0, -2.0], [0.8, 0.8, 0.8]),
            // Just off the right edge, and far away to the right.
            cube(13, "just_right", [9.5, 1.0, 0.0], [1.0, 1.0, 1.0]),
            cube(14, "far_right", [400.0, 1.0, 0.0], [1.0, 1.0, 1.0]),
            // Behind the camera.
            cube(15, "behind_camera", [0.0, 1.0, 40.0], [1.0, 1.0, 1.0]),
            json!({ "id": 16, "name": "title", "components": {
                "UiNode": { "anchor": "Top", "offset": { "x": 10, "y": 20 },
                            "size": { "x": 100, "y": 20 }, "layer": 0 },
                "UiText": { "text": "SCORE 0", "size": 16, "color": { "r": 1, "g": 1, "b": 1, "a": 1 } } } }),
        ],
    );
    let d = call(&mut agent, "observe_describe", scene());
    assert_eq!(d["camera"], 1);
    let seen = |id: u64| {
        d["visible"]
            .as_array()
            .unwrap()
            .iter()
            .find(|e| e["id"] == id)
            .cloned()
            .unwrap_or_else(|| panic!("{id} is not listed: {d}"))
    };
    let front = seen(10);
    assert!(front["hidden"].as_f64().unwrap_or(0.0) < 0.05, "{front}");
    assert!(front.get("behind").is_none(), "{front}");
    assert!((front["dist"].as_f64().unwrap() - 8.0).abs() < 1.0, "{front}");
    let r = front["rect"].as_array().unwrap();
    assert!(
        r[0].as_i64() < r[2].as_i64() && r[1].as_i64() < r[3].as_i64(),
        "{front}"
    );

    let crate_ = seen(12);
    assert!(
        crate_["hidden"].as_f64().unwrap() > 0.9,
        "behind the wall: {crate_}"
    );
    assert_eq!(crate_["behind"], 11, "{crate_}");
    assert!(seen(11)["hidden"].as_f64().unwrap_or(0.0) < 0.05, "{}", seen(11));

    let outside = d["outside"].as_array().unwrap();
    assert_eq!(outside.len(), 1, "{d}");
    assert_eq!(outside[0]["id"], 13);
    assert_eq!(outside[0]["side"], "right");
    assert_eq!(d["far_outside"], 1, "only the far entity is out of reach: {d}");
    for gone in [13u64, 14, 15] {
        assert!(
            d["visible"].as_array().unwrap().iter().all(|e| e["id"] != gone),
            "{gone} must not be in view: {d}"
        );
    }
    assert_eq!(d["texts"][0]["text"], "SCORE 0");
    assert_eq!(d["texts"][0]["at"], json!([650, 20]));
    assert!(size(&d) < 2048, "{} bytes", size(&d));
    assert_eq!(
        d,
        call(&mut agent, "observe_describe", scene()),
        "the same on every run"
    );
}

#[test]
fn describe_without_a_camera_says_what_to_do() {
    let (_dir, mut agent) = project("nocam", vec![]);
    call(&mut agent, "entity_delete", with(scene(), json!({ "id": 1 })));
    let err = agent.call("observe_describe", scene()).unwrap_err();
    let text = serde_json::to_string(&err).unwrap();
    assert!(
        text.contains("agent.no_entity") && text.contains("Camera"),
        "{text}"
    );
}

#[test]
fn summary_find_and_overview_on_a_small_project() {
    let (dir, mut agent) = project(
        "small",
        vec![
            cube(10, "door_left", [-2.0, 0.0, 0.0], [1.0; 3]),
            cube(11, "door_right", [2.0, 0.0, 0.0], [1.0; 3]),
            cube(12, "Crate", [10.0, 0.0, 5.0], [1.0; 3]),
        ],
    );
    std::fs::create_dir_all(dir.path().join("scripts")).unwrap();
    std::fs::write(dir.path().join("scripts/spin.ts"), "export function update() {}").unwrap();
    std::fs::write(dir.path().join("scripts/other.d.ts"), "").unwrap();
    std::fs::write(dir.path().join("hit.wav"), vec![0u8; 100]).unwrap();

    let o = call(&mut agent, "project_overview", json!({}));
    assert_eq!(o["scenes"][0]["path"], "scenes/a.scene.json");
    assert_eq!(o["scenes"][0]["entities"], 6);
    assert_eq!(o["scripts"], json!(["scripts/spin.ts"]));
    assert_eq!(o["assets"]["audio"], json!({ "count": 1, "bytes": 100 }));
    assert_eq!(o["problems"], json!([]), "{o}");
    assert!(size(&o) < 2048);

    let s = call(&mut agent, "scene_summary", scene());
    assert_eq!(s["entities"], 6);
    assert_eq!(s["groups"][0]["count"], 3, "three cubes share one set: {s}");
    assert_eq!(s["cameras"][0]["kind"], "perspective");
    assert_eq!(s["lights"], json!({ "directional": 1 }));
    assert_eq!(s["bounds"], json!([[-2.0, 0.0, 0.0], [10.0, 3.0, 8.0]]), "{s}");
    assert!(size(&s) < 2048);

    let f = call(
        &mut agent,
        "scene_find",
        with(scene(), json!({ "name": "door*" })),
    );
    assert_eq!(f["total"], 2);
    assert_eq!(f["items"][0]["id"], 10);
    assert!(
        f["items"][0]["line"]
            .as_str()
            .unwrap()
            .starts_with("door_left [Model Transform]")
    );
    let f = call(
        &mut agent,
        "scene_find",
        with(scene(), json!({ "name": "crate" })),
    );
    assert_eq!(f["total"], 1, "case is ignored: {f}");
    let f = call(
        &mut agent,
        "scene_find",
        with(
            scene(),
            json!({ "region": { "min": [5.0, -1.0, 0.0], "max": [20.0, 1.0, 9.0] } }),
        ),
    );
    assert_eq!(f["items"].as_array().unwrap().len(), 1, "{f}");
    assert_eq!(f["items"][0]["id"], 12);
    let f = call(
        &mut agent,
        "scene_find",
        with(scene(), json!({ "component": "Camera" })),
    );
    assert_eq!(f["total"], 1);

    for bad in [
        with(scene(), json!({})),
        with(scene(), json!({ "component": "NoSuchThing" })),
    ] {
        assert!(agent.call("scene_find", bad).is_err());
    }
}

#[test]
fn overview_lists_broken_files_and_missing_scripts() {
    let (dir, mut agent) = project(
        "problems",
        vec![json!({ "id": 10, "name": "p", "components": { "Script": { "path": "../scripts/gone.ts" } } })],
    );
    std::fs::write(dir.path().join("scenes/bad.scene.json"), "{ not json").unwrap();
    std::fs::remove_file(dir.path().join("marionette.json")).ok();
    let o = call(&mut agent, "project_overview", json!({}));
    let problems: Vec<&str> = o["problems"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| p.as_str().unwrap())
        .collect();
    assert!(
        problems
            .iter()
            .any(|p| p.contains("missing script ../scripts/gone.ts")),
        "{o}"
    );
    assert!(
        problems.iter().any(|p| p.starts_with("scenes/bad.scene.json: ")),
        "{o}"
    );
    assert!(
        problems.iter().any(|p| p.starts_with("no marionette.json")),
        "{o}"
    );
}

#[test]
fn every_answer_stays_under_2kb_on_a_10000_entity_scene_and_repeats() {
    let mut extra = Vec::new();
    for i in 0..10_000u64 {
        let (x, z) = ((i % 100) as f64 * 3.0 - 150.0, (i / 100) as f64 * 3.0 - 150.0);
        let mut e = cube(100 + i, &format!("tile_{i:05}"), [x, 0.0, z], [1.0; 3]);
        if i % 7 == 0 {
            e["components"]["Script"] = json!({ "path": format!("scripts/s{}.ts", i % 40) });
        }
        extra.push(e);
    }
    let (dir, mut agent) = project("big", extra);
    // Scripts are relative to the scene file.
    std::fs::create_dir_all(dir.path().join("scenes/scripts")).unwrap();
    for n in 0..40 {
        std::fs::write(
            dir.path().join(format!("scenes/scripts/s{n}.ts")),
            "export function update() {}",
        )
        .unwrap();
    }
    let calls = [
        ("project_overview", json!({})),
        ("scene_summary", scene()),
        ("scene_find", with(scene(), json!({ "name": "tile_0*" }))),
        ("scene_find", with(scene(), json!({ "component": "Model" }))),
        ("observe_describe", scene()),
    ];
    for (op, input) in calls {
        let a = call(&mut agent, op, input.clone());
        assert!(size(&a) < 2048, "{op} is {} bytes: {a}", size(&a));
        assert_eq!(a, call(&mut agent, op, input), "{op} differs between runs");
    }
    let d = call(&mut agent, "observe_describe", scene());
    assert!(d["in_view"].as_u64().unwrap() > 10, "{d}");
    assert!(d["more"].as_u64().unwrap() > 0, "the list says it was cut: {d}");
}

#[test]
fn every_answer_stays_under_2kb_on_the_showcase_scene() {
    let mut agent = Agent::new(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples"),
        true,
    );
    let target = json!({ "scene": "showcase.scene.json" });
    let calls = [
        ("project_overview", json!({})),
        ("scene_summary", target.clone()),
        (
            "scene_find",
            with(target.clone(), json!({ "component": "Model" })),
        ),
        ("observe_describe", target),
    ];
    for (op, input) in calls {
        let a = call(&mut agent, op, input.clone());
        assert!(size(&a) < 2048, "{op} is {} bytes: {a}", size(&a));
        assert_eq!(a, call(&mut agent, op, input), "{op} differs between runs");
    }
}
