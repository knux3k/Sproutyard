//! Decision 0905: putting a draw's instances near to far must not change which of two
//! surfaces on the same plane wins the depth test. Floor tiles that overlap, a quad on a
//! wall and two kit boxes whose tops coincide are instances of one mesh with their own
//! `Tint`; at equal depth the depth test keeps the first drawn, so frame order decides. The
//! camera moves in small steps and every picture must be the one frame order draws. GPU
//! test: it skips without a GPU unless SPROUTYARD_REQUIRE_GPU=1.

use engine_core::{Sim, default_registry};
use engine_render::{Gpu, Offscreen, extract};
use glam::Vec3;
use serde_json::{Value, json};
use std::collections::BTreeMap;

const W: u32 = 256;
const H: u32 = 192;
const STEPS: usize = 40;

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

/// Pieces, each with its own hue: eight hues 45 degrees apart.
const PIECES: usize = 8;

/// Hue `k` of [`PIECES`] at the brightness the test lights it with, as linear RGB.
fn colour(k: usize) -> [f32; 3] {
    let h = k as f32 * 6.0 / PIECES as f32;
    let x = 1.0 - (h % 2.0 - 1.0).abs();
    let [r, g, b] = match h as u32 {
        0 => [1.0, x, 0.0],
        1 => [x, 1.0, 0.0],
        2 => [0.0, 1.0, x],
        3 => [0.0, x, 1.0],
        4 => [x, 0.0, 1.0],
        _ => [1.0, 0.0, x],
    };
    [r, g, b].map(|c| 0.05 + 0.45 * c)
}

/// A pixel's hue in sixths of a turn (0 to 6).
fn hue(px: &[u8]) -> f32 {
    let [r, g, b] = [px[0], px[1], px[2]].map(f32::from);
    let (max, min) = (r.max(g).max(b), r.min(g).min(b));
    let d = (max - min).max(1.0);
    let h = if max == r {
        (g - b) / d
    } else if max == g {
        (b - r) / d + 2.0
    } else {
        (r - g) / d + 4.0
    };
    h.rem_euclid(6.0)
}

fn piece(id: u64, asset: &str, at: [f32; 3], rot: [f32; 4], scale: [f32; 3], colour: usize) -> Value {
    let [r, g, b] = self::colour(colour);
    json!({"id": id, "name": format!("piece {id}"), "components": {
        "Model": {"asset": asset},
        "Tint": {"color": {"r": r, "g": g, "b": b, "a": 1.0}},
        "Transform": {"translation": {"x": at[0], "y": at[1], "z": at[2]},
            "rotation": {"x": rot[0], "y": rot[1], "z": rot[2], "w": rot[3]},
            "scale": {"x": scale[0], "y": scale[1], "z": scale[2]}}}})
}

fn scene() -> String {
    let flat = [0.0, 0.0, 0.0, 1.0];
    // A quarter turn about x: the plane's normal +y becomes +z, a wall facing the camera.
    let s = std::f32::consts::FRAC_1_SQRT_2;
    let wall = [s, 0.0, 0.0, s];
    let mut entities = vec![
        json!({"id": 1, "name": "camera", "components": {
            "Camera": {"clear_color": {"r": 0.0, "g": 0.0, "b": 0.0, "a": 1.0},
                "projection": {"Perspective": {"fov_y_degrees": 50.0, "near": 0.1, "far": 100.0}}},
            "Transform": {"translation": {"x": 0, "y": 6, "z": 10}, "rotation": {"x": 0, "y": 0, "z": 0, "w": 1}, "scale": {"x": 1, "y": 1, "z": 1}}}}),
        json!({"id": 2, "name": "sun", "components": {
            "DirectionalLight": {"color": {"r": 1, "g": 1, "b": 1, "a": 1},
                "direction": {"x": -0.3, "y": -0.8, "z": -0.5}, "illuminance": 1.0},
            "Transform": {"translation": {"x": 0, "y": 0, "z": 0}, "rotation": {"x": 0, "y": 0, "z": 0, "w": 1}, "scale": {"x": 1, "y": 1, "z": 1}}}}),
    ];
    // Overlapping floor tiles, all at y = 0.
    entities.push(piece(
        10,
        "primitive:plane",
        [0.0, 0.0, 0.0],
        flat,
        [4.0, 1.0, 4.0],
        0,
    ));
    entities.push(piece(
        11,
        "primitive:plane",
        [1.6, 0.0, 0.9],
        flat,
        [4.0, 1.0, 4.0],
        1,
    ));
    entities.push(piece(
        12,
        "primitive:plane",
        [-1.3, 0.0, 1.1],
        flat,
        [4.0, 1.0, 4.0],
        2,
    ));
    entities.push(piece(
        13,
        "primitive:plane",
        [0.5, 0.0, -1.4],
        flat,
        [4.0, 1.0, 4.0],
        3,
    ));
    // A wall and a smaller quad on it, like a decal.
    entities.push(piece(
        14,
        "primitive:plane",
        [0.0, 2.0, -3.0],
        wall,
        [6.0, 1.0, 4.0],
        4,
    ));
    entities.push(piece(
        15,
        "primitive:plane",
        [1.0, 2.5, -3.0],
        wall,
        [1.5, 1.0, 1.5],
        5,
    ));
    // Kit boxes whose tops coincide: the small one inside the large one.
    entities.push(piece(
        16,
        "primitive:cube",
        [-4.0, 0.5, -1.0],
        flat,
        [2.0, 1.0, 2.0],
        6,
    ));
    entities.push(piece(
        17,
        "primitive:cube",
        [-4.2, 0.75, -0.8],
        flat,
        [1.0, 0.5, 1.0],
        7,
    ));
    json!({"format": "marionette.scene", "version": 1, "resources": {}, "entities": entities}).to_string()
}

/// The piece whose hue the pixel is nearest to (lighting changes brightness, not hue).
fn class(px: &[u8]) -> usize {
    let step = 6.0 / PIECES as f32;
    (hue(px) / step).round() as usize % PIECES
}

/// Which piece wins each pair's overlap: the majority over the pixels where frame order
/// decides (those `tie` marks), keyed by the two pieces frame order and its reverse show.
fn winners(img: &[u8], main: &[u8], rev: &[u8], tie: &[bool]) -> BTreeMap<(usize, usize), usize> {
    let mut votes: BTreeMap<(usize, usize), [u32; PIECES]> = BTreeMap::new();
    for (p, _) in tie.iter().enumerate().filter(|(_, t)| **t) {
        let px = p * 4..p * 4 + 4;
        let (a, b) = (class(&main[px.clone()]), class(&rev[px.clone()]));
        let key = (a.min(b), a.max(b));
        votes.entry(key).or_insert([0; PIECES])[class(&img[px])] += 1;
    }
    votes
        .into_iter()
        .map(|(k, v)| (k, (0..v.len()).max_by_key(|&i| v[i]).unwrap_or(0)))
        .collect()
}

/// Frames (after the first) in which some overlap's winner differs from the frame before.
fn swaps(history: &[BTreeMap<(usize, usize), usize>]) -> usize {
    history
        .windows(2)
        .filter(|w| w[1].iter().any(|(k, v)| w[0].get(k).is_some_and(|u| u != v)))
        .count()
}

#[test]
fn coplanar_pieces_keep_their_winner_as_the_camera_moves() {
    let Some(gpu) = gpu() else {
        return;
    };
    let sim = Sim::from_text(&scene(), None, default_registry(), 1).unwrap();
    let base = extract(&sim.world);
    let mut off = Offscreen::new(&gpu, W, H, 4, std::env::temp_dir());
    let mut draw = |frame: &engine_render::FrameData, sorted: bool| {
        off.set_near_first(sorted);
        off.render(&gpu, frame, None).unwrap();
        off.read_pixels(&gpu).unwrap()
    };
    draw(&base, true);
    let (mut main_hist, mut sorted_hist) = (Vec::new(), Vec::new());
    let (mut differ_frames, mut most, mut tied) = (0, 0, 0);
    for step in 0..STEPS {
        // An orbit from -60 to +60 degrees, rising and closing in a little.
        let t = step as f32 / (STEPS - 1) as f32;
        let a = (-60.0 + 120.0 * t).to_radians();
        let (r, h) = (10.0 - 2.0 * t, 6.0 + 1.5 * t);
        let eye = Vec3::new(r * a.sin(), h, r * a.cos());
        let mut frame = base.clone();
        frame.cameras[0].world =
            glam::camera::rh::view::look_at_mat4(eye, Vec3::new(-0.5, 0.5, -0.5), Vec3::Y).inverse();
        let main = draw(&frame, false);
        let sorted = draw(&frame, true);
        let mut reversed = frame.clone();
        reversed.meshes.reverse();
        let rev = draw(&reversed, false);
        let tie: Vec<bool> = main.chunks(4).zip(rev.chunks(4)).map(|(a, b)| a != b).collect();
        tied += tie.iter().filter(|t| **t).count();
        let differ = main
            .chunks(4)
            .zip(sorted.chunks(4))
            .filter(|(a, b)| a != b)
            .count();
        if differ > 0 {
            differ_frames += 1;
            most = most.max(differ);
        }
        main_hist.push(winners(&main, &main, &rev, &tie));
        sorted_hist.push(winners(&sorted, &main, &rev, &tie));
    }
    let (main_swaps, sorted_swaps) = (swaps(&main_hist), swaps(&sorted_hist));
    eprintln!(
        "{STEPS} frames, {tied} pixels decided by order in all: frame order swaps a winner in \
         {main_swaps} frames, near to far in {sorted_swaps}; near to far differs from frame \
         order in {differ_frames} frames (at most {most} pixels)"
    );
    assert!(tied > 0, "the scene has no pixels where order decides");
    assert_eq!(main_swaps, 0, "frame order itself swapped a winner");
    assert_eq!(
        sorted_swaps, 0,
        "near to far swapped a winner as the camera moved"
    );
    assert_eq!(
        differ_frames, 0,
        "near to far drew another picture than frame order"
    );
}
