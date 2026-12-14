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
