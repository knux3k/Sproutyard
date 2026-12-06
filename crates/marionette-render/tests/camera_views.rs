//! Several cameras in one frame (decisions 0413 and 0414), checked on pixels: cameras in parts
//! of the window, a camera drawing an image that a model and screen UI show, and render
//! layers keeping a first-person weapon out of the wall it pokes into. GPU tests skip without
//! an adapter unless MARIONETTE_REQUIRE_GPU=1.

use marionette_core::{Sim, default_registry};
use marionette_render::{Gpu, Offscreen, extract};
use std::path::{Path, PathBuf};

const W: u32 = 320;
const H: u32 = 180;

fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn gpu() -> Option<Gpu> {
    match Gpu::headless() {
        Ok(g) => Some(g),
        Err(e) if std::env::var("MARIONETTE_REQUIRE_GPU").as_deref() != Ok("1") => {
            eprintln!("skipping GPU test: {e}");
            None
        }
        Err(e) => panic!("GPU required but unavailable: {e}"),
    }
}

fn scene_text(name: &str) -> String {
    std::fs::read_to_string(repo().join("examples").join(name)).unwrap()
}

fn sim_of(text: &str) -> Sim {
    let mut sim = Sim::from_text(text, None, default_registry(), 1).unwrap();
    sim.run(2);
    sim
}

/// Renders the world once on a new renderer, from `camera` (or as the scene says).
fn draw(gpu: &Gpu, off: &mut Offscreen, sim: &Sim, camera: Option<u64>) -> Vec<u8> {
    off.render(gpu, &extract(&sim.world), camera).unwrap();
    off.read_pixels(gpu).unwrap()
}

fn offscreen(gpu: &Gpu) -> Offscreen {
    Offscreen::new(gpu, W, H, 4, repo().join("examples"))
}

fn px(p: &[u8], x: u32, y: u32) -> [u8; 3] {
    let i = ((y * W + x) * 4) as usize;
    [p[i], p[i + 1], p[i + 2]]
}

/// Pixels in the rectangle where `keep` holds.
fn count(p: &[u8], (x0, y0, x1, y1): (u32, u32, u32, u32), keep: impl Fn([u8; 3]) -> bool) -> usize {
    (y0..y1)
        .flat_map(|y| (x0..x1).map(move |x| (x, y)))
        .filter(|&(x, y)| keep(px(p, x, y)))
        .count()
}

/// Channel `k` is well above the other two.
fn leads(c: [u8; 3], k: usize) -> bool {
    let c = c.map(i32::from);
    (0..3).all(|j| j == k || c[k] > c[j] + 40)
}

/// The weapon's dark grey metal.
fn weapon_grey(c: [u8; 3]) -> bool {
    let [r, g, b] = c.map(i32::from);
    r < 110 && g < 110 && b < 120 && (r - g).abs() < 20 && (b - r) < 30 && r > 15
}

/// The ids of the example scenes' cameras, as their ops files make them.
const RED: u64 = 2;
const BLUE: u64 = 3;
const MAP: u64 = 4;
const EYE: u64 = 2;
const ROOM_B: u64 = 4;

#[test]
fn two_cameras_share_the_window_and_each_has_its_own_hud() {
    let Some(gpu) = gpu() else { return };
    let sim = sim_of(&scene_text("cameras-split.scene.json"));
    let mut off = offscreen(&gpu);
    let both = draw(&gpu, &mut off, &sim, None);
    let costs = off.view_costs().to_vec();
    // The red player's camera on its own, on the whole image, for comparison.
    let red = draw(&gpu, &mut offscreen(&gpu), &sim, Some(RED));
    // Left half: red's view squeezed into half the width, so it differs from red on the whole
    // image; right half: blue's view, where the blue capsule stands.
    let blue_pixels = |p: &[u8], x0| {
        count(p, (x0, 40, x0 + W / 2, 140), |[r, g, b]| {
            b > 120 && r < 90 && g < 110
        })
    };
    let red_pixels = |p: &[u8], x0| {
        count(p, (x0, 40, x0 + W / 2, 140), |[r, g, b]| {
            r > 120 && g < 70 && b < 70
        })
    };
    assert!(red_pixels(&both, 0) > 20, "red player in the left view");
    assert!(blue_pixels(&both, W / 2) > 20, "blue player in the right view");
    assert_eq!(blue_pixels(&both, 0), 0, "the left view is the red camera's");
    assert_ne!(both, red);
    // One cost line per view: the two cameras, the window view placing them, the map image.
    let cameras: Vec<u64> = costs.iter().map(|c| c.camera).collect();
    assert_eq!(cameras, vec![RED, BLUE, 0, MAP], "{costs:?}");
    assert_eq!((costs[0].width, costs[0].height), (W / 2, H));
    assert_eq!((costs[2].width, costs[2].height), (W, H));
    assert_eq!((costs[3].width, costs[3].height), (128, 128));
    assert!(costs.iter().all(|c| c.draw_calls > 0), "{costs:?}");
    // The map camera sees the markers (layer 1); the players' cameras do not.
    assert!(costs[3].instances > costs[0].instances, "{costs:?}");
    assert_eq!(off.camera_textures(), (2, 1));
}

#[test]
fn a_camera_image_is_shown_on_a_model_from_the_first_frame() {
    let Some(gpu) = gpu() else { return };
    let text = scene_text("cameras-monitor.scene.json");
    let sim = sim_of(&text);
    let p = draw(&gpu, &mut offscreen(&gpu), &sim, None);
    // Room B's red, green and blue blocks on the monitor (left part of the image).
    let monitor = (40, 50, 150, 110);
    let red = count(&p, monitor, |c| leads(c, 0));
    let green = count(&p, monitor, |c| leads(c, 1));
    let blue = count(&p, monitor, |c| leads(c, 2));
    assert!(
        red > 10 && green > 10 && blue > 10,
        "red {red}, green {green}, blue {blue}"
    );
    // Without the camera image the screen shows no room B.
    let plain = text.replace("\"image\": \"room-b\"", "\"image\": \"other\"");
    let p = draw(&gpu, &mut offscreen(&gpu), &sim_of(&plain), None);
    assert_eq!(count(&p, monitor, |c| leads(c, 0)), 0);
}

#[test]
fn a_weapon_on_its_own_layer_does_not_clip_into_the_wall() {
    let Some(gpu) = gpu() else { return };
    let text = scene_text("cameras-monitor.scene.json");
    let layered = draw(&gpu, &mut offscreen(&gpu), &sim_of(&text), None);
    // The same weapon in the world's layer: the door post hides the part inside it.
    let mut scene: serde_json::Value = serde_json::from_str(&text).unwrap();
    for e in scene["entities"].as_array_mut().unwrap() {
        if e["name"].as_str().is_some_and(|n| n.starts_with("weapon")) {
            e["components"]["RenderLayers"]["mask"] = 1.into();
        }
    }
    let in_world = draw(&gpu, &mut offscreen(&gpu), &sim_of(&scene.to_string()), None);
    // The eye camera alone (layer 0) does not see the weapon at all.
    let eye = draw(&gpu, &mut offscreen(&gpu), &sim_of(&text), Some(EYE));
    let differs = |a: &[u8], b: &[u8], x: u32, y: u32| {
        let (a, b) = (px(a, x, y), px(b, x, y));
        (0..3)
            .map(|k| (i32::from(a[k]) - i32::from(b[k])).abs())
            .sum::<i32>()
            > 60
    };
    let all = (0..H).flat_map(|y| (0..W).map(move |x| (x, y)));
    // Where the two differ, the layered image shows the weapon and the other the post.
    let hidden: Vec<(u32, u32)> = all
        .clone()
        .filter(|&(x, y)| differs(&layered, &in_world, x, y))
        .collect();
    let grey = hidden
        .iter()
        .filter(|&&(x, y)| weapon_grey(px(&layered, x, y)))
        .count();
    assert!(
        hidden.len() > 50,
        "{} pixels of weapon hidden in the post",
        hidden.len()
    );
    assert!(
        grey * 2 > hidden.len(),
        "{grey} of {} are the weapon",
        hidden.len()
    );
    // The weapon is drawn only through its own camera.
    let weapon_px = all.filter(|&(x, y)| differs(&layered, &eye, x, y)).count();
    assert!(weapon_px > hidden.len(), "{weapon_px} pixels of weapon in all");
}

#[test]
fn one_camera_takes_the_path_it_took_before() {
    let Some(gpu) = gpu() else { return };
    let mut off = offscreen(&gpu);
    let sim = sim_of(&scene_text("showcase.scene.json"));
    let stats = off.render(&gpu, &extract(&sim.world), None).unwrap();
    assert!(off.view_costs().is_empty());
    assert_eq!(off.camera_textures(), (0, 0));
    assert_eq!(stats.views, 1);
    // After a frame of several cameras, a frame of one gives every camera texture back.
    let split = sim_of(&scene_text("cameras-split.scene.json"));
    off.render(&gpu, &extract(&split.world), None).unwrap();
    assert_eq!(off.camera_textures(), (2, 1));
    let again = off.render(&gpu, &extract(&sim.world), None).unwrap();
    assert_eq!(off.camera_textures(), (0, 0));
    assert_eq!(again, stats, "the same frame costs the same");
}

#[test]
fn a_camera_image_camera_is_not_the_window_camera_and_drawing_changes_no_state() {
    let Some(gpu) = gpu() else { return };
    // A camera that only draws its image is passed over for the window, even with the lowest id.
    let mut sim = sim_of(&scene_text("cameras-monitor.scene.json"));
    let mut frame = extract(&sim.world);
    assert!(frame.is_target_camera(ROOM_B));
    let pick =
        |f: &marionette_render::FrameData| marionette_render::gpu::pick_camera(f, None).unwrap().entity;
    assert_eq!(pick(&frame), EYE);
    let mut eye_image = frame.camera_targets[0].clone();
    eye_image.entity = EYE;
    frame.camera_targets.push(eye_image);
    assert_eq!(pick(&frame), EYE + 1);
    let before = sim.state_hash();
    let mut off = offscreen(&gpu);
    for _ in 0..3 {
        sim.run(1);
        let h = sim.state_hash();
        off.render(&gpu, &extract(&sim.world), None).unwrap();
        assert_eq!(sim.state_hash(), h);
    }
    assert_ne!(sim.state_hash(), before, "the scene ran on");
}
