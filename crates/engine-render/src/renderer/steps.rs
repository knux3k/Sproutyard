//! A loading frame's prepare under a time budget (decision 0919).
//!
//! A new world's first [`Renderer::prepare`] uploads every mesh and texture it draws and
//! builds every pipeline it can need: on a software GPU most of a second, nearly all of it in
//! pipeline compiles. While a loading card shows, [`Renderer::prepare_step`] runs the same
//! prepare with a clock: each upload or pipeline build (a unit) asks [`Renderer::step_spent`]
//! first, and once the budget is used the units after it wait for the next frame. The caches
//! are the cursor: what was uploaded or built is skipped by the next frame's prepare, so the
//! next step starts where this one stopped. One unit always goes per frame, so a unit longer
//! than the budget still gets done.
//!
//! The units: a game mesh upload, a sprite, UI or surface texture load, one module or pipeline
//! of a game shader (`game_shader.rs`, `ShaderSteps`), one form of a stored game shader, one
//! warm-up pipeline variant (`warm.rs`). Model files already stream in under their own upload
//! budget (decision 0412). A frame is complete when its prepare left no unit and no model is
//! still decoding: then everything it draws is on the GPU and every pipeline it can need is
//! built, and a host may show it.
//!
//! Pipelines built in a step are warm-up, not late: they are built under a loading card, not
//! in a frame a player sees.
//!
//! Ownership: the clock lives in the `Renderer` only for the duration of one `prepare_step`.

use super::Renderer;
use engine_host::time::Instant;

/// One step's clock: when it ends, whether a unit went yet, and the units it left.
pub(super) struct StepClock {
    until: Instant,
    did: bool,
    left: u32,
}

impl Renderer {
    /// Prepares `frame` as [`Renderer::prepare`] does, but starts no new upload or pipeline
    /// build once the step budget ([`Renderer::set_step_budget`]) is spent (decision 0919).
    /// Returns the diagnostics and the units left for later steps; the frame is complete when
    /// that is 0 and [`Renderer::models_loading`] is 0. Do not record a frame that is not
    /// complete where a player sees it: some of what it draws is missing.
    pub fn prepare_step(&mut self, frame: &crate::extract::FrameData) -> (Vec<engine_core::Diagnostic>, u32) {
        let before = self.begin_warm_work();
        self.step = Some(StepClock {
            until: Instant::now() + self.step_budget,
            did: false,
            left: 0,
        });
        let errors = self.prepare(frame);
        // A pipeline still out on the loading worker is not done either.
        if self.ahead_busy() {
            self.step_wait();
        }
        let left = self.step.take().map_or(0, |s| s.left);
        self.end_warm_work(before);
        (errors, left)
    }

    /// Time a loading frame's [`Renderer::prepare_step`] starts new work for (decision 0919;
    /// default [`super::STEP_BUDGET`]). One unit always goes per step.
    pub fn set_step_budget(&mut self, budget: std::time::Duration) {
        self.step_budget = budget;
    }

    /// The step budget [`Renderer::set_step_budget`] set.
    pub fn step_budget(&self) -> std::time::Duration {
        self.step_budget
    }

    /// Called before a unit of work: true when it waits for a later step (the budget is spent
    /// and a unit already went), counting it as left. Outside a step always false.
    pub(super) fn step_spent(&mut self) -> bool {
        let Some(s) = self.step.as_mut() else {
            return false;
        };
        if s.did && Instant::now() >= s.until {
            s.left += 1;
            return true;
        }
        s.did = true;
        false
    }

    /// Counts a unit that waits for a later step without asking the clock: one the loading
    /// worker has, or one queued behind it.
    pub(super) fn step_wait(&mut self) {
        if let Some(s) = self.step.as_mut() {
            s.left += 1;
        }
    }

    /// Units this step has left so far (0 outside a step).
    pub(super) fn step_left(&self) -> u32 {
        self.step.as_ref().map_or(0, |s| s.left)
    }
}
