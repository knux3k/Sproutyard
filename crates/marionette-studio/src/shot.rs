//! Renders the studio with no window to a PNG: the screenshots in the pull request, and a way
//! for an agent to look at the studio as a person sees it (focus 2: a path, not pixels).
//!
//! Ownership: the GPU, painter, target texture and readback buffer are created and dropped
//! inside [`shot`]; the studio is borrowed.

use crate::paint::{Out, Painter, UiFrame, surface_error};
use crate::studio::{Studio, StudioHost};
use crate::theme;
use crate::ui;
use crate::window::apply;
use marionette_core::Errors;
use marionette_render::gpu::Gpu;
use std::path::{Path, PathBuf};

const OUT_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;

pub struct ShotOptions {
    pub width: u32,
    pub height: u32,
    /// Pixels per point (2 for a sharp picture a person looks at).
    pub scale: f32,
    pub sample_count: u32,
    pub base_dir: PathBuf,
    /// Simulation ticks to run first (with the game playing) so moving scenes have moved.
    pub ticks: u64,
}

/// Lays the UI out a few times (egui sizes some things a frame late), then renders and saves
/// `out`. Actions from those frames are not applied, so the picture is the state as given.
pub fn shot(
    studio: &mut Studio,
    host: &mut dyn StudioHost,
    opts: &ShotOptions,
    out: &Path,
) -> Result<(), Errors> {
    let gpu = Gpu::headless()?;
    for _ in 0..opts.ticks {
        studio.editor.sim.step();
    }
    if opts.ticks > 0 {
        studio.editor.game_view = true;
    }
    let ctx = egui::Context::default();
    ctx.set_fonts(theme::fonts());
    theme::apply(&ctx, studio.dark);
    // The renderer keeps its own path to resolve assets.
    let mut painter = Painter::new(&gpu, OUT_FORMAT, opts.sample_count, opts.base_dir.clone());
    let size = wgpu::Extent3d {
        width: opts.width,
        height: opts.height,
        depth_or_array_layers: 1,
    };
    let target = gpu.device.create_texture(&wgpu::TextureDescriptor {
        label: Some("studio shot"),
        size,
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: OUT_FORMAT,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
    });
    let view = target.create_view(&Default::default());
    let points = egui::vec2(opts.width as f32 / opts.scale, opts.height as f32 / opts.scale);
    for pass in 0..3 {
        let mut raw = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, points)),
            ..Default::default()
        };
        if let Some(v) = raw.viewports.get_mut(&egui::ViewportId::ROOT) {
            v.native_pixels_per_point = Some(opts.scale);
        }
        let game = painter.game_texture();
        let mut drawn = ui::Frame0::default();
        let agent = host.agent_name().to_string(); // the UI closure cannot borrow the host
        let full = ctx.run_ui(raw, |ui| drawn = ui::draw(ui, studio, game, &agent));
        // Only the theme switch matters between passes; requests are never sent from here.
        apply(studio, host, Vec::new());
        let r = drawn.game_rect;
        let ppp = full.pixels_per_point;
        let game_px = (
            (r.width() * ppp).round() as u32,
            (r.height() * ppp).round() as u32,
        );
        let frame = UiFrame {
            shapes: full.shapes,
            textures: full.textures_delta,
            pixels_per_point: ppp,
        };
        // The scene is drawn from the second pass on (the first lays the UI out). Models
        // load in the background: wait for them before the last picture.
        let px = if pass >= 1 { game_px } else { (0, 0) };
        if pass == 2 {
            painter.renderer.finish_loading();
        }
        painter.paint(
            &gpu,
            studio,
            px,
            &ctx,
            frame,
            Out {
                view: &view,
                size: (opts.width, opts.height),
                clear: theme::tokens(studio.dark).bg,
            },
        )?;
    }
    save_png(&gpu, &target, opts.width, opts.height, out)
}

fn save_png(gpu: &Gpu, texture: &wgpu::Texture, w: u32, h: u32, out: &Path) -> Result<(), Errors> {
    let align = wgpu::COPY_BYTES_PER_ROW_ALIGNMENT;
    let row = (w * 4).div_ceil(align) * align;
    let buffer = gpu.device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("studio shot readback"),
        size: (row * h) as u64,
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    let mut enc = gpu.device.create_command_encoder(&Default::default());
    enc.copy_texture_to_buffer(
        texture.as_image_copy(),
        wgpu::TexelCopyBufferInfo {
            buffer: &buffer,
            layout: wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(row),
                rows_per_image: Some(h),
            },
        },
        wgpu::Extent3d {
            width: w,
            height: h,
            depth_or_array_layers: 1,
        },
    );
    gpu.queue.submit([enc.finish()]);
    let slice = buffer.slice(..);
    let (tx, rx) = std::sync::mpsc::channel();
    slice.map_async(wgpu::MapMode::Read, move |r| {
        let _ = tx.send(r);
    });
    gpu.device
        .poll(wgpu::PollType::wait_indefinitely())
        .map_err(|e| surface_error(format!("GPU wait failed: {e}")))?;
    match rx.recv() {
        Ok(Ok(())) => {}
        _ => {
            return Err(surface_error(
                "could not read the picture back from the GPU".into(),
            ));
        }
    }
    let data = slice
        .get_mapped_range()
        .map_err(|e| surface_error(format!("could not read the picture back: {e}")))?;
    let mut pixels = Vec::with_capacity((w * h * 4) as usize);
    for y in 0..h {
        let start = (y * row) as usize;
        pixels.extend_from_slice(&data[start..start + (w * 4) as usize]);
    }
    drop(data);
    buffer.unmap();
    let file = std::fs::File::create(out)
        .map_err(|e| surface_error(format!("cannot write {}: {e}", out.display())))?;
    let mut enc = png::Encoder::new(std::io::BufWriter::new(file), w, h);
    enc.set_color(png::ColorType::Rgba);
    enc.set_depth(png::BitDepth::Eight);
    enc.write_header()
        .and_then(|mut wr| wr.write_image_data(&pixels))
        .map_err(|e| surface_error(format!("cannot write {}: {e}", out.display())))
}
