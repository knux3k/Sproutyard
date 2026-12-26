//! A save folder for headless runs (`scene_run` and `test_run` with `saves`, decision 0370):
//! the same host as the window's, writing synchronously so the slot actions arrive on the
//! same tick on every run. Builds without the `save` feature refuse `saves`.

use crate::Agent;
use engine_core::{Errors, Sim};
use engine_input::InputEvent;

#[cfg(feature = "save")]
pub(crate) struct Saves(engine_save::SaveHost);

/// No value exists without the `save` feature: `open` refuses.
#[cfg(not(feature = "save"))]
pub(crate) enum Saves {}

impl Saves {
    /// Opens `dir` (relative to the project root) for `sim` and queues the first slot
    /// actions. `live`: the run is not fed an input file, so `delete_request` may delete.
    #[cfg(feature = "save")]
    pub(crate) fn open(agent: &Agent, dir: &str, sim: &mut Sim, live: bool) -> Result<Self, Errors> {
        let registry = std::sync::Arc::new(engine_core::module::registry_with(sim.modules()));
        let folder = agent.resolve(dir)?;
        // The store writes its slots itself.
        crate::may_write(&folder, dir)?;
        let mut host = engine_save::SaveHost::open(folder, sim, registry, true)?;
        // A run fed a recording never deletes (decision 0916); the folder is the project's
        // own either way, checked by `may_write`.
        if live {
            host.allow_deletes();
        }
        let events = host.attach(sim);
        engine_input::feed(&mut sim.world, &events)?;
        Ok(Self(host))
    }

    #[cfg(not(feature = "save"))]
    pub(crate) fn open(_agent: &Agent, _dir: &str, _sim: &mut Sim, _live: bool) -> Result<Self, Errors> {
        Err(
            engine_core::Diagnostic::error(crate::codes::BAD_INPUT, "this build has no save games")
                .fix("build with the `save` feature")
                .into(),
        )
    }

    /// After each tick: saves, a load request and the slot list; queues their input.
    pub(crate) fn after_step(&mut self, sim: &mut Sim) -> Result<(), Errors> {
        let events: Vec<InputEvent> = self.events(sim);
        if events.is_empty() {
            return Ok(());
        }
        engine_input::feed(&mut sim.world, &events)
    }

    #[cfg(feature = "save")]
    fn events(&mut self, sim: &mut Sim) -> Vec<InputEvent> {
        self.0.after_step(sim)
    }

    #[cfg(not(feature = "save"))]
    fn events(&mut self, _sim: &mut Sim) -> Vec<InputEvent> {
        match *self {}
    }

    /// What was written and loaded, and any problems.
    #[cfg(feature = "save")]
    pub(crate) fn finish(self) -> serde_json::Value {
        self.0.finish()
    }

    #[cfg(not(feature = "save"))]
    pub(crate) fn finish(self) -> serde_json::Value {
        match self {}
    }
}
