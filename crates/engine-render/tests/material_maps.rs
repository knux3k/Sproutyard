//! Material maps (AST-20, decision 0795): one entity draws the made shed's twelve parts of
//! five materials through a map, one draw per entry; a name the map lacks draws in its own
//! colour; a changed map draws its new look after a reload. GPU tests skip without an adapter
//! unless SPROUTYARD_REQUIRE_GPU=1.

use engine_core::reload::{AssetChanges, AssetReloads};
use engine_core::shader::GameShaders;
use engine_core::{Sim, default_registry};
use engine_render::{Gpu, Offscreen, RenderStats, extract};
use std::path::{Path, PathBuf};

const W: u32 = 128;
const H: u32 = 128;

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

/// Pure green, unlit: a shader file beside the map.
const GREEN: &str = r#"
fn surface(s: ptr<function, Surface>, i: SurfaceIn) {
    (*s).base_color = vec4<f32>(0.0, 1.0, 0.0, 1.0);
    (*s).unlit = 1.0;
}
"#;

/// Pure red, unlit: a shader stored by name.
const RED: &str = r#"
fn surface(s: ptr<function, Surface>, i: SurfaceIn) {
    (*s).base_color = vec4<f32>(1.0, 0.0, 0.0, 1.0);
    (*s).unlit = 1.0;
}
"#;

/// Stone and clay share the lit `masonry`; oak draws with the green file, the roof felt with
/// the stored red one; `iron_dark` is not in the map.
const MAP: &str = r#"{
    "entries": {
        "masonry": {"roughness": 0.9},
        "wood": {"shader": "green.wgsl"},
        "cloth": {"shader": "red"}
    },
    "names": {"stone_grey": "masonry", "clay_red": "masonry", "wood_oak": "wood", "felt_blue": "cloth"}
}"#;

/// A folder with the shed, the map and its shader under `maps/`.
fn folder(name: &str) -> engine_host::TempDir {
    let tmp = engine_host::temp_dir(name).unwrap();
    let dir = tmp.path();
    std::fs::copy(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../engine-step/tests/fixtures/shed.step"),
        dir.join("shed.step"),
    )
    .unwrap();
    std::fs::create_dir_all(dir.join("maps")).unwrap();
    std::fs::write(dir.join("maps/shed.materials.json"), MAP).unwrap();
    std::fs::write(dir.join("maps/green.wgsl"), GREEN).unwrap();
    tmp
}

/// A camera facing the shed from its front (-Z of the camera onto the model), lit by a sun;
/// the shed with `extra` components (`""` for none), or no shed when `model` is false.
fn scene(dir: &Path, model: bool, extra: &str) -> Sim {
    let (lo, hi) = engine_assets::load_bounds("shed.step", dir).unwrap();
    let c = (lo + hi) * 0.5;
    let r = (hi - lo).length() * 0.5;
    let shed = if model {
        format!(
            r#", {{"id": 3, "name": "shed", "components": {{"Model": {{"asset": "shed.step"}}{extra},
              "Transform": {{"translation": {{"x": 0, "y": 0, "z": 0}}, "rotation": {{"x": 0, "y": 0, "z": 0, "w": 1}}, "scale": {{"x": 1, "y": 1, "z": 1}}}}}}}}"#
        )
    } else {
        String::new()
    };
    let text = format!(
        r#"{{"format": "marionette.scene", "version": 1, "resources": {{}},
        "entities": [
          {{"id": 1, "name": "camera", "components": {{
            "Camera": {{"clear_color": {{"r": 0, "g": 0, "b": 0, "a": 1}},
              "projection": {{"Perspective": {{"far": 100.0, "fov_y_degrees": 60.0, "near": 0.01}}}}}},
            "Transform": {{"translation": {{"x": {}, "y": {}, "z": {}}}, "rotation": {{"x": 0, "y": 0, "z": 0, "w": 1}}, "scale": {{"x": 1, "y": 1, "z": 1}}}}}}}},
          {{"id": 2, "name": "sun", "components": {{
            "DirectionalLight": {{"direction": {{"x": -0.3, "y": -0.8, "z": -0.5}}, "color": {{"r": 1, "g": 1, "b": 1, "a": 1}}, "illuminance": 3.0}}}}}}{shed}
        ]}}"#,
        c.x,
        c.y,
        c.z + 2.5 * r
    );
    let mut sim = Sim::from_text(&text, None, default_registry(), 1).unwrap();
    sim.world
        .get_resource_or_insert_with(GameShaders::default)
        .set("red", RED);
    sim
}

const MAPPED: &str = r#", "MaterialMap": {"map": "maps/shed.materials.json"}"#;

/// The picture and stats of `sim`, on the second frame (models stream in on the first).
fn draw(gpu: &Gpu, off: &mut Offscreen, sim: &Sim) -> (Vec<u8>, RenderStats) {
    let frame = extract(&sim.world);
    off.render(gpu, &frame, None).unwrap();
    off.finish_loading();
    let stats = off.render(gpu, &frame, None).unwrap();
    (off.read_pixels(gpu).unwrap(), stats)
}

/// Pixels that are pure (unlit) green and pure red.
fn pure(px: &[u8]) -> (usize, usize) {
    let mut out = (0, 0);
    for p in px.as_chunks::<4>().0 {
        match (p[0], p[1], p[2]) {
            (0, 255, 0) => out.0 += 1,
            (255, 0, 0) => out.1 += 1,
            _ => {}
        }
    }
    out
}

fn renderer(gpu: &Gpu, dir: &Path) -> Offscreen {
    Offscreen::new(gpu, W, H, 1, PathBuf::from(dir))
}

/// One entity, twelve parts of five materials: without a map, a draw per part; with one, a
/// draw per entry (two game shaders, one lit material) and one for the name it lacks. The
/// game shaders show where their parts are.
#[test]
fn one_entity_draws_once_per_entry() {
    let Some(gpu) = gpu() else { return };
    let tmp = folder("material-map-draws");
    let dir = tmp.path();
    let (_, empty) = draw(&gpu, &mut renderer(&gpu, dir), &scene(dir, false, ""));
    let (plain_px, plain) = draw(&gpu, &mut renderer(&gpu, dir), &scene(dir, true, ""));
    let (mapped_px, mapped) = draw(&gpu, &mut renderer(&gpu, dir), &scene(dir, true, MAPPED));
    // The sun's shadow map draws the casters again; compare scenes that differ only by the
    // shed, so both passes count.
    let per_pass = |s: &RenderStats| s.draw_calls - empty.draw_calls;
    assert_eq!(
        per_pass(&plain) % 12,
        0,
        "a draw per part in each pass: {}",
        per_pass(&plain)
    );
    let passes = per_pass(&plain) / 12;
    assert_eq!(
        per_pass(&mapped),
        4 * passes,
        "masonry, wood, cloth and iron_dark in each pass"
    );
    assert_eq!(pure(&plain_px), (0, 0));
    let (green, red) = pure(&mapped_px);
    assert!(
        green > 20 && red > 20,
        "the oak frame is green and the felt roof red: {green}, {red}"
    );
}

/// A single frame (a screenshot) draws the map's game shaders: the slots are found after the
/// model loads in that frame, not on the next.
#[test]
fn the_first_frame_draws_the_maps_shaders() {
    let Some(gpu) = gpu() else { return };
    let tmp = folder("material-map-first");
    let dir = tmp.path();
    let mut off = renderer(&gpu, dir);
    let frame = extract(&scene(dir, true, MAPPED).world);
    off.render(&gpu, &frame, None).unwrap();
    let (green, red) = pure(&off.read_pixels(&gpu).unwrap());
    assert!(
        green > 20 && red > 20,
        "green and red on the first frame: {green}, {red}"
    );
}

/// A map that covers none of the shed's names draws it as without a map: every part in its
/// own colour (merged by material, so in fewer draws).
#[test]
fn names_the_map_lacks_draw_in_their_own_colour() {
    let Some(gpu) = gpu() else { return };
    let tmp = folder("material-map-fallback");
    let dir = tmp.path();
    std::fs::write(
        dir.join("maps/shed.materials.json"),
        r#"{"entries": {"unused": {"roughness": 0.1}}}"#,
    )
    .unwrap();
    let (plain, a) = draw(&gpu, &mut renderer(&gpu, dir), &scene(dir, true, ""));
    let (mapped, b) = draw(&gpu, &mut renderer(&gpu, dir), &scene(dir, true, MAPPED));
    assert!(
        b.draw_calls < a.draw_calls,
        "one draw per material: {} vs {}",
        b.draw_calls,
        a.draw_calls
    );
    // The vertices are placed on the CPU instead of by the part's matrix: a rounding apart.
    let off = plain
        .iter()
        .zip(&mapped)
        .filter(|(x, y)| x.abs_diff(**y) > 2)
        .count();
    assert!(
        off * 200 < plain.len(),
        "{off} of {} channels differ",
        plain.len()
    );
    let lit = plain
        .as_chunks::<4>()
        .0
        .iter()
        .filter(|p| p[..3] != [0, 0, 0])
        .count();
    assert!(lit > 500, "the shed fills part of the picture ({lit} pixels)");
}

/// A changed map draws its new look after a reload batch names it, with the same renderer.
#[test]
fn a_changed_map_draws_after_a_reload() {
    let Some(gpu) = gpu() else { return };
    let tmp = folder("material-map-reload");
    let dir = tmp.path();
    let mut off = renderer(&gpu, dir);
    let mut sim = scene(dir, true, MAPPED);
    let (before, _) = draw(&gpu, &mut off, &sim);
    assert!(pure(&before).0 > 20, "green oak first");
    std::fs::write(
        dir.join("maps/shed.materials.json"),
        MAP.replace(r#""shader": "green.wgsl""#, r#""shader": "red""#),
    )
    .unwrap();
    sim.world.insert_resource(AssetReloads::next(&AssetChanges::new([
        "maps/shed.materials.json".to_string(),
    ])));
    let (after, _) = draw(&gpu, &mut off, &sim);
    let (green, red) = pure(&after);
    assert_eq!(green, 0, "no green after the reload");
    assert!(red > pure(&before).1, "the oak is red too now: {red}");
}

/// Open air as grey, from the baked wear's red channel (AST-21, decision 0797).
const AIR: &str = r#"
fn surface(s: ptr<function, Surface>, i: SurfaceIn) {
    (*s).base_color = vec4<f32>(i.color.r, i.color.r, i.color.r, 1.0);
    (*s).unlit = 1.0;
}
"#;

/// Baked wear is data (AST-21, decision 0797): the engine's own shading draws the shed as
/// without it, and a game shader that reads the colour sees the bake.
#[test]
fn baked_wear_reaches_game_shaders_only() {
    let Some(gpu) = gpu() else { return };
    let tmp = folder("material-map-wear");
    let dir = tmp.path();
    std::fs::write(dir.join("maps/air.wgsl"), AIR).unwrap();
    std::fs::write(
        dir.join("maps/shed.materials.json"),
        r#"{"entries": {"air": {"shader": "air.wgsl"}},
            "names": {"stone_grey": "air", "clay_red": "air", "wood_oak": "air", "felt_blue": "air", "iron_dark": "air"}}"#,
    )
    .unwrap();
    let (plain, _) = draw(&gpu, &mut renderer(&gpu, dir), &scene(dir, true, ""));
    let (air_plain, _) = draw(&gpu, &mut renderer(&gpu, dir), &scene(dir, true, MAPPED));
    std::fs::write(dir.join("shed.step.import.json"), r#"{"wear": {"ground": 0.02}}"#).unwrap();
    let (worn, _) = draw(&gpu, &mut renderer(&gpu, dir), &scene(dir, true, ""));
    let (air_worn, _) = draw(&gpu, &mut renderer(&gpu, dir), &scene(dir, true, MAPPED));
    let differ = |a: &[u8], b: &[u8]| a.iter().zip(b).filter(|(x, y)| x.abs_diff(**y) > 2).count();
    assert_eq!(
        differ(&plain, &worn),
        0,
        "the engine's shading leaves the bake out"
    );
    // Without wear the colour is each part's tint (AST-20); with it, open air in grey.
    let greys = |px: &[u8]| {
        px.as_chunks::<4>()
            .0
            .iter()
            .filter(|p| p[0] == p[1] && p[1] == p[2] && (8..247).contains(&p[0]))
            .count()
    };
    let changed = differ(&air_plain, &air_worn);
    assert!(changed > 300, "the game shader sees the bake: {changed} channels");
    assert!(greys(&air_worn) > 300, "open air in grey: {}", greys(&air_worn));
}
