//! The eyes of a rig with a `ViewScale` (decision 0901): each eye's view matrix carries no
//! scale, so the near and far planes the camera's scale already moved out are in the same
//! units as the eye's depth, and a hand close to the eyes is drawn at every scale.

use super::*;
use engine_core::Module;
use engine_render::{Gpu, Offscreen};
use serde_json::json;
use std::sync::Arc;

/// Room height of the simulated head, metres.
const HEAD: f32 = 1.6;
/// How far in front of the eyes the hand is, in room metres.
const HAND: f32 = 0.15;
const W: u32 = 64;

/// A symmetric 90 degree field of view, as a simulated headset reports it.
fn fov() -> xr::Fovf {
    let a = std::f32::consts::FRAC_PI_4;
    xr::Fovf {
        angle_left: -a,
        angle_right: a,
        angle_up: a,
        angle_down: -a,
    }
}

/// The head's pose in the room: standing, looking ahead (-Z).
fn head_local() -> glam::Mat4 {
    glam::Mat4::from_translation(glam::Vec3::new(0.0, HEAD, 0.0))
}

fn place(x: f32, y: f32, z: f32, size: f32) -> serde_json::Value {
    json!({
        "translation": { "x": x, "y": y, "z": z },
        "rotation": { "x": 0.0, "y": 0.0, "z": 0.0, "w": 1.0 },
        "scale": { "x": size, "y": size, "z": size }
    })
}

/// A rig at `scale` with its head camera where the tracking puts it (the rig's scale on it,
/// as `engine-xr` inserts it) and a red hand `HAND` room metres in front of the eyes, the size
/// of a fist to the viewer. The camera's near plane is 0.05 m, its far plane 200 m.
fn rig(scale: f32) -> Sim {
    let s = scale;
    let scene = json!({ "format": "marionette.scene", "version": 1,
        "resources": { "AmbientLight": { "color": { "r": 1.0, "g": 1.0, "b": 1.0, "a": 1.0 }, "intensity": 1.0 } },
        "entities": [
        { "id": 1, "components": {
            "Transform": place(3.0, 0.0, -2.0, 1.0),
            "XrRig": { "height_offset": 0.0 },
            "ViewScale": { "scale": s } } },
        { "id": 2, "components": {
            "Camera": { "clear_color": { "r": 0.0, "g": 0.0, "b": 1.0, "a": 1.0 },
                "projection": { "Perspective": { "fov_y_degrees": 90.0, "near": 0.05, "far": 200.0 } } },
            "Transform": place(3.0, HEAD * s, -2.0, 1.0),
            "XrTracked": { "rig": 1, "source": "Head" },
            "ViewScale": { "scale": s } } },
        { "id": 3, "components": {
            "Model": { "asset": "primitive:cube" },
            "Material": { "base_color": { "r": 1.0, "g": 0.0, "b": 0.0, "a": 1.0 }, "metallic": 0.0, "roughness": 1.0 },
            "Transform": place(3.0, HEAD * s, -2.0 - HAND * s, 0.08 * s) } }
    ] });
    let modules: engine_core::Modules = Arc::new(vec![Box::new(engine_xr::XrModule) as Box<dyn Module>]);
    Sim::with_modules(&scene.to_string(), None, 1, modules, PathBuf::new()).unwrap()
}

/// The eye's view of the rig at `scale`, built as a headset frame builds it.
fn eye(sim: &mut Sim) -> (View, FrameData) {
    let frame = engine_render::extract(&sim.world);
    let cam = pick_camera(&frame, Some(2)).unwrap();
    let space = play_space(sim, cam.entity, &Pacer::new());
    (eye_view(&space, head_local(), &fov(), &cam), frame)
}

/// Depth (0 at the near plane, 1 at the far one) of world point `p` in `view`.
fn depth(view: &View, p: glam::Vec3) -> f32 {
    let c = view.proj * view.view * p.extend(1.0);
    c.z / c.w
}

#[test]
fn a_hand_close_to_the_eyes_is_inside_the_planes_at_every_scale() {
    for s in [1.0f32, 10.0, 200.0] {
        let mut sim = rig(s);
        let (view, _) = eye(&mut sim);
        let eye_at = glam::Vec3::new(3.0, HEAD * s, -2.0);
        assert!(
            view.eye.distance(eye_at) <= 1e-4 * s,
            "scale {s}: eye at {}",
            view.eye
        );
        // The eye's view space is in world metres, as a window camera's is.
        let unit = view.view.x_axis.truncate().length();
        assert!(
            (unit - 1.0).abs() < 1e-5,
            "scale {s}: view matrix scales by {unit}"
        );
        let hand = depth(&view, eye_at - glam::Vec3::Z * (HAND * s));
        assert!(hand > 0.0 && hand < 1.0, "scale {s}: hand at depth {hand}");
        // Far land the camera reaches (150 of its 200 m, times the scale) is not cut away.
        let land = depth(&view, eye_at - glam::Vec3::Z * (150.0 * s));
        assert!(land > 0.0 && land < 1.0, "scale {s}: land at depth {land}");
        // Closer than the near plane (0.05 m to the viewer) is still cut.
        let inside = depth(&view, eye_at - glam::Vec3::Z * (0.03 * s));
        assert!(inside < 0.0, "scale {s}: 3 cm at depth {inside}");
    }
}

/// The headset's eye and the window's view of the same camera put a point at the same depth,
/// so whatever reads depth or the view (fog, shadow cascades, light lists, detail levels)
/// sees the units it sees in a window.
#[test]
fn an_eye_sees_depth_as_the_window_does() {
    for s in [10.0f32, 200.0] {
        let mut sim = rig(s);
        let (view, frame) = eye(&mut sim);
        let window = pick_camera(&frame, Some(2)).unwrap().view(1.0);
        for d in [0.1f32, 0.15, 1.0, 40.0, 190.0] {
            let p = glam::Vec3::new(3.0, HEAD * s, -2.0 - d * s);
            let (a, b) = (depth(&view, p), depth(&window, p));
            assert!((a - b).abs() < 1e-4, "scale {s}, {d} m: eye {a}, window {b}");
            let (va, vb) = (view.view.transform_point3(p).z, window.view.transform_point3(p).z);
            assert!(
                (va - vb).abs() <= 1e-4 * s.max(d * s),
                "scale {s}, {d} m: view z {va} / {vb}"
            );
        }
    }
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

/// Drawn through the renderer: the middle of the eye's image is the red hand, not the blue
/// clear colour, at scale 1, 10 and 200.
#[test]
fn a_scaled_rig_draws_the_hand_in_front_of_its_eyes() {
    let Some(gpu) = gpu() else {
        return;
    };
    for s in [1.0f32, 10.0, 200.0] {
        let mut sim = rig(s);
        let (view, frame) = eye(&mut sim);
        let mut off = Offscreen::new(&gpu, W, W, 1, PathBuf::from("."));
        off.render_view(&gpu, &frame, view).unwrap();
        off.finish_loading();
        off.render_view(&gpu, &frame, view).unwrap();
        let px = off.read_pixels(&gpu).unwrap();
        let i = ((W / 2 * W + W / 2) * 4) as usize;
        let (r, b) = (px[i], px[i + 2]);
        eprintln!("scale {s}: middle pixel {:?}", &px[i..i + 4]);
        assert!(
            r > 100 && b < 60,
            "scale {s}: the hand is not drawn, middle pixel {:?}",
            &px[i..i + 4]
        );
    }
}
