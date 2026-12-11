//! Package NAV-2 (decisions 0487 and 0488) as scenario tests: a two-floor building with a
//! ladder link and a door link (`examples/nav-floors*.test.json`: agents climb, come down,
//! walk under the upper floor; one too large for the doorway is Unreachable; a script shuts
//! the door and the climber cannot reach the room until it opens again), scripts' route
//! queries capped per tick, and cost boxes that change the routes in a pinned example
//! (`examples/nav-costs.test.json`). Each pins its state hash.

use engine_agent::Agent;
use serde_json::json;
use std::path::Path;

#[test]
fn two_floors_ladders_doors_costs_and_script_queries() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut agent = Agent::new(&root, false);
    for name in [
        "nav-floors",
        "nav-floors-door-shut",
        "nav-floors-door",
        "nav-floors-query",
        "nav-costs",
    ] {
        let out = agent
            .call(
                "test_run",
                json!({ "path": format!("examples/{name}.test.json") }),
            )
            .unwrap();
        assert_eq!(out["failed"], 0, "{name}: {out}");
        assert_eq!(out["passed"], 1, "{name}: {out}");
    }
}
