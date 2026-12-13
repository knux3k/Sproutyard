//! Ragdolls and springy bones (decisions 0461, 0462, roadmap ANI-6) on
//! `examples/knight-ragdoll.scene.json` (built by `examples/knight-ragdoll.ops.json`): a CC0
//! knight (entity 10) leaning over the top of a flight of stairs, its ragdoll (entities 11 to
//! 22) in physics from the start, and a running knight (entity 23) with springy arms. The
//! falling, resting, no-overlap and blend-back numbers are checked with the modules directly
//! in `crates/engine-anim/tests/ragdoll.rs`; this file checks the operations, the pinned hash
//! and the picture. The picture check skips without an adapter unless
//! SPROUTYARD_REQUIRE_GPU=1. Set SPROUTYARD_UPDATE_REFERENCES=1 to rewrite
//! `examples/reference/knight-ragdoll.png`.

use engine_agent::{Agent, engine};
use engine_render::assets::{decode_png, encode_png};
use engine_render::compare::{REFERENCE_THRESHOLD, diff, within_reference_tolerance};
use engine_render::{Gpu, Offscreen, extract};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

const SCENE: &str = "examples/knight-ragdoll.scene.json";

/// State hash after 300 ticks, seed 1 (the ragdoll lies still by then). A change here changes
/// simulation results.
const HASH_300: &str = "8783c35d186988be54bec661bf3e65bf4ff700d5ee2ac0f546922006700639fc";

fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn call(agent: &mut Agent, op: &str, input: Value) -> Value {
    agent
        .call(op, input.clone())
        .unwrap_or_else(|e| panic!("{op} {input} failed: {e}"))
}

fn refused(agent: &mut Agent, op: &str, input: Value) -> String {
    match agent.call(op, input.clone()) {
        Ok(v) => panic!("{op} {input} should fail, gave {v}"),
        Err(e) => e.to_string(),
    }
}

/// A temporary project with the knight model and the example's build recipe.
fn project(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("sproutyard-ragdoll-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("examples/assets")).unwrap();
    std::fs::copy(
        repo().join("examples/assets/knight.glb"),
        dir.join("examples/assets/knight.glb"),
    )
    .unwrap();
    std::fs::copy(
        repo().join("examples/knight-ragdoll.ops.json"),
        dir.join("knight-ragdoll.ops.json"),
    )
    .unwrap();
    dir
}

#[test]
fn the_recipe_builds_the_example_and_its_hash_holds() {
    let dir = project("recipe");
    let mut a = Agent::new(dir.clone(), false);
    call(&mut a, "batch_run", json!({ "file": "knight-ragdoll.ops.json" }));
    let built = std::fs::read_to_string(dir.join(SCENE)).unwrap();
    let example = std::fs::read_to_string(repo().join(SCENE)).unwrap();
    assert!(built == example, "{SCENE} differs from what its ops file builds");
    let mut a = Agent::new(repo(), false);
    let run = |a: &mut Agent| {
        call(a, "scene_run", json!({ "scene": SCENE, "seed": 1, "ticks": 300 }))["state_hash"]
            .as_str()
            .unwrap()
            .to_string()
    };
    let first = run(&mut a);
    assert_eq!(first, run(&mut a), "two runs differ");
    assert_eq!(first, HASH_300, "hash changed");
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn ragdoll_build_lists_its_bodies_and_the_ragdoll_lies_asleep() {
    let dir = project("build");
    let mut a = Agent::new(dir.clone(), false);
    call(&mut a, "batch_run", json!({ "file": "knight-ragdoll.ops.json" }));
    // Building again replaces the bodies (new ids after the scene's last).
    let out = call(
        &mut a,
        "ragdoll_build",
        json!({ "scene": SCENE, "id": 10, "mass": 80.0 }),
    );
    let parts = out["parts"].as_array().unwrap();
    assert_eq!(parts.len(), 12, "{out}");
    assert_eq!(out["replaced"].as_array().unwrap().len(), 12);
    assert_eq!(parts[0]["role"], "hips");
    assert_eq!(parts[0]["joint"], "root");
    assert_eq!(parts[3]["shape"], "ball");
    assert!(
        parts[7]["joint"].as_str().unwrap().starts_with("hinge"),
        "{}",
        parts[7]
    );
    assert!(
        out.to_string().len() < 2048,
        "answer over 2 KB: {}",
        out.to_string().len()
    );
    // The example: every body asleep once it lies still.
    let mut a = Agent::new(repo(), false);
    let p = call(
        &mut a,
        "observe_physics",
        json!({ "scene": SCENE, "seed": 1, "ticks": 300 }),
    );
    assert_eq!(p["dynamic"], 12, "{p}");
    assert_eq!(p["joints"], 11, "{p}");
    assert_eq!(p["awake"], 0, "{p}");
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn bad_ragdolls_and_springs_are_refused_with_pointers() {
    let dir = project("refuse");
    let mut a = Agent::new(dir.clone(), false);
    call(&mut a, "batch_run", json!({ "file": "knight-ragdoll.ops.json" }));
    let e = refused(
        &mut a,
        "ragdoll_build",
        json!({ "scene": SCENE, "id": 23, "bones": { "tail": "x" } }),
    );
    assert!(e.contains("anim.ragdoll") && e.contains("not a role"), "{e}");
    let e = refused(
        &mut a,
        "ragdoll_build",
        json!({ "scene": SCENE, "id": 23, "bones": { "head": "nose" } }),
    );
    assert!(e.contains("no bone `nose`"), "{e}");
    // A scene whose Ragdoll or SpringBones names bones the model lacks does not load.
    let mut scene: Value = serde_json::from_str(&std::fs::read_to_string(dir.join(SCENE)).unwrap()).unwrap();
    for e in scene["entities"].as_array_mut().unwrap() {
        if e["id"] == 10 {
            e["components"]["Ragdoll"]["parts"][2]["bone"] = json!("wing");
        }
        if e["id"] == 23 {
            e["components"]["SpringBones"]["chains"][0]["bones"] = json!(["upperarm.l", "hand.l"]);
        }
    }
    std::fs::write(dir.join("examples/bad.scene.json"), scene.to_string()).unwrap();
    let e = refused(
        &mut a,
        "scene_run",
        json!({ "scene": "examples/bad.scene.json", "seed": 1, "ticks": 1 }),
    );
    assert!(e.contains("anim.ragdoll") && e.contains("wing"), "{e}");
    assert!(
        e.contains("anim.spring_bones") && e.contains("not the child"),
        "{e}"
    );
    let _ = std::fs::remove_dir_all(dir);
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
fn the_fallen_knight_renders_and_matches_the_reference() {
    let Some(gpu) = gpu() else { return };
    let scene = repo().join(SCENE);
    let size = (320, 180);
    let draw = || {
        let mut sim = engine::load_file(&scene, "knight-ragdoll", 1).unwrap();
        sim.run(300);
        let mut off = Offscreen::new(&gpu, size.0, size.1, 4, scene.parent().unwrap().to_path_buf());
        off.render(&gpu, &extract(&sim.world), None).unwrap();
        off.read_pixels(&gpu).unwrap()
    };
    let image = draw();
    assert!(image == draw(), "two renders differ");
    let reference = repo().join("examples/reference/knight-ragdoll.png");
    if std::env::var("SPROUTYARD_UPDATE_REFERENCES").as_deref() == Ok("1") {
        std::fs::write(&reference, encode_png(size.0, size.1, &image)).unwrap();
    }
    let expected = decode_png(&std::fs::read(&reference).unwrap()).unwrap();
    let d = diff(&image, &expected.rgba, REFERENCE_THRESHOLD);
    assert!(within_reference_tolerance(&d), "knight-ragdoll.png: {d:?}");
}
