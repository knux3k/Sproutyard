//! A game lets the eyes choose a thing through `engine_sdk` names alone (decision 0990): the
//! code of the VR skill's page `gaze.md`, with scripted eyes and no headset.
#![cfg(all(feature = "xr", feature = "physics"))]

use engine_sdk::{CellPoint, Engine, GazeFn, GazeScript, GazeStatus, GazeWatch, RayFilter, raycast};

fn looks() -> GazeFn {
    let mut rested = (0, 0); // (entity id, frames): the function keeps its own memory
    Box::new(move |world, gaze, out| {
        if gaze.status != GazeStatus::Tracked {
            rested = (0, 0);
            out.show(0, [0.0; 4]); // clear what was shown
            return;
        }
        let from = CellPoint::zero(gaze.world_origin);
        let hit = raycast(world, from, gaze.world_direction, 20.0, RayFilter::default());
        let id = hit.and_then(|h| u32::try_from(h.entity).ok()).unwrap_or(0);
        rested = if id == rested.0 {
            (id, rested.1 + 1)
        } else {
            (id, 0)
        };
        out.show(0, [id as f32, rested.1 as f32, 0.0, 0.0]); // game_frame.values[0] in WGSL
        if id != 0 && rested.1 == 45 {
            out.choose("look_target", id); // an ordinary action, pressed for one tick
        }
    })
}

const SCENE: &str = r#"{"format": "marionette.scene", "version": 1,
  "resources": {"FixedStep": {"dt": 0.016666668},
    "PhysicsSettings": {"mode": "Dim3", "gravity": {"x": 0.0, "y": 0.0, "z": 0.0}}},
  "entities": [{"id": 12, "components": {
    "Transform": {"translation": {"x": 0.0, "y": 1.6, "z": -3.0},
      "rotation": {"x": 0.0, "y": 0.0, "z": 0.0, "w": 1.0}, "scale": {"x": 1.0, "y": 1.0, "z": 1.0}},
    "RigidBody": {"kind": "Fixed", "linear_damping": 0.0, "angular_damping": 0.0,
      "gravity_scale": 1.0, "lock_rotations": false},
    "Collider": {"shape": {"Cuboid": {"half_extents": {"x": 0.5, "y": 0.5, "z": 0.5}}},
      "friction": 0.5, "restitution": 0.0, "density": 1.0, "sensor": false}}}]}"#;

#[test]
fn eyes_resting_on_a_thing_choose_it_once() -> Result<(), Box<dyn std::error::Error>> {
    let engine = Engine::builder().eye_gaze(looks).build()?; // feature `xr`
    let mut sim = engine.load_text(SCENE, None, 1, std::path::Path::new("."))?;
    let script = GazeScript::parse(
        r#"{"format": "sproutyard.gaze", "version": 1, "gaze": [
            {"tick": 10, "status": "tracked", "origin": [0, 1.6, 0], "direction": [0, 0, -1]}]}"#,
        "eyes.gaze.json",
    )?;
    let mut watch = GazeWatch::new(looks);
    let mut chosen = Vec::new();
    for tick in 0..120 {
        let (events, refused) = watch.frame(&mut sim.world, &script.at(tick), tick);
        assert!(refused.is_none());
        chosen.extend(events.iter().map(|e| (e.tick, e.value)));
        sim.step();
    }
    assert_eq!(chosen, [(55, 12.0), (56, 0.0)]);
    Ok(())
}
