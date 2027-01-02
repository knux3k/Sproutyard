//! End-to-end checks of the `sproutyard` binary with `--json`.

use serde_json::Value;
use std::process::Command;

const EXAMPLE: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../examples/drift.scene.json");

fn sproutyard(args: &[&str]) -> (bool, Value) {
    let out = Command::new(env!("CARGO_BIN_EXE_sproutyard"))
        .args(args)
        .output()
        .expect("binary runs");
    let json = serde_json::from_slice(&out.stdout).unwrap_or_else(|e| {
        panic!(
            "stdout is not JSON ({e}): {}",
            String::from_utf8_lossy(&out.stdout)
        )
    });
    (out.status.success(), json)
}

fn run_hash(seed: &str) -> String {
    let (ok, v) = sproutyard(&[
        "run",
        EXAMPLE,
        "--headless",
        "--ticks",
        "1000",
        "--seed",
        seed,
        "--json",
    ]);
    assert!(ok, "{v}");
    v["state_hash"].as_str().unwrap().to_string()
}

#[test]
fn run_is_deterministic() {
    assert_eq!(run_hash("7"), run_hash("7"));
    assert_ne!(run_hash("7"), run_hash("8"));
}

#[test]
fn validate_and_fmt_check_pass_on_example() {
    let (ok, v) = sproutyard(&["validate", EXAMPLE, "--json"]);
    assert!(ok && v["ok"] == true, "{v}");
    let (ok, v) = sproutyard(&["scene", "fmt", "--check", EXAMPLE, "--json"]);
    assert!(ok && v["changed"] == false, "{v}");
}

#[test]
fn schema_is_json_schema() {
    let (ok, v) = sproutyard(&["schema", "--json"]);
    assert!(ok);
    assert!(v["$defs"]["Velocity"].is_object());
}

#[test]
fn errors_are_json() {
    let (ok, v) = sproutyard(&["validate", "does/not/exist.scene.json", "--json"]);
    assert!(!ok);
    assert_eq!(v["ok"], false);
    assert_eq!(v["diagnostics"][0]["code"], "io.read");
    let (ok, v) = sproutyard(&[
        "screenshot",
        EXAMPLE,
        "--size",
        "0x10",
        "--out",
        "x.png",
        "--json",
    ]);
    assert!(!ok);
    assert_eq!(v["diagnostics"][0]["code"], "cli.bad_size");
}

const EXAMPLES: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../examples");

fn gpu_required() -> bool {
    std::env::var("SPROUTYARD_REQUIRE_GPU").as_deref() == Ok("1")
}

#[test]
fn every_example_is_valid_and_canonical() {
    for name in [
        "drift",
        "showcase",
        "sprites",
        "scripted",
        "moving-platforms",
        "wind",
        "one-way-platforms",
        "compound-shapes",
        "structures",
        "gltf-level",
        "lighting",
        "many-lights",
        "looks",
        "post-effects",
        "fog-valley",
        "sky-day",
        "sky-shader",
        "clouds-above",
        "clouds-above-round",
        "world-clouds",
        "game-shader",
        "materials",
        "edges",
        "ambient-occlusion",
        "depth-of-field",
        "decals",
        "see-through",
        "see-through-crossing",
        "water",
        "nav-room",
        "nav-topdown2d",
        "nav-flat-crowd",
        "nav-passing-crowd",
        "nav-crowd-10k",
        "nav-floors",
        "nav-floors-door",
        "nav-floors-query",
        "nav-costs",
        "nav-ground-pit",
        "nav-ground-ramp",
        "tile-keeper",
        "grid-dungeon",
        "terrain-valley",
        "scatter-meadow",
        "scatter-forest",
        "sprite-walk",
        "scroll-layers",
        "tile-ray",
        "lantern-2d",
        "lantern-2d-open",
        "lantern-2d-many",
        "fluid-valley",
        "fluid-spill",
        "fluid-floats",
        "fluid-fine",
        "fluid-surfaces",
        "fluid-terrain",
        "fluid-gases",
        "fluid-wind",
        "ground-stores",
        "weather-front",
        "weather-warmth",
        "weather-water",
        "shared-world",
        "primitives",
        "particles",
        "surfaces",
        "cameras-split",
        "cameras-monitor",
        "tweens",
        "ghost-lap",
        "path-track",
        "vehicle-race",
        "lines",
        "placed-assets",
        "particles-weather",
        "particles-effects",
        "particles-soft",
        "ui-fonts",
        "ui-scale",
        "ui-panels",
        "ui-focus",
        "ui-settings",
        "ui-text",
        "rebind",
        "hands",
        "hand-gestures",
        "knight",
        "knight-ik",
        "knight-gait",
        "knight-ragdoll",
        "puppet-stride",
        "hand-poses",
        "timeline-intro",
        "knight-crowd",
        "crowd-walk",
        "levels/level1",
        "levels/level2",
        "levels/hud",
        "levels/cycle",
        "levels/crowd",
        "music-flow/town",
        "music-flow/field",
        "world-cells/world",
        "terrain-tiles/world",
        "world-recipe/world",
        "round-world/world",
        "round-world/whole",
        "round-world/water",
        "round-planets",
        "round-world-scale/crowd",
        "round-world-scale/sea",
        "round-world-scale/fine-water",
        "round-world-scale/crowd-cards",
        "round-world-scale/tour",
        "far-walk",
        "far-scale",
        "game-data/scenes/pickups",
    ] {
        let path = format!("{EXAMPLES}/{name}.scene.json");
        let (ok, v) = sproutyard(&["scene", "fmt", "--check", &path, "--json"]);
        assert!(ok && v["changed"] == false, "{name}: {v}");
    }
}

#[test]
fn screenshot_is_deterministic_and_leaves_state_alone() {
    let dir = std::env::temp_dir().join(format!("sproutyard-cli-test-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    for name in ["showcase", "sprites"] {
        let scene = format!("{EXAMPLES}/{name}.scene.json");
        let mut images = Vec::new();
        let mut hashes = Vec::new();
        for i in 0..2 {
            let out = dir.join(format!("{name}-{i}.png"));
            let out = out.to_str().unwrap();
            let args = [
                "screenshot",
                &scene,
                "--ticks",
                "30",
                "--seed",
                "3",
                "--size",
                "320x180",
                "--out",
                out,
                "--json",
            ];
            let (ok, v) = sproutyard(&args);
            if !ok && v["diagnostics"][0]["code"] == "render.no_adapter" && !gpu_required() {
                eprintln!("skipping: no GPU adapter");
                return;
            }
            assert!(ok, "{v}");
            images.push(std::fs::read(out).unwrap());
            hashes.push(v["state_hash"].as_str().unwrap().to_string());
        }
        assert!(images[0] == images[1], "{name}: PNG bytes differ between runs");
        let (_, v) = sproutyard(&[
            "run",
            &scene,
            "--headless",
            "--ticks",
            "30",
            "--seed",
            "3",
            "--json",
        ]);
        assert_eq!(
            hashes[0],
            v["state_hash"].as_str().unwrap(),
            "{name}: rendering changed the state hash"
        );
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn drift_hash_is_unchanged_from_plan_line_2() {
    let (ok, v) = sproutyard(&[
        "run",
        EXAMPLE,
        "--headless",
        "--ticks",
        "1000",
        "--seed",
        "1",
        "--json",
    ]);
    assert!(ok);
    assert_eq!(
        v["state_hash"],
        "7441258fdf64141911d44e0608c48498897564168684fdd86cd244e149926558"
    );
}

/// Decision 0103: the benchmark can overlap CPU and GPU (`--in-flight 2`) and time each pass
/// on the GPU (`--gpu-passes`); both draw the same frames as the serialized run.
#[test]
fn bench_overlaps_frames_and_times_passes() {
    let scene = format!("{EXAMPLES}/lighting.scene.json");
    let base = [
        "bench", &scene, "--frames", "4", "--warmup", "1", "--size", "64x36", "--json",
    ];
    let run = |extra: &[&str]| {
        let args: Vec<&str> = base.iter().chain(extra).copied().collect();
        sproutyard(&args)
    };
    let (ok, serial) = run(&[]);
    if !ok && serial["diagnostics"][0]["code"] == "render.no_adapter" && !gpu_required() {
        eprintln!("skipping: no GPU adapter");
        return;
    }
    assert!(ok, "{serial}");
    let (ok, overlapped) = run(&["--in-flight", "2"]);
    assert!(ok, "{overlapped}");
    assert_eq!(overlapped["in_flight"], 2);
    assert_eq!(overlapped["render"], serial["render"], "same work per frame");
    let (ok, timed) = run(&["--gpu-passes"]);
    assert!(ok, "{timed}");
    assert_eq!(timed["in_flight"], 1);
    // Devices without timestamp queries report null; those with them time the main pass.
    if let Some(passes) = timed["gpu_passes_p50_ms"].as_object() {
        assert!(passes.contains_key("main"), "{timed}");
        assert!(passes.contains_key("sun shadow 0"), "{timed}");
    }
}
