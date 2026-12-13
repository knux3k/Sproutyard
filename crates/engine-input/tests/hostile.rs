//! Hostile input for the action map, input events and bindings readers (TLS-8, decision 0642).
#[path = "../../../tools/hostile/hostile.rs"]
mod hostile;

use engine_input::{bindings, parse_events, parse_map};

fn files(names: &[&str]) -> Vec<Vec<u8>> {
    names
        .iter()
        .map(|n| std::fs::read(format!("{}/../../examples/{n}", env!("CARGO_MANIFEST_DIR"))).unwrap())
        .collect()
}

fn maps() -> Vec<Vec<u8>> {
    files(&[
        "planet.actions.json",
        "rebind.actions.json",
        "input-options.actions.json",
        "hand-gestures.actions.json",
    ])
}

fn events() -> Vec<Vec<u8>> {
    files(&[
        "playground3d.inputs.json",
        "playground2d.inputs.json",
        "xr-throw.inputs.json",
    ])
}

#[test]
fn seeds_are_valid() {
    for m in maps() {
        parse_map(&String::from_utf8_lossy(&m), "seed").unwrap();
    }
    for e in events() {
        parse_events(&String::from_utf8_lossy(&e), "seed").unwrap();
    }
}

#[test]
fn action_maps_never_panic() {
    hostile::run_text("input-map-bytes", &maps(), 1 << 16, |t| {
        let _ = parse_map(t, "x");
    });
    hostile::run_json("input-map-values", &maps(), 1 << 16, |t| {
        let _ = parse_map(t, "x");
    });
}

#[test]
fn input_events_never_panic() {
    hostile::run_text("input-events-bytes", &events(), 1 << 16, |t| {
        let _ = parse_events(t, "x");
    });
    hostile::run_json("input-events-values", &events(), 1 << 16, |t| {
        let _ = parse_events(t, "x");
    });
}

#[test]
fn bindings_never_panic() {
    let seed = br#"{"format":"marionette.input-bindings","version":1,"actions":{
        "jump":{"bindings":[{"input":"key:Space"},{"input":"pad:South"}]},
        "use":{"bindings":[{"input":"key:KeyE","hold_ticks":15}]}}}"#;
    bindings::parse(&String::from_utf8_lossy(seed), "seed").unwrap();
    hostile::run_text("input-bindings-bytes", &[seed.to_vec()], 1 << 14, |t| {
        let _ = bindings::parse(t, "x");
    });
    hostile::run_json("input-bindings-values", &[seed.to_vec()], 1 << 14, |t| {
        let _ = bindings::parse(t, "x");
    });
}
