//! A loading frame's prepare under a time budget (decision 0919).
//!
//! A new world's first [`Renderer::prepare`] uploads every mesh and texture it draws and
//! builds every pipeline it can need: on a software GPU most of a second, nearly all of it in
//! pipeline compiles. While a loading card shows, [`Renderer::prepare_step`] runs the same
//! prepare with a clock: each upload or pipeline build (a unit) asks [`Renderer::step_spent`]
//! first, and once the budget is used the units after it wait for the next frame. The caches
//! are the cursor: what was uploaded or built is skipped by the next frame's prepare, so the
//! next step starts where this one stopped. One unit always goes per step that starts any, so
//! a unit longer than the budget still gets done.
//!
//! The units: a game mesh upload, a sprite, UI or surface texture load, one module or pipeline
//! of a game shader (`game_shader.rs`, `ShaderSteps`), one form of a stored game shader, one
//! warm-up pipeline variant (`warm.rs`). Model files already stream in under their own upload
//! budget (decision 0412). A frame is complete when its prepare left no unit and no model is
//! still decoding: then everything it draws is on the GPU and every pipeline it can need is
//! built, and a host may show it.
//!
//! The clock sees the CPU only, and an upload is mostly GPU work (a model's textures and their
//! mip levels). Without more, steps would queue uploads faster than a slow GPU makes them and
//! the first drawn frame would wait for them all. So a step that did work ends with a fence
//! ([`GpuFence`]), a step that finds the last fence still open starts no unit and takes no
//! model, and the frame is complete only once the GPU has passed the last one.
//!
//! Pipelines built in a step are warm-up, not late: they are built under a loading card, not
//! in a frame a player sees.
//!
//! Ownership: the clock lives in the `Renderer` only for the duration of one `prepare_step`.
//! The fence lives there from the step that set it to the step that finds it passed; its flag
//! is shared with the callback wgpu holds, so either may go first.

use super::Renderer;
use engine_host::time::Instant;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

/// A fence older than this no longer holds the steps back: a driver that never answers must
/// not keep a loading card up for good. Far above any one step's uploads (0.9 s for the
/// largest model on Windows' software adapter in a debug build).
const FENCE_LONGEST: Duration = Duration::from_secs(5);

/// Set by wgpu once the GPU has finished everything submitted before it.
pub(super) struct GpuFence {
    passed: Arc<AtomicBool>,
    set: Instant,
}

/// One step's clock: when it ends, whether a unit went yet, and the units it left.
pub(super) struct StepClock {
    until: Instant,
    did: bool,
    left: u32,
    /// The GPU still works on an earlier step: nothing new starts.
    behind: bool,
}

impl Renderer {
    /// Prepares `frame` as [`Renderer::prepare`] does, but starts no new upload or pipeline
    /// build once the step budget ([`Renderer::set_step_budget`]) is spent (decision 0919).
    /// Returns the diagnostics and the units left for later steps; the frame is complete when
    /// that is 0 and [`Renderer::models_loading`] is 0. Do not record a frame that is not
    /// complete where a player sees it: some of what it draws is missing.
    pub fn prepare_step(&mut self, frame: &crate::extract::FrameData) -> (Vec<engine_core::Diagnostic>, u32) {
        let before = self.begin_warm_work();
        let behind = self.gpu_behind();
        self.step = Some(StepClock {
            until: Instant::now() + self.step_budget,
            did: false,
            left: 0,
            behind,
        });
        let errors = self.prepare(frame);
        // A pipeline still out on the loading worker is not done either.
        if self.ahead_busy() {
            self.step_wait();
        }
        let (did, mut left) = self.step.take().map_or((false, 0), |s| (s.did, s.left));
        if did && !behind {
            // Queued writes go with this empty submit, so the fence is behind them too.
            self.shared.queue.submit([]);
            self.step_fence = Some(self.fence());
        }
        // The last units' uploads are waited for once, not until a step does nothing: a frame
        // that asks for a unit in every step (an image that never loads) must still complete.
        if behind {
            left = left.max(1);
        } else if left == 0 && !self.step_settling && self.step_fence.is_some() {
            self.step_settling = true;
            left = 1;
        } else {
            self.step_settling = false;
        }
        self.end_warm_work(before);
        (errors, left)
    }

    fn fence(&self) -> GpuFence {
        let passed = Arc::new(AtomicBool::new(false));
        let flag = Arc::clone(&passed); // shared with the callback, which may outlive the fence
        self.shared
            .queue
            .on_submitted_work_done(move || flag.store(true, Ordering::Release));
        GpuFence {
            passed,
            set: Instant::now(),
        }
    }

    /// Whether the GPU still works on what the last steps queued. Never waits.
    fn gpu_behind(&mut self) -> bool {
        let Some(fence) = self.step_fence.as_ref() else {
            return false;
        };
        // Runs the callbacks that are due. An error is a lost device, which its own callback
        // reports; the fence's age then ends the wait.
        let _ = self.shared.device.poll(wgpu::PollType::Poll);
        if fence.passed.load(Ordering::Acquire) || fence.set.elapsed() > FENCE_LONGEST {
            self.step_fence = None;
        }
        self.step_fence.is_some()
    }

    /// Whether a step is under way that may not take uploads (the GPU is behind).
    pub(super) fn step_holds_uploads(&self) -> bool {
        self.step.as_ref().is_some_and(|s| s.behind)
    }

    /// A model was uploaded: outside the unit budget, but the step's fence covers it.
    pub(super) fn step_uploaded(&mut self) {
        if let Some(s) = self.step.as_mut() {
            s.did = true;
        }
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
    /// and a unit already went, or the GPU is behind), counting it as left. Outside a step always false.
    pub(super) fn step_spent(&mut self) -> bool {
        let Some(s) = self.step.as_mut() else {
            return false;
        };
        if s.behind || (s.did && Instant::now() >= s.until) {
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Gpu, Offscreen, extract};
    use engine_core::{Sim, default_registry};

    fn world(cube: &str) -> crate::FrameData {
        let text = format!(
            r#"{{"format": "marionette.scene", "version": 1, "resources": {{}}, "entities": [
                {{"id": 1, "name": "camera", "components": {{
                    "Camera": {{"clear_color": {{"r": 0, "g": 0, "b": 0, "a": 1}},
                        "projection": {{"Perspective": {{"far": 100.0, "fov_y_degrees": 60.0, "near": 0.1}}}}}}}}}}{cube}]}}"#
        );
        extract(&Sim::from_text(&text, None, default_registry(), 1).unwrap().world)
    }

    /// The GPU is held behind by a fence that is set by hand, so no timing decides the test.
    #[test]
    fn a_step_starts_nothing_while_the_gpu_is_behind() {
        let gpu = match Gpu::headless() {
            Ok(g) => g,
            Err(e) if std::env::var("SPROUTYARD_REQUIRE_GPU").as_deref() != Ok("1") => {
                eprintln!("skipping GPU test: {e}");
                return;
            }
            Err(e) => panic!("GPU required but unavailable: {e}"),
        };
        let glass = r#", {"id": 2, "name": "glass", "components": {"Model": {"asset": "primitive:cube"},
            "Material": {"base_color": {"r": 1, "g": 1, "b": 1, "a": 0.5}, "metallic": 0, "roughness": 0.5},
            "Transform": {"translation": {"x": 0, "y": 0, "z": -3}, "rotation": {"x": 0, "y": 0, "z": 0, "w": 1},
                "scale": {"x": 1, "y": 1, "z": 1}}}}"#;
        let mut off = Offscreen::new(&gpu, 32, 32, 1, std::env::temp_dir());
        off.render(&gpu, &world(""), None).unwrap();
        let next = world(glass);
        let passed = Arc::new(AtomicBool::new(false));
        off.renderer.step_fence = Some(GpuFence {
            passed: Arc::clone(&passed), // the test's end of the flag
            set: Instant::now(),
        });
        let made = off.renderer.pipelines_made();
        // The loading worker compiles on the CPU and may go on; no unit starts here.
        for _ in 0..3 {
            let (_, left) = off.renderer.prepare_step(&next);
            assert!(left > 0, "the world is not complete while the GPU is behind");
            assert!(off.renderer.step_fence.is_some(), "the same fence still holds");
        }
        passed.store(true, Ordering::Release);
        let mut n = 0;
        while off.renderer.prepare_step(&next).1 > 0 {
            n += 1;
            assert!(n < 100_000, "the steps never ended");
            std::thread::sleep(Duration::from_millis(1));
        }
        assert!(off.renderer.pipelines_made() > made, "the glass came in");
    }
}
