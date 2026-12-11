//! Occlusion culling (decision 0418, roadmap FRM-6). GPU tests: they skip (pass with a note)
//! when no GPU adapter exists, unless SPROUTYARD_REQUIRE_GPU=1 is set.
//!
//! A building of 3 x 3 rooms with doorways and a box field in every room; a camera walks a
//! recorded path through the middle room. With `OcclusionCulling` every frame is pixel-equal to
//! the frame without it, and under a third of the instances are drawn.

use engine_core::{Sim, default_registry};
use engine_render::{Gpu, Offscreen, extract};
use glam::{Mat4, Quat, Vec3};
use std::path::{Path, PathBuf};
use std::time::Instant;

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

/// One scene entity: a primitive at `pos` sized `size`, with a color.
fn piece(id: &mut u32, shape: &str, pos: Vec3, size: Vec3, rgb: [f32; 3]) -> String {
    *id += 1;
    format!(
        r#", {{"id": {id}, "name": "p{id}", "components": {{
        "Model": {{"asset": "primitive:{shape}"}},
        "Material": {{"base_color": {{"r": {}, "g": {}, "b": {}, "a": 1}}, "metallic": 0, "roughness": 0.8}},
        "Transform": {{"translation": {{"x": {}, "y": {}, "z": {}}}, "rotation": {{"x": 0, "y": 0, "z": 0, "w": 1}}, "scale": {{"x": {}, "y": {}, "z": {}}}}}}}}}"#,
        rgb[0], rgb[1], rgb[2], pos.x, pos.y, pos.z, size.x, size.y, size.z
    )
}

/// Room side, wall height and thickness, doorway width and height (meters).
const ROOM: f32 = 10.0;
const HEIGHT: f32 = 4.0;
const THICK: f32 = 0.3;
const DOOR_W: f32 = 1.6;
const DOOR_H: f32 = 2.5;

/// The building: outer walls, inner walls with a doorway per room side, a floor, a 4 x 4 field
/// of boxes and balls in each room, a sun with shadows. `extra_resources` is appended.
fn building(extra_resources: &str) -> Sim {
    let mut id = 1;
    let mut e = String::new();
    let wall = [0.75, 0.72, 0.68];
    let half = 1.5 * ROOM;
    e += &piece(
        &mut id,
        "cube",
        Vec3::new(0.0, -0.1, 0.0),
        Vec3::new(2.0 * half + 1.0, 0.2, 2.0 * half + 1.0),
        [0.5, 0.5, 0.5],
    );
    for s in [-1.0, 1.0] {
        e += &piece(
            &mut id,
            "cube",
            Vec3::new(0.0, HEIGHT / 2.0, s * half),
            Vec3::new(2.0 * half + THICK, HEIGHT, THICK),
            wall,
        );
        e += &piece(
            &mut id,
            "cube",
            Vec3::new(s * half, HEIGHT / 2.0, 0.0),
            Vec3::new(THICK, HEIGHT, 2.0 * half + THICK),
            wall,
        );
    }
    // Inner walls on the lines x = +-5 and z = +-5, one segment per room with a doorway.
    let side = (ROOM - DOOR_W) / 2.0;
    for line in [-0.5 * ROOM, 0.5 * ROOM] {
        for row in [-ROOM, 0.0, ROOM] {
            for along_x in [false, true] {
                let at = |a: f32, y: f32| {
                    if along_x {
                        Vec3::new(row + a, y, line)
                    } else {
                        Vec3::new(line, y, row + a)
                    }
                };
                let size = |len: f32, h: f32| {
                    if along_x {
                        Vec3::new(len, h, THICK)
                    } else {
                        Vec3::new(THICK, h, len)
                    }
                };
                let off = DOOR_W / 2.0 + side / 2.0;
                e += &piece(&mut id, "cube", at(-off, HEIGHT / 2.0), size(side, HEIGHT), wall);
                e += &piece(&mut id, "cube", at(off, HEIGHT / 2.0), size(side, HEIGHT), wall);
                e += &piece(
                    &mut id,
                    "cube",
                    at(0.0, (DOOR_H + HEIGHT) / 2.0),
                    size(DOOR_W, HEIGHT - DOOR_H),
                    wall,
                );
            }
        }
    }
    for rx in -1..=1 {
        for rz in -1..=1 {
            for k in 0..16 {
                let (gx, gz) = ((k % 4) as f32, (k / 4) as f32);
                let p = Vec3::new(
                    rx as f32 * ROOM + (gx - 1.5) * 2.0 + 0.3,
                    0.4 + 0.2 * (k % 3) as f32,
                    rz as f32 * ROOM + (gz - 1.5) * 2.0 - 0.2,
                );
                let shape = if k % 2 == 0 { "cube" } else { "sphere" };
                let rgb = [
                    0.2 + 0.25 * (rx + 1) as f32,
                    0.3 + 0.2 * (rz + 1) as f32,
                    0.2 + 0.05 * k as f32,
                ];
                e += &piece(&mut id, shape, p, Vec3::splat(0.6 + 0.1 * (k % 4) as f32), rgb);
            }
        }
    }
    let text = format!(
        r#"{{"format": "marionette.scene", "version": 1,
        "resources": {{
          "AmbientLight": {{"color": {{"r": 1, "g": 1, "b": 1, "a": 1}}, "intensity": 0.25}},
          "Shadows": {{"distance": 30.0, "resolution": 1024, "softness": 1.0}} {extra_resources} }},
        "entities": [
          {{"id": 1, "name": "camera", "components": {{
            "Camera": {{"clear_color": {{"r": 0.4, "g": 0.6, "b": 0.9, "a": 1}},
              "projection": {{"Perspective": {{"far": 200.0, "fov_y_degrees": 70.0, "near": 0.1}}}}}},
            "Transform": {{"translation": {{"x": 0, "y": 1.7, "z": 0}}, "rotation": {{"x": 0, "y": 0, "z": 0, "w": 1}}, "scale": {{"x": 1, "y": 1, "z": 1}}}}}}}},
          {{"id": 900, "name": "sun", "components": {{"DirectionalLight": {{"color": {{"r": 1, "g": 0.95, "b": 0.9, "a": 1}}, "direction": {{"x": -0.5, "y": -1, "z": -0.3}}, "illuminance": 2.5}}}}}}
          {e}
        ]}}"#
    );
    Sim::from_text(&text, None, default_registry(), 1).unwrap()
}

/// The recorded camera path: a walk round the middle room, turning a full circle, sometimes
/// looking straight through a doorway, then up close to a wall and over the walls.
fn path() -> Vec<Mat4> {
    let mut out = Vec::new();
    for k in 0..24 {
        let t = k as f32 / 24.0;
        let yaw = t * std::f32::consts::TAU;
        let pos = Vec3::new(2.5 * (yaw * 2.0).cos(), 1.7, 2.5 * (yaw * 2.0).sin());
        out.push(Mat4::from_rotation_translation(
            Quat::from_rotation_y(yaw) * Quat::from_rotation_x(-0.08),
            pos,
        ));
    }
    // Straight down the middle row through two doorways, and nose to a wall.
    out.push(Mat4::from_rotation_translation(
        Quat::IDENTITY,
        Vec3::new(0.0, 1.5, 4.0),
    ));
    out.push(Mat4::from_rotation_translation(
        Quat::from_rotation_y(0.3),
        Vec3::new(4.5, 1.7, 0.0),
    ));
    out
}

/// Settings of the tests: 128 pixels wide, occluders from a tenth of the screen, 64 at most.
const ON: &str = r#", "OcclusionCulling": {"resolution": 128, "min_size": 0.1, "max_occluders": 64}"#;

/// Decision 0418: along the path, every frame with occlusion culling is pixel-equal to the
/// frame without it, at most a third of the instances are drawn, and occluded instances that
/// can throw a shadow into the view are still drawn into the shadow maps.
#[test]
fn a_building_interior_draws_under_a_third_and_every_frame_is_unchanged() {
    let Some(gpu) = gpu() else { return };
    let sim = building(ON);
    let base = extract(&sim.world);
    assert!(base.occlusion.is_some(), "the resource reaches the frame");
    let mut off = Offscreen::new(&gpu, 320, 180, 4, repo().join("examples"));
    let mut worst = 0.0f32;
    for (k, cam) in path().iter().enumerate() {
        let mut frame = base.clone();
        frame.cameras[0].world = *cam;
        frame.occlusion = None;
        let plain_stats = off.render(&gpu, &frame, None).unwrap();
        let plain = off.read_pixels(&gpu).unwrap();
        frame.occlusion = base.occlusion;
        let stats = off.render(&gpu, &frame, None).unwrap();
        let culled = off.read_pixels(&gpu).unwrap();
        let differ = plain
            .chunks(4)
            .zip(culled.chunks(4))
            .filter(|(a, b)| a != b)
            .count();
        assert_eq!(differ, 0, "frame {k}: {differ} pixels changed; {stats:?}");
        let total = stats.instances + stats.culled;
        assert_eq!(total, plain_stats.instances + plain_stats.culled, "frame {k}");
        assert_eq!(plain_stats.occluded, 0);
        assert!(stats.occluded > 0, "frame {k}: nothing occluded; {stats:?}");
        // Occluded casters stay in the shadow maps.
        assert_eq!(stats.shadow_instances, plain_stats.shadow_instances, "frame {k}");
        let share = stats.instances as f32 / total as f32;
        worst = worst.max(share);
        eprintln!(
            "frame {k:2}: drawn {:3} of {total} ({:4.1}%), frustum only {:3}, occluded {:3}",
            stats.instances,
            share * 100.0,
            plain_stats.instances,
            stats.occluded
        );
        assert!(share < 1.0 / 3.0, "frame {k}: {share}");
    }
    eprintln!("worst share drawn: {:.1}%", worst * 100.0);
}

/// Decision 0418: occlusion culling is presentation only. The state hash is the same with the
/// resource and without it; and a frame without `OcclusionCulling` draws as before.
#[test]
fn occlusion_culling_leaves_the_simulation_alone() {
    let mut with = building(ON);
    let mut without = building("");
    with.run(30);
    without.run(30);
    // The resource is in the saved state, so compare the hash of what the tick computed by
    // removing it first.
    with.world
        .remove_resource::<engine_core::spatial::OcclusionCulling>();
    assert_eq!(with.state_hash(), without.state_hash());
    assert!(extract(&without.world).occlusion.is_none());
}

/// Release-mode measurement for the decision record, interleaving frames with and without
/// occlusion culling along the path: the whole frame (recording plus the software GPU, median
/// over rounds) at two sizes, and the CPU work culling adds on its own (the depth images and
/// one box test per instance in view, as the renderer does it, timed through the public API).
/// `cargo test --release -p engine-render --test occlusion -- --ignored --nocapture`.
#[test]
#[ignore = "measurement; run by hand in release"]
fn measure_occlusion_cost_and_saving() {
    let Some(gpu) = gpu() else { return };
    let sim = building(ON);
    let base = extract(&sim.world);
    let cams = path();
    let median = |v: &mut Vec<f64>| {
        v.sort_by(f64::total_cmp);
        v[v.len() / 2]
    };
    for (w, h) in [(320, 180), (1280, 720)] {
        let mut off = Offscreen::new(&gpu, w, h, 4, repo().join("examples"));
        let (mut t_off, mut t_on) = (Vec::new(), Vec::new());
        for round in 0..6 {
            for cam in &cams {
                for on in [false, true] {
                    let mut frame = base.clone();
                    frame.cameras[0].world = *cam;
                    frame.occlusion = if on { base.occlusion } else { None };
                    let t = Instant::now();
                    off.render(&gpu, &frame, None).unwrap();
                    let _ = off.read_pixels(&gpu).unwrap();
                    if round > 0 {
                        let ms = t.elapsed().as_secs_f64() * 1e3;
                        if on { t_on.push(ms) } else { t_off.push(ms) }
                    }
                }
            }
        }
        eprintln!(
            "{w}x{h}: frame median off {:.2} ms, on {:.2} ms",
            median(&mut t_off),
            median(&mut t_on)
        );
    }
    // The CPU part: every wall and the floor as occluders (the renderer draws at most 64), and
    // a box test for every instance, per path frame.
    let (pos, idx) = cube_mesh();
    let shape = engine_render::occlusion::Shape::from_mesh(&pos, &idx).unwrap();
    let placed: Vec<Mat4> = base.meshes.iter().map(|m| m.world).collect();
    let mut clip = engine_render::occlusion::Clip::default();
    let mut spent = Vec::new();
    for _ in 0..20 {
        for cam in &cams {
            let proj =
                glam::camera::rh::proj::directx::perspective(70f32.to_radians(), 16.0 / 9.0, 0.1, 200.0);
            let vp = proj * cam.inverse();
            let t = Instant::now();
            let mut map = engine_render::occlusion::DepthMap::new(vp, &proj, 128);
            for m in placed.iter().take(41) {
                map.draw(&shape, m, false, &mut clip);
            }
            map.finish();
            let hidden = placed
                .iter()
                .filter(|m| {
                    map.hides_box(&engine_render::occlusion::box_corners(
                        Vec3::splat(-0.5),
                        Vec3::splat(0.5),
                        m,
                    ))
                })
                .count();
            spent.push(t.elapsed().as_secs_f64() * 1e3);
            assert!(hidden < placed.len());
        }
    }
    eprintln!("culling CPU work per frame: median {:.3} ms", median(&mut spent));
}

/// A unit cube as `primitive:cube` makes it: 24 vertices, 12 triangles, outward faces
/// counter-clockwise.
fn cube_mesh() -> (Vec<[f32; 3]>, Vec<u32>) {
    let mut pos = Vec::new();
    let mut idx = Vec::new();
    let faces = [
        (Vec3::X, Vec3::Y, Vec3::Z),
        (Vec3::NEG_X, Vec3::Y, Vec3::NEG_Z),
        (Vec3::Y, Vec3::Z, Vec3::X),
        (Vec3::NEG_Y, Vec3::Z, Vec3::NEG_X),
        (Vec3::Z, Vec3::X, Vec3::Y),
        (Vec3::NEG_Z, Vec3::NEG_X, Vec3::Y),
    ];
    for (n, u, v) in faces {
        let base = pos.len() as u32;
        for (su, sv) in [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)] {
            pos.push((0.5 * (n + u * su + v * sv)).to_array());
        }
        idx.extend_from_slice(&[base, base + 1, base + 2, base, base + 2, base + 3]);
    }
    (pos, idx)
}
