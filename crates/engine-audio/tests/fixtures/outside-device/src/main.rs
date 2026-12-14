//! A game's own audio output, outside the workspace (PLT-5): a kira backend that counts the
//! frames asked of it, handed to the engine's player through `Player::with_backend`. A console
//! port would put its platform audio service where the counter is.

use engine_audio::{AudioModule, Player};
use engine_core::{Module, Sim};
use kira::backend::{Backend, Renderer};
use std::sync::Arc;

struct CountingOutput {
    renderer: Option<Renderer>,
    frames: u64,
}

impl Backend for CountingOutput {
    /// The sample rate the platform output runs at.
    type Settings = u32;
    type Error = String;

    fn setup(rate: u32, _internal_buffer_size: usize) -> Result<(Self, u32), String> {
        Ok((Self { renderer: None, frames: 0 }, rate))
    }

    fn start(&mut self, renderer: Renderer) -> Result<(), String> {
        self.renderer = Some(renderer);
        Ok(())
    }
}

const SCENE: &str = r#"{"format":"marionette.scene","version":1,"resources":{},"entities":[
  {"id":1,"name":"ears","components":{"AudioListener":{"volume":1}}},
  {"id":2,"name":"beep","components":{"AudioSource":{"sound":"builtin:beep","volume":1,"looping":false,"trigger":"OnStart"}}}]}"#;

fn main() -> Result<(), String> {
    let mut player = Player::<CountingOutput>::with_backend(std::env::temp_dir(), 48_000)?;
    let modules = Arc::new(vec![Box::new(AudioModule) as Box<dyn Module>]);
    let mut sim = Sim::with_modules(SCENE, None, 1, modules, Default::default()).map_err(|e| e.to_string())?;
    sim.run(3);
    let started = player.frame(&mut sim.world, 1.0 / 60.0);
    println!("outside-device ok voices={} problems={}", player.voices(), started.len());
    Ok(())
}
