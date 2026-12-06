//! The post chain of each view (decision 0405): render scale and foveation (decisions 0081,
//! 0082) and bloom (decision 0064). It decides which targets a view's world is drawn into and
//! records the render passes: the HDR pass and its glow, the main pass, and the output pass
//! that scales the internal image to the screen.
//!
//! `Post` and `Scale` own the intermediate textures; this file only sizes and uses them.

use super::lights::{FLAG_FOG, FLAG_HDR, LightsUniform};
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
}

impl PostPlan {
    /// A clear or fog color as the HDR target must hold it to come out unchanged.
    fn hdr_color(&self, c: Vec3) -> Vec3 {
        match self.exposure {
            Some(e) => {
                Vec3::new(
                    crate::post::untonemap(c.x),
                    crate::post::untonemap(c.y),
                    crate::post::untonemap(c.z),
                ) / e.max(1e-4)
            }
            None => c,
        }
    }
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
    let plan = PostPlan {
        capture,
        bloom: if capture { None } else { frame.bloom },
        // Render scale and foveation: the world goes to an internal image per view size.
        scaled: frame
            .scale
            .and_then(crate::scale::ScaleSettings::active)
            .filter(|_| !capture),
        exposure: frame.exposure,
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
    if plan.bloom.is_some() || capture {
        lu.count[2] |= FLAG_HDR;
        if lu.count[2] & FLAG_FOG != 0 {
            let f = plan.hdr_color(Vec3::from_slice(&lu.fog[..3]));
            lu.fog = f.extend(lu.fog[3]).to_array();
        }
    }
    if plan.bloom.is_some() {
        let sizes: Vec<(u32, u32)> = views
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
            .collect();
        r.post.prepare(&r.shared.device, &sizes);
    } else if !capture {
        // Frees the HDR targets of earlier frames with bloom.
        r.post.prepare(&r.shared.device, &[]);
    }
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
    let hdr = post.bloom.map(|(threshold, intensity)| {
        let t = r.post.targets((target.width, target.height));
        r.post.write(
            &r.shared.queue,
            t,
            threshold,
            intensity,
            post.exposure,
            (target.width, target.height),
        );
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("hdr"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: t.msaa.as_ref().unwrap_or(&t.hdr),
                depth_slice: None,
                resolve_target: t.msaa.as_ref().map(|_| &t.hdr),
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(clear(post.hdr_color(rgb), c[3])),
                    store: if t.msaa.is_some() {
                        wgpu::StoreOp::Discard
                    } else {
                        wgpu::StoreOp::Store
                    },
                },
            })],
            depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                view: target.depth,
                depth_ops: Some(wgpu::Operations {
                    load: wgpu::LoadOp::Clear(1.0),
                    store: wgpu::StoreOp::Store,
                }),
                stencil_ops: None,
            }),
            timestamp_writes: r.pass_timer.as_ref().and_then(|t| t.writes("hdr")),
            occlusion_query_set: None,
            multiview_mask: None,
        });
        super::draw_world(r, plan, &mut pass, &world(variants::HDR), stats);
        drop(pass);
        stats.draw_calls += r.post.glow(t, encoder);
        t
    });
    let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
        label: Some("main"),
        color_attachments: &[Some(wgpu::RenderPassColorAttachment {
            view: target.color,
            depth_slice: None,
            resolve_target: target.resolve,
            ops: wgpu::Operations {
                load: wgpu::LoadOp::Clear(clear(if post.capture { post.hdr_color(rgb) } else { rgb }, c[3])),
                store: if target.resolve.is_some() {
                    wgpu::StoreOp::Discard
                } else {
                    wgpu::StoreOp::Store
                },
            },
        })],
        depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
            view: target.depth,
            depth_ops: Some(wgpu::Operations {
                load: if hdr.is_some() {
                    wgpu::LoadOp::Load
                } else {
                    wgpu::LoadOp::Clear(1.0)
                },
                store: wgpu::StoreOp::Discard,
            }),
            stencil_ops: None,
        }),
        timestamp_writes: r.pass_timer.as_ref().and_then(|t| t.writes("main")),
        occlusion_query_set: None,
        multiview_mask: None,
    });
    match hdr {
        Some(t) => {
            r.post.composite(t, &mut pass);
            stats.draw_calls += 1;
        }
        // A probe capture draws into the floating-point target.
        None => super::draw_world(r, plan, &mut pass, &world(usize::from(post.capture)), stats),
    }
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
