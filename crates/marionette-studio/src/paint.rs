//! The GPU side shared by the window and the offscreen screenshot: the scene renderer draws
//! the game into a texture, then egui draws the whole UI (game texture included) into the
//! target.
//!
//! Ownership: [`Painter`] owns both renderers and the game texture. The device and queue are
//! owned by the caller's `Gpu` and lent (`&Gpu`) for each call.

use crate::studio::Studio;
use egui::TextureId;
use marionette_core::{Diagnostic, Errors};
use marionette_render::extract;
use marionette_render::gpu::{Gpu, OFFSCREEN_FORMAT};
use marionette_render::renderer::{DEPTH_FORMAT, Renderer, Target};
use std::path::PathBuf;

/// The scene renders in sRGB; egui reads the same bytes through a plain-UNORM view because
/// it treats texture values as already gamma-encoded (no double conversion).
const GAME_VIEW_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;

struct GameTarget {
    _texture: wgpu::Texture,
    color: wgpu::TextureView,
    msaa: Option<wgpu::TextureView>,
    depth: wgpu::TextureView,
    size: (u32, u32),
}

pub struct Painter {
    pub renderer: Renderer,
    egui: egui_wgpu::Renderer,
    game: Option<GameTarget>,
    game_id: Option<TextureId>,
    sample_count: u32,
}

/// Where the UI is drawn: a view of `size` pixels, cleared to `clear` first.
pub struct Out<'a> {
    pub view: &'a wgpu::TextureView,
    pub size: (u32, u32),
    pub clear: egui::Color32,
}

/// One frame of egui output, ready to paint.
pub struct UiFrame {
    pub shapes: Vec<egui::epaint::ClippedShape>,
    /// Owned: egui insists every delta is applied (or cleared) before it is dropped.
    pub textures: egui::TexturesDelta,
    pub pixels_per_point: f32,
}

impl Painter {
    pub fn new(gpu: &Gpu, out_format: wgpu::TextureFormat, sample_count: u32, base_dir: PathBuf) -> Self {
        let mut renderer = Renderer::new(&gpu.device, &gpu.queue, OFFSCREEN_FORMAT, sample_count, base_dir);
        renderer.set_streaming(true);
        let egui = egui_wgpu::Renderer::new(&gpu.device, out_format, egui_wgpu::RendererOptions::default());
        Self {
            renderer,
            egui,
            game: None,
            game_id: None,
            sample_count,
        }
    }

    /// The game texture as egui knows it (none before the first frame).
    pub fn game_texture(&self) -> Option<TextureId> {
        self.game_id
    }

    /// Draws the scene at `game_px` pixels (skipped when zero), then the UI into `target`
    /// (`size` pixels), cleared to `clear` first.
    pub fn paint(
        &mut self,
        gpu: &Gpu,
        studio: &Studio,
        game_px: (u32, u32),
        ctx: &egui::Context,
        ui: UiFrame,
        out: Out<'_>,
    ) -> Result<(), Errors> {
        let UiFrame {
            shapes,
            mut textures,
            pixels_per_point,
        } = ui;
        for (id, deltas) in &textures.set {
            for delta in deltas {
                self.egui.update_texture(&gpu.device, &gpu.queue, *id, delta);
            }
        }
        let mut encoder = gpu.device.create_command_encoder(&Default::default());
        let mut scene_errors = Vec::new();
        if game_px.0 > 0 && game_px.1 > 0 {
            self.ensure_game(gpu, game_px);
            let frame = extract(&studio.editor.sim.world);
            // A scene with a broken asset still draws what it can; the problem is returned.
            scene_errors = self.renderer.prepare(&frame);
            let view = studio.editor.view(&frame, game_px.0 as f32 / game_px.1 as f32);
            if let Some(g) = &self.game {
                let target = Target {
                    color: g.msaa.as_ref().unwrap_or(&g.color),
                    resolve: g.msaa.as_ref().map(|_| &g.color),
                    depth: &g.depth,
                    width: g.size.0,
                    height: g.size.1,
                };
                self.renderer.render(&frame, &view, &target, &mut encoder);
            }
        }

        let jobs = ctx.tessellate(shapes, pixels_per_point);
        let screen = egui_wgpu::ScreenDescriptor {
            size_in_pixels: [out.size.0, out.size.1],
            pixels_per_point,
        };
        let extra = self
            .egui
            .update_buffers(&gpu.device, &gpu.queue, &mut encoder, &jobs, &screen);
        {
            let [r, g, b, a] = out.clear.to_normalized_gamma_f32();
            let mut pass = encoder
                .begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("studio ui"),
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view: out.view,
                        resolve_target: None,
                        depth_slice: None,
                        ops: wgpu::Operations {
                            load: wgpu::LoadOp::Clear(wgpu::Color {
                                r: r as f64,
                                g: g as f64,
                                b: b as f64,
                                a: a as f64,
                            }),
                            store: wgpu::StoreOp::Store,
                        },
                    })],
                    ..Default::default()
                })
                .forget_lifetime();
            self.egui.render(&mut pass, &jobs, &screen);
        }
        gpu.queue.submit(extra.into_iter().chain([encoder.finish()]));
        for id in &textures.free {
            self.egui.free_texture(id);
        }
        textures.clear();
        if scene_errors.is_empty() {
            Ok(())
        } else {
            Err(Errors(scene_errors))
        }
    }

    fn ensure_game(&mut self, gpu: &Gpu, size: (u32, u32)) {
        if self.game.as_ref().is_some_and(|g| g.size == size) {
            return;
        }
        let extent = wgpu::Extent3d {
            width: size.0,
            height: size.1,
            depth_or_array_layers: 1,
        };
        let make = |label, format, samples, usage, view_formats: &[wgpu::TextureFormat]| {
            gpu.device.create_texture(&wgpu::TextureDescriptor {
                label: Some(label),
                size: extent,
                mip_level_count: 1,
                sample_count: samples,
                dimension: wgpu::TextureDimension::D2,
                format,
                usage,
                view_formats,
            })
        };
        let attach = wgpu::TextureUsages::RENDER_ATTACHMENT;
        let texture = make(
            "studio game view",
            OFFSCREEN_FORMAT,
            1,
            attach | wgpu::TextureUsages::TEXTURE_BINDING,
            &[GAME_VIEW_FORMAT],
        );
        let color = texture.create_view(&Default::default());
        let sampled = texture.create_view(&wgpu::TextureViewDescriptor {
            format: Some(GAME_VIEW_FORMAT),
            ..Default::default()
        });
        let msaa = (self.sample_count > 1).then(|| {
            make(
                "studio game msaa",
                OFFSCREEN_FORMAT,
                self.sample_count,
                attach,
                &[],
            )
            .create_view(&Default::default())
        });
        let depth = make("studio game depth", DEPTH_FORMAT, self.sample_count, attach, &[])
            .create_view(&Default::default());
        match self.game_id {
            Some(id) => self.egui.update_egui_texture_from_wgpu_texture(
                &gpu.device,
                &sampled,
                wgpu::FilterMode::Linear,
                id,
            ),
            None => {
                self.game_id = Some(self.egui.register_native_texture(
                    &gpu.device,
                    &sampled,
                    wgpu::FilterMode::Linear,
                ))
            }
        }
        self.game = Some(GameTarget {
            _texture: texture,
            color,
            msaa,
            depth,
            size,
        });
    }
}

pub fn surface_error(m: String) -> Errors {
    Errors::from(Diagnostic::error(marionette_render::renderer::codes::SURFACE, m))
}
