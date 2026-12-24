//! A game's own system pushes and finds bodies on `engine_sdk` names alone (decision 0852):
//! an impulse on a scene body through `BodyForces`, a body the game owns, and rays.
#![cfg(feature = "physics")]

use bevy_ecs::prelude::*;
use engine_sdk::{
    BodyForces, CellPoint, Engine, GameBody, Module, QueryOptions, RayFilter, Registry, SceneId, Stage,
    add_body, body_state, raycast, raycast_first,
};

/// Pushes entity 2 along +X once.
struct Kick;

impl Module for Kick {
    fn name(&self) -> &'static str {
        "kick"
    }
    fn register(&self, _: &mut Registry) {}
    fn add_systems(&self, schedule: &mut Schedule) {
        schedule.add_systems(kick.in_set(Stage::Logic));
    }
}

fn kick(mut done: Local<bool>, mut forces: ResMut<BodyForces>, q: Query<&SceneId>) {
    if !*done && q.iter().any(|id| id.0 == 2) {
        *done = true;
        forces.impulses.push((2, [5.0, 0.0, 0.0], [0.0; 3]));
    }
}

const SCENE: &str = r#"{"format": "marionette.scene", "version": 1,
  "resources": {"FixedStep": {"dt": 0.016666668},
    "PhysicsSettings": {"mode": "Dim3", "gravity": {"x": 0.0, "y": 0.0, "z": 0.0}}},
  "entities": [{"id": 2, "components": {
    "RigidBody": {"kind": "Dynamic", "linear_damping": 0.0, "angular_damping": 0.0,
      "gravity_scale": 1.0, "lock_rotations": false},
    "Collider": {"shape": {"Ball": {"radius": 0.5}}, "friction": 0.5, "restitution": 0.0,
      "density": 1.0, "sensor": false},
    "Transform": {"translation": {"x": 0.0, "y": 0.0, "z": 0.0},
      "rotation": {"x": 0.0, "y": 0.0, "z": 0.0, "w": 1.0},
      "scale": {"x": 1.0, "y": 1.0, "z": 1.0}}
  }}]}"#;

#[test]
fn a_system_pushes_a_scene_body_and_the_game_finds_its_own() -> Result<(), Box<dyn std::error::Error>> {
    let engine = Engine::builder().module(Kick).build()?;
    let mut sim = engine.load_text(SCENE, None, 1, std::path::Path::new("."))?;
    sim.run(30);
    let x = sim
        .world
        .query::<&engine_sdk::Transform>()
        .single(&sim.world)?
        .translation
        .x;
    assert!(x > 0.5, "the impulse moved the ball: {x}");

    let own = GameBody {
        position: [0.0, 10.0, 0.0],
        ..GameBody::default()
    };
    add_body(&mut sim.world, 7, &own)?;
    sim.run(1);
    assert!(body_state(&sim.world, 7).is_some());
    let down = [0.0, -1.0, 0.0];
    let hit = raycast_first(&sim.world, [0.0, 20.0, 0.0], down, 30.0, QueryOptions::default())
        .ok_or("the ray missed")?;
    assert_eq!(hit.target, engine_sdk::Target::Body(7));
    // The seam's ray (what scripts cast) sees scene entities.
    let from = CellPoint::zero([x, 5.0, 0.0]);
    let hit = raycast(&sim.world, from, down, 30.0, RayFilter::default()).ok_or("the ray missed")?;
    assert_eq!(hit.entity, 2);
    Ok(())
}
