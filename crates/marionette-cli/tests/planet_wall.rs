//! Package NAV-3 (decision 0489): a round world bakes its grid after the first physics step,
//! so a wall that is only in the scene file (a collider, no `NavObstacle`) shapes the first
//! route. The scenario runs two ticks: every walker's first route goes round the wall (on a
//! load-time probe it went straight through), and the state hash is pinned.

use marionette_agent::Agent;
use serde_json::json;
use std::path::Path;

#[test]
fn first_routes_go_round_a_wall_from_the_scene_file() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut agent = Agent::new(&root, false);
    let out = agent
        .call("test_run", json!({ "path": "examples/planet-wall.test.json" }))
        .unwrap();
    assert_eq!(out["failed"], 0, "{out}");
    assert_eq!(out["passed"], 1, "{out}");
}
