//! Package PHY-2 (decision 0472): the one-way-platforms example scene through the operation
//! table. A scripted character jumps up through two one-way ledges and drops back down
//! through them; its script emits `misplaced` if it is not where a move should have put it.
//! Crates thrown up through a one-way shelf rest on it. The scenario pins the state hash,
//! and two runs must agree.

use marionette_agent::Agent;
use serde_json::json;
use std::path::Path;

#[test]
fn a_character_jumps_through_and_drops_and_runs_repeat() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut hashes = Vec::new();
    for _ in 0..2 {
        let mut agent = Agent::new(&root, false);
        let out = agent
            .call(
                "test_run",
                json!({ "path": "examples/one-way-platforms.test.json" }),
            )
            .unwrap();
        assert_eq!(out["failed"], 0, "{out}");
        assert_eq!(out["passed"], 1, "{out}");
        hashes.push(out["results"][0]["state_hash"].clone());
    }
    assert_eq!(hashes[0], hashes[1]);
}
