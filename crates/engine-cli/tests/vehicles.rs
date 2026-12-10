//! Package PHY-3 (decisions 0473, 0474): the racing variant with `Vehicle` cars. The rival,
//! an AI driver steering through `VehicleInput`, drives three laps and wins while the player's
//! car stands; the player's car drives from its actions. Both runs repeat with their pinned
//! hashes. The physics of the wheels is tested in `crates/engine-physics/tests/vehicles.rs`.

use engine_agent::Agent;
use serde_json::json;
use std::path::Path;

fn root() -> std::path::PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

#[test]
fn the_vehicle_race_drives_laps_and_repeats() {
    for test in [
        "examples/vehicle-race-idle.test.json",
        "examples/vehicle-race-drive.test.json",
    ] {
        let mut hashes = Vec::new();
        for _ in 0..2 {
            let mut agent = Agent::new(root(), false);
            let out = agent.call("test_run", json!({ "path": test })).unwrap();
            assert_eq!(out["failed"], 0, "{out}");
            hashes.push(out["results"][0]["state_hash"].clone());
        }
        assert_eq!(hashes[0], hashes[1], "{test}");
    }
}
