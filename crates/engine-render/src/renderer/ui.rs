//! Screen UI (decision 0405): rectangles, images and bitmap text in screen pixels in one
//! buffer, font text through its own pass (decision 0521), drawn last over each screen view.
//!
//! `ScreenUi` owns the pipelines, the buffers and the font text pass; the batches `prepare`
//! returns borrow the image names from the frame.

use super::images::GpuTexture;
use super::shared::{Shared, write_growable};
use super::sprites::{SpriteShader, SpriteVertex};
use super::{RenderStats, Renderer, Target, View};
use crate::assets;
use crate::extract::FrameData;
use std::collections::BTreeMap;
use std::path::Path;

/// One run of screen UI drawn with one texture: bitmap text, rectangles and images from the
/// UI buffer by image name, or font text from the text pass (decision 0521).
pub(super) enum UiBatch<'a> {
    Image(&'a str, std::ops::Range<u32>),
    Text(std::ops::Range<u32>),
    /// A module's distance-field drawing (decision 0524) from the screen quad pass.
    Quads(&'a str, std::ops::Range<u32>),
}

pub(super) struct ScreenUi {
    pipeline: wgpu::RenderPipeline,
    output_pipeline: wgpu::RenderPipeline,
    /// Screen text in real fonts (decision 0521).
    text: crate::ui_text::UiTextPass,
    /// Widget panels on the screen (decision 0524).
    quads: crate::screen_quads::ScreenQuadPass,
    vertices: Option<wgpu::Buffer>,
    indices: Option<wgpu::Buffer>,
}

impl ScreenUi {
    pub fn new(
        shared: &Shared,
        shader: &SpriteShader,
        color_format: wgpu::TextureFormat,
        multisample: wgpu::MultisampleState,
    ) -> Self {
        // UI: same shader as sprites, drawn over everything (no depth test).
        let over = wgpu::DepthStencilState {
            depth_compare: Some(wgpu::CompareFunction::Always),
            ..super::depth_stencil(false)
        };
        let pipeline = shader.pipeline("ui", Some(over.clone()), multisample);
        // UI in the output pass of render scale and foveation: single-sampled, no depth
        // (decision 0081). UI quads are pixel-aligned, so multisampling adds nothing there.
        let output_pipeline = shader.pipeline("ui output", None, wgpu::MultisampleState::default());
        let quads = crate::screen_quads::ScreenQuadPass::new(
            &shared.pipes,
            &shared.view_layout,
            &shared.sprite_tex_layout,
            color_format,
            over.clone(),
            multisample,
        );
        let text = crate::ui_text::UiTextPass::new(
            &shared.pipes,
            &shared.view_layout,
            color_format,
            over,
            multisample,
        );
        Self {
            pipeline,
            output_pipeline,
            text,
            quads,
            vertices: None,
            indices: None,
        }
    }
}

impl ScreenUi {
    /// See [`crate::ui_text::UiTextPass::ready`].
    pub(super) fn fonts_ready(&mut self, fonts: &[String], base_dir: &Path) {
        if !fonts.is_empty() {
            self.text.ready(fonts, base_dir);
        }
    }

    /// Counts every font load so far as warm-up (the end of the first frame).
    pub(super) fn end_first_frame(&mut self) {
        self.text.warm_loads = self.text.fonts.loads();
    }

    /// Font loads and glyph bakes since the first frame that no `UiFontsReady` asked for.
    pub(super) fn late_fonts(&self) -> u32 {
        self.text.fonts.loads() - self.text.warm_loads
    }
}

/// Lays out the UI of the first `ui_views` views (each at its target's size) into one
/// buffer, and font text into the text pass. Shots after them get no UI. With a `layout`
/// (several cameras, decision 0413) a camera's view gets the nodes tied to it by `UiView`, and
/// the window view first the other views' pictures, then the nodes tied to no camera.
pub(super) fn prepare<'a>(
    ui: &mut ScreenUi,
    shared: &Shared,
    (textures, base_dir): (&BTreeMap<String, Result<GpuTexture, String>>, &Path),
    frame: &'a FrameData,
    (views, ui_views, layout): (
        &[(View, &Target)],
        usize,
        Option<&'a crate::camera_views::ViewLayout>,
    ),
) -> Vec<Vec<UiBatch<'a>>> {
    // UI: quads in screen pixels (y down), batched by texture like sprites. Layout depends
    // on the target size, so each view gets its own batches in one shared buffer.
    let mut uv: Vec<SpriteVertex> = Vec::new();
    let mut ui_idx: Vec<u32> = Vec::new();
    let mut ui_batches: Vec<Vec<UiBatch>> = Vec::with_capacity(views.len());
    ui.text.scratch_v.clear();
    ui.text.scratch_i.clear();
    // A new frame for the glyph atlas: it may make room by dropping glyphs not drawn last
    // frame (decision 0682), so it comes before any text of this frame is laid out.
    ui.text.fonts.frame();
    ui.quads.clear();
    for (vi, (_, target)) in views.iter().enumerate() {
        let (sw, sh) = (target.width as f32, target.height as f32);
        // Layout pixels to target pixels (decisions 0322, 0522); 1 without `ScreenUiScale`
        // and `UiPlayerScale`.
        let k = engine_core::ui::screen_factor(frame.ui_scale.as_ref(), frame.ui_player.as_ref(), sw, sh);
        let scaled = frame.ui_scale.is_some() || frame.ui_player.is_some();
        let mut view_batches: Vec<UiBatch> = Vec::new();
        // Shots (decision 0286) see the world, not the screen's UI.
        let screen_ui: &[_] = if vi < ui_views { &frame.ui } else { &[] };
        let shows = layout.map(|l| l.ui_of(vi));
        if let Some(crate::camera_views::UiFor::Window) = shows {
            // The camera views' pictures, each over its rectangle (decision 0413).
            for p in layout.map_or(&[][..], |l| l.placed.as_slice()) {
                if !matches!(textures.get(p.image.as_str()), Some(Ok(_))) {
                    continue;
                }
                let [x, y, w, h] = p.rect;
                let base = uv.len() as u32;
                let start = ui_idx.len() as u32;
                for (px, py, tu, tv) in [
                    (x, y, 0.0, 0.0),
                    (x + w, y, 1.0, 0.0),
                    (x + w, y + h, 1.0, 1.0),
                    (x, y + h, 0.0, 1.0),
                ] {
                    uv.push(SpriteVertex {
                        position: [px, py, 0.0],
                        uv: [tu, tv],
                        color: [1.0; 4],
                    });
                }
                ui_idx.extend_from_slice(&[base, base + 1, base + 2, base, base + 2, base + 3]);
                view_batches.push(UiBatch::Image(p.image.as_str(), start..ui_idx.len() as u32));
            }
        }
        let belongs = |u: &crate::extract::UiDraw| match shows {
            None | Some(crate::camera_views::UiFor::All) => true,
            Some(crate::camera_views::UiFor::Window) => u.view.is_none(),
            Some(crate::camera_views::UiFor::Camera(id)) => u.view == Some(id),
            Some(crate::camera_views::UiFor::Nothing) => false,
        };
        for u in screen_ui.iter().filter(|u| belongs(u)) {
            let image = u.look.image();
            let Some(Ok(tex)) = textures.get(image) else {
                continue;
            };
            let (mut x, mut y, w, h) = engine_core::ui::layout_scaled(&u.node, sw, sh, k);
            // A followed node (decision 0531) is centred on its target's point in this view.
            if let Some(f) = &u.follow {
                match project(&views[vi].0, f.world, sw, sh) {
                    Some((px, py)) => {
                        x = px + f.offset[0] * k - w / 2.0;
                        y = py + f.offset[1] * k - h / 2.0;
                    }
                    None => continue,
                }
            }
            let clip = u.clip.map(|c| c.rect_scaled(sw, sh, k));
            // A turned node (decision 0523) is built unturned, clipped in its own frame,
            // then its vertices are turned about its pivot.
            let turn = u.rotate.and_then(|r| r.turn((x, y, w, h)));
            let first_vertex = uv.len();
            let start = ui_idx.len() as u32;
            let mut quad =
                |x0: f32, y0: f32, x1: f32, y1: f32, uv0: [f32; 2], uv1: [f32; 2], color: [f32; 4]| {
                    // Clipped nodes lose what lies outside their clip (decision 0175).
                    let ([x0, y0, x1, y1], uv0, uv1) = match clip {
                        Some(c) => match engine_core::ui::clip_quad([x0, y0, x1, y1], uv0, uv1, c) {
                            Some(cut) => cut,
                            None => return,
                        },
                        None => ([x0, y0, x1, y1], uv0, uv1),
                    };
                    let base = uv.len() as u32;
                    for (px, py, tu, tv) in [
                        (x0, y0, uv0[0], uv0[1]),
                        (x1, y0, uv1[0], uv0[1]),
                        (x1, y1, uv1[0], uv1[1]),
                        (x0, y1, uv0[0], uv1[1]),
                    ] {
                        uv.push(SpriteVertex {
                            position: [px, py, 0.0],
                            uv: [tu, tv],
                            color,
                        });
                    }
                    ui_idx.extend_from_slice(&[base, base + 1, base + 2, base, base + 2, base + 3]);
                };
            match &u.look {
                crate::extract::UiLook::Rect { color } | crate::extract::UiLook::Image { color, .. } => {
                    quad(x, y, x + w, y + h, [0.0, 0.0], [1.0, 1.0], *color)
                }
                crate::extract::UiLook::FontText {
                    text,
                    size,
                    color,
                    style,
                } => {
                    let start = ui.text.scratch_i.len() as u32;
                    let first_text_vertex = ui.text.scratch_v.len();
                    let draw = crate::ui_text::TextDraw {
                        text,
                        size: *size * k,
                        color: *color,
                        style,
                        origin: [x, y],
                        width: w,
                        clip,
                    };
                    ui.text.push(&draw, base_dir);
                    if let Some(t) = &turn {
                        ui.text.turn_since(first_text_vertex, t);
                    }
                    let end = ui.text.scratch_i.len() as u32;
                    match view_batches.last_mut() {
                        Some(UiBatch::Text(range)) => range.end = end,
                        _ => view_batches.push(UiBatch::Text(start..end)),
                    }
                    continue;
                }
                crate::extract::UiLook::Quads { units, quads, .. } => {
                    let (s, ox, oy) = engine_core::ui_screen::fit(
                        engine_core::spatial::Vec2 {
                            x: units[0],
                            y: units[1],
                        },
                        w,
                        h,
                    );
                    let range = ui.quads.push(&crate::screen_quads::Placed {
                        quads,
                        origin: [x + ox, y + oy],
                        scale: s,
                        clip,
                        turn,
                    });
                    view_batches.push(UiBatch::Quads(image, range));
                    continue;
                }
                crate::extract::UiLook::Text { text, size, color } => {
                    use assets::font::{CELL_H, CELL_W, cell};
                    let k = size * k / CELL_H as f32;
                    let (tw, th) = (tex.width as f32, tex.height as f32);
                    // Scaled text starts on a whole pixel so its letters keep one shape.
                    let (x, y) = if scaled { (x.round(), y.round()) } else { (x, y) };
                    let (mut cx, mut cy) = (x, y);
                    for ch in text.chars() {
                        if ch == '\n' {
                            cx = x;
                            cy += CELL_H as f32 * k;
                            continue;
                        }
                        if ch != ' ' {
                            let (gx, gy) = cell(ch);
                            let uv0 = [gx as f32 / tw, gy as f32 / th];
                            let uv1 = [(gx + CELL_W) as f32 / tw, (gy + CELL_H) as f32 / th];
                            quad(
                                cx,
                                cy,
                                cx + CELL_W as f32 * k,
                                cy + CELL_H as f32 * k,
                                uv0,
                                uv1,
                                *color,
                            );
                        }
                        cx += CELL_W as f32 * k;
                    }
                }
            }
            if let Some(t) = &turn {
                for v in &mut uv[first_vertex..] {
                    let (px, py) = t.apply(v.position[0], v.position[1]);
                    v.position[0] = px;
                    v.position[1] = py;
                }
            }
            let end = ui_idx.len() as u32;
            match view_batches.last_mut() {
                Some(UiBatch::Image(img, range)) if *img == image => range.end = end,
                _ => view_batches.push(UiBatch::Image(image, start..end)),
            }
        }
        ui_batches.push(view_batches);
    }
    if !uv.is_empty() {
        write_growable(
            &shared.device,
            &shared.queue,
            &mut ui.vertices,
            &uv,
            wgpu::BufferUsages::VERTEX,
        );
        write_growable(
            &shared.device,
            &shared.queue,
            &mut ui.indices,
            &ui_idx,
            wgpu::BufferUsages::INDEX,
        );
    }

    ui.text.upload(&shared.device, &shared.queue);
    ui.quads.upload(&shared.device, &shared.queue);
    ui_batches
}

/// Window pixel of world point `p` seen by `view` in a `w` x `h` target, or None behind the
/// camera (decision 0531). Plain matrix math on `f32`: the same on every machine.
fn project(view: &crate::extract::View, p: [f32; 3], w: f32, h: f32) -> Option<(f32, f32)> {
    let clip = view.proj * view.view * glam::Vec4::new(p[0], p[1], p[2], 1.0);
    if clip.w.is_nan() || clip.w <= 0.0 {
        return None;
    }
    let (nx, ny) = (clip.x / clip.w, clip.y / clip.w);
    Some(((nx * 0.5 + 0.5) * w, (0.5 - ny * 0.5) * h))
}

/// The UI of view `i` over everything in its output; `output` is the single-sampled output
/// pass of render scale and foveation. Not into probe captures.
pub(super) fn draw(
    r: &Renderer,
    plan: &super::FramePlan,
    pass: &mut wgpu::RenderPass,
    (i, output, ui_offset): (usize, bool, u32),
    stats: &mut RenderStats,
) {
    if plan.ui[i].is_empty() || plan.post.capture {
        return;
    }
    let ui = &r.ui;
    // Bitmap and image quads share one pipeline and buffer; font text has its own
    // (decision 0521), so switching between them sets both again.
    let pipeline = if output { &ui.output_pipeline } else { &ui.pipeline };
    let mut bound = false;
    for batch in &plan.ui[i] {
        match batch {
            UiBatch::Image(image, range) => {
                let (Some(vb), Some(ib), Some(group)) = (
                    &ui.vertices,
                    &ui.indices,
                    r.image_group_for(image, plan.pixel_art),
                ) else {
                    continue;
                };
                if !bound {
                    pass.set_pipeline(pipeline);
                    pass.set_bind_group(0, &r.shared.view_group, &[ui_offset]);
                    pass.set_vertex_buffer(0, vb.slice(..));
                    pass.set_index_buffer(ib.slice(..), wgpu::IndexFormat::Uint32);
                    bound = true;
                }
                pass.set_bind_group(1, group, &[]);
                pass.draw_indexed(range.clone(), 0, 0..1);
                stats.draw_calls += 1;
            }
            UiBatch::Quads(image, range) => {
                if let Some(group) = r.image_group(image) {
                    stats.draw_calls += ui.quads.draw(
                        pass,
                        (&r.shared.view_group, ui_offset),
                        group,
                        range.clone(),
                        output,
                    );
                }
                bound = false;
            }
            UiBatch::Text(range) => {
                stats.draw_calls +=
                    ui.text
                        .draw(pass, &r.shared.view_group, ui_offset, range.clone(), output);
                bound = false;
            }
        }
    }
}
