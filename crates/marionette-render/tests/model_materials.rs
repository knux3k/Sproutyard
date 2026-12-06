//! GPU tests of the glTF material features of decision 0385: the occlusion texture, texture
//! transforms, unlit materials, vertex colours and a second texture coordinate set. Each draws
//! a small model made here (one square facing the camera) and pins a lit pixel. The loader
//! tests at the top need no GPU; the drawing tests skip (pass with a note) when no GPU
//! adapter exists, unless MARIONETTE_REQUIRE_GPU=1.

use marionette_core::{Sim, default_registry};
use marionette_render::assets::{UvTransform, encode_png, load_gltf};
use marionette_render::{Gpu, Offscreen, extract};
use serde_json::{Value, json};

const W: u32 = 160;
const H: u32 = 160;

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

/// A `size` x `size` PNG from `f(u, v)` at texel centres.
fn texture(size: u32, f: impl Fn(f32, f32) -> [u8; 4]) -> Vec<u8> {
    let mut rgba = Vec::with_capacity((size * size * 4) as usize);
    for y in 0..size {
        for x in 0..size {
            rgba.extend_from_slice(&f((x as f32 + 0.5) / size as f32, (y as f32 + 0.5) / size as f32));
        }
    }
    encode_png(size, size, &rgba)
}

/// Red where u < 0.5, green elsewhere.
fn halves() -> Vec<u8> {
    texture(8, |u, _| {
        if u < 0.5 {
            [255, 0, 0, 255]
        } else {
            [0, 255, 0, 255]
        }
    })
}

/// Texture coordinates of the square's corners in glTF order (v down): top left, top right,
/// bottom left, bottom right.
const UV: [[f32; 2]; 4] = [[0.0, 0.0], [1.0, 0.0], [0.0, 1.0], [1.0, 1.0]];

/// The extra vertex data and the file-level parts of one test model.
#[derive(Default)]
struct Extra {
    uv1: Option<[[f32; 2]; 4]>,
    colors: Option<[[f32; 4]; 4]>,
    extensions: Vec<&'static str>,
}

/// A 2 by 2 square at z = 0 facing +z, with `material` (JSON whose texture indices are
/// indices into `pngs`), as a binary glTF.
fn square(material: Value, pngs: &[Vec<u8>], uv0: [[f32; 2]; 4], extra: &Extra) -> Vec<u8> {
    let mut bin: Vec<u8> = Vec::new();
    let mut views = Vec::new();
    let mut push = |bytes: &[u8]| {
        while !bin.len().is_multiple_of(4) {
            bin.push(0);
        }
        views.push(json!({ "buffer": 0, "byteOffset": bin.len(), "byteLength": bytes.len() }));
        bin.extend_from_slice(bytes);
        views.len() - 1
    };
    let pos: [[f32; 3]; 4] = [
        [-1.0, 1.0, 0.0],
        [1.0, 1.0, 0.0],
        [-1.0, -1.0, 0.0],
        [1.0, -1.0, 0.0],
    ];
    let nrm = [[0.0f32, 0.0, 1.0]; 4];
    let idx: [u32; 6] = [0, 2, 1, 1, 2, 3];
    let mut accessors = vec![
        json!({ "bufferView": push(bytemuck::cast_slice(&pos)), "componentType": 5126, "count": 4, "type": "VEC3",
                "min": [-1.0, -1.0, 0.0], "max": [1.0, 1.0, 0.0] }),
        json!({ "bufferView": push(bytemuck::cast_slice(&nrm)), "componentType": 5126, "count": 4, "type": "VEC3" }),
        json!({ "bufferView": push(bytemuck::cast_slice(&uv0)), "componentType": 5126, "count": 4, "type": "VEC2" }),
        json!({ "bufferView": push(bytemuck::cast_slice(&idx)), "componentType": 5125, "count": 6, "type": "SCALAR" }),
    ];
    let mut attributes = json!({ "POSITION": 0, "NORMAL": 1, "TEXCOORD_0": 2 });
    if let Some(uv1) = extra.uv1 {
        let v = push(bytemuck::cast_slice(&uv1));
        accessors.push(json!({ "bufferView": v, "componentType": 5126, "count": 4, "type": "VEC2" }));
        attributes["TEXCOORD_1"] = json!(accessors.len() - 1);
    }
    if let Some(c) = extra.colors {
        let v = push(bytemuck::cast_slice(&c));
        accessors.push(json!({ "bufferView": v, "componentType": 5126, "count": 4, "type": "VEC4" }));
        attributes["COLOR_0"] = json!(accessors.len() - 1);
    }
    let images: Vec<Value> = pngs
        .iter()
        .map(|p| json!({ "bufferView": push(p), "mimeType": "image/png" }))
        .collect();
    while !bin.len().is_multiple_of(4) {
        bin.push(0);
    }
    let mut doc = json!({
        "asset": { "version": "2.0", "generator": "marionette render test models", "copyright": "CC0 1.0 (public domain)" },
        "scene": 0,
        "scenes": [{ "nodes": [0] }],
        "nodes": [{ "mesh": 0 }],
        "meshes": [{ "primitives": [{ "attributes": attributes, "indices": 3, "material": 0 }] }],
        "materials": [material],
        // Nearest filtering without mips: each pixel shows one texel's colour exactly.
        "samplers": [{ "magFilter": 9728, "minFilter": 9728 }],
        "textures": (0..pngs.len()).map(|i| json!({ "source": i, "sampler": 0 })).collect::<Vec<_>>(),
        "images": images,
        "accessors": accessors,
        "bufferViews": views,
        "buffers": [{ "byteLength": bin.len() }],
    });
    if !extra.extensions.is_empty() {
        doc["extensionsUsed"] = json!(extra.extensions);
    }
    let mut text = serde_json::to_vec(&doc).unwrap();
    while !text.len().is_multiple_of(4) {
        text.push(b' ');
    }
    let total = 12 + 8 + text.len() + 8 + bin.len();
    let mut out = Vec::with_capacity(total);
    out.extend_from_slice(b"glTF");
    out.extend_from_slice(&2u32.to_le_bytes());
    out.extend_from_slice(&(total as u32).to_le_bytes());
    out.extend_from_slice(&(text.len() as u32).to_le_bytes());
    out.extend_from_slice(b"JSON");
    out.extend_from_slice(&text);
    out.extend_from_slice(&(bin.len() as u32).to_le_bytes());
    out.extend_from_slice(b"BIN\0");
    out.extend_from_slice(&bin);
    out
}

/// A plain, rough, non-metal material; `pbr` and `rest` add to its JSON.
fn material(pbr: Value, rest: Value) -> Value {
    let mut p =
        json!({ "baseColorFactor": [1.0, 1.0, 1.0, 1.0], "metallicFactor": 0.0, "roughnessFactor": 1.0 });
    for (k, v) in pbr.as_object().into_iter().flatten() {
        p[k] = v.clone();
    }
    let mut m = json!({ "pbrMetallicRoughness": p });
    for (k, v) in rest.as_object().into_iter().flatten() {
        m[k] = v.clone();
    }
    m
}

/// Writes `bytes` as `name` in a new folder and loads it.
fn load(name: &str, bytes: &[u8]) -> marionette_render::assets::ModelData {
    let tmp = marionette_host::temp_dir(&format!("model-materials-{name}")).unwrap();
    let path = tmp.path().join("m.glb");
    std::fs::write(&path, bytes).unwrap();
    load_gltf(&path).unwrap()
}

/// The square at the origin seen from 2.5 m in front, under white ambient light of
/// `ambient` and, when `sun` > 0, a white light of that illuminance shining straight at it.
fn draw(gpu: &Gpu, name: &str, glb: &[u8], ambient: f32, sun: f32) -> Vec<u8> {
    let tmp = marionette_host::temp_dir(&format!("model-materials-{name}")).unwrap();
    std::fs::write(tmp.path().join("m.glb"), glb).unwrap();
    let light = if sun > 0.0 {
        format!(
            r#", {{"id": 3, "name": "sun", "components": {{"DirectionalLight": {{"direction": {{"x": 0.0, "y": 0.0, "z": -1.0}}, "color": {{"r": 1, "g": 1, "b": 1, "a": 1}}, "illuminance": {sun}}}}}}}"#
        )
    } else {
        String::new()
    };
    let text = format!(
        r#"{{"format": "marionette.scene", "version": 1,
        "resources": {{ "AmbientLight": {{"color": {{"r": 1, "g": 1, "b": 1, "a": 1}}, "intensity": {ambient}}} }},
        "entities": [
          {{"id": 1, "name": "camera", "components": {{
            "Camera": {{"clear_color": {{"r": 0, "g": 0, "b": 0, "a": 1}},
              "projection": {{"Perspective": {{"far": 100.0, "fov_y_degrees": 60.0, "near": 0.1}}}}}},
            "Transform": {{"translation": {{"x": 0, "y": 0, "z": 2.5}}, "rotation": {{"x": 0, "y": 0, "z": 0, "w": 1}}, "scale": {{"x": 1, "y": 1, "z": 1}}}}}}}},
          {{"id": 2, "name": "square", "components": {{"Model": {{"asset": "m.glb"}},
            "Transform": {{"translation": {{"x": 0, "y": 0, "z": 0}}, "rotation": {{"x": 0, "y": 0, "z": 0, "w": 1}}, "scale": {{"x": 1, "y": 1, "z": 1}}}}}}}}
          {light}
        ]}}"#
    );
    let sim = Sim::from_text(&text, None, default_registry(), 1).unwrap();
    let mut off = Offscreen::new(gpu, W, H, 4, tmp.path().to_path_buf());
    off.render(gpu, &extract(&sim.world), None).unwrap();
    off.read_pixels(gpu).unwrap()
}

/// RGB at the point of the square with texture coordinates (u, v) under `UV` (the square
/// covers about 110 pixels around the image centre).
fn at(pixels: &[u8], u: f32, v: f32) -> [i32; 3] {
    let x = (W as f32 * 0.5 + (u - 0.5) * 2.0 * 55.0) as u32;
    let y = (H as f32 * 0.5 + (v - 0.5) * 2.0 * 55.0) as u32;
    let i = ((y * W + x) * 4) as usize;
    [pixels[i] as i32, pixels[i + 1] as i32, pixels[i + 2] as i32]
}

/// A red and a green texel as drawn under ambient light 1 (the ambient reflection of a rough
/// non-metal adds linear 0.02, 39 in sRGB, to every channel).
const RED: [i32; 3] = [255, 39, 39];
const GREEN: [i32; 3] = [39, 255, 39];

fn near(a: [i32; 3], b: [i32; 3], tol: i32) -> bool {
    (0..3).all(|k| (a[k] - b[k]).abs() <= tol)
}

// ---- What the loader reads (no GPU) ----

#[test]
fn loader_reads_occlusion_transform_unlit_colours_and_notes() {
    let mat = material(
        json!({ "baseColorTexture": { "index": 0, "extensions": { "KHR_texture_transform": {
            "offset": [0.5, 0.25], "rotation": 0.5, "scale": [2.0, 3.0] } } } }),
        json!({ "occlusionTexture": { "index": 1, "strength": 0.25 },
                "extensions": { "KHR_materials_unlit": {} } }),
    );
    let extra = Extra {
        colors: Some([[1.0, 0.0, 0.0, 1.0]; 4]),
        extensions: vec!["KHR_texture_transform", "KHR_materials_unlit", "EXT_made_up"],
        ..Default::default()
    };
    let model = load("reads", &square(mat, &[halves(), halves()], UV, &extra));
    let m = &model.materials[0];
    assert_eq!(m.occlusion_texture, Some(1));
    assert_eq!(m.occlusion_strength, 0.25);
    assert!(m.unlit);
    assert_eq!(
        m.uv_transform,
        Some(UvTransform {
            offset: [0.5, 0.25],
            rotation: 0.5,
            scale: [2.0, 3.0]
        })
    );
    assert_eq!(model.parts[0].mesh.colors, vec![[1.0, 0.0, 0.0, 1.0]; 4]);
    // Only the extension the engine does not apply is noted.
    assert_eq!(model.notes, vec!["extension EXT_made_up ignored".to_string()]);
}

#[test]
fn second_uv_set_feeds_the_mesh_and_a_texture_on_another_set_is_noted() {
    // Every texture on set 1: the mesh carries set 1, nothing is noted.
    let mat = material(
        json!({ "baseColorTexture": { "index": 0, "texCoord": 1 } }),
        json!({}),
    );
    let uv1 = [[0.25, 0.0], [0.75, 0.0], [0.25, 1.0], [0.75, 1.0]];
    let extra = Extra {
        uv1: Some(uv1),
        ..Default::default()
    };
    let model = load("set1", &square(mat, &[halves()], UV, &extra));
    assert_eq!(model.parts[0].mesh.uvs, uv1.to_vec());
    assert!(model.notes.is_empty(), "{:?}", model.notes);

    // Occlusion on set 1 beside a base colour on set 0: occlusion is left out and noted.
    let mat = material(
        json!({ "baseColorTexture": { "index": 0 } }),
        json!({ "occlusionTexture": { "index": 1, "texCoord": 1 } }),
    );
    let model = load("mixed", &square(mat, &[halves(), halves()], UV, &extra));
    assert_eq!(model.parts[0].mesh.uvs, UV.to_vec());
    assert_eq!(model.materials[0].occlusion_texture, None);
    assert_eq!(
        model.notes,
        vec!["occlusion texture on TEXCOORD_1 left out (the others use TEXCOORD_0)".to_string()]
    );
}

#[test]
fn a_plain_model_has_no_notes_and_no_new_material_features() {
    let model = load(
        "plain",
        &square(material(json!({}), json!({})), &[], UV, &Extra::default()),
    );
    let m = &model.materials[0];
    assert!(model.notes.is_empty());
    assert_eq!(
        (m.occlusion_texture, m.uv_transform, m.unlit),
        (None, None, false)
    );
    assert!(model.parts[0].mesh.colors.is_empty());
}

#[test]
fn uv_transform_matches_the_extension_example() {
    // The extension's example: offset (0, 1), a quarter turn, half scale shows the lower
    // left quarter of the image turned clockwise.
    let t = UvTransform {
        offset: [0.0, 1.0],
        rotation: std::f32::consts::FRAC_PI_2,
        scale: [0.5, 0.5],
    };
    let close = |a: [f32; 2], b: [f32; 2]| (a[0] - b[0]).abs() < 1e-6 && (a[1] - b[1]).abs() < 1e-6;
    assert!(close(t.apply([0.0, 0.0]), [0.0, 1.0]));
    assert!(close(t.apply([1.0, 0.0]), [0.0, 0.5]));
    assert!(close(t.apply([0.0, 1.0]), [0.5, 1.0]));
}

// ---- What is drawn ----

#[test]
fn occlusion_texture_darkens_ambient_light_only() {
    let Some(gpu) = gpu() else { return };
    // Occlusion is black on the left half (red channel 0), white on the right.
    let occ = texture(8, |u, _| {
        if u < 0.5 {
            [0, 0, 0, 255]
        } else {
            [255, 255, 255, 255]
        }
    });
    let with = |strength: f32| {
        square(
            material(
                json!({}),
                json!({ "occlusionTexture": { "index": 0, "strength": strength } }),
            ),
            std::slice::from_ref(&occ),
            UV,
            &Extra::default(),
        )
    };
    let full = draw(&gpu, "occ-full", &with(1.0), 0.5, 0.0);
    let (dark, lit) = (at(&full, 0.25, 0.5), at(&full, 0.75, 0.5));
    eprintln!("occlusion: occluded {dark:?}, open {lit:?}");
    assert!(
        near(dark, [0, 0, 0], 2),
        "fully occluded ambient light should be gone: {dark:?}"
    );
    assert!(lit[0] > 150, "open side keeps its ambient light: {lit:?}");

    // Half strength leaves about half the ambient light (in linear light).
    let half = draw(&gpu, "occ-half", &with(0.5), 0.5, 0.0);
    let mid = at(&half, 0.25, 0.5);
    assert!(
        mid[0] > dark[0] + 60 && mid[0] < lit[0] - 20,
        "half strength: {mid:?}"
    );
    assert!(near(at(&half, 0.75, 0.5), lit, 2));

    // Direct light is not occluded.
    let sun = draw(&gpu, "occ-sun", &with(1.0), 0.0, 0.5);
    let (a, b) = (at(&sun, 0.25, 0.5), at(&sun, 0.75, 0.5));
    assert!(
        near(a, b, 2) && a[0] > 100,
        "direct light ignores occlusion: {a:?} {b:?}"
    );
}

#[test]
fn texture_transform_moves_and_turns_the_texture() {
    let Some(gpu) = gpu() else { return };
    let with = |t: Value| {
        square(
            material(
                json!({ "baseColorTexture": { "index": 0, "extensions": { "KHR_texture_transform": t } } }),
                json!({}),
            ),
            &[halves()],
            UV,
            &Extra {
                extensions: vec!["KHR_texture_transform"],
                ..Default::default()
            },
        )
    };
    // Ambient 1 lights a white texel to full; the ambient reflection adds about 0.02 (39 in
    // sRGB) to the other channels.
    let (red, green) = (RED, GREEN);
    let plain = draw(&gpu, "tt-plain", &with(json!({})), 1.0, 0.0);
    assert!(near(at(&plain, 0.25, 0.5), red, 4), "{:?}", at(&plain, 0.25, 0.5));
    assert!(near(at(&plain, 0.75, 0.5), green, 4));

    // Offset half a texture and half the scale: the whole square shows the right half.
    let moved = draw(
        &gpu,
        "tt-moved",
        &with(json!({ "offset": [0.5, 0.0], "scale": [0.5, 1.0] })),
        1.0,
        0.0,
    );
    assert!(
        near(at(&moved, 0.25, 0.5), green, 4),
        "{:?}",
        at(&moved, 0.25, 0.5)
    );
    assert!(near(at(&moved, 0.75, 0.5), green, 4));

    // A quarter turn with offset (0, 1) samples (v, 1 - u): red on top, green below.
    let t = UvTransform {
        offset: [0.0, 1.0],
        rotation: std::f32::consts::FRAC_PI_2,
        scale: [1.0, 1.0],
    };
    assert!(t.apply([0.3, 0.2])[0] < 0.5 && t.apply([0.3, 0.8])[0] > 0.5);
    let turned = draw(
        &gpu,
        "tt-turned",
        &with(json!({ "offset": [0.0, 1.0], "rotation": std::f32::consts::FRAC_PI_2 })),
        1.0,
        0.0,
    );
    assert!(near(at(&turned, 0.3, 0.2), red, 4), "{:?}", at(&turned, 0.3, 0.2));
    assert!(
        near(at(&turned, 0.3, 0.8), green, 4),
        "{:?}",
        at(&turned, 0.3, 0.8)
    );
}

#[test]
fn unlit_material_ignores_the_lights() {
    let Some(gpu) = gpu() else { return };
    let with = |unlit: bool| {
        let rest = if unlit {
            json!({ "extensions": { "KHR_materials_unlit": {} } })
        } else {
            json!({})
        };
        square(
            material(json!({ "baseColorFactor": [0.2, 0.4, 0.6, 1.0] }), rest),
            &[],
            UV,
            &Extra {
                extensions: if unlit {
                    vec!["KHR_materials_unlit"]
                } else {
                    vec![]
                },
                ..Default::default()
            },
        )
    };
    let dim = draw(&gpu, "unlit-dim", &with(true), 0.0, 0.0);
    let bright = draw(&gpu, "unlit-bright", &with(true), 0.3, 2.0);
    let (a, b) = (at(&dim, 0.5, 0.5), at(&bright, 0.5, 0.5));
    eprintln!("unlit: in the dark {a:?}, under lights {b:?}");
    // Linear 0.2, 0.4, 0.6 encoded as sRGB.
    assert!(near(a, [124, 170, 203], 3), "unlit shows its base colour: {a:?}");
    assert!(near(a, b, 1), "lights change nothing: {a:?} {b:?}");
    // The same material lit is black in the dark.
    let lit = draw(&gpu, "lit-dim", &with(false), 0.0, 0.0);
    assert!(near(at(&lit, 0.5, 0.5), [0, 0, 0], 1));
}

#[test]
fn vertex_colours_multiply_the_base_colour() {
    let Some(gpu) = gpu() else { return };
    // Top corners red, bottom corners blue.
    let colors = [
        [1.0, 0.0, 0.0, 1.0],
        [1.0, 0.0, 0.0, 1.0],
        [0.0, 0.0, 1.0, 1.0],
        [0.0, 0.0, 1.0, 1.0],
    ];
    let glb = square(
        material(json!({}), json!({})),
        &[],
        UV,
        &Extra {
            colors: Some(colors),
            ..Default::default()
        },
    );
    let px = draw(&gpu, "colours", &glb, 1.0, 0.0);
    // Near the edges, so the colours are mostly one corner pair's; the middle is a mix.
    let (top, mid, bottom) = (at(&px, 0.5, 0.05), at(&px, 0.5, 0.5), at(&px, 0.5, 0.95));
    eprintln!("vertex colours: top {top:?}, middle {mid:?}, bottom {bottom:?}");
    assert!(top[0] > 240 && top[1] < 45 && top[2] < 100, "top is red: {top:?}");
    assert!(
        bottom[2] > 240 && bottom[1] < 45 && bottom[0] < 100,
        "bottom is blue: {bottom:?}"
    );
    assert!(
        (mid[0] - mid[2]).abs() <= 3 && mid[0] > 150,
        "middle is half and half: {mid:?}"
    );
}

#[test]
fn second_uv_set_is_drawn() {
    let Some(gpu) = gpu() else { return };
    // Set 0 points every corner at the red half; set 1 spans the texture.
    let glb = square(
        material(
            json!({ "baseColorTexture": { "index": 0, "texCoord": 1 } }),
            json!({}),
        ),
        &[halves()],
        [[0.1, 0.5]; 4],
        &Extra {
            uv1: Some(UV),
            ..Default::default()
        },
    );
    let px = draw(&gpu, "uv1", &glb, 1.0, 0.0);
    assert!(near(at(&px, 0.25, 0.5), RED, 4), "{:?}", at(&px, 0.25, 0.5));
    assert!(near(at(&px, 0.75, 0.5), GREEN, 4), "{:?}", at(&px, 0.75, 0.5));
}
