//! A game's own system plays a sound through `engine_sdk` names alone (decision 0856): the
//! request is logged and the state hash is what it is without it.
#![cfg(feature = "audio")]

use bevy_ecs::prelude::*;
use engine_sdk::{Engine, EventLog, Module, Registry, SoundRequest, Stage, play_sound, stop_sound};

struct Chime;

impl Module for Chime {
    fn name(&self) -> &'static str {
        "chime"
    }
    fn register(&self, _: &mut Registry) {}
    fn add_systems(&self, schedule: &mut Schedule) {
        schedule.add_systems(chime.in_set(Stage::Logic));
    }
}

fn chime(mut commands: Commands) {
    commands.queue(|world: &mut World| {
        play_sound(world, &SoundRequest::new("builtin:click"));
        stop_sound(world, 1, 0.1);
    });
}

const SCENE: &str = r#"{"format": "marionette.scene", "version": 1,
  "resources": {"FixedStep": {"dt": 0.016666668}}, "entities": []}"#;

#[test]
fn a_system_plays_a_sound_that_changes_no_hash() -> Result<(), Box<dyn std::error::Error>> {
    let run = |engine: Engine| -> Result<(String, usize), Box<dyn std::error::Error>> {
        let mut sim = engine.load_text(SCENE, None, 1, std::path::Path::new("."))?;
        sim.run(3);
        let logged = sim
            .world
            .get_resource::<EventLog>()
            .map_or(0, |log| format!("{log:?}").matches("builtin:click").count());
        Ok((sim.state_hash(), logged))
    };
    let (quiet, none) = run(Engine::standard())?;
    let (loud, some) = run(Engine::builder().module(Chime).build()?)?;
    assert_eq!(none, 0);
    assert!(some > 0, "the request is logged");
    assert_eq!(quiet, loud);
    Ok(())
}
