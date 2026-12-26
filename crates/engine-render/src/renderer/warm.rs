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

use super::Renderer;
use super::ahead::{Job, Set};
use super::variants::{self, BLENDED, DOUBLE_SIDED, VARIANTS};
use crate::extract::FrameData;
use engine_core::spatial::ParticleBlend;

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

/// One warm-up pipeline: a lit or skinned variant into a target, or a particle blend mode
/// into a target.
#[derive(Debug, Clone, Copy)]
enum WarmItem {
    Variant(Set, usize, usize),
    Particle(usize, usize),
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
        self.warm_game(frame);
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
        if lit == [0, 0] && particles == 0 {
            w.targets_made = w.targets;
            return;
        }
        let targets = w.targets;
        // The list, in the order they were always made: per target the lit, skinned and
        // particle variants. Each is a unit of a loading frame's step (decision 0919); the
        // seam where several threads can build a step's share (decision 0904).
        let mut list = Vec::new();
        let traced = self.rt.is_some();
        for t in (0..variants::TARGETS).filter(|t| targets & (1 << t) != 0) {
            for v in (0..VARIANTS).filter(|v| lit[0] & (1 << v) != 0) {
                list.push(WarmItem::Variant(Set::Lit, v, t));
                if traced {
                    list.push(WarmItem::Variant(Set::TracedLit, v, t));
                }
            }
            for v in (0..VARIANTS).filter(|v| lit[1] & (1 << v) != 0) {
                list.push(WarmItem::Variant(Set::Skinned, v, t));
                if traced {
                    list.push(WarmItem::Variant(Set::TracedSkinned, v, t));
                }
            }
            for b in (0..2).filter(|b| particles & (1 << b) != 0) {
                list.push(WarmItem::Particle(b, t));
            }
        }
        for item in list {
            if self.warm_made(item) {
                continue;
            }
            // During a step the loading worker makes it, one at a time (decision 0919); else
            // it is made here, while the step's budget lasts. The rest wait for a later step:
            // the masks stay, so the next look lists them again (what was made is skipped).
            if self.ahead_usable() {
                if self.hand_off(self.warm_job(item)).is_err() && self.ahead_usable() {
                    self.step_wait();
                }
                if self.ahead_usable() {
                    return;
                }
            }
            if self.step_spent() {
                return;
            }
            self.warm_make(item);
        }
        let w = &mut self.warm;
        w.made = w.wanted;
        w.particles_made = w.particles_wanted;
        w.targets_made = targets;
    }

    /// Whether `item` is made (or has nothing to make: ray tracing went off).
    fn warm_made(&self, item: WarmItem) -> bool {
        match item {
            WarmItem::Variant(set, v, t) => self.variant_set(set).is_none_or(|p| p.made(v, t)),
            WarmItem::Particle(b, t) => self.particles.pipeline_made(b, t),
        }
    }

    /// Makes `item` here.
    fn warm_make(&self, item: WarmItem) {
        match item {
            WarmItem::Variant(set, v, t) => {
                if let Some(p) = self.variant_set(set) {
                    p.get(v, t);
                }
            }
            WarmItem::Particle(b, t) => {
                self.particles.pipeline(b, t);
            }
        }
    }

    /// The loading worker's job that makes `item`.
    fn warm_job(&self, item: WarmItem) -> Job {
        match item {
            WarmItem::Variant(set, variant, target) => Job::Variant {
                set,
                variant,
                target,
                make: self
                    .variant_set(set)
                    .map_or_else(|| self.lit.pbr.maker(), |p| p.maker()),
            },
            WarmItem::Particle(blend, target) => Job::Particle {
                blend,
                target,
                make: self.particles.maker(),
            },
        }
    }

    /// Builds the stored game shaders when the store or the forms they need changed: a pointer
    /// check otherwise (the store is shared until a shader is set).
    fn warm_game(&mut self, frame: &FrameData) {
        let stereo = self.warm.targets & (1 << variants::STEREO) != 0;
        let cutouts = frame.anti_aliasing.cutouts && self.sample_count > 1;
        let hdr = super::post_chain::wants_hdr(frame) || !frame.probes.is_empty();
        let coverage = [cutouts, cutouts && hdr];
        let same = self.warm.game_seen.as_ref().is_some_and(|(store, s, c)| {
            std::sync::Arc::ptr_eq(store, &frame.game_shaders) && *s == stereo && *c == coverage
        });
        if same {
            return;
        }
        // A loading frame's step that left some for later looks again next frame (decision 0919).
        if self.warm_game_shaders(frame, stereo, coverage) {
            self.warm.game_seen = Some((std::sync::Arc::clone(&frame.game_shaders), stereo, coverage));
        }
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

    /// Pipelines made from here to [`Renderer::end_warm_work`] are warm-up, not late (a
    /// loading frame's step, decision 0919). Returns the count so far.
    pub(super) fn begin_warm_work(&self) -> u32 {
        self.shared.pipes.set_late(false);
        self.shared.pipes.made()
    }

    /// Ends what [`Renderer::begin_warm_work`] began (`before` is what it returned).
    pub(super) fn end_warm_work(&mut self, before: u32) {
        self.shared.pipes.set_late(self.warm.first_frame_done);
        self.warm.warm += self.shared.pipes.made() - before;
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

    /// Pipelines made since this renderer was created.
    pub fn pipelines_made(&self) -> u32 {
        self.shared.pipes.made() + self.shared.pipes.made_ahead()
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
    fn a_part_warms_its_own_variant_and_the_blended_one() {
        assert_eq!(part_variants(0, false), 0b0101);
        assert_eq!(part_variants(DOUBLE_SIDED as u8, true), 0b1010);
        assert_eq!(part_variants((DOUBLE_SIDED | BLENDED) as u8, true), 0b1000);
    }
}
