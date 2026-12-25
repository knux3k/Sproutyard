//! Asset hot reload (decision 0540) through the operation table: a texture and a model swapped
//! on disk show in the next screenshot of a live session after `assets_reload`, the state hash
//! stays, a triangle-mesh collider follows its model, and a broken file keeps the old version.
//! Screenshots need a GPU: they are skipped without one unless `SPROUTYARD_REQUIRE_GPU=1`.

use engine_agent::Agent;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

const SCENE: &str = "hot-reload.scene.json";

fn examples() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples")
}

fn call(agent: &mut Agent, op: &str, input: Value) -> Value {
    agent
        .call(op, input.clone())
        .unwrap_or_else(|e| panic!("{op} {input} failed: {e}"))
}

/// A temporary copy of the variant scene and its two assets.
fn project(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("sproutyard-asset-reload-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    for f in [SCENE, "assets/gem.glb", "assets/panel.png"] {
        let to = d.join(f);
        std::fs::create_dir_all(to.parent().unwrap()).unwrap();
        std::fs::copy(examples().join(f), to).unwrap();
    }
    d
}

/// The sha256 of a screenshot of the session, or `None` without a GPU.
fn shot(a: &mut Agent, id: &str, n: u32) -> Option<String> {
    match a.call(
        "observe_screenshot",
        json!({ "session": id, "size": "160x90", "out": format!(".sproutyard/shot-{n}.png") }),
    ) {
        Ok(v) => Some(v["sha256"].as_str().unwrap().to_string()),
        Err(e)
            if e.0.iter().any(|d| d.code == "render.no_adapter")
                && std::env::var("SPROUTYARD_REQUIRE_GPU").as_deref() != Ok("1") =>
        {
            eprintln!("skipping screenshots: no GPU");
            None
        }
        Err(e) => panic!("screenshot failed: {e}"),
    }
}

/// Distance along a ray from in front of the model, through its centre.
fn ray(a: &mut Agent, id: &str) -> f64 {
    let r = call(
        a,
        "observe_raycast",
        json!({ "session": id, "origin": [0.0, 1.0, 5.0], "direction": [0.0, 0.0, -1.0] }),
    );
    r["hit"]["distance"]
        .as_f64()
        .unwrap_or_else(|| panic!("no hit: {r}"))
}

fn names(v: &Value, key: &str) -> Vec<String> {
    v[key]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| p.as_str().unwrap().to_string())
        .collect()
}

#[test]
fn swapped_texture_and_model_show_after_a_reload_and_broken_files_keep_the_old_ones() {
    let d = project("swap");
    let mut a = Agent::new(&d, false);
    let s = call(
        &mut a,
        "session_start",
        json!({ "scene": SCENE, "seed": 1, "ticks": 10 }),
    );
    let id = s["session"].as_str().unwrap().to_string();
    let hash = s["state_hash"].as_str().unwrap().to_string();
    let first = shot(&mut a, &id, 1);
    let gem = ray(&mut a, &id);
    assert!(
        (gem - 4.5).abs() < 0.05,
        "the gem's side is 0.5 m from its centre: {gem}"
    );

    // Swap both files on disk. Nothing changes until the reload.
    std::fs::copy(examples().join("assets/fence.glb"), d.join("assets/gem.glb")).unwrap();
    // A copy can keep its source's old modified time (Windows does): it must still count.
    std::fs::File::options()
        .write(true)
        .open(d.join("assets/gem.glb"))
        .unwrap()
        .set_modified(std::time::SystemTime::now() - std::time::Duration::from_secs(3600))
        .unwrap();
    let green: Vec<u8> = [40u8, 220, 90, 255].repeat(64);
    std::fs::write(
        d.join("assets/panel.png"),
        engine_render::assets::encode_png(8, 8, &green),
    )
    .unwrap();
    assert_eq!(
        shot(&mut a, &id, 2),
        first,
        "the session keeps its copies until a reload"
    );

    let r = call(&mut a, "assets_reload", json!({ "session": id }));
    assert_eq!(
        names(&r, "reloaded"),
        ["assets/gem.glb", "assets/panel.png"],
        "{r}"
    );
    assert_eq!(r["failed_count"], 0, "{r}");
    assert_eq!(
        r["state_hash"],
        hash.as_str(),
        "reloading is not a change of state"
    );
    let swapped = shot(&mut a, &id, 3);
    if first.is_some() {
        assert_ne!(swapped, first, "the next screenshot shows the new files");
    }
    let fence = ray(&mut a, &id);
    assert!(
        (fence - 5.0).abs() < 0.05,
        "the collider follows the flat fence: {fence}"
    );

    // Nothing changed since: a reload without paths does nothing.
    let r = call(&mut a, "assets_reload", json!({ "session": id }));
    assert_eq!(r["reloaded_count"], 0, "{r}");

    // Broken files: refused, the old versions stay in use everywhere.
    std::fs::write(d.join("assets/panel.png"), b"not a png").unwrap();
    std::fs::write(d.join("assets/gem.glb"), b"not a model").unwrap();
    let r = call(&mut a, "assets_reload", json!({ "session": id }));
    assert_eq!(r["reloaded_count"], 0, "{r}");
    assert_eq!(r["failed_count"], 2, "{r}");
    assert_eq!(r["failed"][0]["code"], "agent.asset_reload", "{r}");
    assert_eq!(r["state_hash"], hash.as_str());
    assert_eq!(
        shot(&mut a, &id, 4),
        swapped,
        "a broken file keeps drawing the old version"
    );
    assert!(
        (ray(&mut a, &id) - fence).abs() < 1e-6,
        "and keeps the old collider"
    );

    // Fixed again: the next reload takes it.
    std::fs::copy(examples().join("assets/gem.glb"), d.join("assets/gem.glb")).unwrap();
    let r = call(&mut a, "assets_reload", json!({ "session": id }));
    assert_eq!(names(&r, "reloaded"), ["assets/gem.glb"], "{r}");
    assert!((ray(&mut a, &id) - gem).abs() < 1e-6, "the gem is back");
    let _ = std::fs::remove_dir_all(&d);
}

#[test]
fn named_paths_reload_even_when_unchanged_and_missing_ones_are_refused() {
    let d = project("paths");
    let mut a = Agent::new(&d, false);
    let s = call(&mut a, "session_start", json!({ "scene": SCENE, "seed": 1 }));
    let id = s["session"].as_str().unwrap().to_string();
    let r = call(
        &mut a,
        "assets_reload",
        json!({ "session": id, "paths": ["./assets/panel.png", "assets\\gem.glb", "assets/none.png"] }),
    );
    assert_eq!(
        names(&r, "reloaded"),
        ["assets/gem.glb", "assets/panel.png"],
        "{r}"
    );
    assert_eq!(r["failed_count"], 1, "{r}");
    assert_eq!(r["failed"][0]["file"], "assets/none.png", "{r}");
    let _ = std::fs::remove_dir_all(&d);
}

/// A STEP model (decision 0793) reloads like a glTF one: the edited file is converted again,
/// drawn and given to its collider, and the state hash stays. The unchanged file's second
/// load is read from the model cache.
#[test]
fn an_edited_step_model_redraws_after_a_reload() {
    let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("../engine-step/tests/fixtures");
    let d = project("step");
    let scene = std::fs::read_to_string(d.join(SCENE)).unwrap();
    std::fs::write(d.join(SCENE), scene.replace("assets/gem.glb", "assets/shed.step")).unwrap();
    std::fs::copy(fixtures.join("shed.step"), d.join("assets/shed.step")).unwrap();
    // 25 times its size, so the 0.17 m shed stands out past the panel in front of it.
    std::fs::write(d.join("assets/shed.step.import.json"), r#"{ "scale": 25.0 }"#).unwrap();
    let mut a = Agent::new(&d, false);
    let s = call(
        &mut a,
        "session_start",
        json!({ "scene": SCENE, "seed": 1, "ticks": 10 }),
    );
    let id = s["session"].as_str().unwrap().to_string();
    let hash = s["state_hash"].as_str().unwrap().to_string();
    let first = shot(&mut a, &id, 1);
    // Straight down onto the roof.
    let hit = |a: &mut Agent| {
        let r = call(
            a,
            "observe_raycast",
            json!({ "session": id, "origin": [0.0, 10.0, 0.0], "direction": [0.0, -1.0, 0.0] }),
        );
        r["hit"]["distance"].as_f64()
    };
    let shed = hit(&mut a).expect("the ray meets the shed");

    std::fs::copy(fixtures.join("small.step"), d.join("assets/shed.step")).unwrap();
    std::fs::File::options()
        .write(true)
        .open(d.join("assets/shed.step"))
        .unwrap()
        .set_modified(std::time::SystemTime::now() - std::time::Duration::from_secs(3600))
        .unwrap();
    let r = call(&mut a, "assets_reload", json!({ "session": id }));
    assert_eq!(names(&r, "reloaded"), ["assets/shed.step"], "{r}");
    assert_eq!(r["failed_count"], 0, "{r}");
    assert_eq!(
        r["state_hash"],
        hash.as_str(),
        "reloading is not a change of state"
    );
    let edited = shot(&mut a, &id, 2);
    if first.is_some() {
        assert_ne!(edited, first, "the next screenshot shows the edited model");
    }
    let after = hit(&mut a);
    assert!(
        after.is_none_or(|d| (d - shed).abs() > 1e-3),
        "the collider follows the edited model: {shed} then {after:?}"
    );
    let _ = std::fs::remove_dir_all(&d);
}

/// A STEP model (decision 0790) draws: its parts carry the texture coordinates the renderer
/// reads, and the shot differs from the same scene with the glTF gem in its place.
#[test]
fn a_step_model_draws() {
    let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("../engine-step/tests/fixtures");
    let d = project("step-draw");
    let mut a = Agent::new(&d, false);
    let s = call(&mut a, "session_start", json!({ "scene": SCENE, "seed": 1 }));
    let gem = shot(&mut a, s["session"].as_str().unwrap(), 1);

    let scene = std::fs::read_to_string(d.join(SCENE)).unwrap();
    std::fs::write(d.join(SCENE), scene.replace("assets/gem.glb", "assets/shed.step")).unwrap();
    std::fs::copy(fixtures.join("shed.step"), d.join("assets/shed.step")).unwrap();
    // 25 times its size, so the 0.17 m shed stands out past the panel in front of it.
    std::fs::write(d.join("assets/shed.step.import.json"), r#"{ "scale": 25.0 }"#).unwrap();
    let s = call(&mut a, "session_start", json!({ "scene": SCENE, "seed": 1 }));
    let shed = shot(&mut a, s["session"].as_str().unwrap(), 2);
    if gem.is_some() {
        assert_ne!(shed, gem, "the shed is drawn");
    }
    let _ = std::fs::remove_dir_all(&d);
}
