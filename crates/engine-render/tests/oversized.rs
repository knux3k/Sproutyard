//! What a frame cannot draw never ends a running game (decision 0773): images the GPU cannot
//! hold are refused with the file's name, or halved in a model, and a frame with something
//! missing still draws the rest. Skips without a GPU adapter unless SPROUTYARD_REQUIRE_GPU=1.

use engine_core::{Severity, Sim, default_registry};
use engine_render::assets::{MAX_TEXTURE_SIDE, encode_png, load_model};
use engine_render::{Gpu, Offscreen, Problems, Renderer, extract};
use std::path::Path;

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

fn strip(width: u32) -> Vec<u8> {
    encode_png(width, 1, &vec![255; width as usize * 4])
}

const PLACE: &str = r#""Transform":{"translation":{"x":0,"y":0,"z":0},"rotation":{"x":0,"y":0,"z":0,"w":1},"scale":{"x":1,"y":1,"z":1}}"#;

/// A camera, a white sprite and an entity with `extra`.
fn sim(extra: &str) -> Sim {
    let text = format!(
        r#"{{"format":"marionette.scene","version":1,"resources":{{}},"entities":[
        {{"id":1,"components":{{"Camera":{{"projection":{{"Perspective":{{"fov_y_degrees":60,"near":0.1,"far":100}}}},"clear_color":{{"r":0,"g":0,"b":0,"a":1}}}},{}}}}},
        {{"id":2,"components":{{"Sprite":{{"image":"builtin:white","size":{{"x":1,"y":1}},"layer":0,"color":{{"r":1,"g":1,"b":1,"a":1}}}},{PLACE}}}}},
        {{"id":3,"components":{{{extra},{PLACE}}}}}]}}"#,
        PLACE.replace(r#""z":0},"rotation""#, r#""z":5},"rotation""#)
    );
    Sim::from_text(&text, None, default_registry(), 1).unwrap()
}

/// The diagnostics of one prepared frame, and the pixels when the frame is drawn anyway.
fn draw(gpu: &Gpu, dir: &Path, sim: &Sim) -> Vec<engine_core::Diagnostic> {
    let mut off = Offscreen::new(gpu, 64, 64, 1, dir.to_path_buf());
    let frame = extract(&sim.world);
    let found = off.renderer.prepare(&frame);
    // Drawn as a running game does: whatever failed is left out.
    let format = wgpu::TextureFormat::Rgba8UnormSrgb;
    let mut live = Renderer::new(&gpu.device, &gpu.queue, format, 1, dir.to_path_buf());
    let size = wgpu::Extent3d {
        width: 64,
        height: 64,
        depth_or_array_layers: 1,
    };
    let texture = |format, usage| {
        gpu.device
            .create_texture(&wgpu::TextureDescriptor {
                label: None,
                size,
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format,
                usage,
                view_formats: &[],
            })
            .create_view(&Default::default())
    };
    let color = texture(format, wgpu::TextureUsages::RENDER_ATTACHMENT);
    let depth = texture(
        engine_render::renderer::DEPTH_FORMAT,
        wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
    );
    let mut problems = Problems::default();
    problems.sift(Vec::new()).unwrap();
    let told = problems.sift(live.prepare(&frame)).unwrap();
    assert_eq!(told.len(), found.len());
    let mut encoder = gpu.device.create_command_encoder(&Default::default());
    let target = engine_render::renderer::Target {
        color: &color,
        resolve: None,
        depth: &depth,
        width: 64,
        height: 64,
    };
    let stats = live.render(&frame, &frame.cameras[0].view(1.0), &target, &mut encoder);
    gpu.queue.submit([encoder.finish()]);
    gpu.device.poll(wgpu::PollType::wait_indefinitely()).unwrap();
    assert!(stats.draw_calls > 0, "the rest of the frame is drawn");
    found
}

#[test]
fn an_image_too_wide_for_a_texture_is_refused_and_the_rest_drawn() {
    let Some(gpu) = gpu() else { return };
    let dir = tempfile("oversized");
    std::fs::write(dir.join("wide.png"), strip(MAX_TEXTURE_SIDE + 1)).unwrap();
    for extra in [
        r#""Sprite":{"image":"wide.png","size":{"x":1,"y":1},"layer":1,"color":{"r":1,"g":1,"b":1,"a":1}}"#,
        r#""UiNode":{"anchor":"Center","layer":0,"offset":{"x":0,"y":0},"size":{"x":9,"y":9}},"UiImage":{"image":"wide.png","color":{"r":1,"g":1,"b":1,"a":1}}"#,
        r#""Model":{"asset":"primitive:cube"},"MaterialTextures":{"base_color":"wide.png","emissive":"","metallic_roughness":"","normal":"","occlusion":"","offset":{"x":0,"y":0},"tiling":{"x":1,"y":1}}"#,
        r#""Sprite":{"image":"missing.png","size":{"x":1,"y":1},"layer":1,"color":{"r":1,"g":1,"b":1,"a":1}}"#,
        r#""Model":{"asset":"missing.glb"}"#,
    ] {
        let found = draw(&gpu, &dir, &sim(extra));
        assert!(!found.is_empty(), "{extra}");
        assert!(found.iter().all(|d| d.severity == Severity::Error));
        if extra.contains("wide") {
            assert!(found[0].message.contains("8193x1"), "{}", found[0].message);
            assert!(found[0].message.contains("max_size"), "{}", found[0].message);
        }
    }
    // The fix it names works.
    std::fs::write(dir.join("wide.png.import.json"), r#"{"max_size": 8192}"#).unwrap();
    assert!(draw(&gpu, &dir, &sim(r#""Sprite":{"image":"wide.png","size":{"x":1,"y":1},"layer":1,"color":{"r":1,"g":1,"b":1,"a":1}}"#)).is_empty());
    let _ = std::fs::remove_dir_all(&dir);
}

/// The environment's image is read once, not every frame, and says each time what is wrong.
#[test]
fn a_broken_environment_is_read_once() {
    let Some(gpu) = gpu() else { return };
    let dir = tempfile("broken-env");
    let path = dir.join("env.png");
    std::fs::write(&path, b"not an image").unwrap();
    let mut sim = sim(r#""Model":{"asset":"primitive:cube"}"#);
    sim.world.insert_resource(engine_core::spatial::Environment {
        background: true,
        image: "env.png".into(),
        intensity: 1.0,
    });
    let mut off = Offscreen::new(&gpu, 64, 64, 1, dir.to_path_buf());
    let frame = extract(&sim.world);
    let first = off.renderer.prepare(&frame);
    assert_eq!(first.len(), 1, "{first:?}");
    // Were it read again, the good image would be found.
    std::fs::write(&path, strip(2)).unwrap();
    assert_eq!(off.renderer.prepare(&frame), first);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_model_with_an_image_too_wide_is_drawn_with_it_halved() {
    let dir = tempfile("oversized-model");
    std::fs::write(dir.join("wide.png"), strip(MAX_TEXTURE_SIDE + 2)).unwrap();
    std::fs::write(dir.join("m.bin"), {
        let corners: [f32; 9] = [0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0];
        corners.iter().flat_map(|v| v.to_le_bytes()).collect::<Vec<u8>>()
    })
    .unwrap();
    std::fs::write(
        dir.join("m.gltf"),
        r#"{"asset":{"version":"2.0"},"scene":0,"scenes":[{"nodes":[0]}],"nodes":[{"mesh":0}],
        "meshes":[{"primitives":[{"attributes":{"POSITION":0},"material":0}]}],
        "materials":[{"pbrMetallicRoughness":{"baseColorTexture":{"index":0}}}],
        "textures":[{"source":0}],"images":[{"uri":"wide.png"}],
        "buffers":[{"uri":"m.bin","byteLength":36}],"bufferViews":[{"buffer":0,"byteLength":36}],
        "accessors":[{"bufferView":0,"componentType":5126,"count":3,"type":"VEC3","min":[0,0,0],"max":[1,1,0]}]}"#,
    )
    .unwrap();
    let model = load_model("m.gltf", &dir).unwrap();
    assert_eq!((model.images[0].width, model.images[0].height), (4097, 1));
    assert!(
        model.notes.iter().any(|n| n.contains("8194x1")),
        "{:?}",
        model.notes
    );
    if let Some(gpu) = gpu() {
        assert!(draw(&gpu, &dir, &sim(r#""Model":{"asset":"m.gltf"}"#)).is_empty());
    }
    let _ = std::fs::remove_dir_all(&dir);
}

fn tempfile(tag: &str) -> std::path::PathBuf {
    let d = std::env::temp_dir().join(format!("sproutyard-{tag}-{}", std::process::id()));
    std::fs::create_dir_all(&d).unwrap();
    d
}
