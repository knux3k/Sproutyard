//! Upgrading a project (package DOC-2, decisions 0696 and 0697): a fixture project made
//! before its module renamed a component loads with one warning and runs, upgrades, and
//! passes its tests after; the proof games pass through `project_upgrade` unchanged.

use bevy_ecs::prelude::*;
use bevy_reflect::Reflect;
use engine_agent::{Agent, Engine};
use engine_core::migrate::{Action, ENGINE_VERSION, Step};
use engine_core::{Module, Registry, Stage};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

/// The module's component, called `Lamp` before this engine version.
#[derive(Component, Reflect, Debug, Clone, Default, PartialEq)]
pub struct Beacon {
    pub strength: f32,
    pub pulses: u32,
}

fn pulse(mut beacons: Query<&mut Beacon>) {
    for mut b in &mut beacons {
        b.pulses += 1;
    }
}

struct Beacons;

impl Module for Beacons {
    fn name(&self) -> &'static str {
        "beacons"
    }
    fn register(&self, registry: &mut Registry) {
        registry.register_component::<Beacon>();
        registry.add_migration(Step {
            action: Action::RenameComponent {
                from: "Lamp",
                to: "Beacon",
            },
            since: ENGINE_VERSION,
            removed_in: "99.0.0",
        });
    }
    fn add_systems(&self, schedule: &mut Schedule) {
        schedule.add_systems(pulse.in_set(Stage::Logic));
    }
}

fn copy_dir(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).expect("mkdir");
    for e in std::fs::read_dir(from).expect("read fixture") {
        let e = e.expect("entry");
        let target = to.join(e.file_name());
        if e.path().is_dir() {
            copy_dir(&e.path(), &target);
        } else {
            std::fs::copy(e.path(), target).expect("copy");
        }
    }
}

fn fixture() -> (engine_host::TempDir, PathBuf) {
    let tmp = engine_host::temp_dir("upgrade").expect("temp dir");
    let dir = tmp.path().join("behind");
    let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/upgrade-behind");
    copy_dir(&src, &dir);
    (tmp, dir)
}

fn call(agent: &mut Agent, op: &str, input: Value) -> Value {
    agent
        .call(op, input.clone())
        .unwrap_or_else(|e| panic!("{op} {input}: {}", serde_json::to_string(&e).unwrap()))
}

fn read(dir: &Path, rel: &str) -> String {
    std::fs::read_to_string(dir.join(rel)).expect("read")
}

#[test]
fn a_project_one_version_behind_warns_runs_and_upgrades() {
    let (_tmp, dir) = fixture();
    let engine = Engine::builder().module(Beacons).build().expect("engine");
    let mut agent = Agent::with_engine(&dir, false, engine);

    // Loaded without upgrading: one warning for the file, and it runs.
    let run = json!({ "scene": "scenes/main.scene.json", "seed": 1, "ticks": 30 });
    let old = call(&mut agent, "scene_run", run.clone());
    let warnings = old["warnings"].as_array().expect("warnings");
    assert_eq!(warnings.len(), 1, "{old}");
    assert_eq!(warnings[0]["code"], "migrate.deprecated");
    assert_eq!(warnings[0]["file"], "scenes/main.scene.json");
    assert!(
        warnings[0]["message"]
            .as_str()
            .unwrap()
            .contains("Lamp -> Beacon"),
        "{old}"
    );
    let tests = call(&mut agent, "test_run", json!({}));
    assert_eq!(
        (tests["passed"].as_u64(), tests["failed"].as_u64()),
        (Some(1), Some(0)),
        "{tests}"
    );
    let valid = call(&mut agent, "project_validate", json!({}));
    assert_eq!(valid["ok"], true, "{valid}");
    let warned: Vec<&str> = valid["files"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|f| {
            f["diagnostics"]
                .as_array()
                .is_some_and(|d| d.iter().any(|d| d["code"] == "migrate.deprecated"))
        })
        .map(|f| f["path"].as_str().unwrap())
        .collect();
    assert_eq!(
        warned,
        [
            "scenes/main.scene.json",
            "prefabs/lamp.prefab.json",
            "tests/main.test.json"
        ],
        "{valid}"
    );

    // What changed since the project's engine, and where the project uses it.
    let changes = call(&mut agent, "engine_changes", json!({}));
    assert_eq!(changes["from"], "0.0.1", "{changes}");
    assert_eq!(changes["changes"][0]["entry"], "module Lamp", "{changes}");
    assert!(changes["changes"][0]["used_in"].is_string(), "{changes}");

    // A dry run lists the changes and writes nothing.
    let before = read(&dir, "scenes/main.scene.json");
    let dry = call(&mut agent, "project_upgrade", json!({}));
    let listed: Vec<&str> = dry["files"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| f["path"].as_str().unwrap())
        .collect();
    assert_eq!(
        listed,
        [
            "prefabs/lamp.prefab.json",
            "scenes/main.scene.json",
            "tests/main.test.json"
        ],
        "{dry}"
    );
    assert_eq!(dry["written"], false);
    assert_eq!(read(&dir, "scenes/main.scene.json"), before);

    // Written: validation and tests before against after.
    let up = call(&mut agent, "project_upgrade", json!({ "write": true }));
    assert_eq!(up["ok"], true, "{up}");
    assert_eq!(up["before"], up["after"], "{up}");
    assert_eq!(up["after"]["tests_passed"], 1, "{up}");
    assert_eq!(up["recorded"], "0.0.1");
    for file in [
        "scenes/main.scene.json",
        "prefabs/lamp.prefab.json",
        "tests/main.test.json",
    ] {
        let text = read(&dir, file);
        assert!(
            text.contains("Beacon") && !text.contains("Lamp"),
            "{file}: {text}"
        );
    }
    let manifest: Value = serde_json::from_str(&read(&dir, "marionette.json")).unwrap();
    assert_eq!(manifest["engine"], ENGINE_VERSION);

    // The upgraded project loads without a warning and gives the same hash.
    let new = call(&mut agent, "scene_run", run);
    assert!(new.get("warnings").is_none(), "{new}");
    assert_eq!(new["state_hash"], old["state_hash"]);
    let again = call(&mut agent, "project_upgrade", json!({}));
    assert_eq!(again["files"], json!([]), "{again}");
}

#[test]
fn the_proof_games_pass_through_unchanged() {
    let games = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../games");
    let mut seen = 0;
    for e in std::fs::read_dir(&games).expect("games") {
        let dir = e.expect("entry").path();
        if !dir.join("marionette.json").is_file() {
            continue;
        }
        // A dry run writes nothing; the operation is marked mutating for its `write`.
        let mut agent = Agent::new(&dir, false);
        let out = call(&mut agent, "project_upgrade", json!({}));
        assert_eq!(out["files"], json!([]), "{}: {out}", dir.display());
        seen += 1;
    }
    assert!(seen >= 8, "proof games found: {seen}");
}

#[test]
fn a_new_project_records_the_engine_version() {
    let tmp = engine_host::temp_dir("upgrade-init").expect("temp dir");
    let mut agent = Agent::new(tmp.path(), false);
    call(&mut agent, "project_init", json!({ "path": "fresh" }));
    let manifest: Value = serde_json::from_str(&read(tmp.path(), "fresh/marionette.json")).unwrap();
    assert_eq!(manifest["engine"], ENGINE_VERSION);
    let changes = call(
        &mut Agent::new(tmp.path().join("fresh"), true),
        "engine_changes",
        json!({}),
    );
    assert_eq!(changes["changes"], json!([]), "{changes}");
}
