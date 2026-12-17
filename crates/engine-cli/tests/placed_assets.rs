//! Generated assets placed with no hand-measured numbers (AST-9, decisions 0554 and 0555).
//! `examples/placed-assets.ops.json` writes three mock recipes (a sprite on a padded canvas,
//! a model that floats off center with its front along +X, a tiling texture set), builds them
//! and places them with `generate_run`'s `place`: the ops file holds no measured number. The
//! tests rebuild the scene from it, check that every placed thing stands on the ground, and
//! compare a render with `examples/reference/placed-assets.png`. The render skips without a
//! GPU unless SPROUTYARD_REQUIRE_GPU=1; SPROUTYARD_UPDATE_REFERENCES=1 rewrites the image.
#![cfg(feature = "generate")]

use engine_agent::Agent;
use engine_render::assets::{decode_png, encode_png};
use engine_render::compare::{REFERENCE_THRESHOLD, diff, soften, within_reference_tolerance};
use engine_render::{Gpu, Offscreen, extract};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

const SCENE: &str = "examples/placed-assets.scene.json";
const DIR: &str = "examples/assets/generated";

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn scene(root: &Path) -> Value {
    serde_json::from_str(&std::fs::read_to_string(root.join(SCENE)).unwrap()).unwrap()
}

fn entity(scene: &Value, id: u64) -> &Value {
    scene["entities"]
        .as_array()
        .unwrap()
        .iter()
        .find(|e| e["id"] == id)
        .unwrap_or_else(|| panic!("entity {id}"))
}

fn f(v: &Value) -> f64 {
    v.as_f64().unwrap()
}

#[test]
fn the_ops_file_rebuilds_the_scene_and_assets_byte_for_byte() {
    let tmp = std::env::temp_dir().join(format!("sproutyard-placed-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp);
    let t = tmp.as_path();
    std::fs::create_dir_all(t.join(DIR)).unwrap();
    std::fs::copy(
        root().join("examples/placed-assets.ops.json"),
        t.join("examples/placed-assets.ops.json"),
    )
    .unwrap();
    let mut agent = Agent::new(t.to_path_buf(), false);
    agent
        .call("batch_run", json!({"file": "examples/placed-assets.ops.json"}))
        .unwrap_or_else(|e| panic!("the ops file runs: {e}"));
    assert_eq!(
        std::fs::read_to_string(t.join(SCENE)).unwrap(),
        std::fs::read_to_string(root().join(SCENE)).unwrap(),
        "the committed scene is what the ops file makes"
    );
    for e in std::fs::read_dir(root().join(DIR)).unwrap() {
        let name = e.unwrap().file_name();
        let name = name.to_string_lossy();
        if !name.starts_with("placed_") {
            continue;
        }
        assert_eq!(
            std::fs::read(t.join(DIR).join(&*name)).unwrap(),
            std::fs::read(root().join(DIR).join(&*name)).unwrap(),
            "{name} rebuilds identically"
        );
    }
    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn every_placed_asset_stands_on_the_ground() {
    let s = scene(&root());
    // The ground's top is y = 0 (a cube 0.5 tall centered at -0.25).
    let ground = entity(&s, 3);
    let gt = &ground["components"]["Transform"];
    let top = f(&gt["translation"]["y"]) + f(&gt["scale"]["y"]) * 0.5;
    assert!(top.abs() < 1e-9);
    assert_eq!(
        ground["components"]["MaterialTextures"]["normal"],
        "assets/generated/placed_stone_normal.png"
    );

    // Lowest vertex of the generated model, in its own space.
    let model = engine_render::assets::load_gltf(&root().join(DIR).join("placed_robot.glb")).unwrap();
    let (mut lo, mut hi) = ([f32::INFINITY; 3], [f32::NEG_INFINITY; 3]);
    for part in &model.parts {
        for p in &part.mesh.positions {
            let w = part.transform.transform_point3(glam::Vec3::from(*p));
            for i in 0..3 {
                lo[i] = lo[i].min(w[i]);
                hi[i] = hi[i].max(w[i]);
            }
        }
    }
    assert!(lo[1].abs() < 1e-5, "the model's origin is at its lowest point");

    // On a collider box: placement puts the feet on the bottom of the box, and the model
    // inside it.
    let robot = &entity(&s, 4)["components"];
    let mp = &robot["ModelPlacement"];
    let feet = f(&robot["Transform"]["translation"]["y"])
        + f(&mp["offset"]["y"])
        + f(&mp["scale"]["y"]) * lo[1] as f64;
    assert!(feet.abs() < 1e-4, "feet at {feet}");
    let half = &robot["Collider"]["shape"]["Cuboid"]["half_extents"];
    for (i, axis) in ["x", "y", "z"].iter().enumerate() {
        let extent = (hi[i] - lo[i]) as f64 * f(&mp["scale"][axis]);
        assert!(extent <= 2.0 * f(&half[axis]) + 1e-3, "{axis}: {extent}");
    }

    // With the recipe's own collider: the box's bottom is the entity's origin, on the ground.
    let own = &entity(&s, 5)["components"];
    let y = f(&own["Transform"]["translation"]["y"]);
    let box_bottom = y + f(&own["ColliderOffset"]["translation"]["y"])
        - f(&own["Collider"]["shape"]["Cuboid"]["half_extents"]["y"]);
    assert!(box_bottom.abs() < 1e-5 && y.abs() < 1e-9);

    // The sprite: cropped to its visible pixels, so the bottom of the quad is the bottom of
    // the beetle; the quad is centered on the entity.
    let beetle = &entity(&s, 6)["components"];
    let region = &beetle["SpriteRegion"];
    let img = engine_render::assets::decode_png(
        &std::fs::read(root().join(DIR).join("placed_beetle.png")).unwrap(),
    )
    .unwrap();
    let (x0, y0) = (
        region["x"].as_u64().unwrap() as u32,
        region["y"].as_u64().unwrap() as u32,
    );
    let (w, h) = (
        region["width"].as_u64().unwrap() as u32,
        region["height"].as_u64().unwrap() as u32,
    );
    let bottom_row = y0 + h - 1;
    let visible = |x: u32, y: u32| img.rgba[((y * img.width + x) * 4 + 3) as usize] >= 16;
    assert!(
        (x0..x0 + w).any(|x| visible(x, bottom_row)),
        "the region's last row has the beetle's feet"
    );
    assert!(
        (x0..x0 + w).all(|x| !visible(x, bottom_row + 1)),
        "nothing visible below the region"
    );
    let size = &beetle["Sprite"]["size"];
    let quad_bottom = f(&beetle["Transform"]["translation"]["y"]) - f(&size["y"]) * 0.5;
    assert!(quad_bottom.abs() < 1e-9);
    let aspect = f(&size["x"]) / f(&size["y"]);
    assert!(
        (aspect - w as f64 / h as f64).abs() < 1e-3,
        "the sprite keeps the region's shape"
    );
}

fn gpu() -> Option<Gpu> {
    match Gpu::headless() {
        Ok(g) => Some(g),
        Err(e) if std::env::var("SPROUTYARD_REQUIRE_GPU").as_deref() != Ok("1") => {
            eprintln!("skipping GPU test: {e}");
            None
        }
        Err(e) => panic!("GPU required but unavailable: {e}"),
    }
}

#[test]
fn placed_assets_match_the_reference_image() {
    let Some(gpu) = gpu() else { return };
    let size = (320, 180);
    let mut sim = Agent::new(root(), true)
        .load_sim(SCENE, 1)
        .expect("the example loads");
    sim.run(2);
    let mut off = Offscreen::new(&gpu, size.0, size.1, 4, root().join("examples"));
    off.render(&gpu, &extract(&sim.world), None).unwrap();
    let pixels = off.read_pixels(&gpu).unwrap();
    let reference = root().join("examples/reference/placed-assets.png");
    if std::env::var("SPROUTYARD_UPDATE_REFERENCES").as_deref() == Ok("1") {
        std::fs::write(&reference, encode_png(size.0, size.1, &pixels)).unwrap();
    }
    let expected = decode_png(&std::fs::read(&reference).unwrap()).unwrap();
    // Compared softened (decision 0760): the checker floor's texture lookups land on either side
    // of a checker line by driver, as on `surfaces` (decision 0734).
    let d = diff(
        &soften(&pixels, size.0),
        &soften(&expected.rgba, size.0),
        REFERENCE_THRESHOLD,
    );
    assert!(within_reference_tolerance(&d), "placed-assets.png: {d:?}");
}
