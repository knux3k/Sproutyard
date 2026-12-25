//! The first lockstep frame makes the shared-play checks (decision 0890): a module's
//! `check_shared` refusal stops the session there, before any shared tick, the same world
//! alone keeps running, and a restored world is checked again.

use bevy_ecs::prelude::*;
use engine_core::error::{Diagnostic, Result};
use engine_core::{Module, SharedPlay, Sim};
use engine_net::sim::{apply_frame, encode_snapshot, restore_snapshot};
use engine_net::*;
use serde_json::json;
use std::sync::Arc;

/// Refuses shared play while the world holds a resource `LocalOnly` (standing in for a
/// setup that follows one machine's own view), and counts its calls.
struct Guard;

#[derive(Resource)]
struct LocalOnly;

#[derive(Resource, Default)]
struct Checks(u32);

impl Module for Guard {
    fn name(&self) -> &'static str {
        "guard"
    }
    fn check_shared(&self, world: &mut World) -> Result<()> {
        world.get_resource_or_insert_with(Checks::default).0 += 1;
        if world.contains_resource::<LocalOnly>() {
            return Err(Diagnostic::error("guard.local", "follows this machine's view".to_string()).into());
        }
        Ok(())
    }
}

fn sim() -> Sim {
    let text = json!({"format": "marionette.scene", "version": 1,
        "resources": {"FixedStep": {"dt": 1.0 / 60.0}}, "entities": []})
    .to_string();
    let modules: Vec<Box<dyn Module>> = vec![
        Box::new(engine_input::InputModule),
        Box::new(NetModule),
        Box::new(Guard),
    ];
    Sim::with_modules(&text, None, 1, Arc::new(modules), std::env::temp_dir()).unwrap()
}

fn frame(tick: u64) -> Frame {
    Frame {
        tick,
        roster: Vec::new(),
        inputs: Vec::new(),
        streams: Vec::new(),
    }
}

#[test]
fn the_first_frame_makes_the_shared_checks_once_and_again_after_a_restore() {
    let cfg = LockstepConfig::default();
    // Refused on the first frame.
    let mut bad = sim();
    bad.world.insert_resource(LocalOnly);
    let err = apply_frame(&mut bad, &cfg, &frame(0)).unwrap_err();
    assert_eq!(err.0[0].code, "guard.local");
    // The same world alone runs: only shared play makes the check.
    bad.run(5);
    // A good world is checked on its first frame only.
    let mut good = sim();
    for t in 0..10 {
        apply_frame(&mut good, &cfg, &frame(t)).unwrap();
        good.step();
    }
    assert!(good.world.contains_resource::<SharedPlay>());
    assert_eq!(good.world.resource::<Checks>().0, 1);
    // A restore builds a new world, which the next frame checks again.
    let bytes = encode_snapshot(&mut good);
    let mut joined = sim();
    assert!(restore_snapshot(&mut joined, &bytes));
    assert!(!joined.world.contains_resource::<SharedPlay>());
    apply_frame(&mut joined, &cfg, &frame(10)).unwrap();
    assert!(joined.world.contains_resource::<SharedPlay>());
}
