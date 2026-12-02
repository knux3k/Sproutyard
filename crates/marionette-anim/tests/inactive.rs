//! Decision 0342: the clips of an off entity hold where they are and carry on when it is on.

use marionette_anim::{AnimModule, Animator};
use marionette_core::active::Inactive;
use marionette_core::scene::SceneId;
use marionette_core::{Module, Sim};
use std::path::PathBuf;
use std::sync::Arc;

const SCENE: &str = r#"{"format":"marionette.scene","version":1,"resources":{},"entities":[
  {"id":1,"name":"walker","components":{"Model":{"asset":"assets/puppet.glb"},
    "Transform":{"translation":{"x":0,"y":0,"z":0},"rotation":{"x":0,"y":0,"z":0,"w":1},"scale":{"x":1,"y":1,"z":1}},
    "Animator":{"layers":[{"clip":"walk","fade":0.0,"looping":true,"speed":1.0,"target_weight":1.0,"time":0.0,"weight":1.0}]}}}]}"#;

#[test]
fn an_off_entity_holds_its_clip_and_carries_on_when_on() {
    let dir = PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/../../examples"));
    let modules = Arc::new(vec![Box::new(AnimModule) as Box<dyn Module>]);
    let mut sim = Sim::with_modules(SCENE, None, 1, modules, dir).unwrap();
    sim.run(10);
    let mut q = sim.world.query::<(bevy_ecs::entity::Entity, &SceneId)>();
    let e = q.iter(&sim.world).next().unwrap().0;
    let time = |sim: &Sim| sim.world.get::<Animator>(e).unwrap().layers[0].time;
    let before = time(&sim);
    assert!(before > 0.1);
    sim.world.entity_mut(e).insert(Inactive);
    sim.run(20);
    assert_eq!(time(&sim), before, "an off entity's clip holds");
    sim.world.entity_mut(e).remove::<Inactive>();
    sim.run(6);
    assert!(
        (time(&sim) - before - 0.1).abs() < 1e-4,
        "it carries on from where it was"
    );
}
