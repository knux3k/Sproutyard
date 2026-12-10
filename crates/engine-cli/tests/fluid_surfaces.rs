//! Package WLD-10 (decision 0439): the fluid surfaces example (a lake spilling down a channel,
//! an oil film on a pond inside fine tiles, over a terrain) repeats with its pinned state hash
//! and both reference images.

use engine_agent::Agent;
use serde_json::json;
use std::path::Path;

#[test]
fn the_fluid_surfaces_example_repeats() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    for test in ["fluid-surfaces-wide", "fluid-surfaces-oil"] {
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
