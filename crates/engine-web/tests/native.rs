//! The web build's run, natively: it must reach the hashes the engine's own runs pin.

use std::path::{Path, PathBuf};

fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

#[test]
fn drift_hash_is_the_pinned_one() {
    let s = engine_web::Scenario {
        scene: "drift.scene.json".into(),
        input: None,
        ticks: 1000,
        seed: 1,
        saves: false,
    };
    let o = engine_web::run(&repo().join("examples"), &s).unwrap();
    assert_eq!(
        o.state_hash,
        "7441258fdf64141911d44e0608c48498897564168684fdd86cd244e149926558"
    );
}

#[test]
fn proof_games_reach_their_pinned_hashes() {
    for (game, test) in [
        ("cloudstep", "tests/play.test.json"),
        ("lantern-keeper", "tests/play.test.json"),
    ] {
        let root = repo().join("games").join(game);
        let text = std::fs::read_to_string(root.join(test)).unwrap();
        let v: serde_json::Value = serde_json::from_str(&text).unwrap();
        let pinned = v["assertions"]
            .as_array()
            .unwrap()
            .iter()
            .find_map(|a| a["state_hash"].as_str())
            .unwrap()
            .to_string();
        let o = engine_web::run_test(&root, test).unwrap();
        assert_eq!(o.state_hash, pinned, "{game}");
    }
}

/// Job TypeScript in the web build's modules (decision 0759): the swarm example (a schedule
/// and a script running job functions over 4,096 particles) reaches the hash the engine's own
/// job test pins (`crates/engine-cli/tests/job_scenes.rs`, 600 ticks, seed 1).
#[test]
fn swarm_jobs_reach_the_pinned_hash() {
    let s = engine_web::Scenario {
        scene: "swarm.scene.json".into(),
        input: None,
        ticks: 600,
        seed: 1,
        saves: false,
    };
    let o = engine_web::run(&repo().join("examples"), &s).unwrap();
    assert_eq!(
        o.state_hash,
        "f39ab44c85fbb75a1edcf1182caf6249ad8b069953c616d238dacf4f49286f33"
    );
}

/// Saves in a folder in memory (decision 0755) give the same world as saves in a folder on
/// disk: the fixture saves at tick 10 and loads it at tick 30, and without saves it does
/// neither, so its hash differs.
#[test]
fn saves_in_memory_equal_saves_on_disk() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/saves");
    let s = engine_web::Scenario {
        scene: "save-load.scene.json".into(),
        input: None,
        ticks: 60,
        seed: 1,
        saves: true,
    };
    let files = engine_save::MemoryFolder::new();
    let memory =
        engine_web::run_with(&root, &s, Some(engine_save::SaveStore::in_memory(files.clone()))).unwrap();
    let dir = std::env::temp_dir().join(format!("sproutyard-web-saves-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let disk = engine_web::run_with(&root, &s, Some(engine_save::SaveStore::open(&dir).unwrap())).unwrap();
    let _ = std::fs::remove_dir_all(&dir);
    assert_eq!(memory, disk);
    assert_eq!(files.names(), ["checkpoint.msave"]);
    let unsaved = engine_web::run(&root, &engine_web::Scenario { saves: false, ..s }).unwrap();
    assert_ne!(unsaved.state_hash, memory.state_hash, "the load changed nothing");
}
