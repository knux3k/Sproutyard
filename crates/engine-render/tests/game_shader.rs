//! Game shaders (decision 0181): a game's WGSL `surface` / `vertex` functions drawn through
//! the engine's lighting and shadows, blend modes, errors as data. GPU tests skip without
//! an adapter unless SPROUTYARD_REQUIRE_GPU=1.

use engine_core::shader::{GameShaders, ShaderMaterial};
use engine_core::{Sim, default_registry};
use engine_render::{Gpu, Offscreen, extract};
use std::path::{Path, PathBuf};

const W: u32 = 160;
const H: u32 = 90;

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

/// Top-down camera 12 m up, a sun leaning toward +x, a 16 m floor (entity 3, white unless
/// `floor_shader`) and a 2 m cube at x = -2 (entity 4) raised 2 m.
fn stage(floor_shader: Option<&str>, resources: &str) -> Sim {
    let shader = floor_shader.map_or(String::new(), |s| format!(r#", "ShaderMaterial": {s}"#));
    let text = format!(
        r#"{{"format": "marionette.scene", "version": 1,
        "resources": {{ "AmbientLight": {{"color": {{"r": 1, "g": 1, "b": 1, "a": 1}}, "intensity": 0.2}} {resources} }},
        "entities": [
          {{"id": 1, "name": "camera", "components": {{
            "Camera": {{"clear_color": {{"r": 0, "g": 0, "b": 0, "a": 1}},
              "projection": {{"Perspective": {{"far": 100.0, "fov_y_degrees": 60.0, "near": 0.1}}}}}},
            "LookAt": {{"target": {{"x": 0, "y": 0, "z": 0}}, "up": {{"x": 0, "y": 0, "z": -1}}}},
            "Transform": {{"translation": {{"x": 0, "y": 12, "z": 0.01}}, "rotation": {{"x": 0, "y": 0, "z": 0, "w": 1}}, "scale": {{"x": 1, "y": 1, "z": 1}}}}}}}},
          {{"id": 2, "name": "sun", "components": {{
            "DirectionalLight": {{"direction": {{"x": 0.6, "y": -1, "z": 0}}, "color": {{"r": 1, "g": 1, "b": 1, "a": 1}}, "illuminance": 1.0}}}}}},
          {{"id": 3, "name": "floor", "components": {{
            "Model": {{"asset": "primitive:plane"}} {shader},
            "Transform": {{"translation": {{"x": 0, "y": 0, "z": 0}}, "rotation": {{"x": 0, "y": 0, "z": 0, "w": 1}}, "scale": {{"x": 16, "y": 1, "z": 16}}}}}}}},
          {{"id": 4, "name": "box", "components": {{
            "Model": {{"asset": "primitive:cube"}},
            "Transform": {{"translation": {{"x": -2, "y": 2, "z": 0}}, "rotation": {{"x": 0, "y": 0, "z": 0, "w": 1}}, "scale": {{"x": 2, "y": 2, "z": 2}}}}}}}}
        ]}}"#
    );
    Sim::from_text(&text, None, default_registry(), 1).unwrap()
}

fn render(gpu: &Gpu, sim: &Sim) -> Result<Vec<u8>, engine_core::Errors> {
    let mut off = Offscreen::new(gpu, W, H, 4, repo().join("examples"));
    off.render(gpu, &extract(&sim.world), None)?;
    Ok(off.read_pixels(gpu).unwrap())
}

fn rgb(px: &[u8], x: u32, y: u32) -> [i32; 3] {
    let i = ((y * W + x) * 4) as usize;
    [px[i] as i32, px[i + 1] as i32, px[i + 2] as i32]
}

/// Pixel column of world x (12 m up, 60 degree vertical view, 160x90).
fn col(x: f32) -> u32 {
    let half_h = 12.0 * 30f32.to_radians().tan();
    (80.0 + x / half_h * 45.0).round() as u32
}

const TINT: &str = r#"
// Base color from the material's first three params; lighting stays the engine's.
fn surface(s: ptr<function, Surface>, i: SurfaceIn) {
    (*s).base_color = vec4<f32>(game.params[0].xyz, 1.0);
}
"#;

fn with_shader(sim: &mut Sim, name: &str, source: &str) {
    sim.world
        .get_resource_or_insert_with(GameShaders::default)
        .set(name, source);
}

#[test]
fn a_surface_shader_colors_the_model_and_keeps_engine_lighting_and_shadows() {
    let Some(gpu) = gpu() else { return };
    let mat = r#"{"shader": "tint", "params": [0.0, 0.0, 1.0], "textures": []}"#;
    let shadows = r#", "Shadows": {"resolution": 1024, "distance": 20.0, "softness": 1.0}"#;
    let mut lit = stage(Some(mat), shadows);
    with_shader(&mut lit, "tint", TINT);
    let px = render(&gpu, &lit).unwrap();
    // A floor spot far from the box: blue, lit by the sun.
    let open = rgb(&px, col(5.0), H / 2);
    assert!(
        open[2] > 120 && open[0] < 60 && open[0] == open[1],
        "blue floor: {open:?}"
    );
    // The box's shadow falls toward +x (the sun leans +x): darker blue there.
    let shade = rgb(&px, col(-2.0 + 2.0 * 0.6 + 1.3), H / 2);
    assert!(
        shade[2] + 40 < open[2],
        "shadow on the game-shaded floor: {shade:?} vs {open:?}"
    );
    // Without the sun the floor is only ambient-lit: the shader did not bypass lighting.
    let dark = stage(Some(mat), "");
    let mut dark = dark;
    with_shader(&mut dark, "tint", TINT);
    let e = dark
        .world
        .query_filtered::<bevy_ecs::entity::Entity, bevy_ecs::query::With<engine_core::spatial::DirectionalLight>>()
        .iter(&dark.world)
        .next()
        .unwrap();
    dark.world.despawn(e);
    let px = render(&gpu, &dark).unwrap();
    let amb = rgb(&px, col(5.0), H / 2);
    assert!(
        amb[2] < open[2] / 2,
        "lighting comes from the engine: {amb:?} vs {open:?}"
    );
}

#[test]
fn a_vertex_function_moves_the_mesh_and_its_shadow() {
    let Some(gpu) = gpu() else { return };
    // Shrinks the floor to a quarter of its width around x = 0.
    let src = r#"
fn vertex(v: ptr<function, Vertex>) {
    (*v).position.x = (*v).position.x * game.params[0].x;
}
"#;
    let mut sim = stage(
        Some(r#"{"shader": "squeeze", "params": [0.25], "textures": []}"#),
        "",
    );
    with_shader(&mut sim, "squeeze", src);
    let px = render(&gpu, &sim).unwrap();
    assert_eq!(
        rgb(&px, col(5.0), H / 2),
        [0, 0, 0],
        "floor moved away from x = 5 m"
    );
    assert!(rgb(&px, col(1.0), H - 10)[0] > 50, "floor still at x = 1 m");
}

/// `// @still` (decision 0955): the floor stays where the mesh is, though the function writes a
/// position, and what else it writes counts.
#[test]
fn a_still_vertex_function_colors_the_mesh_and_moves_nothing() {
    let Some(gpu) = gpu() else { return };
    let mat = r#"{"shader": "ground", "params": [0.0, 0.0, 1.0], "textures": []}"#;
    let shadows = r#", "Shadows": {"resolution": 1024, "distance": 20.0, "softness": 1.0}"#;
    let shot = |src: &str| {
        let mut sim = stage(Some(mat), shadows);
        with_shader(&mut sim, "ground", src);
        // The box casts with the shader too.
        let shader = ShaderMaterial {
            shader: "ground".into(),
            params: vec![0.0, 0.0, 1.0],
            ..Default::default()
        };
        let models: Vec<_> = sim
            .world
            .query_filtered::<bevy_ecs::entity::Entity, bevy_ecs::query::With<engine_core::spatial::Model>>()
            .iter(&sim.world)
            .collect();
        for e in models {
            sim.world.entity_mut(e).insert(shader.clone()); // each entity owns its material
        }
        render(&gpu, &sim).unwrap()
    };
    let still = shot(
        "// @still
fn vertex(v: ptr<function, Vertex>) {
    (*v).base_color = vec4<f32>(game.params[0].xyz, 1.0);
    (*v).position.x = (*v).position.x * 0.25;
}
",
    );
    let shade = rgb(&still, col(-2.0 + 2.0 * 0.6 + 1.3), H / 2);
    let open = rgb(&still, col(5.0), H / 2);
    assert!(shade[2] + 40 < open[2], "the box's shadow: {shade:?} vs {open:?}");
    let worst = still.iter().zip(&shot(TINT)).map(|(a, b)| a.abs_diff(*b)).max();
    assert!(worst <= Some(1), "not the picture `surface` makes: {worst:?}");
}

#[test]
fn blended_and_unlit_shaders_draw_after_opaque_ones() {
    let Some(gpu) = gpu() else { return };
    // An additive, unlit red glow on the floor adds to nothing behind it (black clear), so
    // it shows as pure red regardless of light.
    let src = r#"
// @blend additive
// @double_sided
fn surface(s: ptr<function, Surface>, i: SurfaceIn) {
    (*s).base_color = vec4<f32>(0.0, 0.0, 0.0, 1.0);
    (*s).emissive = vec3<f32>(0.5, 0.0, 0.0);
    (*s).unlit = 1.0;
}
"#;
    let mut sim = stage(Some(r#"{"shader": "glow", "params": [], "textures": []}"#), "");
    with_shader(&mut sim, "glow", src);
    let px = render(&gpu, &sim).unwrap();
    let c = rgb(&px, col(5.0), H / 2);
    assert!(
        (c[0] - 188).abs() <= 3 && c[1] == 0 && c[2] == 0,
        "linear 0.5 red after sRGB: {c:?}"
    );
    // The box (opaque, drawn first) is not covered by the glow: additive adds on top of
    // it but does not write depth, and the box itself is lit grey.
    let b = rgb(&px, col(-2.0), H / 2);
    assert!(b[1] > 40, "box still visible through the additive floor: {b:?}");
}

#[test]
fn cull_front_draws_only_back_faces() {
    let Some(gpu) = gpu() else { return };
    // The floor plane seen from above shows only its front: with `// @cull front` it is gone,
    // and the box (standard shader) is untouched.
    let body = "fn surface(s: ptr<function, Surface>, i: SurfaceIn) {\n    (*s).base_color = vec4<f32>(0.5, 0.0, 0.0, 1.0);\n    (*s).unlit = 1.0;\n}\n";
    let mat = r#"{"shader": "hull", "params": [], "textures": []}"#;
    let mut plain = stage(Some(mat), "");
    with_shader(&mut plain, "hull", body);
    let c = rgb(&render(&gpu, &plain).unwrap(), col(5.0), H / 2);
    assert!((c[0] - 188).abs() <= 3, "front face drawn by default: {c:?}");
    let mut culled = stage(Some(mat), "");
    with_shader(&mut culled, "hull", &format!("// @cull front\n{body}"));
    let px = render(&gpu, &culled).unwrap();
    assert_eq!(rgb(&px, col(5.0), H / 2), [0, 0, 0], "front face culled");
    assert!(rgb(&px, col(-2.0), H / 2)[1] > 40, "box still drawn");
}

#[test]
fn shaders_read_the_target_size_in_pixels() {
    let Some(gpu) = gpu() else { return };
    // `view.viewport` is (width, height, 1 / width, 1 / height) of the image drawn: green
    // when it matches, red otherwise.
    let src = format!(
        "fn surface(s: ptr<function, Surface>, i: SurfaceIn) {{\n    let ok = abs(view.viewport.x - {W}.0) < 0.5 && abs(view.viewport.y - {H}.0) < 0.5 && abs(view.viewport.z * {W}.0 - 1.0) < 0.001 && abs(view.viewport.w * {H}.0 - 1.0) < 0.001;\n    (*s).base_color = select(vec4<f32>(0.5, 0.0, 0.0, 1.0), vec4<f32>(0.0, 0.5, 0.0, 1.0), ok);\n    (*s).unlit = 1.0;\n}}\n"
    );
    let mut sim = stage(Some(r#"{"shader": "size", "params": [], "textures": []}"#), "");
    with_shader(&mut sim, "size", &src);
    let c = rgb(&render(&gpu, &sim).unwrap(), col(5.0), H / 2);
    assert!(
        c[0] < 10 && (c[1] - 188).abs() <= 3,
        "viewport matches the image: {c:?}"
    );
}

#[test]
fn no_fog_shaders_keep_their_color_in_thick_fog() {
    let Some(gpu) = gpu() else { return };
    // Thick blue fog: at 12 m everything without `// @no_fog` is the fog color.
    let fog = r#", "Fog": {"color": {"r": 0, "g": 0, "b": 1, "a": 1}, "density": 0.5}"#;
    let body = "fn surface(s: ptr<function, Surface>, i: SurfaceIn) {\n    (*s).base_color = vec4<f32>(0.5, 0.0, 0.0, 1.0);\n    (*s).unlit = 1.0;\n}\n";
    let mat = r#"{"shader": "dome", "params": [], "textures": []}"#;
    let mut fogged = stage(Some(mat), fog);
    with_shader(&mut fogged, "dome", body);
    let c = rgb(&render(&gpu, &fogged).unwrap(), col(5.0), H / 2);
    assert!(c[0] < 10 && c[2] > 240, "fogged without the option: {c:?}");
    let mut clear = stage(Some(mat), fog);
    with_shader(&mut clear, "dome", &format!("// @no_fog\n{body}"));
    let c = rgb(&render(&gpu, &clear).unwrap(), col(5.0), H / 2);
    assert!(
        (c[0] - 188).abs() <= 3 && c[2] < 10,
        "no_fog keeps linear 0.5 red: {c:?}"
    );
}

#[test]
fn a_backdrop_shader_draws_the_same_picture() {
    let Some(gpu) = gpu() else { return };
    // The floor as a backdrop (decision 0714): drawn after the box instead of before it, the
    // depth test keeps the same pixels, so the image is identical; the box still covers it.
    let body = "fn surface(s: ptr<function, Surface>, i: SurfaceIn) {\n    (*s).base_color = vec4<f32>(0.5, 0.0, 0.0, 1.0);\n    (*s).unlit = 1.0;\n}\n";
    let mat = r#"{"shader": "dome", "params": [], "textures": []}"#;
    let mut plain = stage(Some(mat), "");
    with_shader(&mut plain, "dome", body);
    let before = render(&gpu, &plain).unwrap();
    let mut last = stage(Some(mat), "");
    with_shader(&mut last, "dome", &format!("// @backdrop\n{body}"));
    let after = render(&gpu, &last).unwrap();
    assert!(
        (rgb(&after, col(5.0), H / 2)[0] - 188).abs() <= 3,
        "backdrop drawn"
    );
    assert!(rgb(&after, col(-2.0), H / 2)[1] > 40, "box drawn over it");
    assert!(before == after, "same picture with and without `// @backdrop`");
}

#[test]
fn shader_problems_are_errors_as_data() {
    let Some(gpu) = gpu() else { return };
    // Unknown name.
    let sim = stage(Some(r#"{"shader": "nope", "params": [], "textures": []}"#), "");
    let err = render(&gpu, &sim).unwrap_err();
    assert_eq!(err.0[0].code, "render.shader");
    assert!(err.0[0].message.contains("nope"));
    // Does not compile: the message points into the composed shader.
    let mut sim = stage(Some(r#"{"shader": "bad", "params": [], "textures": []}"#), "");
    with_shader(
        &mut sim,
        "bad",
        "fn surface(s: ptr<function, Surface>, i: SurfaceIn) { let x: f32 = true; }",
    );
    let err = render(&gpu, &sim).unwrap_err();
    assert_eq!(err.0[0].code, "render.shader");
    assert!(
        err.0[0].message.contains("game source starts at line"),
        "{}",
        err.0[0].message
    );
    // Unknown option.
    let mut sim = stage(Some(r#"{"shader": "opt", "params": [], "textures": []}"#), "");
    with_shader(
        &mut sim,
        "opt",
        "// @blend glass\nfn surface(s: ptr<function, Surface>, i: SurfaceIn) {}",
    );
    assert!(
        render(&gpu, &sim).unwrap_err().0[0]
            .message
            .contains("unknown option")
    );
}

#[test]
fn shaders_load_from_files_and_textures_bind() {
    let Some(gpu) = gpu() else { return };
    let sim = stage(
        Some(
            r#"{"shader": "shaders/checker-tint.wgsl", "params": [1.0, 0.2, 0.2, 8.0], "textures": ["builtin:checker"]}"#,
        ),
        "",
    );
    let px = render(&gpu, &sim).unwrap();
    // The checker image tiles 8 times: neighbouring tiles differ in brightness.
    let row: Vec<i32> = (col(1.0)..col(7.0)).map(|x| rgb(&px, x, H / 2)[0]).collect();
    let (lo, hi) = (row.iter().min().unwrap(), row.iter().max().unwrap());
    assert!(hi - lo > 40, "checker visible: {lo}..{hi}");
    let _ = ShaderMaterial::default();
}

#[test]
fn time_animates_shaders_and_standard_models_are_unchanged() {
    let Some(gpu) = gpu() else { return };
    let src = r#"
fn surface(s: ptr<function, Surface>, i: SurfaceIn) {
    (*s).base_color = vec4<f32>(fract(i.time), 0.0, 0.0, 1.0);
}
"#;
    let mut sim = stage(Some(r#"{"shader": "pulse", "params": [], "textures": []}"#), "");
    with_shader(&mut sim, "pulse", src);
    let a = rgb(&render(&gpu, &sim).unwrap(), col(5.0), H / 2);
    sim.run(15); // a quarter second at 60 ticks per second
    let b = rgb(&render(&gpu, &sim).unwrap(), col(5.0), H / 2);
    assert!(b[0] > a[0] + 20, "time moved the color: {a:?} -> {b:?}");
    // The box (standard shader) looks the same in both frames.
    let mut plain = stage(None, "");
    let p1 = render(&gpu, &plain).unwrap();
    plain.run(15);
    let p2 = render(&gpu, &plain).unwrap();
    assert_eq!(p1, p2, "standard shader ignores time");
}

#[test]
fn bulk_draws_take_a_game_shader() {
    let Some(gpu) = gpu() else { return };
    let mut sim = stage(None, "");
    with_shader(&mut sim, "tint", TINT);
    let mut frame = extract(&sim.world);
    frame.bulk.push(engine_core::spatial::BulkDraw {
        asset: "primitive:cube".into(),
        material: None,
        // One 1 m cube at x = 4, y = 1.
        transforms: vec![[1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 4.0, 1.0, 0.0]],
        shader: Some(ShaderMaterial {
            shader: "tint".into(),
            params: vec![0.0, 1.0, 0.0],
            textures: Vec::new(),
        }),
        palettes: Vec::new(),
        values: Vec::new(),
        no_shadows: false,
    });
    let mut off = Offscreen::new(&gpu, W, H, 4, repo().join("examples"));
    off.render(&gpu, &frame, None).unwrap();
    let c = rgb(&off.read_pixels(&gpu).unwrap(), col(4.0), H / 2);
    assert!(c[1] > 100 && c[0] < 60 && c[0] == c[2], "green bulk cube: {c:?}");
}

/// Three 1 m cubes at x = 2, 4 and 6 (y = 1) drawn as one bulk draw.
fn three_cubes(shader: Option<ShaderMaterial>, values: Vec<[f32; 4]>) -> engine_core::spatial::BulkDraw {
    let at = |x: f32| [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, x, 1.0, 0.0];
    engine_core::spatial::BulkDraw {
        asset: "primitive:cube".into(),
        transforms: vec![at(2.0), at(4.0), at(6.0)],
        shader,
        values,
        ..Default::default()
    }
}

fn render_bulk(gpu: &Gpu, sim: &Sim, bulk: engine_core::spatial::BulkDraw) -> Vec<u8> {
    let mut frame = extract(&sim.world);
    frame.bulk.push(bulk);
    let mut off = Offscreen::new(gpu, W, H, 4, repo().join("examples"));
    off.render(gpu, &frame, None).unwrap();
    off.read_pixels(gpu).unwrap()
}

#[test]
fn bulk_copies_read_their_own_value() {
    let Some(gpu) = gpu() else { return };
    let mut sim = stage(None, "");
    // `surface` shows the copy's value; `vertex` lifts a copy whose value has w = 1.
    let src = "fn vertex(v: ptr<function, Vertex>) {\n    (*v).position.y = (*v).position.y + 3.0 * (*v).value.w;\n}\n\
               fn surface(s: ptr<function, Surface>, i: SurfaceIn) {\n    (*s).base_color = vec4<f32>(i.value.rgb, 1.0);\n    (*s).unlit = 1.0;\n}\n";
    with_shader(&mut sim, "copy", src);
    let shader = || {
        Some(ShaderMaterial {
            shader: "copy".into(),
            params: Vec::new(),
            textures: Vec::new(),
        })
    };
    // The third copy has no value: it reads zero (black).
    let px = render_bulk(
        &gpu,
        &sim,
        three_cubes(shader(), vec![[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0]]),
    );
    let (a, b, c) = (
        rgb(&px, col(2.0), H / 2),
        rgb(&px, col(4.0), H / 2),
        rgb(&px, col(6.0), H / 2),
    );
    assert!(a[0] > 200 && a[1] < 30 && a[2] < 30, "first copy red: {a:?}");
    assert!(b[1] > 200 && b[0] < 30 && b[2] < 30, "second copy green: {b:?}");
    assert!(
        c.iter().all(|&v| v < 30),
        "a copy past the values reads zero: {c:?}"
    );
    // The value is not light: the same copies without a `surface` look like plain cubes.
    with_shader(&mut sim, "still", "fn vertex(v: ptr<function, Vertex>) {}\n");
    let still = || {
        Some(ShaderMaterial {
            shader: "still".into(),
            params: Vec::new(),
            textures: Vec::new(),
        })
    };
    let glowing = render_bulk(&gpu, &sim, three_cubes(still(), vec![[9.0, 9.0, 9.0, 0.0]; 3]));
    let plain = render_bulk(&gpu, &sim, three_cubes(still(), Vec::new()));
    assert_eq!(glowing, plain, "values never glow");
    // Without a game shader the values are ignored.
    let unshaded = render_bulk(&gpu, &sim, three_cubes(None, vec![[1.0, 0.0, 0.0, 1.0]; 3]));
    assert_eq!(unshaded, render_bulk(&gpu, &sim, three_cubes(None, Vec::new())));
    // `vertex` reads it too: a copy with w = 1 moves up toward the camera and looks bigger.
    let red_cols = |values: Vec<[f32; 4]>| {
        let px = render_bulk(&gpu, &sim, three_cubes(shader(), values));
        (0..W)
            .filter(|&c| {
                let p = rgb(&px, c, H / 2);
                p[0] > 200 && p[1] < 60
            })
            .count()
    };
    let flat = red_cols(vec![[1.0, 0.0, 0.0, 0.0], [1.0, 0.0, 0.0, 0.0]]);
    let lifted = red_cols(vec![[1.0, 0.0, 0.0, 0.0], [1.0, 0.0, 0.0, 1.0]]);
    assert!(
        lifted > flat,
        "the lifted copy is wider on screen: {lifted} vs {flat}"
    );
}

#[test]
fn a_game_image_binds_as_a_shader_texture_and_follows_updates() {
    use engine_core::image::GameImage;
    let Some(gpu) = gpu() else { return };
    let mut sim = stage(
        Some(r#"{"shader": "screen", "params": [], "textures": ["game:screen"]}"#),
        "",
    );
    with_shader(
        &mut sim,
        "screen",
        "fn surface(s: ptr<function, Surface>, i: SurfaceIn) {\n    (*s).base_color = textureSampleLevel(tex0, game_samp, i.uv, 0.0);\n    (*s).unlit = 1.0;\n}\n",
    );
    let solid = |c: [u8; 4]| GameImage {
        width: 4,
        height: 4,
        rgba: c.repeat(16),
        nearest: false,
    };
    game_images(&mut sim)
        .set("screen", solid([255, 0, 0, 255]))
        .unwrap();
    let mut off = Offscreen::new(&gpu, W, H, 4, repo().join("examples"));
    off.render(&gpu, &extract(&sim.world), None).unwrap();
    let [r, g, _] = rgb(&off.read_pixels(&gpu).unwrap(), col(4.0), 45);
    assert!(r > 200 && g < 40, "the floor shows the red image: {r} {g}");
    game_images(&mut sim)
        .update("screen", |px| px.copy_from_slice(&[0, 255, 0, 255].repeat(16)))
        .unwrap();
    off.render(&gpu, &extract(&sim.world), None).unwrap();
    let [r, g, _] = rgb(&off.read_pixels(&gpu).unwrap(), col(4.0), 45);
    assert!(
        g > 200 && r < 40,
        "and then the green one, same bind group: {r} {g}"
    );
    // A size that does not match its pixels is refused.
    game_images(&mut sim)
        .set(
            "screen",
            GameImage {
                width: 2,
                ..solid([0, 0, 255, 255])
            },
        )
        .unwrap_err();
    let mut blue = solid([0, 0, 255, 255]);
    blue.width = 2;
    blue.rgba.truncate(2 * 4 * 4);
    game_images(&mut sim).set("screen", blue).unwrap();
    off.render(&gpu, &extract(&sim.world), None).unwrap();
    let [r, _, b] = rgb(&off.read_pixels(&gpu).unwrap(), col(4.0), 45);
    assert!(
        b > 200 && r < 40,
        "resized: a new texture and bind group: {r} {b}"
    );
}

fn game_images(sim: &mut Sim) -> bevy_ecs::world::Mut<'_, engine_core::image::GameImages> {
    sim.world
        .get_resource_or_insert_with(engine_core::image::GameImages::default)
}

/// Decision 0751: `// @include` pastes snippets once before the game's source. A library
/// snippet and a stored `game:` one draw exactly what the same code pasted by hand draws; a
/// changed stored snippet rebuilds the shader; an error inside a snippet names it.
#[test]
fn included_snippets_draw_like_pasted_code() {
    let Some(gpu) = gpu() else { return };
    let color = engine_render::shader_lib::library("color").unwrap();
    let body = "fn surface(s: ptr<function, Surface>, i: SurfaceIn) {\n    (*s).base_color = vec4<f32>(color_from_hsv(vec3<f32>(0.3, 0.8, 0.9)) * game_tint_k(), 1.0);\n}\n";
    let tint = |k: &str| format!("fn game_tint_k() -> f32 {{ return {k}; }}\n");
    let floor = |name: &str| format!(r#"{{"shader": "{name}", "params": [], "textures": []}}"#);

    let mut pasted = stage(Some(&floor("pasted")), "");
    with_shader(&mut pasted, "pasted", &format!("{color}\n{}{body}", tint("0.75")));
    let want = render(&gpu, &pasted).unwrap();

    let mut sim = stage(Some(&floor("inc")), "");
    with_shader(&mut sim, "tint", &tint("0.75"));
    with_shader(
        &mut sim,
        "inc",
        &format!("// @include color\n// @include game:tint\n{body}"),
    );
    let mut off = Offscreen::new(&gpu, W, H, 4, repo().join("examples"));
    off.render(&gpu, &extract(&sim.world), None).unwrap();
    let got = off.read_pixels(&gpu).unwrap();
    let floor_px = rgb(&got, col(5.0), H / 2);
    assert!(
        floor_px[1] > 60 && floor_px[1] > floor_px[2],
        "green floor: {floor_px:?}"
    );
    assert!(got == want, "included and pasted draw the same pixels");

    // The stored snippet changes: the shader that includes it is rebuilt.
    with_shader(&mut sim, "tint", &tint("0.25"));
    off.render(&gpu, &extract(&sim.world), None).unwrap();
    let darker = rgb(&off.read_pixels(&gpu).unwrap(), col(5.0), H / 2);
    assert!(
        darker[1] + 20 < floor_px[1],
        "rebuilt with the new snippet: {darker:?} vs {floor_px:?}"
    );

    // A mistake inside the snippet is told by its name and line.
    with_shader(
        &mut sim,
        "tint",
        "fn game_tint_k() -> f32 {\n    return true;\n}\n",
    );
    let err = off.render(&gpu, &extract(&sim.world), None).unwrap_err();
    assert_eq!(err.0[0].code, "render.shader");
    assert!(
        err.0[0].message.contains("line 2 of snippet `game:tint`"),
        "{}",
        err.0[0].message
    );

    // An unknown snippet.
    let mut sim = stage(Some(&floor("bad")), "");
    with_shader(&mut sim, "bad", &format!("// @include colour\n{body}"));
    let err = render(&gpu, &sim).unwrap_err();
    assert!(
        err.0[0].message.contains("no library snippet `colour`"),
        "{}",
        err.0[0].message
    );
}
