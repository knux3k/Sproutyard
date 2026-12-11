//! Package AST-5 (decisions 0548, 0549): a level laid out in a modelling tool, through the
//! operation table. `examples/gltf-level.scene.json` (built by `examples/gltf-level.ops.json`
//! with `gltf_instantiate`) is the sample level file as one prefab copy; a walker crosses the
//! floor, climbs the ramp onto the platform and enters the goal sensor, and two runs agree.
//! A piece of the same file (`level-kit.gltf#Pillar`) draws alone at the origin. Drawing
//! needs a GPU: skipped without one unless `SPROUTYARD_REQUIRE_GPU=1`.

use engine_agent::Agent;
use serde_json::json;
use std::path::{Path, PathBuf};

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

#[test]
fn the_walker_crosses_the_level_and_runs_repeat() {
    let mut hashes = Vec::new();
    for _ in 0..2 {
        let mut agent = Agent::new(root(), false);
        let out = agent
            .call("test_run", json!({ "path": "examples/gltf-level.test.json" }))
            .unwrap();
        assert_eq!(out["failed"], 0, "{out}");
        assert_eq!(out["passed"], 1, "{out}");
        hashes.push(out["results"][0]["state_hash"].clone());
    }
    assert_eq!(hashes[0], hashes[1]);
}

/// Pixels that are not the clear colour, and their mean column (0 left, 1 right).
fn drawn(png: &[u8], clear: [u8; 3]) -> (usize, f32) {
    let img = engine_render::assets::decode_png(png).unwrap();
    let (mut n, mut x_sum) = (0usize, 0f32);
    for (i, px) in img.rgba.as_chunks::<4>().0.iter().enumerate() {
        let d: i32 = (0..3).map(|c| (px[c] as i32 - clear[c] as i32).abs()).sum();
        if d > 24 {
            n += 1;
            x_sum += (i as u32 % img.width) as f32 / img.width as f32;
        }
    }
    (n, if n > 0 { x_sum / n as f32 } else { 0.0 })
}

fn shot(a: &mut Agent, scene: &str, out: &str) -> Option<Vec<u8>> {
    match a.call(
        "observe_screenshot",
        json!({ "scene": scene, "size": "160x90", "msaa": 1, "out": out }),
    ) {
        Ok(_) => Some(std::fs::read(root().join(out)).unwrap()),
        Err(e)
            if e.0.iter().any(|d| d.code == "render.no_adapter")
                && std::env::var("SPROUTYARD_REQUIRE_GPU").as_deref() != Ok("1") =>
        {
            eprintln!("skipping: no GPU");
            None
        }
        Err(e) => panic!("screenshot failed: {e}"),
    }
}

#[test]
fn a_piece_of_the_level_file_draws_alone() {
    let dir = format!("target/gltf-level-{}", std::process::id());
    let scene = format!("{dir}/piece.scene.json");
    std::fs::create_dir_all(root().join(&dir)).unwrap();
    let t = |x: f64, y: f64, z: f64| {
        json!({ "translation": { "x": x, "y": y, "z": z }, "rotation": { "x": 0, "y": 0, "z": 0, "w": 1 },
                "scale": { "x": 1, "y": 1, "z": 1 } })
    };
    let mut a = Agent::new(root(), false);
    let clear = json!({ "r": 0.0, "g": 0.0, "b": 0.0, "a": 1.0 });
    let mut pngs = Vec::new();
    for (i, asset) in [
        "../../examples/assets/level-kit.gltf#Pillar",
        "../../examples/assets/level-kit.gltf",
    ]
    .iter()
    .enumerate()
    {
        let _ = std::fs::remove_file(root().join(&scene));
        a.call("scene_create", json!({ "scene": scene })).unwrap();
        a.call(
            "entity_create",
            json!({ "scene": scene, "name": "eye", "components": { "Transform": t(0.0, 0.4, 6.0),
                "Camera": { "projection": { "Perspective": { "fov_y_degrees": 40.0, "near": 0.1, "far": 100.0 } },
                            "clear_color": clear } } }),
        )
        .unwrap();
        a.call(
            "entity_create",
            json!({ "scene": scene, "name": "sun", "components": { "Transform": t(0.0, 0.0, 0.0),
                "DirectionalLight": { "direction": { "x": -0.3, "y": -1.0, "z": -0.5 },
                    "color": { "r": 1.0, "g": 1.0, "b": 1.0, "a": 1.0 }, "illuminance": 1.0 } } }),
        )
        .unwrap();
        a.call(
            "entity_create",
            json!({ "scene": scene, "name": "piece", "components": { "Transform": t(0.0, 0.0, 0.0),
                "Model": { "asset": asset } } }),
        )
        .unwrap();
        let Some(png) = shot(&mut a, &scene, &format!("{dir}/piece-{i}.png")) else {
            return;
        };
        pngs.push(png);
    }
    let (piece, x) = drawn(&pngs[0], [0, 0, 0]);
    let (whole, _) = drawn(&pngs[1], [0, 0, 0]);
    assert!(piece > 300, "the pillar and its cap draw: {piece} pixels");
    assert!(
        (x - 0.5).abs() < 0.08,
        "centred where the entity is, not where the file put it: {x}"
    );
    assert!(
        whole > piece * 2,
        "the whole file draws more: {whole} against {piece}"
    );
    let _ = std::fs::remove_dir_all(root().join(&dir));
}
