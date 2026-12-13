//! One pinned-pixel test per image format and the quantised glTF reader (AST-6, decision 0550).
//! Fixtures are made by `tools/make_format_fixtures.py`: a 16 x 16 picture of four flat squares
//! (red, green, blue, yellow; the yellow one at alpha 128 in the alpha WebP), and a triangle
//! stored with 16-bit positions. Tests of a format sit behind its cargo feature; the last
//! group runs in a build without the features and checks the message.

#![cfg_attr(
    not(any(feature = "jpeg", feature = "webp", feature = "ktx2")),
    allow(dead_code)
)]

use engine_assets::{Image, load_gltf, load_image};
use std::path::{Path, PathBuf};

fn dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/assets/formats")
}

const RED: [u8; 3] = [224, 32, 32];
const GREEN: [u8; 3] = [32, 200, 40];
const BLUE: [u8; 3] = [40, 48, 208];
const YELLOW: [u8; 3] = [232, 224, 40];

fn pixel(img: &Image, x: u32, y: u32) -> [u8; 4] {
    let i = ((y * img.width + x) * 4) as usize;
    [img.rgba[i], img.rgba[i + 1], img.rgba[i + 2], img.rgba[i + 3]]
}

/// The middle of each square, left to right, top to bottom.
fn squares(img: &Image) -> [[u8; 4]; 4] {
    [
        pixel(img, 4, 4),
        pixel(img, 12, 4),
        pixel(img, 4, 12),
        pixel(img, 12, 12),
    ]
}

/// Each channel within `tol` of the wanted colour (opaque unless `alpha` says otherwise).
fn near(got: [u8; 4], want: [u8; 3], alpha: u8, tol: i32) -> bool {
    (0..3).all(|c| (i32::from(got[c]) - i32::from(want[c])).abs() <= tol)
        && (i32::from(got[3]) - i32::from(alpha)).abs() <= tol
}

fn check_quad(img: &Image, tol: i32, yellow_alpha: u8) {
    assert_eq!((img.width, img.height), (16, 16));
    let s = squares(img);
    assert!(near(s[0], RED, 255, tol), "red square {:?}", s[0]);
    assert!(near(s[1], GREEN, 255, tol), "green square {:?}", s[1]);
    assert!(near(s[2], BLUE, 255, tol), "blue square {:?}", s[2]);
    assert!(near(s[3], YELLOW, yellow_alpha, tol), "yellow square {:?}", s[3]);
}

#[cfg(feature = "jpeg")]
#[test]
fn jpeg_decodes_to_the_pinned_pixels() {
    let img = load_image("quad.jpg", &dir()).unwrap();
    // A lossy file: each square within 3 of its source colour. The values of one machine's
    // decoder (SIMD or not) may differ by one in the last place, so no exact pin.
    check_quad(&img, 3, 255);
    assert_eq!(pixel(&img, 0, 0)[3], 255);
}

#[cfg(feature = "webp")]
#[test]
fn webp_lossy_decodes_to_the_pinned_pixels() {
    let img = load_image("quad.webp", &dir()).unwrap();
    check_quad(&img, 3, 255);
}

#[cfg(feature = "webp")]
#[test]
fn webp_lossless_with_alpha_is_exact() {
    let img = load_image("quad-alpha.webp", &dir()).unwrap();
    check_quad(&img, 0, 128);
    let s = squares(&img);
    assert_eq!(s[0], [224, 32, 32, 255]);
    assert_eq!(s[3], [232, 224, 40, 128]);
}

#[cfg(feature = "ktx2")]
#[test]
fn ktx2_uncompressed_is_exact_and_keeps_its_colour_space() {
    let rgba = load_image("quad-rgba8.ktx2", &dir()).unwrap();
    check_quad(&rgba, 0, 255);
    assert!(rgba.srgb, "R8G8B8A8_SRGB says sRGB");
    let rgb = load_image("quad-rgb8.ktx2", &dir()).unwrap();
    check_quad(&rgb, 0, 255);
    assert!(!rgb.srgb, "R8G8B8_UNORM says linear");
}

#[cfg(feature = "ktx2")]
#[test]
fn ktx2_bc1_blocks_decode_to_the_565_colours() {
    let img = load_image("quad-bc1.ktx2", &dir()).unwrap();
    // 5-6-5 storage: 224 -> 231, 32 -> 33 (the low bits are filled from the high ones); green 200 -> 203.
    let s = squares(&img);
    assert_eq!(s[0], [231, 32, 33, 255]);
    assert_eq!(s[1], [33, 203, 41, 255]);
    check_quad(&img, 9, 255);
}

#[cfg(feature = "ktx2")]
#[test]
fn ktx2_formats_and_layouts_not_supported_say_what() {
    let mut bytes = std::fs::read(dir().join("quad-rgba8.ktx2")).unwrap();
    // VK_FORMAT_R16G16B16A16_SFLOAT = 97 at byte 12.
    bytes[12..16].copy_from_slice(&97u32.to_le_bytes());
    let err = engine_assets::formats::decode_image(&bytes).unwrap_err();
    assert!(
        err.contains("KTX2") && err.contains("R16G16B16A16_SFLOAT"),
        "{err}"
    );
    // supercompressionScheme (byte 44) = 2, zstd.
    let mut bytes = std::fs::read(dir().join("quad-rgba8.ktx2")).unwrap();
    bytes[44..48].copy_from_slice(&2u32.to_le_bytes());
    let err = engine_assets::formats::decode_image(&bytes).unwrap_err();
    assert!(err.contains("supercompression"), "{err}");
    // faceCount (byte 36) = 6: a cube map.
    let mut bytes = std::fs::read(dir().join("quad-rgba8.ktx2")).unwrap();
    bytes[36..40].copy_from_slice(&6u32.to_le_bytes());
    let err = engine_assets::formats::decode_image(&bytes).unwrap_err();
    assert!(err.contains("cube"), "{err}");
}

#[cfg(all(feature = "jpeg", feature = "webp", feature = "ktx2"))]
#[test]
fn format_comes_from_the_bytes_not_the_name() {
    let tmp = std::env::temp_dir().join(format!("sproutyard-formats-{}", std::process::id()));
    std::fs::create_dir_all(&tmp).unwrap();
    for (src, as_name) in [
        ("quad.jpg", "a.png"),
        ("quad.webp", "b.jpg"),
        ("quad-rgba8.ktx2", "c.webp"),
    ] {
        std::fs::copy(dir().join(src), tmp.join(as_name)).unwrap();
        let img = load_image(as_name, &tmp).unwrap_or_else(|e| panic!("{src} as {as_name}: {e}"));
        check_quad(&img, 3, 255);
    }
    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn damaged_files_are_errors_not_panics() {
    for name in [
        "quad.jpg",
        "quad.webp",
        "quad-alpha.webp",
        "quad-rgba8.ktx2",
        "quad-bc1.ktx2",
    ] {
        let bytes = std::fs::read(dir().join(name)).unwrap();
        for cut in [0, 4, 11, 20, bytes.len() / 2, bytes.len() - 1] {
            let _ = engine_assets::formats::decode_image(&bytes[..cut]);
        }
    }
    let err = engine_assets::formats::decode_image(b"GIF89a....").unwrap_err();
    assert!(err.contains("unknown image format"), "{err}");
}

#[test]
fn a_bigger_picture_than_the_limit_is_refused_before_it_is_allocated() {
    // A PNG header would decode through the png crate; a KTX2 header names the size itself.
    if cfg!(feature = "ktx2") {
        let mut bytes = std::fs::read(dir().join("quad-rgba8.ktx2")).unwrap();
        bytes[20..24].copy_from_slice(&0x7FFF_FFFFu32.to_le_bytes());
        bytes[24..28].copy_from_slice(&0x7FFF_FFFFu32.to_le_bytes());
        let err = engine_assets::formats::decode_image(&bytes).unwrap_err();
        assert!(err.contains("limit"), "{err}");
    }
}

#[cfg(feature = "quantized")]
#[test]
fn quantized_mesh_reads_as_floats() {
    let model = load_gltf(&dir().join("quantized-triangle.glb")).unwrap();
    let part = &model.parts[0];
    // 16-bit integer positions stay as the file has them; the node's 0.001 scale is the part's
    // transform, so the triangle is one metre across once drawn.
    assert_eq!(
        part.mesh.positions,
        [[0.0, 0.0, 0.0], [1000.0, 0.0, 0.0], [0.0, 1000.0, 0.0]]
    );
    let far = part
        .transform
        .transform_point3(glam::Vec3::from(part.mesh.positions[1]));
    assert!((far - glam::Vec3::X).length() < 1e-5, "{far:?}");
    // Normalized 8-bit normals: 127 is exactly 1.
    assert_eq!(part.mesh.normals[0], [0.0, 0.0, 1.0]);
    // Normalized 16-bit texture coordinates: 65535 is exactly 1.
    assert_eq!(part.mesh.uvs, [[0.0, 1.0], [1.0, 1.0], [0.0, 0.0]]);
    assert_eq!(part.mesh.indices, [0, 1, 2]);
}

#[cfg(not(feature = "quantized"))]
#[test]
fn quantized_mesh_without_the_feature_names_it() {
    let err = load_gltf(&dir().join("quantized-triangle.glb")).unwrap_err();
    assert!(
        err.contains("KHR_mesh_quantization") && err.contains("`quantized`"),
        "{err}"
    );
}

#[test]
fn compressed_meshes_are_refused_with_their_name() {
    let err = load_gltf(&dir().join("draco-required.glb")).unwrap_err();
    assert!(
        err.contains("KHR_draco_mesh_compression") && err.contains("without mesh compression"),
        "{err}"
    );
}

#[cfg(not(feature = "jpeg"))]
#[test]
fn jpeg_without_the_feature_names_it() {
    let err = load_image("quad.jpg", &dir()).unwrap_err();
    assert!(err.contains("JPEG") && err.contains("`jpeg`"), "{err}");
}

#[cfg(not(feature = "webp"))]
#[test]
fn webp_without_the_feature_names_it() {
    let err = load_image("quad.webp", &dir()).unwrap_err();
    assert!(err.contains("WebP") && err.contains("`webp`"), "{err}");
}

#[cfg(not(feature = "ktx2"))]
#[test]
fn ktx2_without_the_feature_names_it() {
    let err = load_image("quad-rgba8.ktx2", &dir()).unwrap_err();
    assert!(err.contains("KTX2") && err.contains("`ktx2`"), "{err}");
}
