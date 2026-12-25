//! Package PHY-16 (decisions 0626, 0627): the structures example through the operation
//! table. A house goes up through four stages, one reference image each; a blow at its base
//! frees seven pieces (three hit, four by the support rule) and a blast throws them out; the
//! scenario files pin the state hashes. The `structure_*` operations change and report a live
//! house within the 2 KB output budget.

use engine_agent::Agent;
use serde_json::{Value, json};
use std::path::Path;

fn root() -> std::path::PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

#[test]
fn the_house_goes_up_in_four_stages_and_falls_the_same_way_twice() {
    for test in ["foundation", "frame", "walls", "roof", "broken"] {
        let mut hashes = Vec::new();
        for _ in 0..2 {
            let mut agent = Agent::new(root(), false);
            let out = agent
                .call(
                    "test_run",
                    json!({ "path": format!("examples/structures-{test}.test.json") }),
                )
                .unwrap();
            assert_eq!(out["failed"], 0, "{test}: {out}");
            hashes.push(out["results"][0]["state_hash"].clone());
        }
        assert_eq!(hashes[0], hashes[1], "{test}");
    }
}

fn call(agent: &mut Agent, op: &str, input: Value) -> Value {
    let out = agent.call(op, input).unwrap();
    assert!(
        out.to_string().len() < 2048,
        "{op}: {} bytes",
        out.to_string().len()
    );
    out
}

#[test]
fn the_structure_operations_change_and_report_a_live_house() {
    let mut agent = Agent::new(root(), false);
    let s = agent
        .call(
            "session_start",
            json!({ "scene": "examples/structures.scene.json", "seed": 1 }),
        )
        .unwrap()["session"]
        .as_str()
        .unwrap()
        .to_string();
    let list = call(&mut agent, "structure_info", json!({ "session": s }));
    assert_eq!(list["total"], 1);
    assert_eq!(list["structures"][0]["standing"], 1);
    let up = call(
        &mut agent,
        "structure_set_stage",
        json!({ "session": s, "entity": 4, "stage": 3 }),
    );
    assert_eq!(up["structures"][0]["standing"], 21);
    assert_eq!(up["structures"][0]["stages"].as_array().unwrap().len(), 4);
    let less = call(
        &mut agent,
        "structure_set_stage",
        json!({ "session": s, "entity": 4, "remove": ["RoofN"], "add": [] }),
    );
    assert_eq!(less["structures"][0]["standing"], 20);
    let broke = call(
        &mut agent,
        "structure_break",
        json!({ "session": s, "entity": 4, "at": [-2.85, 0.5, 2.35], "radius": 0.6, "strength": 10.0 }),
    );
    assert_eq!(broke["structures"][0]["freed"], 7);
    assert_eq!(broke["structures"][0]["bodies"].as_array().unwrap().len(), 7);
    // Wrong input is refused with a code, not applied.
    let err = agent
        .call(
            "structure_break",
            json!({ "session": s, "entity": 4, "at": [0, 0, 0], "radius": 0 }),
        )
        .unwrap_err();
    assert_eq!(err.0[0].code, "agent.bad_input");
    let err = agent
        .call("structure_info", json!({ "session": s, "entity": 1 }))
        .unwrap_err();
    assert_eq!(err.0[0].code, "agent.no_entity");
    // A piece the house does not have is an error, not an unchanged answer.
    for (op, input) in [
        (
            "structure_break",
            json!({ "session": s, "entity": 4, "pieces": ["wal_3"] }),
        ),
        (
            "structure_set_stage",
            json!({ "session": s, "entity": 4, "add": ["wal_3"] }),
        ),
    ] {
        let err = agent.call(op, input).unwrap_err();
        assert_eq!(err.0[0].code, "structure.piece", "{op}");
        assert!(err.0[0].message.contains("wal_3"), "{op}: {}", err.0[0].message);
    }
}
