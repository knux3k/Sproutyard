//! `FixedStep.dt` is checked when read (decision 0881): 0 hung a window's catch-up loop and a
//! negative value stopped time.

use engine_core::{Sim, default_registry};
use serde_json::json;

fn scene(dt: f64) -> String {
    json!({ "format": "marionette.scene", "version": 1,
            "resources": { "FixedStep": { "dt": dt } }, "entities": [] })
    .to_string()
}

#[test]
fn a_tick_of_zero_negative_or_over_a_second_is_refused() {
    for dt in [0.0, -0.016, 1.5, 1e30] {
        let err = Sim::from_text(&scene(dt), None, default_registry(), 1).err();
        assert!(err.is_some(), "dt {dt} was accepted");
    }
}

#[test]
fn usual_ticks_load() {
    for dt in [1.0 / 60.0, 1.0 / 90.0, 0.1, 1.0] {
        assert!(
            Sim::from_text(&scene(dt), None, default_registry(), 1).is_ok(),
            "dt {dt}"
        );
    }
}
