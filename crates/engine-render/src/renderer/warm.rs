//! Pipeline warm-up and the late-pipeline count (decision 0412).
//!
//! Lit, skinned and particle pipelines come in variants (sidedness, blending, target), each
//! made the first time it is needed. Made while a frame is being recorded, a variant stops
//! that frame for a driver compile: the hitch players see the first time a see-through
//! material, a double-sided leaf or a smoke plume appears. So `prepare` asks for every
//! variant the loaded models and the frame's emitters can need, before anything is drawn:
//! - for every part of every loaded model, its own variant and the blended variant of the
//!   same sidedness (a `Material` override with a see-through color blends any part);
//! - for every cut-out part, its coverage variant while the frame has
//!   `AntiAliasing.cutouts` on a multisampled renderer (REN-2);
//! - for every particle emitter in the frame, its blend mode;
//! - into the final target, the floating-point target while the frame has bloom or probes,
//!   and the stereo target once a frame was drawn with both eyes in one pass;
//! - with `RenderReady.skinned`, the deforming forms of the plain material (decision 0724);
//! - every game shader stored in `GameShaders`, drawn or not, with its stereo and coverage
//!   forms where those targets are in use (decision 0722): game shaders were built the first
//!   time something drew with them, which in play was a frame stopped for a few compiles.
//!
//! Pipelines made during the first frame (its `prepare` and its recording) or inside
//! [`Renderer::warm_up`] are warm-up. Any other pipeline is late; the count of those is in
//! [`Renderer::late_pipelines`], `observe_stats`, the stability report and the window's frame
//! numbers. A late pipeline means a variant this file does not foresee yet.
//!
//! State is a few bit masks: bit `v` of a mask is variant `v`, bit `t` of `targets` target `t`.
//!
//! Warm-up builds on several threads (decision 0904): what it wants is listed first, in a
//! fixed order, then built on up to `Warm::workers` scoped threads (every core but one, at
//! most six, by default), each taking the next item of the list. Every result lands in the slot its item
//! names (a variant's `OnceLock`, a game shader's name), so where a pipeline ends up never
//! depends on thread timing. The thread that asked waits for them. Pipelines made while they
//! are late (after the first frame, outside [`Renderer::warm_up`]) are built one after
//! another, so their names keep the order they were asked in.

use super::Renderer;
use super::variants::{self, BLENDED, DOUBLE_SIDED, VARIANTS};
use crate::extract::FrameData;
use engine_core::spatial::ParticleBlend;
use std::sync::atomic::{AtomicU32, AtomicUsize, Ordering};

#[derive(Default)]
pub(super) struct Warm {
    /// Variants wanted and already made, per kind: static parts, deformed (skinned or morphed)
    /// parts.
    wanted: [u8; 2],
    made: [u8; 2],
    /// Coverage variants of the cut-out parts (REN-2), added to `wanted` while a frame asks.
    cutouts: [u8; 2],
    /// Particle blend modes wanted and made: bit 0 additive, bit 1 alpha.
    particles_wanted: u8,
    particles_made: u8,
    /// Targets in use and targets every wanted variant was made for.
    targets: u8,
    targets_made: u8,
    /// Model uploads handed out ([`super::models::serials_handed`]) when the models were
    /// last looked at.
    models_seen: Option<u64>,
    /// The first frame was recorded; pipelines made after it are late unless warming.
    first_frame_done: bool,
    /// Pipelines made by warm-up, so `late = made - warm`.
    warm: u32,
    /// The game shader store and the forms (stereo, coverage per target) last warmed.
    game_seen: Option<(GameShaderStore, bool, [bool; 2])>,
    /// The game shader store whose shaders were last built.
    pub(super) game_built: Option<GameShaderStore>,
    /// Threads warm-up builds on; 0 is every core but one, at least one, at most six.
    workers: usize,
    /// The batch being built, for [`Renderer::warming`].
    pub(super) progress: Progress,
}

/// How far an off-thread warm-up has come: items built (a pipeline, or a game shader with its
/// pipelines) of those asked for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WarmProgress {
    pub done: u32,
    pub total: u32,
}

/// Counts of the batch being built, shared with its workers.
#[derive(Default)]
pub(super) struct Progress {
    done: AtomicU32,
    total: AtomicU32,
}

/// Most threads warm-up builds on by default (decision 0904): each costs about 10 MB of peak
/// memory while it compiles, and past six the first frame is held up by its slowest compiles
/// more than by the number of threads.
const MAX_WORKERS: usize = 6;

impl Warm {
    /// Threads to build on: [`Renderer::set_warm_workers`], or every core but one (left to
    /// the rest of the program), at least one and at most [`MAX_WORKERS`].
    fn workers(&self) -> usize {
        if self.workers > 0 {
            return self.workers;
        }
        default_workers(std::thread::available_parallelism().map_or(1, usize::from))
    }
}

/// The default thread count on a machine with `cores` cores.
fn default_workers(cores: usize) -> usize {
    cores.saturating_sub(1).clamp(1, MAX_WORKERS)
}

/// Runs `job` on every item on up to `workers` threads; the results come back in the items'
/// order. Each thread takes the next item not taken yet, so a slow compile holds up one
/// thread only. The threads are scoped: all have ended when this returns, and a panic in one
/// goes on in the caller, as it would without threads. With one worker, or when no thread
/// starts, the caller builds them itself.
pub(super) fn build_all<T: Sync, R: Send>(
    items: &[T],
    workers: usize,
    progress: &Progress,
    job: impl Fn(&T) -> R + Sync,
) -> Vec<R> {
    progress.done.store(0, Ordering::Relaxed);
    let total = u32::try_from(items.len()).unwrap_or(u32::MAX);
    progress.total.store(total, Ordering::Relaxed);
    let next = AtomicUsize::new(0);
    // Each thread keeps (index, result) in the order it took its items.
    let take = || {
        let mut out = Vec::new();
        loop {
            let i = next.fetch_add(1, Ordering::Relaxed);
            let Some(item) = items.get(i) else { break };
            out.push((i, job(item)));
            progress.done.fetch_add(1, Ordering::Relaxed);
        }
        out
    };
    let threads = workers.min(items.len());
    if threads <= 1 {
        return take().into_iter().map(|(_, r)| r).collect();
    }
    let mut parts = Vec::with_capacity(threads);
    std::thread::scope(|s| {
        let handles: Vec<_> = (0..threads)
            .filter_map(|n| {
                std::thread::Builder::new()
                    .name(format!("sproutyard-warm-{n}"))
                    .spawn_scoped(s, take)
                    .ok()
            })
            .collect();
        if handles.is_empty() {
            parts.push(take());
        }
        for handle in handles {
            match handle.join() {
                Ok(part) => parts.push(part),
                Err(panic) => std::panic::resume_unwind(panic),
            }
        }
    });
    let mut slots: Vec<Option<R>> = std::iter::repeat_with(|| None).take(items.len()).collect();
    for (i, r) in parts.into_iter().flatten() {
        if let Some(slot) = slots.get_mut(i) {
            *slot = Some(r);
        }
    }
    slots.into_iter().flatten().collect()
}

/// One pipeline warm-up wants, in the cache that keeps it.
enum Want<'a> {
    /// A lit or skinned variant into a target.
    Variant(&'a variants::VariantPipelines, usize, usize),
    /// A particle blend mode into a target.
    Particle(&'a crate::particles::Particles, usize, usize),
    /// A game shader's one-pass stereo form (`true`: its skinned one).
    Stereo(&'a super::game_shader::GameShaderGpu, bool),
    /// A game shader's coverage form (`true`: into the floating-point target).
    Coverage(&'a super::game_shader::GameShaderGpu, bool),
}

impl Want<'_> {
    /// Makes the pipeline into its slot (nothing when it is there already).
    fn make(&self) {
        match *self {
            Want::Variant(pipelines, v, t) => {
                pipelines.get(v, t);
            }
            Want::Particle(particles, b, t) => {
                particles.pipeline(b, t);
            }
            Want::Stereo(shader, false) => {
                let _ = shader.stereo();
            }
            Want::Stereo(shader, true) => {
                let _ = shader.skinned_stereo();
            }
            Want::Coverage(shader, hdr) => {
                let _ = shader.coverage(hdr);
            }
        }
    }
}

type GameShaderStore = std::sync::Arc<std::collections::BTreeMap<String, std::sync::Arc<str>>>;

impl Warm {
    /// Marks `target` as used by a frame (called while recording single-pass stereo).
    pub fn use_target(&mut self, target: usize) {
        self.targets |= 1 << target;
    }

    /// Forgets what was made, so the next warm pass asks for every wanted variant again: for
    /// a new set of pipelines (the ray tracing ones). Asking for a made one costs a check.
    pub fn remake(&mut self) {
        self.made = [0; 2];
        self.particles_made = 0;
        self.targets_made = 0;
    }
}

/// The variants a part of sidedness `double_sided` and own variant `own` can be drawn with.
fn part_variants(own: u8, double_sided: bool) -> u8 {
    let sides = if double_sided { DOUBLE_SIDED } else { 0 };
    (1 << own) | (1 << (sides | BLENDED))
}

impl Renderer {
    /// Makes every pipeline variant the loaded models and `frame`'s emitters can need that is
    /// not made yet. Cheap when nothing is new: a few mask tests, and one walk over the model
    /// cache when a model was uploaded.
    pub(super) fn warm_pipelines(&mut self, frame: &FrameData) {
        let game_forms = self.warm_game(frame);
        let w = &mut self.warm;
        // Any upload since the last look (a model swapped for another keeps the count).
        let uploads = super::models::serials_handed();
        if w.models_seen != Some(uploads) {
            w.models_seen = Some(uploads);
            for model in self.models.values().filter_map(|m| m.as_ref().ok()) {
                for part in &model.parts {
                    let Some((_, md)) = model
                        .materials
                        .get(part.material.min(model.materials.len().saturating_sub(1)))
                    else {
                        continue;
                    };
                    let look = variants::Look::of(md, None);
                    let kind = usize::from(part.deform.is_some());
                    w.wanted[kind] |= part_variants(look.variant, md.double_sided);
                    if look.masked {
                        w.cutouts[kind] |= 1 << look.variant_with(true);
                    }
                }
            }
        }
        if frame.render_ready.skinned {
            // Skinned game meshes draw with the plain material (decision 0724).
            w.wanted[1] |= part_variants(0, false);
        }
        if frame.anti_aliasing.cutouts && self.sample_count > 1 {
            w.wanted[0] |= w.cutouts[0];
            w.wanted[1] |= w.cutouts[1];
        }
        for p in &frame.particles {
            w.particles_wanted |= 1 << u8::from(p.emitter.blend == ParticleBlend::Alpha);
        }
        w.targets |= 1 << variants::FINAL;
        // Probes capture into the HDR target too.
        if super::post_chain::wants_hdr(frame) || !frame.probes.is_empty() {
            w.targets |= 1 << variants::HDR;
        }
        let new_targets = w.targets & !w.targets_made;
        // A new target needs every wanted variant again; a new variant needs every target.
        let todo = |wanted: u8, made: u8| if new_targets != 0 { wanted } else { wanted & !made };
        let lit = [todo(w.wanted[0], w.made[0]), todo(w.wanted[1], w.made[1])];
        let particles = todo(w.particles_wanted, w.particles_made);
        let targets = w.targets;
        w.made = w.wanted;
        w.particles_made = w.particles_wanted;
        w.targets_made = targets;
        // The list, in a fixed order: game shader forms by name, then per target the lit,
        // skinned and particle variants.
        let mut wants = Vec::new();
        if let Some((stereo, coverage)) = game_forms
            && let Some(game) = self.game.as_ref()
        {
            for shader in game
                .shaders
                .values()
                .filter_map(|(_, built, _)| built.as_ref().ok())
            {
                if stereo {
                    wants.push(Want::Stereo(shader, false));
                    if shader.skinned.is_some() {
                        wants.push(Want::Stereo(shader, true));
                    }
                }
                for hdr in [false, true].into_iter().filter(|&h| coverage[usize::from(h)]) {
                    wants.push(Want::Coverage(shader, hdr));
                }
            }
        }
        let rt = self.rt.as_ref();
        for t in (0..variants::TARGETS).filter(|t| targets & (1 << t) != 0) {
            for v in (0..VARIANTS).filter(|v| lit[0] & (1 << v) != 0) {
                wants.push(Want::Variant(&self.lit.pbr, v, t));
                if let Some(rt) = rt {
                    wants.push(Want::Variant(&rt.lit.pbr, v, t));
                }
            }
            for v in (0..VARIANTS).filter(|v| lit[1] & (1 << v) != 0) {
                wants.push(Want::Variant(&self.skinning.lit, v, t));
                if let Some(rt) = rt {
                    wants.push(Want::Variant(&rt.skinned, v, t));
                }
            }
            for b in (0..2).filter(|b| particles & (1 << b) != 0) {
                wants.push(Want::Particle(&self.particles, b, t));
            }
        }
        if !wants.is_empty() {
            build_all(&wants, self.warm_workers(), &self.warm.progress, Want::make);
        }
    }

    /// Threads to build on now: one while pipelines are late, so their names keep the order
    /// they were asked in.
    pub(super) fn warm_workers(&self) -> usize {
        if self.shared.pipes.is_late() {
            1
        } else {
            self.warm.workers()
        }
    }

    /// The forms (stereo, coverage per target) the stored game shaders need, when the store
    /// or those forms changed since the last look: a pointer check otherwise (the store is
    /// shared until a shader is set).
    fn warm_game(&mut self, frame: &FrameData) -> Option<(bool, [bool; 2])> {
        let stereo = self.warm.targets & (1 << variants::STEREO) != 0;
        let cutouts = frame.anti_aliasing.cutouts && self.sample_count > 1;
        let hdr = super::post_chain::wants_hdr(frame) || !frame.probes.is_empty();
        let coverage = [cutouts, cutouts && hdr];
        let same = self.warm.game_seen.as_ref().is_some_and(|(store, s, c)| {
            std::sync::Arc::ptr_eq(store, &frame.game_shaders) && *s == stereo && *c == coverage
        });
        if same || frame.game_shaders.is_empty() {
            return None;
        }
        self.warm.game_seen = Some((std::sync::Arc::clone(&frame.game_shaders), stereo, coverage));
        Some((stereo, coverage))
    }

    /// Ends the first frame's warm-up (called at the end of every recording).
    pub(super) fn end_first_frame(&mut self) {
        if !self.warm.first_frame_done {
            self.warm.first_frame_done = true;
            self.warm.warm = self.shared.pipes.made();
            self.shared.pipes.set_late(true);
            self.ui.end_first_frame();
        }
    }

    /// Loads everything `frame` draws and makes every pipeline it can need now, waiting for
    /// models still decoding in the background. Call it where a pause is expected (a loading
    /// screen, a scene that was just added) so the frames after it make no pipeline. The
    /// pipelines it makes are warm-up, not late. Returns a diagnostic per asset that failed.
    pub fn warm_up(&mut self, frame: &FrameData) -> Vec<engine_core::Diagnostic> {
        let before = self.shared.pipes.made();
        self.shared.pipes.set_late(false);
        let errors = self.prepare(frame);
        self.finish_loading();
        self.warm_pipelines(frame);
        self.shared.pipes.set_late(self.warm.first_frame_done);
        self.warm.warm += self.shared.pipes.made() - before;
        errors
    }

    /// Fonts loaded and glyph blocks baked after the first frame that no `UiFontsReady` asked
    /// for ahead (decision 0713): each one paused the frame that first drew that text.
    pub fn late_fonts(&self) -> u32 {
        if self.warm.first_frame_done {
            self.ui.late_fonts()
        } else {
            0
        }
    }

    /// Threads warm-up builds pipelines on (decision 0904), any count; 0 goes back to the
    /// default, every core but one, at most six. One builds them on the thread that asks, one
    /// after another.
    pub fn set_warm_workers(&mut self, workers: usize) {
        self.warm.workers = workers;
    }

    /// `Some` while pipelines warm-up asked for are still being built on its threads
    /// (decision 0904). Today a frame waits for them, so outside `prepare` this is `None`;
    /// a host that draws a loading view instead of waiting will read it.
    pub fn warming(&self) -> Option<WarmProgress> {
        let done = self.warm.progress.done.load(Ordering::Relaxed);
        let total = self.warm.progress.total.load(Ordering::Relaxed);
        (done < total).then_some(WarmProgress { done, total })
    }

    /// Pipelines made since this renderer was created.
    pub fn pipelines_made(&self) -> u32 {
        self.shared.pipes.made()
    }

    /// Pipelines made after warm-up: outside the first frame and [`Renderer::warm_up`]. Each
    /// one stopped a frame for a driver compile. Zero for a scene whose variants warm-up
    /// foresees.
    pub fn late_pipelines(&self) -> u32 {
        if self.warm.first_frame_done {
            self.shared.pipes.made() - self.warm.warm
        } else {
            0
        }
    }

    /// The first 32 of [`Renderer::late_pipelines`], named in the order made: label, sample
    /// count, colour and depth formats, and a stereo pipeline's view mask.
    pub fn late_pipeline_names(&self) -> Vec<String> {
        self.shared.pipes.late()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_workers_leave_a_core_and_stop_at_six() {
        let got: Vec<usize> = [1, 2, 4, 7, 8, 16, 64].map(default_workers).to_vec();
        assert_eq!(got, vec![1, 1, 3, 6, 6, 6, 6]);
    }

    #[test]
    fn built_results_keep_the_order_of_their_items_on_any_thread_count() {
        let items: Vec<u64> = (0..50).collect();
        for workers in [1, 3, 8] {
            let progress = Progress::default();
            let out = build_all(&items, workers, &progress, |&i| {
                // Uneven work, so threads finish out of order.
                std::thread::sleep(std::time::Duration::from_micros((i * 7919) % 300));
                i * 2
            });
            assert_eq!(out, items.iter().map(|i| i * 2).collect::<Vec<_>>());
            assert_eq!(progress.done.load(Ordering::Relaxed), 50);
        }
    }

    #[test]
    fn a_part_warms_its_own_variant_and_the_blended_one() {
        assert_eq!(part_variants(0, false), 0b0101);
        assert_eq!(part_variants(DOUBLE_SIDED as u8, true), 0b1010);
        assert_eq!(part_variants((DOUBLE_SIDED | BLENDED) as u8, true), 0b1000);
    }
}
