//! Models inside a running game for headless runs (`scene_run` with `ask`, decision 0665):
//! the same host a window uses. `fallback` answers every ask from the game's scripted
//! answers (tests, CI); `provider` asks the project's language provider (`providers.json`,
//! the free mock unless a person chose another), within the game's budget and the spend cap.
//! Builds without the `ask` feature refuse `ask`.

use engine_core::{Diagnostic, Errors, Sim};
use engine_input::InputEvent;
use std::path::Path;

/// How a run answers asks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Fallback,
    Provider,
}

pub fn mode(text: &str) -> Result<Mode, Errors> {
    match text {
        "fallback" => Ok(Mode::Fallback),
        "provider" => Ok(Mode::Provider),
        other => Err(
            Diagnostic::error(crate::codes::BAD_INPUT, format!("ask `{other}` is not a mode"))
                .fix("use `fallback` (scripted answers) or `provider` (the project's language provider)")
                .into(),
        ),
    }
}

#[cfg(feature = "ask")]
pub struct Asks {
    host: engine_ask::AskHost,
    mode: Mode,
    /// Owned here so the borrowed [`engine_ask::Line`] can be made per call.
    root: std::path::PathBuf,
    config: Option<engine_providers::ProvidersConfig>,
}

/// No value exists without the `ask` feature: `open` refuses.
#[cfg(not(feature = "ask"))]
pub enum Asks {}

impl Asks {
    #[cfg(feature = "ask")]
    /// A host for the project at `root` (its `providers.json`, keys and spend ledger).
    pub fn open(root: &Path, mode: Mode) -> Result<Self, Errors> {
        let config = match mode {
            Mode::Fallback => None,
            Mode::Provider => {
                let env_var = crate::env_lookup(root);
                let (cfg, _) = engine_providers::ProvidersConfig::load(root)?;
                Some(engine_providers::endpoints::apply_models(cfg, &env_var))
            }
        };
        Ok(Self {
            host: engine_ask::AskHost::new(),
            mode,
            root: root.to_path_buf(),
            config,
        })
    }

    #[cfg(not(feature = "ask"))]
    pub fn open(_root: &Path, _mode: Mode) -> Result<Self, Errors> {
        Err(
            Diagnostic::error(crate::codes::BAD_INPUT, "this build has no models while playing")
                .fix("build with the `ask` feature")
                .into(),
        )
    }

    /// After each tick: answers the asks of the tick just run, queued for later ticks.
    pub fn after_step(&mut self, sim: &mut Sim) -> Result<(), Errors> {
        let events = self.answers(sim)?;
        if events.is_empty() {
            return Ok(());
        }
        engine_input::feed(&mut sim.world, &events)
    }

    /// The answers to the asks of the tick just run, for the caller to queue (a window adds
    /// them to its other answers).
    #[cfg(feature = "ask")]
    pub fn answers(&mut self, sim: &Sim) -> Result<Vec<InputEvent>, Errors> {
        let tick = sim.tick();
        Ok(match (&self.mode, &self.config) {
            (Mode::Provider, Some(config)) if self.host.has_new(&sim.world) => {
                let var = crate::env_lookup(&self.root);
                let transport = crate::providers::transport();
                let ledger = engine_providers::spend::ledger_file(&self.root);
                let provider_caps = engine_providers::spend::resolve_provider_caps(&var)?;
                let wait = |_: u32| std::thread::sleep(std::time::Duration::from_secs(3));
                let env = engine_providers::Env {
                    var: &var,
                    transport: transport.as_ref(),
                    ledger: &ledger,
                    cap: engine_providers::spend::resolve_cap(&var)?,
                    provider_caps: &provider_caps,
                    max_polls: 20,
                    wait: &wait,
                };
                let line = engine_ask::Line { config, env: &env };
                self.host.after_step(&sim.world, tick, Some(&line))
            }
            _ => self.host.after_step(&sim.world, tick, None),
        })
    }

    #[cfg(not(feature = "ask"))]
    pub fn answers(&mut self, _sim: &Sim) -> Result<Vec<InputEvent>, Errors> {
        match *self {}
    }

    /// The host's counts for the run's output.
    #[cfg(feature = "ask")]
    pub fn finish(self) -> serde_json::Value {
        serde_json::to_value(&self.host.report).unwrap_or_default()
    }

    #[cfg(not(feature = "ask"))]
    pub fn finish(self) -> serde_json::Value {
        match self {}
    }
}

/// The scene opted in (`AskConfig`, read when its world was built). A window answers asks
/// only then, unless told a mode.
pub fn opted_in(sim: &Sim) -> bool {
    #[cfg(feature = "ask")]
    {
        sim.world.contains_resource::<engine_ask::Rules>()
    }
    #[cfg(not(feature = "ask"))]
    {
        let _ = sim;
        false
    }
}
