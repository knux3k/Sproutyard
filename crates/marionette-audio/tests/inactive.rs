//! Decision 0342: an off entity makes no sound; an `OnStart` sound plays again when the
//! entity comes back on.

use marionette_audio::AudioModule;
use marionette_core::active::Inactive;
use marionette_core::scene::SceneId;
use marionette_core::{Module, Sim};
use std::sync::Arc;

const SCENE: &str = r#"{"format":"marionette.scene","version":1,"resources":{},"entities":[
  {"id":1,"name":"ears","components":{"AudioListener":{"volume":1}}},
  {"id":2,"name":"off","components":{"Inactive":{},"AudioSource":{"sound":"builtin:beep","volume":1,"looping":false,"trigger":"OnStart"}}},
  {"id":3,"name":"on","components":{"AudioSource":{"sound":"builtin:beep","volume":1,"looping":false,"trigger":"OnStart"}}}]}"#;

fn sounds(sim: &Sim) -> Vec<(u64, u64)> {
    sim.events()
        .events
        .iter()
        .filter(|e| e.kind == "sound")
        .map(|e| (e.tick, e.entity.unwrap_or(0)))
        .collect()
}

#[test]
fn an_off_entity_is_silent_and_starts_again_when_it_comes_on() {
    let modules = Arc::new(vec![Box::new(AudioModule) as Box<dyn Module>]);
    let mut sim = Sim::with_modules(SCENE, None, 1, modules, Default::default()).unwrap();
    sim.run(5);
    assert_eq!(sounds(&sim), [(0, 3)]);
    let mut q = sim.world.query::<(bevy_ecs::entity::Entity, &SceneId)>();
    let e = q.iter(&sim.world).find(|(_, id)| id.0 == 2).unwrap().0;
    sim.world.entity_mut(e).remove::<Inactive>();
    sim.run(5);
    assert_eq!(sounds(&sim), [(0, 3), (5, 2)]);
}
