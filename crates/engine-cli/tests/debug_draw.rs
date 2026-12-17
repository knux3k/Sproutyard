//! Package TLS-2 (decisions 0631 and 0632): debug layers and labelled screenshots.
//!
//! - A planted fault: a crate whose collider sits 3 m from its model. The `colliders` layer
//!   puts a box there, the screenshot shows green lines where the model is not, and the
//!   labels name the entity.
//! - Every layer on for 600 ticks leaves the state hash as it was.
//! - Script shapes (`engine.debug.*`) appear in the `script` layer and do nothing in a world
//!   without the observer's resource.
//! - The default answer with labels is under 2 KB; an unknown layer is refused with the names.
//! - The nav room with `colliders` and `nav`, and the playground with `colliders`, match their
//!   reference images (`examples/reference/debug-*.png`).
//!
//! GPU tests skip without an adapter unless SPROUTYARD_REQUIRE_GPU=1;
//! SPROUTYARD_UPDATE_REFERENCES=1 rewrites the reference image.

use engine_agent::Agent;
use engine_core::debug::{self, Shape};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn call(agent: &mut Agent, op: &str, input: Value) -> Value {
    agent
        .call(op, input.clone())
        .unwrap_or_else(|e| panic!("{op} {input} failed: {e}"))
}

/// Takes the one GPU lock for the length of a test, or `None` when there is no GPU to draw
/// on. The tests of this file each open their own device; on a hardware driver two of them
/// at once stalled for over 11 minutes (the 2026-12-16 pass on a desktop GPU), one at a time
/// they take 7 seconds, so they take turns.
fn has_gpu() -> Option<std::sync::MutexGuard<'static, ()>> {
    static GPU: std::sync::Mutex<()> = std::sync::Mutex::new(());
    // A test that failed while holding the lock poisons it; the next test still may draw.
    let guard = GPU.lock().unwrap_or_else(|e| e.into_inner());
    match engine_render::Gpu::headless() {
        Ok(_) => Some(guard),
        Err(e) => {
            assert!(
                std::env::var("SPROUTYARD_REQUIRE_GPU").as_deref() != Ok("1"),
                "GPU required but unavailable: {e}"
            );
            eprintln!("skipping GPU test: {e}");
            None
        }
    }
}

const ALL: [&str; 11] = [
    "colliders",
    "triggers",
    "contacts",
    "joints",
    "velocity",
    "nav",
    "lights",
    "cameras",
    "bounds",
    "names",
    "sounds",
];

fn all() -> Vec<String> {
    ALL.iter()
        .map(|s| (*s).to_string())
        .chain(["ids".to_string(), "script".to_string()])
        .collect()
}

/// A project with one crate (id 41) whose collider is moved 3 m along x from its model.
fn planted(dir: &Path) {
    let scene = json!({"format": "marionette.scene", "version": 1,
    "resources": {"FixedStep": {"dt": 0.016666668}, "AmbientLight": {"color": {"r":1.0,"g":1.0,"b":1.0,"a":1.0}, "intensity": 0.6}},
    "entities": [
    {"id": 1, "name": "camera", "components": {
        "Camera": {"clear_color": {"r":0.1,"g":0.1,"b":0.12,"a":1.0},
            "projection": {"Perspective": {"fov_y_degrees": 55.0, "near": 0.1, "far": 100.0}}},
        "LookAt": {"target": {"x": 1.5, "y": 0.0, "z": 0.0}, "up": {"x": 0.0, "y": 1.0, "z": 0.0}},
        "Transform": {"translation": {"x": 1.5, "y": 3.0, "z": 8.0},
            "rotation": {"x":0.0,"y":0.0,"z":0.0,"w":1.0}, "scale": {"x":1.0,"y":1.0,"z":1.0}}}},
    {"id": 41, "name": "crate", "components": {
        "Model": {"asset": "primitive:cube"},
        "Collider": {"shape": {"Cuboid": {"half_extents": {"x": 0.5, "y": 0.5, "z": 0.5}}},
            "friction": 0.5, "restitution": 0.0, "density": 1.0, "sensor": false},
        "ColliderOffset": {"translation": {"x": 3.0, "y": 0.0, "z": 0.0},
            "rotation": {"x":0.0,"y":0.0,"z":0.0,"w":1.0}},
        "RigidBody": {"kind": "Dynamic", "linear_damping": 0.0, "angular_damping": 0.0,
            "gravity_scale": 0.0, "lock_rotations": true},
        "Transform": {"translation": {"x": 0.0, "y": 0.0, "z": 0.0},
            "rotation": {"x":0.0,"y":0.0,"z":0.0,"w":1.0}, "scale": {"x":1.0,"y":1.0,"z":1.0}}}}
    ]});
    std::fs::write(dir.join("planted.scene.json"), scene.to_string()).unwrap();
}

#[test]
fn the_colliders_layer_shows_a_collider_that_is_not_where_its_model_is() {
    let dir = engine_host::temp_dir("debug-planted").unwrap();
    planted(dir.path());
    let agent = Agent::new(dir.path(), false);
    let sim = agent.load_sim("planted.scene.json", 1).unwrap();
    let list = debug::collect(&sim.world, &["colliders".to_string(), "ids".to_string()]).unwrap();
    let boxes: Vec<_> = list
        .shapes
        .iter()
        .filter_map(|s| match &s.shape {
            Shape::Box { center, .. } => Some(*center),
            _ => None,
        })
        .collect();
    assert_eq!(boxes.len(), 1, "{list:?}");
    assert!(
        (boxes[0][0] - 3.0).abs() < 1.0e-4,
        "the box is 3 m from the model: {boxes:?}"
    );
    assert!(
        list.shapes
            .iter()
            .any(|s| matches!(&s.shape, Shape::Text { text, .. } if text == "41"))
    );

    let Some(_gpu) = has_gpu() else {
        return;
    };
    let shot = |extra: Value| {
        let mut input = json!({"scene": "planted.scene.json", "size": "640x360", "msaa": 1,
            "out": ".sproutyard/screenshots/planted.png"});
        input
            .as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        let mut agent = Agent::new(dir.path(), false);
        let out = call(&mut agent, "observe_screenshot", input);
        let png = std::fs::read(dir.path().join(".sproutyard/screenshots/planted.png")).unwrap();
        (out, engine_render::assets::decode_png(&png).unwrap())
    };
    let (plain, plain_png) = shot(json!({}));
    let (marked, marked_png) = shot(json!({"debug": ["colliders"], "labels": true}));
    assert_ne!(plain["sha256"], marked["sha256"]);
    assert_eq!(
        plain["state_hash"], marked["state_hash"],
        "drawing never changes the world"
    );
    let labels = &marked["labels"]["items"];
    assert_eq!(labels[0]["id"], 41, "{marked}");
    assert_eq!(labels[0]["name"], "crate");
    // Green lines near the collider's top corner, 3 m right of the model; none there without.
    let frame = engine_render::extract(&sim.world);
    let cam = engine_render::gpu::pick_camera(&frame, None).unwrap();
    let view = cam.view(640.0 / 360.0);
    let at = engine_render::debug_draw::project(&view, glam::Vec3::new(3.5, 0.5, 0.5), 640.0, 360.0).unwrap();
    let green = |png: &engine_render::assets::Image| {
        let mut n = 0;
        for y in (at.y as i32 - 6).max(0)..(at.y as i32 + 6) {
            for x in (at.x as i32 - 6).max(0)..(at.x as i32 + 6) {
                let i = ((y as u32 * png.width + x as u32) * 4) as usize;
                let p = &png.rgba[i..i + 3];
                if p[1] > 180 && p[0] < 140 && p[2] < 170 {
                    n += 1;
                }
            }
        }
        n
    };
    assert_eq!(green(&plain_png), 0);
    assert!(green(&marked_png) >= 3, "no green wire near the collider corner");
}

#[test]
fn an_unknown_layer_is_refused_with_the_known_names() {
    let mut agent = Agent::new(repo(), false);
    let sim = agent.load_sim("examples/nav-room.scene.json", 1).unwrap();
    let e = debug::collect(&sim.world, &["collider".to_string()]).unwrap_err();
    assert!(
        e.contains("colliders") && e.contains("nav") && e.contains("script"),
        "{e}"
    );
    let Some(_gpu) = has_gpu() else {
        return;
    };
    let err = agent
        .call(
            "observe_screenshot",
            json!({"scene": "examples/nav-room.scene.json", "debug": ["collider"], "out": ".sproutyard/screenshots/x.png"}),
        )
        .unwrap_err();
    assert!(err.to_string().contains("observe.debug_layer"), "{err}");
}

#[test]
fn every_layer_on_for_600_ticks_leaves_the_hash_alone() {
    for scene in ["examples/nav-room.scene.json", "examples/playground3d.scene.json"] {
        let agent = Agent::new(repo(), false);
        let mut off = agent.load_sim(scene, 1).unwrap();
        off.run(600);
        let mut on = agent.load_sim(scene, 1).unwrap();
        let mut drawn = 0;
        for _ in 0..60 {
            on.run(10);
            drawn += debug::collect(&on.world, &all()).unwrap().shapes.len();
        }
        assert!(drawn > 100, "{scene}: layers drew {drawn} shapes");
        assert_eq!(on.state_hash(), off.state_hash(), "{scene}");
    }
}

#[test]
fn the_nav_layer_draws_the_route_of_a_walking_agent() {
    let agent = Agent::new(repo(), false);
    let mut sim = agent.load_sim("examples/nav-room.scene.json", 1).unwrap();
    sim.run(120);
    let list = debug::collect(&sim.world, &["nav".to_string()]).unwrap();
    let lines = list
        .shapes
        .iter()
        .filter(|s| matches!(s.shape, Shape::Line { .. }))
        .count();
    let goals = list
        .shapes
        .iter()
        .filter(|s| matches!(s.shape, Shape::Sphere { .. }))
        .count();
    assert!(lines >= 6 && goals >= 6, "{lines} route lines, {goals} goals");
}

#[cfg(feature = "script")]
#[test]
fn script_shapes_show_in_the_script_layer_and_do_nothing_without_the_observer() {
    let dir = engine_host::temp_dir("debug-script").unwrap();
    std::fs::write(
        dir.path().join("s.scene.json"),
        r#"{"format":"marionette.scene","version":1,"resources":{},"entities":[
        {"id":1,"name":"drawer","components":{"Position":{"x":0,"y":0,"z":0},"Script":{"path":"s.ts"}}}]}"#,
    )
    .unwrap();
    std::fs::write(
        dir.path().join("s.ts"),
        "export function update(self: Entity): void {\n  engine.debug.line([0, 0, 0], [1, 2, 3], { color: [1, 0, 0, 1] });\n  engine.debug.sphere([0, 1, 0], 0.5);\n  engine.debug.box([2, 0, 0], [0.5, 0.5, 0.5], { frames: 5 });\n  engine.debug.text([0, 2, 0], \"hello\");\n}\n",
    )
    .unwrap();
    let agent = Agent::new(dir.path(), false);
    let mut sim = agent.load_sim("s.scene.json", 1).unwrap();
    sim.run(10);
    let hash = sim.state_hash();
    let list = debug::collect(&sim.world, &["script".to_string()]).unwrap();
    // Last tick's line, sphere and text, and the box kept for 5 ticks (one per tick since).
    assert!(
        list.shapes
            .iter()
            .any(|s| matches!(s.shape, Shape::Line { b, .. } if b == [1.0, 2.0, 3.0]))
    );
    assert!(
        list.shapes
            .iter()
            .any(|s| matches!(&s.shape, Shape::Text { text, .. } if text == "hello"))
    );
    let boxes = list
        .shapes
        .iter()
        .filter(|s| matches!(s.shape, Shape::Box { .. }))
        .count();
    assert!((2..=6).contains(&boxes), "{boxes} boxes");
    assert!(
        list.shapes.len() < 20,
        "bounded by lifetime: {}",
        list.shapes.len()
    );
    // A world without the observer's resource (a packaged game) records nothing, same hash.
    let mut plain =
        engine_agent::engine::load_file(&dir.path().join("s.scene.json"), "s.scene.json", 1).unwrap();
    plain.world.remove_resource::<debug::DebugShapes>();
    plain.run(10);
    assert!(plain.world.get_resource::<debug::DebugShapes>().is_none());
    assert_eq!(plain.state_hash(), hash);
}

#[test]
fn labels_page_and_the_default_answer_stays_under_2_kb() {
    let Some(_gpu) = has_gpu() else {
        return;
    };
    let mut agent = Agent::new(repo(), false);
    let input = |cursor: usize| {
        json!({"scene": "examples/nav-room.scene.json", "ticks": 60, "labels": true, "labels_limit": 5,
            "labels_cursor": cursor, "debug": ["names"], "msaa": 1, "out": ".sproutyard/screenshots/labels.png"})
    };
    let first = call(&mut agent, "observe_screenshot", input(0));
    assert_eq!(first["labels"]["items"].as_array().unwrap().len(), 5);
    let next = first["labels"]["next_cursor"].as_u64().unwrap() as usize;
    assert_eq!(next, 5);
    let second = call(&mut agent, "observe_screenshot", input(next));
    assert_ne!(first["labels"]["items"][0], second["labels"]["items"][0]);
    assert_eq!(first["labels"]["total"], second["labels"]["total"]);
    let default = call(
        &mut agent,
        "observe_screenshot",
        json!({"scene": "examples/nav-room.scene.json", "ticks": 60, "labels": true, "debug": ["colliders", "nav", "names"],
            "msaa": 1, "out": ".sproutyard/screenshots/labels.png"}),
    );
    let len = default.to_string().len();
    assert!(len < 2048, "{len} bytes: {default}");
}

/// Two pictures with reference images: the nav room with `colliders` and `nav`
/// (`examples/reference/debug-nav.png`) and the 3D playground after one second with
/// `colliders`, `velocity` and `names` (`examples/reference/debug-colliders.png`).
#[test]
fn the_debug_pictures_match_their_reference_images() {
    use engine_render::assets::{decode_png, encode_png};
    use engine_render::compare::{REFERENCE_THRESHOLD, diff, within_reference_tolerance};
    let Some(_gpu) = has_gpu() else {
        return;
    };
    let cases = [
        (
            "examples/nav-room.scene.json",
            120,
            json!(["colliders", "nav"]),
            "debug-nav",
        ),
        (
            "examples/playground3d.scene.json",
            60,
            json!(["colliders", "velocity", "names"]),
            "debug-colliders",
        ),
    ];
    for (scene, ticks, layers, name) in cases {
        let dir = engine_host::temp_dir("debug-ref").unwrap();
        let out = dir.path().join("shot.png");
        let mut agent = Agent::new(repo(), false);
        call(
            &mut agent,
            "observe_screenshot",
            json!({"scene": scene, "seed": 1, "ticks": ticks, "size": "640x360",
                "debug": layers, "labels": name == "debug-nav", "out": out.to_string_lossy()}),
        );
        let pixels = decode_png(&std::fs::read(&out).unwrap()).unwrap();
        let reference = repo().join(format!("examples/reference/{name}.png"));
        if std::env::var("SPROUTYARD_UPDATE_REFERENCES").as_deref() == Ok("1") {
            std::fs::write(&reference, encode_png(pixels.width, pixels.height, &pixels.rgba)).unwrap();
        }
        let expected = decode_png(&std::fs::read(&reference).unwrap()).unwrap();
        assert_eq!((pixels.width, pixels.height), (expected.width, expected.height));
        let d = diff(&pixels.rgba, &expected.rgba, REFERENCE_THRESHOLD);
        assert!(within_reference_tolerance(&d), "{name}.png: {d:?}");
    }
}
