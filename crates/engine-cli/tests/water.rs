//! Package WLD-5 (decisions 0433 and 0434): the water example (a pool with a shore, a rock, a
//! post and a crate floating in a `FluidVolume`) repeats with its pinned state hash, the crate
//! floats at its waterline, and both reference images match: from above the surface and from
//! under it.

use engine_agent::Agent;
use serde_json::json;
use std::path::Path;

#[test]
fn the_water_example_repeats() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    for test in ["water-above", "water-below"] {
        let mut agent = Agent::new(&root, false);
        let out = agent
            .call(
                "test_run",
                json!({ "path": format!("examples/{test}.test.json") }),
            )
            .unwrap();
        assert_eq!(out["failed"], 0, "{test}: {out}");
    }
}
