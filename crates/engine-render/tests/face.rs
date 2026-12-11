//! The window icon of a packaged game (SHP-3, decision 0614) is read from its PNG file.

use engine_render::face::window_icon;

#[test]
fn the_window_icon_reads_a_png_and_names_a_bad_file() {
    let tmp = engine_host::temp_dir("window-icon").unwrap();
    let rgba: Vec<u8> = (0..64 * 64)
        .flat_map(|i| [(i % 251) as u8, 20, 40, 255])
        .collect();
    let good = tmp.path().join("icon.png");
    std::fs::write(&good, engine_assets::encode_png(64, 64, &rgba)).unwrap();
    assert!(window_icon(&good).is_ok());

    let bad = tmp.path().join("bad.png");
    std::fs::write(&bad, b"not a png").unwrap();
    let e = window_icon(&bad).err().unwrap();
    assert!(e.contains("bad.png"), "{e}");
    assert!(
        window_icon(&tmp.path().join("missing.png"))
            .err()
            .unwrap()
            .contains("missing.png")
    );
}

/// Reads an `Rgba8Unorm` texture back as bytes.
fn read_back(gpu: &engine_render::gpu::Gpu, tex: &wgpu::Texture, w: u32, h: u32) -> Vec<u8> {
    let row = (w * 4).next_multiple_of(256);
    let buf = gpu.device.create_buffer(&wgpu::BufferDescriptor {
        label: None,
        size: u64::from(row * h),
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
    buf.slice(..)
        .map_async(wgpu::MapMode::Read, |r| assert!(r.is_ok()));
    gpu.device.poll(wgpu::PollType::wait_indefinitely()).unwrap();
    let data = buf.slice(..).get_mapped_range().unwrap();
    let mut out = Vec::new();
    for y in 0..h {
        out.extend_from_slice(&data[(y * row) as usize..(y * row + w * 4) as usize]);
    }
    out
}

/// The splash is centred, keeps its proportions and leaves black around it.
#[test]
fn the_splash_fits_the_window_over_black() {
    let gpu = match engine_render::gpu::Gpu::headless() {
        Ok(g) => g,
        Err(e) if std::env::var("SPROUTYARD_REQUIRE_GPU").as_deref() != Ok("1") => {
            eprintln!("skipped: no GPU adapter ({e:?})");
            return;
        }
        Err(e) => panic!("no GPU adapter: {e:?}"),
    };
    // A 2:1 red image in a 64x64 window: it fills the width and the middle half of the height.
    let img = engine_assets::Image {
        width: 8,
        height: 4,
        rgba: [255u8, 0, 0, 255].repeat(32),
        srgb: true,
    };
    let (w, h) = (64u32, 64u32);
    let tex = gpu.device.create_texture(&wgpu::TextureDescriptor {
        label: Some("target"),
        size: wgpu::Extent3d {
            width: w,
            height: h,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba8Unorm,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
    });
    let view = tex.create_view(&Default::default());
    engine_render::face::draw_into(&gpu, &view, wgpu::TextureFormat::Rgba8Unorm, (w, h), &img);
    let px = read_back(&gpu, &tex, w, h);
    let at = |x: u32, y: u32| &px[((y * w + x) * 4) as usize..][..4];
    assert_eq!(at(32, 32), [255, 0, 0, 255], "the middle shows the image");
    assert_eq!(at(1, 32), [255, 0, 0, 255], "it reaches the sides");
    assert_eq!(at(32, 4), [0, 0, 0, 255], "black above");
    assert_eq!(at(32, 59), [0, 0, 0, 255], "black below");
}
