//! Package PHY-1 (decisions 0470, 0471): the moving-platforms example scene through the
//! operation table. Five characters ride platforms moved by a script for 600 ticks; the
//! script emits `slipped` if one leaves its place by more than 1 cm. The scenario file pins
//! the state hash, and two runs must agree.

use marionette_agent::Agent;
use serde_json::json;
use std::path::Path;

#[test]
fn riders_keep_their_place_and_runs_repeat() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut hashes = Vec::new();
    for _ in 0..2 {
        let mut agent = Agent::new(&root, false);
        let out = agent
            .call(
                "test_run",
                json!({ "path": "examples/moving-platforms.test.json" }),
            )
            .unwrap();
        assert_eq!(out["failed"], 0, "{out}");
        assert_eq!(out["passed"], 1, "{out}");
        hashes.push(out["results"][0]["state_hash"].clone());
    }
    assert_eq!(hashes[0], hashes[1]);
}
