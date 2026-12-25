//! GPU tests of the headset's eye drawing (decision 0906): both eyes in one pass, into a
//! two-layer image or copied into an image per eye, must give each eye the same picture as a
//! pass per eye, with the headset's asymmetric projections. They draw the same code the
//! OpenXR loop does (`EyeImages`) into plain textures, so no runtime is needed. They skip
//! (pass with a note) without a GPU adapter, unless SPROUTYARD_REQUIRE_GPU=1, and without
//! multiview.
//!
//! `measure_one_pass_against_a_pass_per_eye` (ignored) times both ways at a headset size.

use engine_core::{Sim, default_registry};
use engine_openxr::{EyeImages, Stereo, projection};
use engine_render::compare::{REFERENCE_THRESHOLD, diff};
use engine_render::extract::{FrameData, View};
use engine_render::gpu::pick_camera;
use engine_render::renderer::{DEPTH_FORMAT, RenderStats, Renderer, Target};
use engine_render::{Gpu, extract};
use openxr as xr;
use std::path::{Path, PathBuf};

const FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8UnormSrgb;
const IPD: f32 = 0.064;

fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn gpu() -> Option<Gpu> {
    match Gpu::headless() {
        Ok(g) => Some(g),
        Err(e) if std::env::var("SPROUTYARD_REQUIRE_GPU").as_deref() != Ok("1") => {
            eprintln!("skipping GPU test: {e}");
            None
        }
        Err(e) => panic!("GPU required but unavailable: {e}"),
    }
}

fn sim(scene: &str, ticks: u64) -> Sim {
    let text = std::fs::read_to_string(repo().join("examples").join(scene)).unwrap();
    sim_from(serde_json::from_str(&text).unwrap(), ticks)
}

/// A busy scene: the lighting example (shadows, fog, lamps) with a `side` by `side` grid of
/// shapes and models (cut-out leaves, see-through glass) in eight materials around it, many
/// outside the view.
fn busy(side: i32) -> Sim {
    let text = std::fs::read_to_string(repo().join("examples/lighting.scene.json")).unwrap();
    let mut json: serde_json::Value = serde_json::from_str(&text).unwrap();
    let shapes = [
        "primitive:cube",
        "primitive:sphere",
        "primitive:cylinder",
        "primitive:cone",
        "primitive:capsule",
        "assets/fence.glb",
        "assets/gem.glb",
        "assets/house.glb",
        "assets/lamp.glb",
        "assets/leaves.glb",
        "assets/material-ball.glb",
        "assets/glass.glb",
    ];
    let list = json["entities"].as_array_mut().unwrap();
    for i in 0..side * side {
        let (x, z) = (
            (i % side - side / 2) as f32 * 1.6,
            (i / side - side / 2) as f32 * 1.6,
        );
        let k = i as usize;
        list.push(serde_json::json!({
            "id": 10_000 + i,
            "name": "shape",
            "components": {
                "Model": {"asset": shapes[k % shapes.len()]},
                "Material": {
                    "base_color": {"r": 0.2 + 0.1 * (k % 8) as f32, "g": 0.5, "b": 0.9 - 0.1 * (k % 8) as f32, "a": 1.0},
                    "metallic": 0.0,
                    "roughness": 0.3 + 0.08 * (k % 8) as f32
                },
                "Transform": {
                    "translation": {"x": x, "y": 0.4, "z": z},
                    "rotation": {"x": 0.0, "y": 0.0, "z": 0.0, "w": 1.0},
                    "scale": {"x": 0.6, "y": 0.6, "z": 0.6}
                }
            }
        }));
    }
    sim_from(json, 1)
}

fn sim_from(mut json: serde_json::Value, ticks: u64) -> Sim {
    for e in json["entities"].as_array_mut().unwrap() {
        if let Some(c) = e["components"].as_object_mut() {
            c.remove("Animator");
            c.remove("Script");
        }
    }
    let mut sim = Sim::from_text(&json.to_string(), None, default_registry(), 1).unwrap();
    sim.run(ticks);
    sim
}

/// The scene camera's two eyes as a headset sees them: `IPD` apart, each with the wider half
/// of its view on the outside (an asymmetric frustum), through the OpenXR loop's projection.
fn eye_views(frame: &FrameData) -> [View; 2] {
    let cam = pick_camera(frame, None).unwrap();
    let base = cam.view(1.0);
    let (near, far) = match cam.camera.projection {
        engine_core::spatial::Projection::Perspective { near, far, .. } => (near, far),
        engine_core::spatial::Projection::Orthographic { near, far, .. } => (near.max(0.01), far),
    };
    let eye = |side: f32| {
        let fov = xr::Fovf {
            angle_left: if side < 0.0 { -0.85 } else { -0.7 },
            angle_right: if side < 0.0 { 0.7 } else { 0.85 },
            angle_up: 0.75,
            angle_down: -0.8,
        };
        let view = glam::Mat4::from_translation(glam::Vec3::new(-side * IPD * 0.5, 0.0, 0.0)) * base.view;
        View {
            view,
            proj: projection(&fov, near, far),
            eye: view.inverse().w_axis.truncate(),
            clear: base.clear,
        }
    };
    [eye(-1.0), eye(1.0)]
}

/// Stand-ins for the runtime's images: one two-layer image, or one image per eye.
fn runtime_images(gpu: &Gpu, stereo: Stereo, (w, h): (u32, u32)) -> Vec<Vec<wgpu::Texture>> {
    let make = |layers| {
        gpu.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("runtime image"),
            size: wgpu::Extent3d {
                width: w,
                height: h,
                depth_or_array_layers: layers,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: FORMAT,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                | wgpu::TextureUsages::COPY_SRC
                | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        })
    };
    match stereo {
        Stereo::ArrayImage => vec![vec![make(2)]],
        _ => vec![vec![make(1)], vec![make(1)]],
    }
}

fn read(gpu: &Gpu, texture: &wgpu::Texture, layer: u32) -> Vec<u8> {
    let (w, h) = (texture.width(), texture.height());
    let padded = (w * 4).div_ceil(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT) * wgpu::COPY_BYTES_PER_ROW_ALIGNMENT;
    let buffer = gpu.device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("read eye"),
        size: (padded * h) as u64,
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    let mut encoder = gpu.device.create_command_encoder(&Default::default());
    encoder.copy_texture_to_buffer(
        wgpu::TexelCopyTextureInfo {
            texture,
            mip_level: 0,
            origin: wgpu::Origin3d { x: 0, y: 0, z: layer },
            aspect: wgpu::TextureAspect::All,
        },
        wgpu::TexelCopyBufferInfo {
            buffer: &buffer,
            layout: wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(padded),
                rows_per_image: Some(h),
            },
        },
        wgpu::Extent3d {
            width: w,
            height: h,
            depth_or_array_layers: 1,
        },
    );
    gpu.queue.submit([encoder.finish()]);
    buffer.slice(..).map_async(wgpu::MapMode::Read, |r| r.unwrap());
    gpu.device.poll(wgpu::PollType::wait_indefinitely()).unwrap();
    let data = buffer.slice(..).get_mapped_range().unwrap();
    let mut out = Vec::with_capacity((w * h * 4) as usize);
    for row in data.chunks(padded as usize) {
        out.extend_from_slice(&row[..(w * 4) as usize]);
    }
    out
}

/// A camera shot's own target (decision 0286), drawn after the eyes.
struct Shot {
    color: wgpu::Texture,
    color_view: wgpu::TextureView,
    msaa: wgpu::TextureView,
    depth: wgpu::TextureView,
}

impl Shot {
    fn new(gpu: &Gpu, (w, h): (u32, u32)) -> Self {
        let make = |format, samples, usage| {
            gpu.device.create_texture(&wgpu::TextureDescriptor {
                label: Some("shot"),
                size: wgpu::Extent3d {
                    width: w,
                    height: h,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: samples,
                dimension: wgpu::TextureDimension::D2,
                format,
                usage,
                view_formats: &[],
            })
        };
        let attach = wgpu::TextureUsages::RENDER_ATTACHMENT;
        let color = make(FORMAT, 1, attach | wgpu::TextureUsages::COPY_SRC);
        Self {
            color_view: color.create_view(&Default::default()),
            color,
            msaa: make(FORMAT, 4, attach).create_view(&Default::default()),
            depth: make(DEPTH_FORMAT, 4, attach).create_view(&Default::default()),
        }
    }

    fn target(&self) -> Target<'_> {
        Target {
            color: &self.msaa,
            resolve: Some(&self.color_view),
            depth: &self.depth,
            width: self.color.width(),
            height: self.color.height(),
        }
    }
}

struct Drawn {
    eyes: [Vec<u8>; 2],
    shot: Option<Vec<u8>>,
    stats: RenderStats,
    one_pass: bool,
}

/// Both eyes (and a camera shot when `shot`) drawn `stereo`'s way at `size`, 4x MSAA.
/// `None` when the device cannot draw that way.
fn draw(gpu: &Gpu, sim: &Sim, stereo: Stereo, size: (u32, u32), shot: bool) -> Option<Drawn> {
    let mut renderer = Renderer::new(&gpu.device, &gpu.queue, FORMAT, 4, repo().join("examples"));
    if stereo != Stereo::PerEye && !renderer.single_pass_stereo() {
        return None;
    }
    let eyes = EyeImages::new(
        &gpu.device,
        size,
        (FORMAT, 4),
        stereo,
        runtime_images(gpu, stereo, size),
    );
    let shot_target = shot.then(|| Shot::new(gpu, (size.0 / 2, size.1 / 2)));
    let frame = extract(&sim.world);
    let views = eye_views(&frame);
    let mut last = None;
    // Twice: models stream in on the first frame.
    for _ in 0..2 {
        renderer.prepare(&frame);
        let shots: Vec<(View, Target)> = shot_target
            .iter()
            .map(|s| (pick_camera(&frame, None).unwrap().view(2.0), s.target()))
            .collect();
        let pairs: Vec<(View, &Target)> = shots.iter().map(|(v, t)| (*v, t)).collect();
        let mut encoder = gpu.device.create_command_encoder(&Default::default());
        last = eyes.draw(&mut renderer, &frame, (views, [0, 0]), &pairs, &mut encoder);
        gpu.queue.submit([encoder.finish()]);
        gpu.device.poll(wgpu::PollType::wait_indefinitely()).unwrap();
        renderer.finish_loading();
    }
    let (stats, one_pass) = last.unwrap();
    let images = eyes.images();
    let eyes = match stereo {
        Stereo::ArrayImage => [read(gpu, &images[0][0], 0), read(gpu, &images[0][0], 1)],
        _ => [read(gpu, &images[0][0], 0), read(gpu, &images[1][0], 0)],
    };
    Some(Drawn {
        eyes,
        shot: shot_target.map(|s| read(gpu, &s.color, 0)),
        stats,
        one_pass,
    })
}

/// Each eye (and the shot) of `one` against `two`, within the stereo tests' tolerance.
fn same(scene: &str, two: &Drawn, one: &Drawn) {
    for e in 0..2 {
        let d = diff(&two.eyes[e], &one.eyes[e], REFERENCE_THRESHOLD);
        eprintln!("{scene} eye {e}: {d:?}");
        assert!(d.max <= 2, "{scene}: eye {e} differs in one pass: {d:?}");
    }
    assert_ne!(
        two.eyes[0], two.eyes[1],
        "{scene}: the eyes see the scene from two places"
    );
    if let (Some(a), Some(b)) = (&two.shot, &one.shot) {
        let d = diff(a, b, REFERENCE_THRESHOLD);
        eprintln!("{scene} shot: {d:?}");
        assert!(d.max <= 2, "{scene}: the camera shot differs: {d:?}");
    }
}

fn compare(scene: &str, ticks: u64, shot: bool) -> Option<(Drawn, Drawn, Drawn)> {
    compare_sim(scene, sim(scene, ticks), shot)
}

fn compare_sim(scene: &str, sim: Sim, shot: bool) -> Option<(Drawn, Drawn, Drawn)> {
    let gpu = gpu()?;
    let size = (160, 176);
    let two = draw(&gpu, &sim, Stereo::PerEye, size, shot).unwrap();
    let Some(one) = draw(&gpu, &sim, Stereo::ArrayImage, size, shot) else {
        eprintln!("skipping: no multiview on {}", gpu.describe());
        return None;
    };
    let copied = draw(&gpu, &sim, Stereo::Copied, size, shot).unwrap();
    same(scene, &two, &one);
    same(scene, &two, &copied);
    eprintln!(
        "{scene}: pass per eye {:?} / one pass {:?} / copied {:?}",
        two.stats, one.stats, copied.stats
    );
    Some((two, one, copied))
}

/// Shadows, textures, cut-outs and see-through models: one pass into a two-layer image or
/// copied into an image per eye, each eye as with a pass per eye and every draw recorded once.
#[test]
fn one_pass_gives_each_eye_the_picture_of_a_pass_per_eye() {
    let Some((two, one, copied)) = compare("materials.scene.json", 1, false) else {
        return;
    };
    assert!(!two.one_pass);
    assert!(one.one_pass && copied.one_pass);
    assert_eq!((two.stats.views, one.stats.views), (2, 1));
    assert!(
        one.stats.draw_calls < two.stats.draw_calls,
        "{} vs {}",
        one.stats.draw_calls,
        two.stats.draw_calls
    );
    // Culling keeps what either eye sees (the union of both frusta).
    assert_eq!(one.stats.instances, two.stats.instances);
    assert_eq!(one.stats.culled, two.stats.culled);
}

/// Many shapes, some seen by one eye only and many by neither: one pass culls against both
/// eyes (the union of the two frusta), so each eye keeps everything it sees.
#[test]
fn one_pass_keeps_what_either_eye_sees() {
    let Some((two, one, _)) = compare_sim("busy", busy(16), false) else {
        return;
    };
    assert!(one.one_pass);
    assert!(two.stats.culled > 0, "{:?}", two.stats);
    assert_eq!(
        (one.stats.instances, one.stats.culled),
        (two.stats.instances, two.stats.culled)
    );
}

/// A camera shot after the eyes gets its own pass and leaves the eyes in one.
#[test]
fn a_camera_shot_keeps_the_eyes_in_one_pass() {
    let Some((two, one, _)) = compare("materials.scene.json", 1, true) else {
        return;
    };
    assert!(one.one_pass);
    assert_eq!((two.stats.views, one.stats.views), (3, 2));
}

/// A frame one pass does not cover (bloom) draws a pass per eye in every way, the same.
#[test]
fn bloom_draws_a_pass_per_eye_in_every_way() {
    let Some((_, one, copied)) = compare("particles.scene.json", 60, false) else {
        return;
    };
    assert!(!one.one_pass && !copied.one_pass);
    assert_eq!(one.stats.views, 2);
}

fn median_spread(v: &mut [f64]) -> (f64, f64, f64) {
    v.sort_by(f64::total_cmp);
    let at = |q: f64| v[((v.len() - 1) as f64 * q).round() as usize];
    (at(0.5), at(0.1), at(0.9))
}

/// Times both ways at a headset size (`SPROUTYARD_XR_BENCH_SIZE`, default 1440 per eye side)
/// with 4x MSAA on `SPROUTYARD_XR_BENCH_SCENE` (default `busy`: [`busy`] with 1600 shapes):
/// CPU time to prepare and record a frame, and the GPU time of the main pass(es) from the
/// pass timer. Prints median and the 10th to 90th percentile. A measurement, not a check.
#[test]
#[ignore]
fn measure_one_pass_against_a_pass_per_eye() {
    let Some(gpu) = gpu() else {
        return;
    };
    let scene = std::env::var("SPROUTYARD_XR_BENCH_SCENE").unwrap_or("busy".into());
    let side: u32 = std::env::var("SPROUTYARD_XR_BENCH_SIZE")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(1440);
    let frames: usize = std::env::var("SPROUTYARD_XR_BENCH_FRAMES")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(60);
    let sim = if scene == "busy" { busy(40) } else { sim(&scene, 1) };
    let frame = extract(&sim.world);
    let views = eye_views(&frame);
    for stereo in [
        Stereo::PerEye,
        Stereo::ArrayImage,
        Stereo::PerEye,
        Stereo::ArrayImage,
    ] {
        let mut renderer = Renderer::new(&gpu.device, &gpu.queue, FORMAT, 4, repo().join("examples"));
        if !renderer.set_pass_timing(true) {
            eprintln!("no pass timer on {}", gpu.describe());
        }
        let size = (side, side);
        let eyes = EyeImages::new(
            &gpu.device,
            size,
            (FORMAT, 4),
            stereo,
            runtime_images(&gpu, stereo, size),
        );
        let (mut cpu, mut main) = (Vec::new(), Vec::new());
        let mut stats = None;
        for f in 0..frames + 5 {
            let started = std::time::Instant::now();
            renderer.prepare(&frame);
            let mut encoder = gpu.device.create_command_encoder(&Default::default());
            stats = eyes.draw(&mut renderer, &frame, (views, [0, 0]), &[], &mut encoder);
            let cmd = encoder.finish();
            let record = started.elapsed().as_secs_f64() * 1000.0;
            gpu.queue.submit([cmd]);
            gpu.device.poll(wgpu::PollType::wait_indefinitely()).unwrap();
            renderer.finish_loading();
            let passes = renderer.pass_times().unwrap_or_default();
            // The first frames load models and make pipelines.
            if f >= 5 {
                cpu.push(record);
                main.push(
                    passes
                        .iter()
                        .filter(|(n, _)| n.starts_with("main"))
                        .map(|(_, ms)| ms)
                        .sum(),
                );
            }
        }
        let (c, c10, c90) = median_spread(&mut cpu);
        let (g, g10, g90) = median_spread(&mut main);
        eprintln!(
            "{scene} {side}x{side} x2 msaa4 {:?}: cpu prepare+record {c:.3} ms (p10 {c10:.3}, p90 {c90:.3}); \
             gpu main pass(es) {g:.3} ms (p10 {g10:.3}, p90 {g90:.3}); {frames} frames; {stats:?}",
            stereo.name()
        );
    }
}
