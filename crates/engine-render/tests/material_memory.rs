//! Material caches that keep what frames draw and nothing more (decision 0774): surface
//! textures past the cache's limit load once, unused ones go, and a game shader whose
//! parameters move does not pile up a material per frame. GPU tests skip without an adapter
//! unless SPROUTYARD_REQUIRE_GPU=1.

use engine_core::shader::{GameShaders, ShaderMaterial};
use engine_core::{Sim, default_registry};
use engine_render::extract::FrameData;
use engine_render::{Gpu, GpuObjects, Offscreen, extract};
use std::path::{Path, PathBuf};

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

/// A folder of `count` tiny images `0.png`, `1.png`, ... removed when dropped.
struct Images(PathBuf);

impl Images {
    fn new(name: &str, count: usize) -> Self {
        let dir = std::env::temp_dir().join(format!("material-memory-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let png = std::fs::read(repo.join("examples/assets/lantern-16.png")).unwrap();
        for i in 0..count {
            std::fs::write(dir.join(format!("{i}.png")), &png).unwrap();
        }
        Self(dir)
    }
}

impl Drop for Images {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// A camera and `count` cubes; cube `i` has the texture `<i>.png`.
fn cubes(count: usize) -> Sim {
    let place = |z: f32| {
        format!(
            r#""Transform": {{"translation": {{"x": 0, "y": 0, "z": {z}}}, "rotation": {{"x": 0, "y": 0, "z": 0, "w": 1}}, "scale": {{"x": 1, "y": 1, "z": 1}}}}"#
        )
    };
    let mut text = format!(
        r#"{{"format": "marionette.scene", "version": 1, "entities": [
          {{"id": 1, "components": {{
            "Camera": {{"clear_color": {{"r": 0, "g": 0, "b": 0, "a": 1}},
              "projection": {{"Orthographic": {{"height": 4.0, "near": 0.1, "far": 20.0}}}}}}, {}}}}}"#,
        place(6.0)
    );
    for i in 0..count {
        text += &format!(
            r#", {{"id": {}, "components": {{"Model": {{"asset": "primitive:cube"}}, {},
                "MaterialTextures": {{"base_color": "{i}.png", "normal": "", "metallic_roughness": "", "emissive": "", "occlusion": "", "tiling": {{"x": 1, "y": 1}}, "offset": {{"x": 0, "y": 0}}}}}}}}"#,
            10 + i,
            place(0.0)
        );
    }
    text += "]}";
    Sim::from_text(&text, None, default_registry(), 1).unwrap()
}

/// Draws `frame` and returns the GPU objects left once the GPU is done with it.
fn draw(gpu: &Gpu, off: &mut Offscreen, frame: &FrameData) -> Option<GpuObjects> {
    off.render(gpu, frame, None).unwrap();
    gpu.device.poll(wgpu::PollType::wait_indefinitely()).unwrap();
    gpu.live_objects()
}

#[test]
fn a_frame_with_more_textures_than_the_limit_loads_each_once() {
    let Some(gpu) = gpu() else { return };
    let images = Images::new("many-textures", 300);
    let mut off = Offscreen::new(&gpu, 64, 64, 1, images.0.clone());
    let frame = extract(&cubes(300).world);
    draw(&gpu, &mut off, &frame);
    // With the files gone, loading one again fails the draw.
    for i in 0..300 {
        std::fs::remove_file(images.0.join(format!("{i}.png"))).unwrap();
    }
    for _ in 0..40 {
        draw(&gpu, &mut off, &frame);
    }
}

#[test]
fn textures_no_frame_draws_any_more_are_let_go() {
    let Some(gpu) = gpu() else { return };
    let images = Images::new("changing-textures", 700);
    let mut off = Offscreen::new(&gpu, 64, 64, 1, images.0.clone());
    let mut frame = extract(&cubes(1).world);
    let mut most = 0;
    for i in 0..700 {
        frame.surfaces[0].textures.as_mut().unwrap().base_color = format!("{i}.png");
        let Some(now) = draw(&gpu, &mut off, &frame) else {
            return;
        };
        most = most.max(now.textures);
    }
    assert!(most < 400, "{most} textures alive");
}

#[test]
fn a_moving_shader_parameter_does_not_pile_up_materials() {
    let Some(gpu) = gpu() else { return };
    let mut sim = cubes(1);
    sim.world
        .get_resource_or_insert_with(GameShaders::default)
        .set(
            "glow",
            "fn surface(s: ptr<function, Surface>, i: SurfaceIn) {\n    (*s).base_color = vec4<f32>(game.params[0].x, 0.0, 0.0, 1.0);\n}\n",
        );
    let cube = sim
        .world
        .query_filtered::<bevy_ecs::entity::Entity, bevy_ecs::query::With<engine_core::spatial::Model>>()
        .single(&sim.world)
        .unwrap();
    sim.world
        .entity_mut(cube)
        .remove::<engine_core::spatial::MaterialTextures>();
    let mut off = Offscreen::new(&gpu, 64, 64, 1, PathBuf::new());
    let mut counts = Vec::new();
    for i in 0..600 {
        sim.world.entity_mut(cube).insert(ShaderMaterial {
            shader: "glow".into(),
            params: vec![i as f32 / 600.0],
            ..Default::default()
        });
        let Some(now) = draw(&gpu, &mut off, &extract(&sim.world)) else {
            return;
        };
        counts.push(now);
    }
    let (early, late) = (counts[10], counts[599]);
    assert!(
        late.bind_groups < early.bind_groups + 200 && late.buffers < early.buffers + 200,
        "{early:?} at frame 10, {late:?} at frame 600"
    );
}
