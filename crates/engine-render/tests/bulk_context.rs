//! Bulk draw hooks see the frame: smooth-motion alpha and where the camera is (no GPU needed).

use bevy_ecs::world::World;
use engine_core::spatial::{
    BulkDraw, BulkDrawContext, BulkDrawHooks, QuadContext, QuadDrawHooks, QuadVertex, WorldQuads,
};
use engine_core::{Sim, default_registry};
use engine_render::{FrameData, extract, extract_at, extract_for};
use std::sync::Mutex;

static SEEN: Mutex<Option<BulkDrawContext>> = Mutex::new(None);

fn record(_world: &World, frame: &BulkDrawContext, _out: &mut Vec<BulkDraw>) {
    *SEEN.lock().unwrap() = Some(*frame);
}

const SCENE: &str = r#"{"format":"marionette.scene","version":1,"resources":{},"entities":[
 {"id":1,"name":"camera","components":{
  "Camera":{"clear_color":{"r":0,"g":0,"b":0,"a":1},"projection":{"Perspective":{"far":100.0,"fov_y_degrees":40.0,"near":0.1}}},
  "LookAt":{"target":{"x":0.0,"y":1.6,"z":0.0},"up":{"x":0.0,"y":1.0,"z":0.0}},
  "Transform":{"rotation":{"w":1.0,"x":0.0,"y":0.0,"z":0.0},"scale":{"x":1.0,"y":1.0,"z":1.0},"translation":{"x":3.0,"y":1.6,"z":0.0}}}}]}"#;

#[test]
fn hooks_get_alpha_eye_and_forward() {
    let mut sim = Sim::from_text(SCENE, None, default_registry(), 1).unwrap();
    BulkDrawHooks::add(&mut sim.world, record);
    extract_at(&sim.world, 0.25);
    let seen = SEEN.lock().unwrap().expect("hook ran");
    assert_eq!(seen.alpha, 0.25);
    let eye = seen.eye.expect("camera eye");
    assert!(
        (eye[0] - 3.0).abs() < 1e-5 && (eye[1] - 1.6).abs() < 1e-5 && eye[2].abs() < 1e-5,
        "{eye:?}"
    );
    // Looks at the origin column along -X.
    let f = seen.forward.expect("camera forward");
    assert!(
        (f[0] + 1.0).abs() < 1e-4 && f[1].abs() < 1e-4 && f[2].abs() < 1e-4,
        "{f:?}"
    );
}

/// Every kind of view hook writes the eye it was given into what it adds, so each test reads
/// its own frame (no shared static across tests).
fn bulk_eye(_world: &World, ctx: &BulkDrawContext, out: &mut Vec<BulkDraw>) {
    let e = ctx.eye.unwrap_or_default();
    out.push(BulkDraw {
        transforms: vec![[1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, e[0], e[1], e[2]]],
        ..BulkDraw::default()
    });
}

fn quad_eye(_world: &World, ctx: &QuadContext, out: &mut Vec<WorldQuads>) {
    out.push(WorldQuads {
        vertices: vec![QuadVertex {
            position: ctx.eye,
            uv: [0.0; 2],
            color: [1.0; 4],
        }],
        ..WorldQuads::default()
    });
}

/// `SCENE` with a second camera at x = 7, and `first_extra` added to the first camera.
fn two_cameras(first_extra: &str) -> Sim {
    let first = SCENE.replace(r#""Camera":"#, &format!(r#"{first_extra}"Camera":"#));
    let second = r#",{"id":2,"components":{
      "Camera":{"clear_color":{"r":0,"g":0,"b":0,"a":1},"projection":{"Perspective":{"far":100.0,"fov_y_degrees":40.0,"near":0.1}}},
      "Transform":{"rotation":{"w":1.0,"x":0.0,"y":0.0,"z":0.0},"scale":{"x":1.0,"y":1.0,"z":1.0},"translation":{"x":7.0,"y":1.6,"z":0.0}}}}]}"#;
    let text = format!("{}{second}", first.trim_end().strip_suffix("]}").unwrap());
    let mut sim = Sim::from_text(&text, None, default_registry(), 1).unwrap();
    BulkDrawHooks::add(&mut sim.world, bulk_eye);
    QuadDrawHooks::add(&mut sim.world, quad_eye);
    sim
}

fn eyes(frame: &FrameData) -> (f32, f32) {
    (
        frame.bulk[0].transforms[0][9],
        frame.quads[0].vertices[0].position[0],
    )
}

#[test]
fn hooks_get_the_eye_of_the_camera_the_frame_is_for() {
    let sim = two_cameras("");
    assert_eq!(eyes(&extract_for(&sim.world, Some(2))), (7.0, 7.0));
    assert_eq!(eyes(&extract_for(&sim.world, Some(1))), (3.0, 3.0));
    assert_eq!(eyes(&extract(&sim.world)), (3.0, 3.0));
}

/// Without a named camera the window is drawn from the first camera that has no
/// `CameraTarget`, so that is the eye.
#[test]
fn a_camera_that_draws_into_an_image_is_not_the_default_eye() {
    let sim = two_cameras(r#""CameraTarget":{"image":"mirror","width":64,"height":64},"#);
    assert_eq!(eyes(&extract(&sim.world)), (7.0, 7.0));
    assert_eq!(eyes(&extract_for(&sim.world, Some(1))), (3.0, 3.0));
}
