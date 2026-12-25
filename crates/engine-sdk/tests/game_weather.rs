//! A game's own code writes and reads weather through `engine_sdk` names alone (decision
//! 0854), on a flat scene and on a round world.
#![cfg(feature = "weather")]

use engine_sdk::{Engine, SceneId, Sim, WeatherAccess, WeatherArea, WorldWeatherAccess, weather_values};

fn load(scene: &str) -> Result<Sim, engine_sdk::Errors> {
    Engine::standard().load_text(scene, None, 1, std::path::Path::new("."))
}

#[test]
fn flat_weather_is_painted_and_read() -> Result<(), Box<dyn std::error::Error>> {
    let mut sim = load(
        r#"{"format": "marionette.scene", "version": 1, "resources": {
          "FixedStep": {"dt": 0.016666668},
          "Weather": {"cell_m": 1000, "size": {"x": 8, "z": 8}, "origin": {"x": 0, "z": 0},
            "recipe": "", "seed": 1, "period": 8}}, "entities": []}"#,
    )?;
    let values = weather_values([None, None, None, None, Some(30.0), None])?;
    let point = WeatherArea::Circle {
        x: 2500.0,
        z: 2500.0,
        radius: 0.0,
    };
    let painted = WeatherAccess::paint_area(&mut sim.world, point, &values).ok_or("no module")??;
    assert_eq!(painted, 1);
    let at = WeatherAccess::sample_at(&sim.world, 2500.0, 2500.0).ok_or("off the grid")?;
    assert_eq!(at.temperature, 3000);
    Ok(())
}

#[test]
fn a_round_world_is_painted_under_a_point_and_keeps_it_through_a_save()
-> Result<(), Box<dyn std::error::Error>> {
    let mut sim = load(
        r#"{"format": "marionette.scene", "version": 1,
          "resources": {"FixedStep": {"dt": 0.016666668}},
          "entities": [{"id": 1, "components": {
            "RoundWorld": {"radius_m": 1000.0, "face_cells": 16},
            "WorldWeather": {"cells": 8, "recipe": "", "seed": 3, "period": 4},
            "Transform": {"translation": {"x": 0.0, "y": 0.0, "z": 0.0},
              "rotation": {"x": 0.0, "y": 0.0, "z": 0.0, "w": 1.0},
              "scale": {"x": 1.0, "y": 1.0, "z": 1.0}}}}]}"#,
    )?;
    let planet = {
        let mut q = sim.world.query::<(bevy_ecs::entity::Entity, &SceneId)>();
        q.single(&sim.world)?.0
    };
    // Under the planet, on the face that looks down.
    let point = [100.0, -1000.0, 50.0];
    let values = weather_values([None, None, None, None, Some(45.0), None])?;
    // Before the first pass: it waits in the state, so a save taken now keeps it.
    WorldWeatherAccess::paint_at_point(&mut sim.world, planet, point, 0.0, &values).ok_or("no module")??;
    let saved = sim.save_state();
    let warmth =
        |s: &Sim| WorldWeatherAccess::sample_at_point(&s.world, planet, point).map(|w| w.temperature);
    sim.run(4);
    assert_eq!(warmth(&sim), Some(4500));
    let after = sim.state_hash();
    sim.restore(&saved)?;
    let planet_again = {
        let mut q = sim.world.query::<(bevy_ecs::entity::Entity, &SceneId)>();
        q.single(&sim.world)?.0
    };
    assert_eq!(planet_again, planet);
    sim.run(4);
    assert_eq!(warmth(&sim), Some(4500));
    assert_eq!(sim.state_hash(), after);
    Ok(())
}
