//! The post chain of each view (decision 0405): render scale and foveation (decisions 0081,
//! 0082) and bloom (decision 0064). It decides which targets a view's world is drawn into and
//! records the render passes: the HDR pass and its glow, the main pass, and the output pass
//! that scales the internal image to the screen.
//!
//! Post effects (REN-5, decision 0388) take the bloom path: the world goes to the HDR target,
//! an optional game post shader runs on it, auto exposure measures it, and the effects pass
//! replaces the bloom composite.
//!
//! Post anti-aliasing (REN-2, decision 0383): on a 1x renderer with `AntiAliasing.post`, the
//! main pass draws the world into an image of `Fxaa`, the FXAA pass writes it into the
//! view's target, and a last pass draws sprites, panels and UI over it.
//!
//! `Post`, `EffectsGpu`, `Fxaa` and `Scale` own the intermediate textures; this file only
//! sizes and uses them.

use super::lights::{FLAG_FOG, FLAG_HDR, LightsUniform};
use super::see_through::WorldTargets;
use super::shared::VIEW_STRIDE;
use super::{At, FramePlan, RenderStats, Renderer, Target, View, ui, variants};
use crate::extract::FrameData;
use glam::Vec3;

/// What the post chain does this frame.
pub(super) struct PostPlan {
    /// Drawing a probe's faces: linear light into the HDR target, no bloom, sprites or UI.
    pub capture: bool,
    /// Bloom threshold and intensity.
    pub bloom: Option<(f32, f32)>,
    /// Render scale and foveation, when active.
    pub scaled: Option<crate::scale::ScaleSettings>,
    pub exposure: Option<f32>,
    /// The tone curve when tone mapping is on (REN-15, decision 0597).
    pub curve: engine_core::spatial::ToneCurveKind,
    /// The effects pass replaces the bloom composite (REN-5).
    pub effects: bool,
    /// A compiled post shader runs on each view's scene light.
    pub shader: bool,
    /// Per view: it measures and adapts the auto exposure of its size (the first view of
    /// each size; stereo eyes of one size share one adaptation).
    pub adapts: Vec<bool>,
    /// The FXAA pass runs on each view's world (REN-2): `AntiAliasing.post` on a renderer
    /// that does not multisample.
    pub fxaa: bool,
    /// Depth of field runs on each view's scene light (REN-6).
    pub dof: bool,
}

impl PostPlan {
    /// The world goes to the floating-point target first (bloom or effects).
    pub fn hdr(&self) -> bool {
        self.bloom.is_some() || self.effects || self.dof || self.curve_in_post()
    }

    /// A tone curve other than filmic is applied once to the whole picture after the world is
    /// drawn (decision 0597), so the world goes to the floating-point target.
    fn curve_in_post(&self) -> bool {
        self.exposure.is_some() && self.curve != engine_core::spatial::ToneCurveKind::Filmic
    }

    /// A clear or fog color as the HDR target must hold it to come out unchanged.
    fn hdr_color(&self, c: Vec3) -> Vec3 {
        match self.exposure {
            Some(e) => crate::post::untone(c, self.curve) / e.max(1e-4),
            None => c,
        }
    }
}

/// True when `frame` draws its world into the floating-point target outside a probe
/// capture, as [`PostPlan::hdr`] decides it (warm-up asks this, decision 0886). Post effects
/// count when asked for, whether or not their shader is ready.
pub(super) fn wants_hdr(frame: &FrameData) -> bool {
    frame.bloom.is_some()
        || frame.effects.any()
        || frame.depth_of_field.is_some()
        || (frame.exposure.is_some() && frame.tone_curve != engine_core::spatial::ToneCurveKind::Filmic)
}

/// Sizes the internal and HDR targets for the frame's views and sets the HDR flag. `window`
/// is the window view of a frame of several cameras (decision 0413), which draws no world and
/// needs neither.
pub(super) fn prepare(
    r: &mut Renderer,
    frame: &FrameData,
    (views, ui_views, window): (&[(View, &Target)], usize, Option<usize>),
    lu: &mut LightsUniform,
) -> PostPlan {
    // Bloom: models go to the HDR target untone-mapped; the clear and fog colors are
    // mapped back through the tone curve so they come out unchanged (decision 0064).
    // A probe capture writes linear light the same way, without the glow, at full size.
    let capture = r.capturing;
    let effects = !capture && frame.effects.any() && r.effects.is_some();
    let mut plan = PostPlan {
        capture,
        bloom: if capture { None } else { frame.bloom },
        // Render scale and foveation: the world goes to an internal image per view size.
        scaled: frame
            .scale
            .and_then(crate::scale::ScaleSettings::active)
            .filter(|_| !capture),
        exposure: frame.exposure,
        curve: frame.tone_curve,
        effects,
        shader: effects && r.effects.as_ref().is_some_and(|f| f.shader_ready(&frame.effects)),
        adapts: Vec::new(),
        fxaa: !capture && frame.anti_aliasing.post && r.sample_count == 1,
        dof: !capture && frame.depth_of_field.is_some(),
    };
    let world_size = |t: &Target| match plan.scaled {
        Some(s) => s.internal((t.width, t.height)),
        None => (t.width, t.height),
    };
    // Only screen views are scaled; shots after them draw at full size (decision 0286).
    let outputs: Vec<(u32, u32)> = views
        .iter()
        .take(ui_views)
        .enumerate()
        .filter(|(i, _)| window != Some(*i))
        .map(|(_, (_, t))| (t.width, t.height))
        .collect();
    if !capture {
        // A capture leaves the views' internal images alone.
        r.scale
            .prepare(&r.shared.device, &r.shared.queue, plan.scaled, &outputs);
    }
    if plan.hdr() || capture {
        lu.count[2] |= FLAG_HDR;
        if lu.count[2] & FLAG_FOG != 0 {
            let f = plan.hdr_color(Vec3::from_slice(&lu.fog[..3]));
            lu.fog = f.extend(lu.fog[3]).to_array();
            let t = plan.hdr_color(Vec3::from_slice(&lu.fog_sun[..3]));
            lu.fog_sun = t.extend(0.0).to_array();
        }
    }
    // Every world image of the frame: the views' own size, or their internal image.
    let world_sizes = || -> Vec<(u32, u32)> {
        views
            .iter()
            .enumerate()
            .filter(|(i, _)| window != Some(*i))
            .map(|(i, (_, t))| {
                if i < ui_views {
                    world_size(t)
                } else {
                    (t.width, t.height)
                }
            })
            .collect()
    };
    if plan.fxaa {
        let sizes = world_sizes();
        let fxaa = r
            .fxaa
            .get_or_insert_with(|| crate::fxaa::Fxaa::new(&r.shared.pipes, r.color_format));
        fxaa.prepare(&r.shared.device, &sizes);
    } else if let Some(fxaa) = r.fxaa.as_mut().filter(|_| !capture) {
        // Frees the images of earlier frames with the pass.
        fxaa.prepare(&r.shared.device, &[]);
    }
    if plan.hdr() {
        let sizes = world_sizes();
        r.post.prepare(&r.shared.device, &sizes);
        if frame.effects.auto_exposure.is_some() {
            plan.adapts = sizes
                .iter()
                .enumerate()
                .map(|(i, s)| !sizes[..i].contains(s))
                .collect();
        }
        if let (true, Some(fx)) = (plan.effects, r.effects.as_mut()) {
            let shared = &r.shared;
            fx.prepare(
                &shared.device,
                &shared.queue,
                &frame.effects,
                frame.time_f64,
                r.post.effect_targets(),
            );
        }
    } else if !capture {
        // Frees the HDR targets of earlier frames with bloom.
        r.post.prepare(&r.shared.device, &[]);
    }
    let dof_sizes = if plan.dof { world_sizes() } else { Vec::new() };
    super::depth_of_field::prepare(r, frame, &plan, &dof_sizes);
    plan
}

/// The foveation mask, first in a world target that has one.
pub(super) fn draw_mask(
    r: &Renderer,
    _plan: &FramePlan,
    pass: &mut wgpu::RenderPass,
    at: &At,
    stats: &mut RenderStats,
) {
    if let Some(t) = at.foveate {
        r.scale.mask(t, pass, at.target == variants::HDR);
        stats.draw_calls += 1;
    }
}

fn clear(c: Vec3, a: f32) -> wgpu::Color {
    wgpu::Color {
        r: c.x as f64,
        g: c.y as f64,
        b: c.z as f64,
        a: a as f64,
    }
}

/// Records view `i`: its world (into the HDR target first with bloom), the overlays and its
/// UI, through the internal image when render scale or foveation is on.
pub(super) fn draw_view(
    r: &Renderer,
    plan: &FramePlan,
    encoder: &mut wgpu::CommandEncoder,
    i: usize,
    (view, output): (&View, &Target),
    stats: &mut RenderStats,
) {
    let post = &plan.post;
    let world_offset = (2 * i as u64 * VIEW_STRIDE) as u32;
    let ui_offset = world_offset + VIEW_STRIDE as u32;
    super::draw_view_inputs(r, plan, encoder, (world_offset, plan.layers(i)), stats);
    // The world is drawn into `target`: the output, or its internal image.
    let internal = post
        .scaled
        .filter(|_| i < plan.ui_views)
        .map(|s| r.scale.targets(s.internal((output.width, output.height))));
    let internal_target = internal.map(crate::scale::ScaleTargets::target);
    let target: &Target = internal_target.as_ref().unwrap_or(output);
    let foveate = internal.filter(|_| post.scaled.is_some_and(|s| s.foveation > 0.0));
    let c = view.clear;
    let rgb = Vec3::new(c[0], c[1], c[2]);
    let world = |target: usize| At {
        group: &r.shared.view_group,
        offset: world_offset,
        target,
        foveate,
        layers: plan.layers(i),
    };
    // With bloom, models (and the sky) go to the HDR target first; the final pass
    // then starts with the composite and keeps the depth for sprites.
    // With effects, a post shader's frame draws the world into its own images and depth
    // (which the shader reads), then writes the HDR image from them.
    let fx = r.effects.as_ref().filter(|_| post.effects);
    let hdr = post.hdr().then(|| {
        let t = r.post.targets((target.width, target.height));
        let (threshold, intensity) = post.bloom.unwrap_or((0.0, 0.0));
        r.post.write(
            &r.shared.queue,
            t,
            threshold,
            intensity,
            (post.exposure, post.curve),
            (target.width, target.height),
        );
        let shader = t.extra.shader.as_ref().filter(|_| post.shader);
        // With depth of field (REN-6) the world goes to its scene image and readable depth;
        // a post shader keeps its own images and writes that scene image instead.
        let size = (target.width, target.height);
        let dof = r.dof.targets(size).filter(|_| post.dof);
        let (color, resolve, depth) = match (shader, dof) {
            (Some(s), _) => (
                s.msaa.as_ref().unwrap_or(&s.pre),
                s.msaa.as_ref().map(|_| &s.pre),
                &s.depth,
            ),
            (None, Some(d)) => d.world(),
            (None, None) => (
                t.msaa.as_ref().unwrap_or(&t.hdr),
                t.msaa.as_ref().map(|_| &t.hdr),
                target.depth,
            ),
        };
        let targets = WorldTargets {
            label: "hdr",
            color,
            resolve,
            clear: clear(post.hdr_color(rgb), c[3]),
            depth,
            depth_load: wgpu::LoadOp::Clear(1.0),
            depth_store: wgpu::StoreOp::Store,
            size,
        };
        drop(super::see_through::world_pass(
            r,
            plan,
            encoder,
            targets,
            &world(variants::HDR),
            stats,
        ));
        if let (Some(fx), true) = (fx, shader.is_some()) {
            let out = dof.map_or(&t.hdr, |d| d.scene());
            stats.draw_calls += fx.draw_shader(&t.extra, out, encoder);
        }
        if dof.is_some() {
            let io = (shader.map(|s| &s.depth), &t.hdr);
            super::draw_scene_light(r, encoder, (world_offset, size), io, stats);
        }
        if post.bloom.is_some() {
            stats.draw_calls += r.post.glow(t, encoder);
        }
        if let (Some(fx), true) = (fx, post.adapts.get(i).copied().unwrap_or(false)) {
            stats.draw_calls += fx.draw_exposure(&t.extra, encoder);
        }
        (t, depth)
    });
    // With post anti-aliasing (REN-2) the world goes to the FXAA image first (one sample:
    // the renderer does not multisample then), and the depth is kept for the overlay pass.
    let size = (target.width, target.height);
    let fxaa = r
        .fxaa
        .as_ref()
        .filter(|_| post.fxaa)
        .and_then(|f| Some((f, f.image(size)?)));
    let (world_color, world_resolve) = match fxaa {
        Some((_, image)) => (image, None),
        None => (target.color, target.resolve),
    };
    let depth = hdr.map_or(target.depth, |(_, depth)| depth);
    let depth_store = if fxaa.is_some() {
        wgpu::StoreOp::Store
    } else {
        wgpu::StoreOp::Discard
    };
    let color_store = if world_resolve.is_some() {
        wgpu::StoreOp::Discard
    } else {
        wgpu::StoreOp::Store
    };
    let pass = match hdr {
        Some((t, _)) => {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("main"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: world_color,
                    depth_slice: None,
                    resolve_target: world_resolve,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(clear(rgb, c[3])),
                        store: color_store,
                    },
                })],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: depth,
                    depth_ops: Some(wgpu::Operations {
                        load: wgpu::LoadOp::Load,
                        store: depth_store,
                    }),
                    stencil_ops: None,
                }),
                timestamp_writes: r.pass_timer.as_ref().and_then(|t| t.writes("main")),
                occlusion_query_set: None,
                multiview_mask: None,
            });
            match fx {
                Some(fx) => fx.composite(
                    &t.extra,
                    crate::post::Post::effects_group(t, post.bloom.is_some()),
                    &mut pass,
                ),
                None => r.post.composite(t, &mut pass),
            }
            stats.draw_calls += 1;
            pass
        }
        // A probe capture draws into the floating-point target.
        None => {
            let targets = WorldTargets {
                label: "main",
                color: world_color,
                resolve: world_resolve,
                clear: clear(if post.capture { post.hdr_color(rgb) } else { rgb }, c[3]),
                depth,
                depth_load: wgpu::LoadOp::Clear(1.0),
                depth_store,
                size,
            };
            let at = world(usize::from(post.capture));
            super::see_through::world_pass(r, plan, encoder, targets, &at, stats)
        }
    };
    // Post anti-aliasing (REN-2): the FXAA pass writes the world into the target, then the
    // overlay and UI are drawn over it, sharp, in a pass that keeps the world's depth.
    let mut pass = match fxaa {
        Some((fx, _)) => {
            drop(pass);
            stats.draw_calls += fx.draw(encoder, size, target.color);
            encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("overlay"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: target.color,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Load,
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: depth,
                    depth_ops: Some(wgpu::Operations {
                        load: wgpu::LoadOp::Load,
                        store: wgpu::StoreOp::Discard,
                    }),
                    stencil_ops: None,
                }),
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            })
        }
        None => pass,
    };
    super::draw_overlay(r, plan, &mut pass, &world(variants::FINAL), stats);
    let Some(internal) = internal else {
        ui::draw(r, plan, &mut pass, (i, false, ui_offset), stats);
        return;
    };
    drop(pass);
    // Output pass: the internal image resolved to the output size, then UI. It
    // writes the single-sampled final image directly: the resolve covers every pixel,
    // so a multisampled pass here would only add a full-size clear and resolve.
    let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
        label: Some("output"),
        color_attachments: &[Some(wgpu::RenderPassColorAttachment {
            view: output.resolve.unwrap_or(output.color),
            depth_slice: None,
            resolve_target: None,
            ops: wgpu::Operations {
                // Every pixel is written; a clear is cheaper than loading.
                load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                store: wgpu::StoreOp::Store,
            },
        })],
        depth_stencil_attachment: None,
        timestamp_writes: r.pass_timer.as_ref().and_then(|t| t.writes("output")),
        occlusion_query_set: None,
        multiview_mask: None,
    });
    r.scale.resolve(internal, &mut pass);
    stats.draw_calls += 1;
    ui::draw(r, plan, &mut pass, (i, true, ui_offset), stats);
}

/// Makes the effects' GPU objects on the first frame with an effect, loads the lookup image
/// and compiles the post shader (REN-5). Returns a diagnostic per problem; the effect is
/// then left out until it is fixed.
pub(super) fn sync_effects(r: &mut Renderer, frame: &FrameData) -> Vec<engine_core::Diagnostic> {
    use engine_core::Diagnostic;
    if !frame.effects.any() {
        return Vec::new();
    }
    // A stored source is compared every frame (a pointer check); a file is read once.
    let source = frame.effects.shader.as_ref().and_then(|p| {
        let cached_file = !frame.game_shaders.contains_key(&p.shader)
            && p.shader.ends_with(".wgsl")
            && r.effects.as_ref().is_some_and(|f| f.has_shader(&p.shader));
        (!cached_file).then(|| r.shader_source(&p.shader, frame))
    });
    let fx = r.effects.get_or_insert_with(|| {
        crate::effects::EffectsGpu::new(
            &r.shared.pipes,
            &r.shared.queue,
            r.post.layout(),
            r.color_format,
            r.sample_count,
            r.post.composite_depth(),
        )
    });
    fx.sync(
        &r.shared.pipes,
        &r.shared.queue,
        &frame.effects,
        &r.base_dir,
        source,
        &frame.game_shaders,
    )
        .into_iter()
        .map(|(resource, msg)| match resource {
            "PostShader" => Diagnostic::error(super::codes::SHADER, format!("PostShader: {msg}"))
                .component(resource)
                .fix("see docs/ai/SHADERS.md, \"Post shaders\"; the frame is drawn without it until this is fixed"),
            _ => Diagnostic::error(super::codes::ASSET, msg)
                .component(resource)
                .fix("give a PNG strip of N squares of N by N pixels (256 by 16 or 1024 by 32) relative to the scene file; the frame is graded without it until this is fixed"),
        })
        .collect()
}
