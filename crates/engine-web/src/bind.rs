//! The functions a page calls (wasm-bindgen exports). Errors come back as JavaScript
//! exceptions carrying the engine's message.

use std::path::Path;

use wasm_bindgen::prelude::*;

/// Mounts the game's pack (the bytes of `game.pack`, fetched by the page).
#[wasm_bindgen]
pub fn mount_pack(bytes: Vec<u8>) -> Result<(), JsError> {
    crate::mount(bytes).map_err(|e| JsError::new(&e))
}

/// Runs a scenario file of the mounted game; returns `{state_hash, tick, entities}` as JSON.
#[wasm_bindgen]
pub fn run_test(test: &str) -> Result<String, JsError> {
    crate::run_test(Path::new(crate::GAME_ROOT), test)
        .map(|o| o.to_json())
        .map_err(|e| JsError::new(&e))
}

/// Runs a scene of the mounted game for `ticks` ticks with `seed`, no input.
#[wasm_bindgen]
pub fn run_scene(scene: &str, ticks: u64, seed: u64) -> Result<String, JsError> {
    let s = crate::Scenario {
        scene: scene.to_string(),
        input: None,
        ticks,
        seed,
    };
    crate::run(Path::new(crate::GAME_ROOT), &s)
        .map(|o| o.to_json())
        .map_err(|e| JsError::new(&e))
}
