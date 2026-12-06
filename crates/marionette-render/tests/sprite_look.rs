//! Sprite basics (decisions 0442 and 0443, package TWO-2): flip, anchor, sort by Y,
//! nine-slice and pixel art, each checked on pixels. GPU tests: they skip without an adapter
//! unless MARIONETTE_REQUIRE_GPU=1.
//!
//! The stage: a 64 x 64 target, an orthographic camera 32 world units high, so one world unit
//! is two pixels and world (x, y) is pixel (32 + 2x, 32 - 2y).

use marionette_core::image::{GameImage, GameImages};
use marionette_core::{Sim, default_registry};
use marionette_render::{Gpu, Offscreen, extract};
use std::path::{Path, PathBuf};

const W: u32 = 64;
const H: u32 = 64;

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

/// A sprite entity: id, image, size, position, extra components as JSON text.
fn sprite(id: u64, image: &str, size: (f32, f32), at: (f32, f32), extra: &str) -> String {
    format!(
        r#"{{"id": {id}, "components": {{
            "Sprite": {{"image": "game:{image}", "size": {{"x": {}, "y": {}}}, "color": {{"r": 1, "g": 1, "b": 1, "a": 1}}, "layer": 0}},
            "Transform": {{"translation": {{"x": {}, "y": {}, "z": 0}}, "rotation": {{"x": 0, "y": 0, "z": 0, "w": 1}}, "scale": {{"x": 1, "y": 1, "z": 1}}}}
            {extra}}}}}"#,
        size.0, size.1, at.0, at.1
    )
}

fn stage(resources: &str, sprites: &[String]) -> Sim {
    let text = format!(
        r#"{{"format": "marionette.scene", "version": 1, "resources": {{{resources}}},
        "entities": [
          {{"id": 1, "name": "camera", "components": {{
            "Camera": {{"clear_color": {{"r": 0, "g": 0, "b": 0, "a": 1}},
              "projection": {{"Orthographic": {{"height": 32.0, "near": 0.1, "far": 100.0}}}}}},
            "Transform": {{"translation": {{"x": 0, "y": 0, "z": 10}}, "rotation": {{"x": 0, "y": 0, "z": 0, "w": 1}}, "scale": {{"x": 1, "y": 1, "z": 1}}}}}}}},
          {}
        ]}}"#,
        sprites.join(",\n")
    );
    Sim::from_text(&text, None, default_registry(), 1).unwrap()
}

/// An image from rows of texels (top row first), sampled with the default filter.
fn image(w: u32, h: u32, texel: impl Fn(u32, u32) -> [u8; 4]) -> GameImage {
    let mut rgba = Vec::with_capacity((w * h * 4) as usize);
    for y in 0..h {
        for x in 0..w {
            rgba.extend_from_slice(&texel(x, y));
        }
    }
    GameImage {
        width: w,
        height: h,
        rgba,
        nearest: false,
    }
}

fn draw(gpu: &Gpu, sim: &mut Sim, images: &[(&str, GameImage)]) -> Vec<u8> {
    let store = &mut sim.world.get_resource_or_insert_with(GameImages::default);
    for (name, img) in images {
        store.set(name, img.clone()).unwrap();
    }
    let mut off = Offscreen::new(gpu, W, H, 1, repo().join("examples"));
    off.render(gpu, &extract(&sim.world), None).unwrap();
    off.read_pixels(gpu).unwrap()
}

fn px(p: &[u8], x: u32, y: u32) -> [u8; 3] {
    let i = ((y * W + x) * 4) as usize;
    [p[i], p[i + 1], p[i + 2]]
}

const RED: [u8; 4] = [255, 0, 0, 255];
const GREEN: [u8; 4] = [0, 255, 0, 255];
const BLUE: [u8; 4] = [0, 0, 255, 255];

fn is(c: [u8; 3], want: [u8; 4]) -> bool {
    (0..3).all(|i| c[i].abs_diff(want[i]) <= 8)
}

#[test]
fn flip_mirrors_the_image() {
    let Some(gpu) = gpu() else { return };
    let halves = image(2, 1, |x, _| if x == 0 { RED } else { BLUE });
    let plain = draw(
        &gpu,
        &mut stage("", &[sprite(2, "h", (16.0, 8.0), (0.0, 0.0), "")]),
        &[("h", halves.clone())],
    );
    let flipped = draw(
        &gpu,
        &mut stage(
            "",
            &[sprite(
                2,
                "h",
                (16.0, 8.0),
                (0.0, 0.0),
                r#","SpriteFlip": {"x": true, "y": false}"#,
            )],
        ),
        &[("h", halves)],
    );
    // Pixel 20 is 6 world units left of centre, inside the left half.
    assert!(is(px(&plain, 20, 32), RED), "{:?}", px(&plain, 20, 32));
    assert!(is(px(&flipped, 20, 32), BLUE), "{:?}", px(&flipped, 20, 32));
    assert!(is(px(&flipped, 44, 32), RED), "{:?}", px(&flipped, 44, 32));
}

#[test]
fn anchor_puts_the_position_at_a_corner() {
    let Some(gpu) = gpu() else { return };
    let solid = image(1, 1, |_, _| GREEN);
    let p = draw(
        &gpu,
        &mut stage(
            "",
            &[sprite(
                2,
                "s",
                (8.0, 8.0),
                (0.0, 0.0),
                r#","SpriteAnchor": {"x": 0.0, "y": 0.0}"#,
            )],
        ),
        &[("s", solid)],
    );
    // The quad spans world 0..8 on both axes: pixels 32..48 right, 16..32 down.
    assert!(is(px(&p, 40, 24), GREEN), "{:?}", px(&p, 40, 24));
    assert!(is(px(&p, 24, 24), [0, 0, 0, 255]), "nothing left of the anchor");
    assert!(is(px(&p, 40, 40), [0, 0, 0, 255]), "nothing below the anchor");
}

#[test]
fn sort_by_y_draws_the_lower_sprite_on_top() {
    let Some(gpu) = gpu() else { return };
    let red = image(1, 1, |_, _| RED);
    let blue = image(1, 1, |_, _| BLUE);
    let pair = |extra: &str| {
        vec![
            // Red is lower on the screen but has the smaller id.
            sprite(2, "r", (8.0, 8.0), (0.0, 0.0), extra),
            sprite(3, "b", (8.0, 8.0), (0.0, 2.0), extra),
        ]
    };
    let images = [("r", red), ("b", blue)];
    let plain = draw(&gpu, &mut stage("", &pair("")), &images);
    let sorted = draw(
        &gpu,
        &mut stage("", &pair(r#","SpriteSort": {"by_y": true}"#)),
        &images,
    );
    assert!(is(px(&plain, 32, 30), BLUE), "id order: {:?}", px(&plain, 32, 30));
    assert!(is(px(&sorted, 32, 30), RED), "by Y: {:?}", px(&sorted, 32, 30));
}

#[test]
fn nine_slice_keeps_the_borders() {
    let Some(gpu) = gpu() else { return };
    // 6 x 6: a 2-texel red border around a green middle.
    let framed = image(6, 6, |x, y| {
        if (2..4).contains(&x) && (2..4).contains(&y) {
            GREEN
        } else {
            RED
        }
    });
    let slice = r#","SpriteSlice": {"left": 2, "right": 2, "top": 2, "bottom": 2, "pixels_per_unit": 1.0}"#;
    let wide = (24.0, 12.0);
    let plain = draw(
        &gpu,
        &mut stage("", &[sprite(2, "f", wide, (0.0, 0.0), "")]),
        &[("f", framed.clone())],
    );
    let sliced = draw(
        &gpu,
        &mut stage("", &[sprite(2, "f", wide, (0.0, 0.0), slice)]),
        &[("f", framed)],
    );
    // 7 units in from the left edge (pixel 22). Stretched, the border is 8 units wide, so it
    // is still mostly red there; sliced, the border is 2 units and the middle's 2 texels span
    // 20 units, so this is the centre of the first green texel.
    assert!(
        is(px(&plain, 16, 32), RED),
        "stretched border: {:?}",
        px(&plain, 16, 32)
    );
    let [r, _, _] = px(&plain, 22, 32);
    assert!(r > 150, "stretched, still blending with the border: {r}");
    assert!(is(px(&sliced, 22, 32), GREEN), "{:?}", px(&sliced, 22, 32));
    // The border itself: 1 unit in from the left edge.
    assert!(is(px(&sliced, 10, 32), RED), "{:?}", px(&sliced, 10, 32));
    // Top border, 1 unit below the top edge (y = 5): pixel row 22.
    assert!(is(px(&sliced, 32, 22), RED), "{:?}", px(&sliced, 32, 22));
}

/// A 4 x 4 image of 16 distinct colours.
fn texels() -> GameImage {
    image(4, 4, |x, y| {
        [
            40 + 60 * x as u8,
            40 + 60 * y as u8,
            220 - 30 * (x + y) as u8,
            255,
        ]
    })
}

/// The non-black box of a frame: (left, top, right, bottom), exclusive ends.
fn bounds(p: &[u8]) -> (u32, u32, u32, u32) {
    let (mut l, mut t, mut r, mut b) = (W, H, 0, 0);
    for y in 0..H {
        for x in 0..W {
            if px(p, x, y) != [0, 0, 0] {
                (l, t, r, b) = (l.min(x), t.min(y), r.max(x + 1), b.max(y + 1));
            }
        }
    }
    (l, t, r, b)
}

#[test]
fn pixel_art_gives_exact_texels_at_whole_scale() {
    let Some(gpu) = gpu() else { return };
    // 4 world units = 8 pixels: each texel covers 2 x 2 pixels. The position is off the pixel
    // grid on purpose.
    let one = |res: &str| stage(res, &[sprite(2, "t", (4.0, 4.0), (0.3, 0.2), "")]);
    let crisp = draw(&gpu, &mut one(r#""PixelArt": {"on": true}"#), &[("t", texels())]);
    let (l, t, r, b) = bounds(&crisp);
    assert_eq!((r - l, b - t), (8, 8), "snapped to whole pixels: {l} {t} {r} {b}");
    let want = texels();
    let mut worst = 0;
    for y in 0..8 {
        for x in 0..8 {
            let got = px(&crisp, l + x, t + y);
            let i = (((y / 2) * 4 + x / 2) * 4) as usize;
            for (c, g) in got.iter().enumerate() {
                worst = worst.max(g.abs_diff(want.rgba[i + c]));
            }
        }
    }
    assert!(worst <= 1, "every pixel is its texel (worst difference {worst})");
    // Without it the same sprite is blended between texels somewhere.
    let soft = draw(&gpu, &mut one(""), &[("t", texels())]);
    let (l, t, _, _) = bounds(&soft);
    let mut blended = 0;
    for y in 0..8 {
        for x in 0..8 {
            let got = px(&soft, l + x, t + y);
            let i = (((y / 2).min(3) * 4 + (x / 2).min(3)) * 4) as usize;
            blended = blended.max(
                (0..3)
                    .map(|c| got[c].abs_diff(want.rgba[i + c]))
                    .max()
                    .unwrap_or(0),
            );
        }
    }
    assert!(blended > 8, "linear sampling blends ({blended})");
}

#[test]
fn pixel_art_uses_exact_atlas_edges() {
    let Some(gpu) = gpu() else { return };
    // The right half (2 x 4 texels) of the image as a region, 2 pixels per texel.
    let region = r#","SpriteRegion": {"x": 2, "y": 0, "width": 2, "height": 4}"#;
    let mut sim = stage(
        r#""PixelArt": {"on": true}"#,
        &[sprite(2, "t", (2.0, 4.0), (0.0, 0.0), region)],
    );
    let p = draw(&gpu, &mut sim, &[("t", texels())]);
    let (l, t, r, b) = bounds(&p);
    assert_eq!((r - l, b - t), (4, 8));
    let want = texels();
    for y in 0..8 {
        for x in 0..4 {
            let got = px(&p, l + x, t + y);
            let i = (((y / 2) * 4 + 2 + x / 2) * 4) as usize;
            for (c, g) in got.iter().enumerate() {
                assert!(g.abs_diff(want.rgba[i + c]) <= 1, "({x}, {y}): {got:?}");
            }
        }
    }
}
