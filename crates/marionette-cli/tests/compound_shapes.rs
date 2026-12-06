//! Package PHY-4 (decisions 0475, 0476): the compound-shapes example scene through the
//! operation table. A table made of five child colliders, a crate with a `ColliderOffset` and
//! two balls fall onto `HeightField` hills from a 16-bit image; the table must stand on its
//! legs. The scenario file pins the state hash, and two runs must agree.

use marionette_agent::Agent;
use serde_json::json;
use std::path::Path;

#[test]
fn the_table_stands_on_the_hills_and_runs_repeat() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut hashes = Vec::new();
    for _ in 0..2 {
        let mut agent = Agent::new(&root, false);
        let out = agent
            .call(
                "test_run",
                json!({ "path": "examples/compound-shapes.test.json" }),
            )
            .unwrap();
        assert_eq!(out["failed"], 0, "{out}");
        assert_eq!(out["passed"], 1, "{out}");
        hashes.push(out["results"][0]["state_hash"].clone());
    }
    assert_eq!(hashes[0], hashes[1]);
}
