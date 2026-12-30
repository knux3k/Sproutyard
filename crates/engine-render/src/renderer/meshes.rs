//! What every model pass shares (decision 0405): the frame's draw calls ([`DrawCall`] for
//! static parts, skinned calls for deformed ones) and [`MeshCalls`], which records them into
//! a shadow map, the depth prepass, or the lit passes (opaque, then see-through).
//!
//! `MeshCalls` holds only borrows: the draw calls live in the frame plan (`FramePlan`), the
//! parts and material groups in the renderer's model cache.

use super::bundles::{BundleTarget, Bundles, Sink};
use super::models::{GpuPart, ModelCache};
use super::shared::Shared;
use super::{MAX_CASCADES, RenderStats, game_shader, variants};
use crate::extract::FrameData;

/// Where a pass keeps its static draws as a reused bundle (decision 0417): the renderer's
/// bundles, the device, and what the pass draws into. `None` draws them directly.
pub(super) type BundleUse<'b> = Option<(&'b std::cell::RefCell<Bundles>, &'b Shared, BundleTarget)>;

/// One instanced draw of a static mesh part.
#[derive(Clone)]
pub(crate) struct DrawCall<'a> {
    /// The model shares its entity with a shadow-casting point or spot light: it does not
    /// cast into local light shadow maps (a lantern would otherwise block its own light).
    pub lamp: bool,
    /// False for a group that casts into no shadow map (`BulkDraw.no_shadows`): the views draw
    /// it, no shadow pass does.
    pub casts: bool,
    pub part: &'a GpuPart,
    pub material: &'a wgpu::BindGroup,
    /// Index buffer and count of the level drawn (full detail or a reduced level).
    pub indices: (&'a wgpu::Buffer, u32),
    /// All instances (shadow maps draw them all) ...
    pub instances: std::ops::Range<u32>,
    /// ... of which the first `seen` are inside a view (views draw only those).
    pub seen: u32,
    /// Copies of the casters each sun shadow map touches (decision 0102), placed after every
    /// group's `instances` in the instance buffer; map `k` draws only `cascades[k]`.
    pub cascades: [std::ops::Range<u32>; MAX_CASCADES],
    /// A game shader and its material group (decision 0181).
    pub game: Option<game_shader::GameDraw<'a>>,
    /// Sides, blending and cut-out of the material (decision 0280).
    pub look: variants::Look,
    /// Render layers of its instances (decision 0414): a view draws it when its own mask
    /// shares a bit. Shadow maps draw every layer.
    pub layers: u32,
}

/// Which instances of each draw a pass makes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Casters {
    /// Those inside a view (views and the depth prepass).
    InView,
    /// Those inside sun shadow map `k` (decision 0102).
    SunMap(usize),
    /// Every caster (point and spot light shadow maps).
    All,
}

/// Which of a frame's model draws a pass makes (decision 0280): opaque and cut-out ones, then
/// (after the sky) see-through ones.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Phase {
    Opaque,
    Blended,
}

/// Pipelines of one pass over the models.
#[derive(Clone, Copy)]
enum Pipes<'a> {
    /// Depth only: static parts, one-sided static parts (`None`: as static parts, decision
    /// 0302), cut-out static parts (`None`: leave them out), skinned parts.
    Depth(
        &'a wgpu::RenderPipeline,
        Option<&'a wgpu::RenderPipeline>,
        Option<&'a wgpu::RenderPipeline>,
        &'a wgpu::RenderPipeline,
    ),
    /// Lit, per material variant: static, skinned; and the target (`variants::FINAL`, ...).
    Lit(
        &'a variants::VariantPipelines,
        &'a variants::VariantPipelines,
        usize,
    ),
}

/// Everything a frame draws for models, shared by the shadow, HDR and final passes.
pub(super) struct MeshCalls<'a> {
    pub calls: &'a [DrawCall<'a>],
    /// `calls[..first_blended]` are opaque or cut out; the rest are see-through.
    pub first_blended: usize,
    pub instances: Option<&'a wgpu::Buffer>,
    pub skinned: &'a [crate::skinning::SkinnedCall<'a>],
    pub deform_groups: &'a [wgpu::BindGroup],
    /// Per skinned call: its game shader and group 3 when it draws with one (decision 0185).
    pub skinned_game: &'a [Option<(&'a game_shader::GameShaderGpu, wgpu::BindGroup)>],
    pub skinned_instances: Option<&'a wgpu::Buffer>,
    /// Empty bind group for groups 1 and 2 of game shader depth pipelines.
    pub empty_group: Option<&'a wgpu::BindGroup>,
    /// The standard lights group, which game shader pipelines use (decision 0181).
    pub game_lights: Option<&'a wgpu::BindGroup>,
    /// Empty group 1 of the cut-out shadow pipeline (decision 0280).
    pub masked_empty: &'a wgpu::BindGroup,
    /// Group 1 of game shaders' cut shadows (REN-15, decision 0596): the lights group with
    /// stand-in shadow maps, since a pass cannot read the map it draws. `None` while no
    /// shader of the frame cuts its shadows.
    pub cut_lights: Option<&'a wgpu::BindGroup>,
    /// Cut-outs draw with alpha to coverage (REN-2, decision 0384): `AntiAliasing.cutouts`
    /// on a multisampled renderer.
    pub coverage: bool,
    /// In the second half of a split world pass: per material group of a shader with
    /// `// @scene_depth`, the same group over the view's depth copy ([`SceneGroups`]).
    /// Empty elsewhere.
    pub scene_groups: &'a SceneGroups,
}

/// Per material group (by its address, as it stands this frame) of a game shader with
/// `// @scene_depth`: the same group with a view's depth copy in place of the far texel.
/// An address and not a borrow, so the list lives with the copy it binds, frame to frame;
/// it is made again every frame the copy is drawn.
pub(super) type SceneGroups = [(usize, wgpu::BindGroup)];

/// The group a game draw binds at 3: its own, or the one over the view's depth copy.
pub(super) fn scene_group<'g>(groups: &'g SceneGroups, group: &'g wgpu::BindGroup) -> &'g wgpu::BindGroup {
    let at = group as *const wgpu::BindGroup as usize;
    groups.iter().find(|(a, _)| *a == at).map_or(group, |(_, g)| g)
}

impl MeshCalls<'_> {
    /// Instances inside a view of the frame whose render layers share a bit with `layers`
    /// (decision 0414), static and skinned.
    pub fn seen_by(&self, layers: u32) -> u32 {
        let fixed: u32 = self
            .calls
            .iter()
            .filter(|c| c.layers & layers != 0)
            .map(|c| c.seen)
            .sum();
        let skinned: u32 = self
            .skinned
            .iter()
            .filter(|c| c.layers & layers != 0)
            .map(|c| c.instances.end - c.instances.start)
            .sum();
        fixed + skinned
    }

    /// Depth only (shadow maps): group 0 at `offset` holds the light's view-projection.
    #[allow(clippy::too_many_arguments)]
    pub fn draw_depth(
        &self,
        pass: &mut wgpu::RenderPass,
        pipelines: (
            &wgpu::RenderPipeline,
            &wgpu::RenderPipeline,
            &wgpu::RenderPipeline,
            &wgpu::RenderPipeline,
        ),
        view_group: &wgpu::BindGroup,
        offset: u32,
        sun_map: Option<usize>,
        bundles: BundleUse,
        stats: &mut RenderStats,
    ) {
        let (plain, one_sided, masked, skinned) = pipelines;
        // Local light maps skip lamps' own models; sun maps draw only the casters inside them.
        // Only sun maps skip back faces (decision 0302): they hold most casters, while lamps'
        // maps are small and close, where a contact shadow shows most.
        let (skip_lamps, casters, one_sided) = match sun_map {
            Some(k) => (false, Casters::SunMap(k), Some(one_sided)),
            None => (true, Casters::All, None),
        };
        self.draw(
            pass,
            Pipes::Depth(plain, one_sided, Some(masked), skinned),
            // Shadow maps hold every layer: a model a camera does not see still casts.
            (view_group, offset, u32::MAX),
            (None, skip_lamps, casters, Phase::Opaque),
            bundles,
            stats,
        );
    }

    /// Depth of what the view draws (decision 0093 prepass): only the opaque instances in
    /// view; cut-outs draw their own depth in the lit pass.
    pub fn draw_prepass(
        &self,
        pass: &mut wgpu::RenderPass,
        (plain, skinned): (&wgpu::RenderPipeline, &wgpu::RenderPipeline),
        (view_group, offset, layers): (&wgpu::BindGroup, u32, u32),
        stats: &mut RenderStats,
    ) {
        self.draw(
            pass,
            Pipes::Depth(plain, None, None, skinned),
            (view_group, offset, layers),
            (None, false, Casters::InView, Phase::Opaque),
            None,
            stats,
        );
    }

    /// Lit: groups 0 (view at `offset`), 1 (lights) and 2 (material); `target` picks the
    /// pipelines ([`variants::FINAL`], [`variants::HDR`] or [`variants::STEREO`]).
    #[allow(clippy::too_many_arguments)]
    pub fn draw_lit(
        &self,
        pass: &mut wgpu::RenderPass,
        pipelines: (&variants::VariantPipelines, &variants::VariantPipelines),
        view_group: &wgpu::BindGroup,
        offset: u32,
        lights: &wgpu::BindGroup,
        (target, phase, layers): (usize, Phase, u32),
        stats: &mut RenderStats,
    ) {
        self.draw(
            pass,
            Pipes::Lit(pipelines.0, pipelines.1, target),
            (view_group, offset, layers),
            (Some(lights), false, Casters::InView, phase),
            None,
            stats,
        );
    }

    fn draw(
        &self,
        pass: &mut wgpu::RenderPass,
        pipes: Pipes,
        // The view group and its slot, and the render layers the view sees (decision 0414).
        (view_group, offset, layers): (&wgpu::BindGroup, u32, u32),
        // Lights group (lit draws), or none (depth); skip models holding a lamp; which
        // instances; which draws.
        (lights, skip_lamps, casters, phase): (Option<&wgpu::BindGroup>, bool, Casters, Phase),
        bundles: BundleUse,
        stats: &mut RenderStats,
    ) {
        let calls = match phase {
            Phase::Opaque => &self.calls[..self.first_blended.min(self.calls.len())],
            Phase::Blended => &self.calls[self.first_blended.min(self.calls.len())..],
        };
        let hdr = matches!(pipes, Pipes::Lit(_, _, variants::HDR));
        let stereo = matches!(pipes, Pipes::Lit(_, _, variants::STEREO));
        let in_view = casters == Casters::InView;
        match bundles {
            Some((cache, shared, target)) => {
                let mut cache = cache.borrow_mut();
                let state = (view_group, offset, layers);
                self.draw_static(
                    cache.record(),
                    calls,
                    pipes,
                    state,
                    (lights, skip_lamps, casters),
                    stats,
                );
                cache.draw(shared, target, pass);
            }
            None => {
                let state = (view_group, offset, layers);
                self.draw_static(pass, calls, pipes, state, (lights, skip_lamps, casters), stats);
            }
        }
        let skinned_calls = self
            .skinned
            .iter()
            .zip(self.deform_groups)
            .enumerate()
            .filter(|(_, (c, _))| c.look.blended() == (phase == Phase::Blended) && c.layers & layers != 0)
            // The prepass leaves cut-outs to the lit pass.
            .filter(|(_, (c, _))| !(c.look.masked && matches!(pipes, Pipes::Depth(_, _, None, _))));
        if let (Some(ib), false) = (self.skinned_instances, self.skinned.is_empty()) {
            let mut current: *const wgpu::RenderPipeline = std::ptr::null();
            let mut started = false;
            let mut bound_lights: *const wgpu::BindGroup = std::ptr::null();
            for (i, (call, group)) in skinned_calls {
                let Some(deform) = &call.part.deform else {
                    continue;
                };
                // Skinned game shaders (decision 0185): their own lit pipelines; in depth passes
                // the standard skinned one (the game's `vertex` function does not move shadows),
                // and none for shaders that cast no shadows or move vertices in the prepass.
                let game = self.skinned_game.get(i).and_then(Option::as_ref);
                let pipeline = match (pipes, game) {
                    (Pipes::Lit(_, _, target), Some((g, _))) if target != variants::STEREO => {
                        match &g.skinned {
                            Some(p) => &p[hdr as usize],
                            None => continue,
                        }
                    }
                    // A skinned variant that compiled has a stereo form (decision 0710).
                    (Pipes::Lit(..), Some((g, _))) if g.skinned.is_some() => match g.skinned_stereo() {
                        Some(p) => p,
                        None => continue,
                    },
                    (Pipes::Lit(_, skinned, target), _) => {
                        skinned.get(call.look.variant_with(self.coverage), target)
                    }
                    (Pipes::Depth(..), Some((g, _))) if !g.options.casts_shadows() => continue,
                    (Pipes::Depth(..), Some((g, _))) if in_view && g.shadow.is_some() => continue,
                    (Pipes::Depth(.., skinned), _) => skinned,
                };
                // A game pipeline drew this call (in stereo only through its stereo form).
                let game_lit = lights.is_some() && game.is_some_and(|(g, _)| !stereo || g.skinned.is_some());
                if !started {
                    pass.set_bind_group(0, view_group, &[offset]);
                    pass.set_vertex_buffer(1, ib.slice(..));
                    started = true;
                }
                if !std::ptr::eq(current, pipeline) {
                    pass.set_pipeline(pipeline);
                    current = pipeline;
                }
                if let Some(l) = lights {
                    // Game shaders are built against the standard lights group (as above).
                    let want = match (game_lit, self.game_lights) {
                        (true, Some(std)) => std,
                        _ => l,
                    };
                    if !std::ptr::eq(bound_lights, want) {
                        pass.set_bind_group(1, want, &[]);
                        bound_lights = want;
                    }
                    pass.set_bind_group(2, call.material, &[]);
                }
                match game {
                    Some((_, game_group)) if game_lit => pass.set_bind_group(3, game_group, &[]),
                    _ => pass.set_bind_group(3, group, &[]),
                }
                pass.set_vertex_buffer(0, call.part.vertices.slice(..));
                pass.set_vertex_buffer(2, deform.skin_vertices.slice(..));
                pass.set_index_buffer(call.part.indices.slice(..), wgpu::IndexFormat::Uint32);
                pass.draw_indexed(0..call.part.index_count, 0, call.instances.clone());
                stats.draw_calls += 1;
            }
        }
    }

    /// The static parts' draws of [`MeshCalls::draw`], into a pass or a record.
    fn draw_static<S: Sink + ?Sized>(
        &self,
        sink: &mut S,
        calls: &[DrawCall],
        pipes: Pipes,
        (view_group, offset, layers): (&wgpu::BindGroup, u32, u32),
        (lights, skip_lamps, casters): (Option<&wgpu::BindGroup>, bool, Casters),
        stats: &mut RenderStats,
    ) {
        let hdr = matches!(pipes, Pipes::Lit(_, _, variants::HDR));
        let stereo = matches!(pipes, Pipes::Lit(_, _, variants::STEREO));
        let in_view = casters == Casters::InView;
        if let (Some(ib), false) = (self.instances, calls.is_empty()) {
            let mut current: *const wgpu::RenderPipeline = std::ptr::null();
            sink.group(0, view_group, Some(offset));
            let mut bound_lights: *const wgpu::BindGroup = std::ptr::null();
            if let Some(l) = lights {
                sink.group(1, l, None);
                bound_lights = l;
            }
            sink.vertices(1, ib);
            for call in calls
                .iter()
                .filter(|c| !(skip_lamps && c.lamp) && c.layers & layers != 0)
                .filter(|c| c.casts || casters == Casters::InView)
            {
                let range = match casters {
                    Casters::InView => call.instances.start..call.instances.start + call.seen,
                    Casters::SunMap(k) => call.cascades[k].clone(),
                    Casters::All => call.instances.clone(),
                };
                if range.is_empty() {
                    continue;
                }
                let one_sided = call.look.variant as usize & variants::DOUBLE_SIDED == 0;
                // The standard pipeline for this call's material, or none (left out).
                let standard = match pipes {
                    Pipes::Lit(pbr, _, target) => {
                        Some(pbr.get(call.look.variant_with(self.coverage), target))
                    }
                    Pipes::Depth(_, _, masked, _) if call.look.masked && call.game.is_none() => masked,
                    // Shadow maps skip the back faces of one-sided materials, as the lit pass
                    // does (decision 0302).
                    Pipes::Depth(_, Some(single), _, _) if call.game.is_none() && one_sided => Some(single),
                    Pipes::Depth(plain, ..) => Some(plain),
                };
                // Game shaders (decision 0181): their own pipelines; blended or
                // `no_shadows` ones do not cast.
                // A depth prepass (decision 0093) keeps opaque game shaders whose vertices do not
                // move (no `vertex` function, or a `// @still` one, decision 0955); the others draw their own depth in the lit pass.
                let pipeline = match (lights.is_some(), call.game, standard) {
                    // Both eyes in one pass (decision 0710): `stereo::draw` checked every
                    // game shader of the frame has its stereo pipeline.
                    (true, Some((g, _)), _) if stereo => match g.stereo() {
                        Some(p) => p,
                        None => continue,
                    },
                    (true, Some((g, _)), _) => {
                        // Asked only for a cut-out part: asking makes the pipeline.
                        let cut = self.coverage && call.look.masked;
                        match cut.then(|| g.coverage(hdr)).flatten() {
                            Some(p) => p,
                            None => &g.lit[hdr as usize],
                        }
                    }
                    (false, Some((g, _)), Some(plain)) if in_view => {
                        // A shader that cuts its shadows discards: it draws its own depth.
                        if g.options.blend != engine_core::shader::ShaderBlend::Opaque
                            || g.shadow.is_some()
                            || g.cut_shadow.is_some()
                        {
                            continue;
                        }
                        plain
                    }
                    (false, Some((g, _)), _) if !g.options.casts_shadows() => continue,
                    // Cut shadows (decision 0596): only with their lights group at hand.
                    (false, Some((g, _)), _) if g.cut_shadow.is_some() => {
                        match (g.cut_shadow.as_ref(), self.cut_lights) {
                            (Some(p), Some(_)) => p,
                            _ => continue,
                        }
                    }
                    (false, Some((g, _)), Some(plain)) => g.shadow.as_ref().unwrap_or(plain),
                    (_, _, Some(p)) => p,
                    (_, _, None) => continue,
                };
                if !std::ptr::eq(current, pipeline) {
                    sink.pipeline(pipeline);
                    current = pipeline;
                }
                if let Some(l) = lights {
                    sink.group(2, call.material, None);
                    // Game shaders are built against the standard lights group; ray-traced
                    // frames bind their own, so swap it around game draws.
                    let want = match (call.game, self.game_lights) {
                        (Some(_), Some(std)) => std,
                        _ => l,
                    };
                    if !std::ptr::eq(bound_lights, want) {
                        sink.group(1, want, None);
                        bound_lights = want;
                    }
                } else if call.look.masked && call.game.is_none() {
                    // Cut-out shadows read the material's base color (decision 0280).
                    sink.group(1, self.masked_empty, None);
                    sink.group(2, call.material, None);
                }
                if let Some((g, group)) = call.game {
                    if lights.is_none()
                        && g.cut_shadow.is_some()
                        && let Some(cut) = self.cut_lights
                    {
                        sink.group(1, cut, None);
                        sink.group(2, call.material, None);
                    } else if lights.is_none()
                        && g.shadow.is_some()
                        && let Some(empty) = self.empty_group
                    {
                        sink.group(1, empty, None);
                        sink.group(2, empty, None);
                    }
                    sink.group(3, scene_group(self.scene_groups, group), None);
                }
                sink.vertices(0, &call.part.vertices);
                sink.indices(call.indices.0);
                if !in_view {
                    stats.shadow_instances += range.len() as u32;
                }
                sink.draw(call.indices.1, range);
                stats.draw_calls += 1;
            }
        }
    }
}

/// Skinned and morphed parts of one frame: their instanced draws, and the joint palette group
/// of each (decision 0185).
pub(super) struct Skinned<'a> {
    pub calls: Vec<crate::skinning::SkinnedCall<'a>>,
    pub deform_groups: Vec<wgpu::BindGroup>,
}

/// Builds the skinned draws and uploads their joint palettes and morph weights.
pub(super) fn prepare_skinned<'a>(
    skinning: &mut crate::skinning::Skinning,
    shared: &Shared,
    frame: &FrameData,
    (models, plain_material): (&'a ModelCache, &'a wgpu::BindGroup),
    stats: &mut RenderStats,
) -> Skinned<'a> {
    // Skinned parts: their own instanced draws, one joint palette per character.
    let built = crate::skinning::build(frame, models, plain_material);
    let deform_groups = skinning.upload(
        &shared.device,
        &shared.queue,
        &built.palettes,
        &built.morph_weights,
        &built.instances,
        &built.calls,
    );
    for call in &built.calls {
        let n = call.instances.end - call.instances.start;
        stats.instances += n;
        stats.triangles += (call.part.index_count / 3) as u64 * n as u64;
    }
    Skinned {
        calls: built.calls,
        deform_groups,
    }
}

/// Per skinned call: group 3 of its game shader over this frame's skin buffers, when it draws
/// with one.
pub(super) fn skinned_game<'a>(
    skinning: &'a crate::skinning::Skinning,
    game: Option<&'a game_shader::GameShading>,
    shared: &Shared,
    calls: &[crate::skinning::SkinnedCall],
) -> Vec<Option<(&'a game_shader::GameShaderGpu, wgpu::BindGroup)>> {
    calls
        .iter()
        .map(|call| game?.skinned_draw(&shared.device, call.game?, skinning.buffers(call)))
        .collect()
}
