//! The engine's start card (decision 0940) drawn on a GPU: the picture over the frame, its
//! fade in from the ground colour, its fade out to the game, and the clear a headset layer
//! uses. Reads `SPROUTYARD_REQUIRE_GPU`: with it set to 1 a machine without a GPU fails.

use engine_render::title_card::{CardLook, CardPicture};

const W: u32 = 320;
const H: u32 = 180;

fn gpu() -> Option<engine_render::gpu::Gpu> {
    match engine_render::gpu::Gpu::headless() {
        Ok(g) => Some(g),
        Err(e) if std::env::var("SPROUTYARD_REQUIRE_GPU").as_deref() != Ok("1") => {
            eprintln!("skipped: no GPU adapter ({e:?})");
            None
        }
        Err(e) => panic!("no GPU adapter: {e:?}"),
    }
}

/// A plain (not sRGB) target, so the bytes read back are the bytes drawn.
fn target(gpu: &engine_render::gpu::Gpu) -> wgpu::Texture {
    gpu.device.create_texture(&wgpu::TextureDescriptor {
        label: Some("target"),
        size: wgpu::Extent3d {
            width: W,
            height: H,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba8Unorm,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
    })
}

/// Fills the target with the "game" (red), lays the card over it with `look`, reads it back.
fn draw(gpu: &engine_render::gpu::Gpu, card: &CardPicture, look: CardLook, clear: bool) -> Vec<u8> {
    let tex = target(gpu);
    let view = tex.create_view(&Default::default());
    let mut enc = gpu.device.create_command_encoder(&Default::default());
    {
        let _game = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("game"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: &view,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color::RED),
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: None,
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
    }
    card.draw(&gpu.queue, &mut enc, &view, look, clear);
    gpu.queue.submit([enc.finish()]);
    read_back(gpu, &tex)
}

fn read_back(gpu: &engine_render::gpu::Gpu, tex: &wgpu::Texture) -> Vec<u8> {
    let row = (W * 4).next_multiple_of(256);
    let buf = gpu.device.create_buffer(&wgpu::BufferDescriptor {
        label: None,
        size: u64::from(row * H),
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    let mut enc = gpu.device.create_command_encoder(&Default::default());
    enc.copy_texture_to_buffer(
        tex.as_image_copy(),
        wgpu::TexelCopyBufferInfo {
            buffer: &buf,
            layout: wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(row),
                rows_per_image: Some(H),
            },
        },
        wgpu::Extent3d {
            width: W,
            height: H,
            depth_or_array_layers: 1,
        },
    );
    gpu.queue.submit([enc.finish()]);
    buf.slice(..)
        .map_async(wgpu::MapMode::Read, |r| assert!(r.is_ok()));
    gpu.device.poll(wgpu::PollType::wait_indefinitely()).unwrap();
    let data = buf.slice(..).get_mapped_range().unwrap();
    let mut out = Vec::new();
    for y in 0..H {
        out.extend_from_slice(&data[(y * row) as usize..(y * row + W * 4) as usize]);
    }
    out
}

fn at(px: &[u8], x: u32, y: u32) -> [u8; 3] {
    let i = ((y * W + x) * 4) as usize;
    [px[i], px[i + 1], px[i + 2]]
}

fn close(a: [u8; 3], b: [u8; 3]) -> bool {
    a.iter().zip(b).all(|(x, y)| x.abs_diff(y) <= 2)
}

#[test]
fn the_card_covers_the_game_and_fades_both_ways() {
    let Some(gpu) = gpu() else { return };
    let card = CardPicture::new(&gpu.device, &gpu.queue, wgpu::TextureFormat::Rgba8Unorm, (W, H)).unwrap();
    assert_eq!(card.size(), (W, H));
    let painted = engine_assets::card_image::paint(W, H, engine_core::brand::NAME).unwrap();
    let ground = engine_assets::card_image::GROUND;
    // The stem's middle, a quarter of the way down the card.
    let stem = (W / 2, H * 295 / 720);
    let want_stem = {
        let i = ((stem.1 * W + stem.0) * 4) as usize;
        [painted.rgba[i], painted.rgba[i + 1], painted.rgba[i + 2]]
    };
    assert_ne!(want_stem, ground, "the stem is drawn in the picture");

    let full = draw(
        &gpu,
        &card,
        CardLook {
            content: 1.0,
            cover: 1.0,
        },
        false,
    );
    assert!(close(at(&full, 2, 2), ground), "{:?}", at(&full, 2, 2));
    assert!(
        close(at(&full, stem.0, stem.1), want_stem),
        "{:?}",
        at(&full, stem.0, stem.1)
    );
    if let Ok(out) = std::env::var("SPROUTYARD_CARD_SHOT") {
        std::fs::write(out, engine_assets::encode_png(W, H, &full)).unwrap();
    }

    // Fading in: only the ground, and still none of the game.
    let start = draw(
        &gpu,
        &card,
        CardLook {
            content: 0.0,
            cover: 1.0,
        },
        false,
    );
    assert!(close(at(&start, stem.0, stem.1), ground));
    assert!(close(at(&start, 2, 2), ground));

    // Fading out: half the game shows through.
    let half = draw(
        &gpu,
        &card,
        CardLook {
            content: 1.0,
            cover: 0.5,
        },
        false,
    );
    let mid = [
        ((255 + u32::from(ground[0])) / 2) as u8,
        (u32::from(ground[1]) / 2) as u8,
        (u32::from(ground[2]) / 2) as u8,
    ];
    assert!(close(at(&half, 2, 2), mid), "{:?} vs {mid:?}", at(&half, 2, 2));

    // Gone: the game as it was.
    let gone = draw(
        &gpu,
        &card,
        CardLook {
            content: 1.0,
            cover: 0.0,
        },
        false,
    );
    assert_eq!(at(&gone, 2, 2), [255, 0, 0]);

    // A headset layer is cleared first: the fade goes to black, not to what was there.
    let layer = draw(
        &gpu,
        &card,
        CardLook {
            content: 1.0,
            cover: 0.0,
        },
        true,
    );
    assert_eq!(at(&layer, 2, 2), [0, 0, 0]);
}
