//! Screen text in real fonts (decision 0521): glyph quads from the assets crate's layout,
//! drawn with a distance-field shader (`shaders/ui_text.wgsl`) from one shared atlas.
//!
//! Ownership: [`UiTextPass`] owns the CPU fonts and atlas (`marionette_assets::text::Fonts`),
//! the atlas texture and this frame's vertex and index buffers. The renderer lends it the
//! frame's text while building UI batches ([`UiTextPass::push`]), then calls
//! [`UiTextPass::upload`] once and [`UiTextPass::draw`] per batch. Kept out of `renderer.rs`
//! so the bitmap UI path there stays as it was.

use crate::renderer::write_growable;
use bytemuck::{Pod, Zeroable};
use marionette_assets::text::{Align, BAKE_PX, Fonts, SPREAD, TextParams};
use marionette_core::ui::{TextAlign, UiTextStyle};
use std::ops::Range;
use std::path::Path;

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
pub(crate) struct TextVertex {
    position: [f32; 2],
    /// Atlas texels: the shader divides by the atlas size, which may grow after layout.
    uv: [f32; 2],
    color: [f32; 4],
    /// Distance value drawn as the edge: 0.5 is the letter's outline, lower values grow it
    /// (outlines and their shadows).
    edge: f32,
}

/// One text to draw: what the extracted `UiLook::FontText` holds, placed on the target.
pub(crate) struct TextDraw<'a> {
    pub text: &'a str,
    /// Pixels per em on the target.
    pub size: f32,
    pub color: [f32; 4],
    pub style: &'a UiTextStyle,
    /// The node's top-left corner and width on the target, in pixels.
    pub origin: [f32; 2],
    pub width: f32,
    /// Only the part inside this rectangle (x, y, w, h) is drawn.
    pub clip: Option<(f32, f32, f32, f32)>,
}

pub(crate) struct UiTextPass {
    pub(crate) fonts: Fonts,
    /// For the main pass (multisampled, depth test always) and the output pass of render
    /// scale (single-sampled, no depth), like the bitmap UI pipelines.
    pipeline: wgpu::RenderPipeline,
    output_pipeline: wgpu::RenderPipeline,
    tex_layout: wgpu::BindGroupLayout,
    sampler: wgpu::Sampler,
    /// The atlas on the GPU: texture, bind group, height and the atlas version it holds.
    atlas: Option<(wgpu::Texture, wgpu::BindGroup, u32, u64)>,
    vertices: Option<wgpu::Buffer>,
    indices: Option<wgpu::Buffer>,
    pub(crate) scratch_v: Vec<TextVertex>,
    pub(crate) scratch_i: Vec<u32>,
    /// Font loads and glyph bakes that were warm-up (the first frame, or asked for ahead by
    /// `UiFontsReady`); the rest were late (decision 0713).
    pub(crate) warm_loads: u32,
}

impl UiTextPass {
    pub(crate) fn new(
        pipes: &crate::pipeline_maker::PipelineMaker,
        view_layout: &wgpu::BindGroupLayout,
        color_format: wgpu::TextureFormat,
        depth: wgpu::DepthStencilState,
        multisample: wgpu::MultisampleState,
    ) -> Self {
        let device = &pipes.device;
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("ui text"),
            source: wgpu::ShaderSource::Wgsl(include_str!("shaders/ui_text.wgsl").into()),
        });
        let tex_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("ui text atlas"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
            ],
        });
        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("ui text"),
            bind_group_layouts: &[Some(view_layout), Some(&tex_layout)],
            immediate_size: 0,
        });
        let attrs = wgpu::vertex_attr_array![0 => Float32x2, 1 => Float32x2, 2 => Float32x4, 3 => Float32];
        let pipeline_for = |label, depth: Option<wgpu::DepthStencilState>, multisample| {
            pipes.render(&wgpu::RenderPipelineDescriptor {
                label: Some(label),
                layout: Some(&layout),
                vertex: wgpu::VertexState {
                    module: &shader,
                    entry_point: Some("vs_main"),
                    compilation_options: Default::default(),
                    buffers: &[Some(wgpu::VertexBufferLayout {
                        array_stride: size_of::<TextVertex>() as u64,
                        step_mode: wgpu::VertexStepMode::Vertex,
                        attributes: &attrs,
                    })],
                },
                primitive: wgpu::PrimitiveState::default(),
                depth_stencil: depth,
                multisample,
                fragment: Some(wgpu::FragmentState {
                    module: &shader,
                    entry_point: Some("fs_main"),
                    compilation_options: Default::default(),
                    targets: &[Some(wgpu::ColorTargetState {
                        format: color_format,
                        blend: Some(wgpu::BlendState::ALPHA_BLENDING),
                        write_mask: wgpu::ColorWrites::ALL,
                    })],
                }),
                multiview_mask: None,
                cache: None,
            })
        };
        let pipeline = pipeline_for("ui text", Some(depth), multisample);
        let output_pipeline = pipeline_for("ui text output", None, wgpu::MultisampleState::default());
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("ui text atlas"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        Self {
            fonts: Fonts::new(),
            pipeline,
            output_pipeline,
            tex_layout,
            sampler,
            atlas: None,
            vertices: None,
            indices: None,
            scratch_v: Vec::new(),
            scratch_i: Vec::new(),
            warm_loads: 0,
        }
    }

    /// Loads the fonts a frame asks to have ready (decision 0713); what it loads is warm-up.
    pub(crate) fn ready(&mut self, fonts: &[String], base_dir: &Path) {
        let before = self.fonts.loads();
        for f in fonts {
            self.fonts.ready(f, base_dir);
        }
        self.warm_loads += self.fonts.loads() - before;
    }

    /// Lays out one text and appends its quads (shadow, then outline, then letters) to the
    /// scratch buffers. Returns how many characters had no glyph in any font.
    pub(crate) fn push(&mut self, t: &TextDraw, base_dir: &Path) -> u32 {
        let chain = self.fonts.chain(&t.style.font, "", base_dir);
        let params = TextParams {
            size: t.size,
            width: t.width,
            wrap: t.style.wrap,
            align: match t.style.align {
                TextAlign::Left => Align::Left,
                TextAlign::Center => Align::Center,
                TextAlign::Right => Align::Right,
            },
            line_height: t.style.line_height,
        };
        let layout = self.fonts.layout(t.text, &chain, &params);
        // Screen pixels to distance units of the atlas: the field drops 0.5 over SPREAD
        // baked pixels, and one screen pixel is BAKE_PX / size baked pixels.
        let per_px = if t.size > 0.0 {
            BAKE_PX / (t.size * 2.0 * SPREAD as f32)
        } else {
            0.0
        };
        // Outlines past 90 % of the spread would hit the edge of each glyph's cell.
        let outline = (t.style.outline.width.max(0.0) * per_px).min(0.45);
        let rgba = |c: marionette_core::spatial::Color| [c.r, c.g, c.b, c.a];
        let fill_edge = 0.5;
        let outer_edge = 0.5 - outline;
        let shadow = t.style.shadow;
        let [ox, oy] = [t.origin[0].round(), t.origin[1].round()];
        if shadow.offset.x != 0.0 || shadow.offset.y != 0.0 {
            let d = [ox + shadow.offset.x, oy + shadow.offset.y];
            self.quads(&layout.glyphs, d, rgba(shadow.color), outer_edge, t.clip);
        }
        if outline > 0.0 {
            self.quads(
                &layout.glyphs,
                [ox, oy],
                rgba(t.style.outline.color),
                outer_edge,
                t.clip,
            );
        }
        self.quads(&layout.glyphs, [ox, oy], t.color, fill_edge, t.clip);
        layout.missing
    }

    /// Turns every vertex pushed since `start` (a `scratch_v` length) on screen (decision
    /// 0523): a turned node's text turns with it about the node's pivot.
    pub(crate) fn turn_since(&mut self, start: usize, turn: &marionette_core::ui::Turn) {
        for v in self.scratch_v.iter_mut().skip(start) {
            let (x, y) = turn.apply(v.position[0], v.position[1]);
            v.position = [x, y];
        }
    }

    fn quads(
        &mut self,
        glyphs: &[marionette_assets::text::PlacedGlyph],
        origin: [f32; 2],
        color: [f32; 4],
        edge: f32,
        clip: Option<(f32, f32, f32, f32)>,
    ) {
        for g in glyphs {
            let [x0, y0, x1, y1] = g.rect;
            let quad = [x0 + origin[0], y0 + origin[1], x1 + origin[0], y1 + origin[1]];
            let (uv0, uv1) = ([g.texels[0], g.texels[1]], [g.texels[2], g.texels[3]]);
            let (quad, uv0, uv1) = match clip {
                Some(c) => match marionette_core::ui::clip_quad(quad, uv0, uv1, c) {
                    Some(cut) => cut,
                    None => continue,
                },
                None => (quad, uv0, uv1),
            };
            let [x0, y0, x1, y1] = quad;
            let base = self.scratch_v.len() as u32;
            for (px, py, u, v) in [
                (x0, y0, uv0[0], uv0[1]),
                (x1, y0, uv1[0], uv0[1]),
                (x1, y1, uv1[0], uv1[1]),
                (x0, y1, uv0[0], uv1[1]),
            ] {
                self.scratch_v.push(TextVertex {
                    position: [px, py],
                    uv: [u, v],
                    color,
                    edge,
                });
            }
            self.scratch_i
                .extend_from_slice(&[base, base + 1, base + 2, base, base + 2, base + 3]);
        }
    }

    /// Sends this frame's quads and, when it changed, the atlas to the GPU.
    pub(crate) fn upload(&mut self, device: &wgpu::Device, queue: &wgpu::Queue) {
        if self.scratch_i.is_empty() {
            return;
        }
        write_growable(
            device,
            queue,
            &mut self.vertices,
            &self.scratch_v,
            wgpu::BufferUsages::VERTEX,
        );
        write_growable(
            device,
            queue,
            &mut self.indices,
            &self.scratch_i,
            wgpu::BufferUsages::INDEX,
        );
        let atlas = &self.fonts.atlas;
        let stale = !matches!(&self.atlas, Some((_, _, h, v)) if *h == atlas.height && *v == atlas.version);
        if !stale {
            return;
        }
        // A taller atlas needs a new texture; a changed one of the same size is written over.
        let texture = match self.atlas.take() {
            Some((texture, group, h, _)) if h == atlas.height => (texture, group),
            _ => {
                let texture = device.create_texture(&wgpu::TextureDescriptor {
                    label: Some("ui text atlas"),
                    size: wgpu::Extent3d {
                        width: atlas.width,
                        height: atlas.height,
                        depth_or_array_layers: 1,
                    },
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format: wgpu::TextureFormat::R8Unorm,
                    usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
                    view_formats: &[],
                });
                let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
                let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some("ui text atlas"),
                    layout: &self.tex_layout,
                    entries: &[
                        wgpu::BindGroupEntry {
                            binding: 0,
                            resource: wgpu::BindingResource::TextureView(&view),
                        },
                        wgpu::BindGroupEntry {
                            binding: 1,
                            resource: wgpu::BindingResource::Sampler(&self.sampler),
                        },
                    ],
                });
                (texture, group)
            }
        };
        queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: &texture.0,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            &atlas.pixels,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(atlas.width),
                rows_per_image: Some(atlas.height),
            },
            wgpu::Extent3d {
                width: atlas.width,
                height: atlas.height,
                depth_or_array_layers: 1,
            },
        );
        self.atlas = Some((texture.0, texture.1, atlas.height, atlas.version));
    }

    /// Draws `range` of this frame's text indices. `output` picks the pipeline of the render
    /// scale output pass. Returns the number of draw calls made.
    pub(crate) fn draw(
        &self,
        pass: &mut wgpu::RenderPass,
        view_group: &wgpu::BindGroup,
        ui_offset: u32,
        range: Range<u32>,
        output: bool,
    ) -> u32 {
        let (Some(vb), Some(ib), Some((_, group, _, _))) = (&self.vertices, &self.indices, &self.atlas)
        else {
            return 0;
        };
        pass.set_pipeline(if output {
            &self.output_pipeline
        } else {
            &self.pipeline
        });
        pass.set_bind_group(0, view_group, &[ui_offset]);
        pass.set_bind_group(1, group, &[]);
        pass.set_vertex_buffer(0, vb.slice(..));
        pass.set_index_buffer(ib.slice(..), wgpu::IndexFormat::Uint32);
        pass.draw_indexed(range, 0, 0..1);
        1
    }
}
