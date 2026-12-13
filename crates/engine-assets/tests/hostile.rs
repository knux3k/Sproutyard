//! Hostile input for the model, image and bake readers (TLS-8, decision 0642): a damaged or
//! planted file is an error sentence, never a panic and never a huge allocation.
#[path = "../../../tools/hostile/hostile.rs"]
mod hostile;

use engine_assets::crowd::CrowdBake;
use engine_assets::hdr::decode_radiance;
use engine_assets::{decode_png, decode_png_heights, load_gltf};

fn files(names: &[&str]) -> Vec<Vec<u8>> {
    names
        .iter()
        .map(|n| {
            std::fs::read(format!(
                "{}/../../examples/assets/{n}",
                env!("CARGO_MANIFEST_DIR")
            ))
            .unwrap()
        })
        .collect()
}

#[test]
fn png_never_panics() {
    let corpus = files(&["panel.png", "tiles-16.png", "valley.png"]);
    for c in &corpus {
        assert!(decode_png(c).is_ok(), "the seeds decode");
    }
    hostile::run("png", &corpus, 1 << 17, |b| {
        let _ = decode_png(b);
    });
    hostile::run("png-heights", &corpus, 1 << 17, |b| {
        let _ = decode_png_heights(b);
    });
}

#[test]
fn radiance_never_panics() {
    let corpus = files(&["flat-2.hdr", "sky-sun.hdr"]);
    for c in &corpus {
        assert!(decode_radiance(c).is_ok(), "the seeds decode");
    }
    hostile::run("radiance", &corpus, 1 << 17, |b| {
        let _ = decode_radiance(b);
    });
}

#[test]
fn crowd_bakes_never_panic() {
    let corpus = files(&["knight.crowd"]);
    assert!(CrowdBake::from_bytes(&corpus[0]).is_ok());
    hostile::run("crowd-bake", &corpus, 1 << 17, |b| {
        let _ = CrowdBake::from_bytes(b);
    });
}

#[test]
fn models_never_panic() {
    let corpus = files(&["gem.glb", "lamp.glb"]);
    let dir = engine_host::temp_dir("hostile-glb").unwrap();
    let path = dir.path().join("m.glb");
    for c in &corpus {
        std::fs::write(&path, c).unwrap();
        assert!(load_gltf(&path).is_ok(), "the seeds load");
    }
    hostile::run("glb", &corpus, 1 << 17, |b| {
        std::fs::write(&path, b).unwrap();
        let _ = load_gltf(&path);
    });
}

/// Every file the run found that broke a reader is kept here (decision 0642) and must be
/// refused with a sentence. The names say what was wrong with the file.
#[test]
fn found_files_are_refused_not_panics() {
    let dir = engine_host::temp_dir("hostile-found").unwrap();
    let path = dir.path().join("m.glb");
    let found = std::fs::read_dir(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/hostile-fixtures")).unwrap();
    let mut n = 0;
    for f in found {
        let f = f.unwrap().path();
        std::fs::copy(&f, &path).unwrap();
        let e = load_gltf(&path).unwrap_err();
        eprintln!("{}: {e}", f.display());
        n += 1;
    }
    assert!(n >= 5, "the fixtures are there");
}
