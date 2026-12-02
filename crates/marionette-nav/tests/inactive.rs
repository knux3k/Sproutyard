//! Decision 0342: an off navigation agent stands still and carries on to its goal once it is
//! on again.

use marionette_core::Sim;
use marionette_core::active::Inactive;
use marionette_core::scene::SceneId;
use marionette_core::spatial::Transform;
use marionette_nav::{NavAgentState, NavStatus};
use serde_json::{Value, json};
use std::sync::Arc;

fn t(p: [f32; 3]) -> Value {
    json!({ "translation": { "x": p[0], "y": p[1], "z": p[2] }, "rotation": { "x": 0, "y": 0, "z": 0, "w": 1 },
            "scale": { "x": 1, "y": 1, "z": 1 } })
}

/// A smooth planet with one agent crossing the north pole along x.
fn load() -> Sim {
    let r = 30.0;
    let k = r * std::f32::consts::FRAC_1_SQRT_2;
    let text = json!({
        "format": "marionette.scene", "version": 1, "resources": {},
        "entities": [
            { "id": 1, "name": "planet", "components": { "Transform": t([0.0, 0.0, 0.0]),
                "NavSurface": { "radius": r, "resolution": 48, "max_grade": 1.0, "probe": 0.0, "sea_level": 0.0, "clearance": 0.3 } } },
            { "id": 2, "name": "walker", "components": { "Transform": t([-k, k, 0.0]),
                "NavAgent": { "surface": 1, "goal": { "x": k, "y": k, "z": 0.0 }, "active": true,
                              "speed": 3.0, "acceleration": 8.0, "radius": 0.4, "height": 0.0,
                              "arrive_distance": 0.5, "drive": "Direct" } } }
        ]
    })
    .to_string();
    let modules = Arc::new(vec![
        Box::new(marionette_nav::NavModule) as Box<dyn marionette_core::Module>
    ]);
    Sim::with_modules(&text, None, 1, modules, Default::default()).unwrap()
}

fn walker(sim: &mut Sim) -> bevy_ecs::entity::Entity {
    let mut q = sim.world.query::<(bevy_ecs::entity::Entity, &SceneId)>();
    q.iter(&sim.world).find(|(_, id)| id.0 == 2).unwrap().0
}

#[test]
fn an_off_agent_stands_still_and_arrives_once_it_is_on() {
    let mut sim = load();
    sim.run(60);
    let e = walker(&mut sim);
    sim.world.entity_mut(e).insert(Inactive);
    sim.run(1);
    let at = *sim.world.get::<Transform>(e).unwrap();
    sim.run(300);
    assert_eq!(
        *sim.world.get::<Transform>(e).unwrap(),
        at,
        "an off agent does not move"
    );
    sim.world.entity_mut(e).remove::<Inactive>();
    sim.run(1200);
    assert_ne!(*sim.world.get::<Transform>(e).unwrap(), at);
    assert_eq!(
        sim.world.get::<NavAgentState>(e).unwrap().status,
        NavStatus::Arrived
    );
}
