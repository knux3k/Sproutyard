//! Digs in shared play over tiled ground that follows world cells (decision 0890): every
//! machine loads the tiles round every simulated anchor, so two peers fed the same strokes
//! agree on which go through and which are refused. An anchor on a camera, which follows one
//! machine's own view, would split them; shared play refuses it, and one machine alone keeps
//! running with it.

use bevy_ecs::entity::Entity;
use engine_core::Sim;
use engine_core::ground::{GroundEdit, GroundEditMode};
use engine_core::scene::SceneId;
use engine_terrain::tiles;
use serde_json::{Value, json};
use std::sync::Arc;

fn modules() -> engine_core::Modules {
    Arc::new(vec![
        Box::new(engine_input::InputModule) as Box<dyn engine_core::Module>,
        Box::new(engine_physics::PhysicsModule),
        Box::new(engine_terrain::TerrainModule),
        Box::new(engine_cells::CellsModule),
    ])
}

fn at() -> Value {
    json!({"translation": {"x": 0.0, "y": 0.0, "z": 0.0}, "rotation": {"x": 0.0, "y": 0.0, "z": 0.0, "w": 1.0}, "scale": {"x": 1.0, "y": 1.0, "z": 1.0}})
}

/// Eight players spread over a 1,024 m square of 16 by 16 tiles of 64 m.
const PLAYERS: [[f32; 2]; 8] = [
    [96.0, 96.0],
    [928.0, 96.0],
    [96.0, 928.0],
    [928.0, 928.0],
    [512.0, 96.0],
    [96.0, 512.0],
    [928.0, 512.0],
    [512.0, 928.0],
];
/// Where nobody stands.
const MIDDLE: [f32; 2] = [512.0, 512.0];

/// The ground (entity 1), an anchor per player (ids from 100) and, when `camera` is set, a
/// camera at the middle that also carries an anchor (id 200).
fn scene(camera: bool) -> String {
    let mut entities = vec![json!({"id": 1, "name": "ground", "components": {
        "TerrainTiles": {
            "folder": "", "tiles_x": 16, "tiles_z": 16, "tile_cells": 64, "cell_mm": 1000, "step_mm": 5,
            "noise": {"kind": 1, "seed": 7, "wavelength_m": 40.0, "amplitude_m": 6.0, "octaves": 4},
            "layers": [{"texture": "", "color": {"r": 0.3, "g": 0.5, "b": 0.2, "a": 1.0}, "roughness": 0.9, "tiling_m": 4.0, "numbers": []}],
            "follow_cells": true, "loaded": [], "edited": []
        },
        "Transform": at()
    }})];
    for (i, p) in PLAYERS.iter().enumerate() {
        entities.push(
            json!({"id": 100 + i as u64, "name": format!("player{i}"), "components": {
                "Position": {"x": p[0], "y": 0.0, "z": p[1]},
                "StreamAnchor": {"radius": 40.0, "keep": 10.0}
            }}),
        );
    }
    if camera {
        entities.push(json!({"id": 200, "name": "view", "components": {
            "Position": {"x": MIDDLE[0], "y": 30.0, "z": MIDDLE[1]},
            "Camera": {"clear_color": {"r": 0.5, "g": 0.6, "b": 0.8, "a": 1.0},
                "projection": {"Perspective": {"fov_y_degrees": 60.0, "near": 0.1, "far": 500.0}}},
            "StreamAnchor": {"radius": 40.0, "keep": 10.0}
        }}));
    }
    json!({"format": "marionette.scene", "version": 1,
        "resources": {"FixedStep": {"dt": 1.0 / 60.0},
            "PhysicsSettings": {"mode": "Dim3", "gravity": {"x": 0.0, "y": -9.81, "z": 0.0}},
            "WorldCells": {"folder": "cells", "cell_m": 64.0, "bands": [100.0], "lead": 2, "per_tick": 50}},
        "entities": entities})
    .to_string()
}

fn sim(text: &str) -> Sim {
    Sim::with_modules(text, None, 1, modules(), std::env::temp_dir()).unwrap()
}

fn dig(s: &mut Sim, p: [f32; 2]) -> bool {
    let mut q = s.world.query::<(Entity, &SceneId)>();
    let g = q.iter(&s.world).find(|(_, i)| i.0 == 1).unwrap().0;
    let e = GroundEdit {
        mode: GroundEditMode::Lower,
        x: f64::from(p[0]),
        z: f64::from(p[1]),
        radius: 3.0,
        amount: 300,
        layer: 0,
        height: 0,
    };
    match tiles::edit(&mut s.world, g, &e) {
        Ok(_) => true,
        Err(e) => {
            assert!(e.starts_with(engine_terrain::codes::TILE_UNLOADED), "{e}");
            false
        }
    }
}

/// One peer's run: a second of ticks, then a dig at every player and one at the middle, a
/// tick after each; which digs went through and the state hash after every step.
fn play(s: &mut Sim) -> (Vec<bool>, Vec<String>) {
    s.run(60);
    let mut ok = Vec::new();
    let mut hashes = Vec::new();
    for p in PLAYERS.iter().chain(std::iter::once(&MIDDLE)) {
        ok.push(dig(s, *p));
        s.run(1);
        hashes.push(s.state_hash());
    }
    s.run(60);
    hashes.push(s.state_hash());
    (ok, hashes)
}

#[test]
fn two_peers_load_round_every_player_and_agree_on_every_dig() {
    let text = scene(false);
    let mut a = sim(&text);
    let mut b = sim(&text);
    a.begin_shared().unwrap();
    b.begin_shared().unwrap();
    let ra = play(&mut a);
    let rb = play(&mut b);
    assert_eq!(ra.0, [true, true, true, true, true, true, true, true, false]);
    assert_eq!(ra, rb, "same digs, same hashes on both peers");
}

#[test]
fn an_anchor_on_a_camera_is_refused_in_shared_play_and_kept_alone() {
    // What the check prevents: one peer anchors its view at the middle, the other has no
    // such camera, and the middle dig goes through on one machine only.
    let mut a = sim(&scene(true));
    let mut b = sim(&scene(false));
    let (ra, rb) = (play(&mut a), play(&mut b));
    assert!(ra.0[8], "the middle dig goes through where the camera anchors");
    assert!(!rb.0[8], "and is refused on the other peer");
    // Shared play refuses that world before its first shared tick, naming the camera.
    let mut shared = sim(&scene(true));
    let err = shared.begin_shared().unwrap_err();
    assert_eq!(err.0.len(), 1, "{err:?}");
    assert_eq!(err.0[0].code, engine_cells::codes::LOCAL_ANCHOR);
    assert_eq!(err.0[0].entity, Some(200));
    // One machine alone (no shared play) runs the same world as before.
    let mut alone = sim(&scene(true));
    assert_eq!(play(&mut alone), ra);
}
