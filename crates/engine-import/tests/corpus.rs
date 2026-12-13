//! Importers against real-world files (AST-2, decision 0542).
//!
//! Imports every file of the corpus that `tools/corpus/fetch.py` fetched (FBX through the
//! converter, glTF through the loader) and checks what a game relies on: nothing panics, bounds
//! are finite, indices are in range, skin weights add up to one, clips have finite lengths and
//! ascending keys, materials exist. Files the importer refuses with a sentence are counted, not
//! failures, but each must be listed in `corpus-known.txt` so a new refusal is noticed.
//!
//! Without `SPROUTYARD_CORPUS` (the folder `fetch.py` filled) the test prints a note and
//! passes; `SPROUTYARD_REQUIRE_CORPUS=1` makes a missing corpus a failure (the nightly job sets
//! it). The corpus is never committed (about 370 MB).

use engine_assets::{ModelData, load_gltf};
use engine_import::fbx::{self, ResolvedImage, TextureRequest};
use std::collections::BTreeMap;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};

/// What one file came to.
#[derive(Debug)]
enum Outcome {
    /// Imported and every invariant held.
    Pass,
    /// The importer said no with a sentence (a corrupt, unsupported or too old file).
    Refused(String),
    /// A broken invariant or a panic: a bug in the importer.
    Fail(String),
}

/// Refusals that are the importer's stated limits, not findings: FBX older than 2011 (the
/// sentence tells the author to re-export) and files of the fuzzer-mutated folder.
fn legacy(results: &[(String, Outcome)], rel: &str) -> bool {
    results
        .iter()
        .any(|(r, o)| r == rel && matches!(o, Outcome::Refused(w) if w.starts_with("FBX file version ")))
}

fn corpus_dir() -> Option<PathBuf> {
    std::env::var_os("SPROUTYARD_CORPUS").map(PathBuf::from)
}

fn files_of(root: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let Ok(rd) = std::fs::read_dir(&dir) else { continue };
        for e in rd.flatten() {
            let p = e.path();
            if p.is_dir() {
                stack.push(p);
            } else if matches!(
                p.extension()
                    .and_then(|x| x.to_str())
                    .map(str::to_ascii_lowercase)
                    .as_deref(),
                Some("fbx" | "glb" | "gltf")
            ) {
                out.push(p);
            }
        }
    }
    out.sort();
    out
}

/// Textures next to the file by name; a missing one is a note, not an error of the importer.
fn resolver(dir: PathBuf) -> impl FnMut(&TextureRequest) -> Result<ResolvedImage, String> {
    move |req| {
        let bytes = match &req.embedded {
            Some(b) => b.clone(),
            None => std::fs::read(dir.join(req.file_name())).map_err(|e| e.to_string())?,
        };
        // As the importer does: a JPEG stays, anything else it can read becomes a PNG, and
        // bytes that are no image leave the texture out.
        if bytes.starts_with(&[0xFF, 0xD8]) && image::load_from_memory(&bytes).is_ok() {
            return Ok(ResolvedImage {
                bytes,
                mime: "image/jpeg",
                origin: "corpus".into(),
            });
        }
        let img = image::load_from_memory(&bytes).map_err(|e| e.to_string())?;
        let mut png = Vec::new();
        img.write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
            .map_err(|e| e.to_string())?;
        Ok(ResolvedImage {
            bytes: png,
            mime: "image/png",
            origin: "corpus".into(),
        })
    }
}

fn check_model(m: &ModelData) -> Result<(), String> {
    let nodes = m.rig.nodes.len();
    for (i, part) in m.parts.iter().enumerate() {
        let me = &part.mesh;
        let n = me.positions.len();
        if part.material >= m.materials.len() {
            return Err(format!(
                "part {i}: material {} of {}",
                part.material,
                m.materials.len()
            ));
        }
        if me.positions.iter().flatten().any(|v| !v.is_finite()) {
            return Err(format!("part {i}: non-finite position"));
        }
        if me.indices.len() % 3 != 0 || me.indices.iter().any(|&x| x as usize >= n) {
            return Err(format!(
                "part {i}: bad indices ({} for {n} vertices)",
                me.indices.len()
            ));
        }
        if !me.normals.is_empty() && me.normals.len() != n {
            return Err(format!("part {i}: {} normals for {n} vertices", me.normals.len()));
        }
        if me.normals.iter().flatten().any(|v| !v.is_finite()) {
            return Err(format!("part {i}: non-finite normal"));
        }
        if !me.uvs.is_empty() && me.uvs.len() != n {
            return Err(format!("part {i}: {} uvs for {n} vertices", me.uvs.len()));
        }
        if part.transform.to_cols_array().iter().any(|v| !v.is_finite()) {
            return Err(format!("part {i}: non-finite transform"));
        }
        if part.node.is_some_and(|nd| nd >= nodes) {
            return Err(format!("part {i}: node out of range"));
        }
        if let Some(s) = part.skin {
            let Some(skin) = m.rig.skins.get(s) else {
                return Err(format!("part {i}: skin {s} of {}", m.rig.skins.len()));
            };
            if me.joints.len() != n || me.weights.len() != n {
                return Err(format!(
                    "part {i}: skinned, {} joint sets for {n} vertices",
                    me.joints.len()
                ));
            }
            for (v, (j, w)) in me.joints.iter().zip(&me.weights).enumerate() {
                let sum: f32 = w.iter().sum();
                if w.iter().any(|x| !x.is_finite() || *x < 0.0) || (sum - 1.0).abs() > 1e-3 {
                    return Err(format!("part {i}: vertex {v} weights {w:?} sum {sum}"));
                }
                if j.iter()
                    .zip(w)
                    .any(|(&jj, &ww)| ww > 0.0 && jj as usize >= skin.joints.len())
                {
                    return Err(format!("part {i}: vertex {v} joint out of range"));
                }
            }
        }
        for t in &me.morph_targets {
            if t.positions.len() != n || t.positions.iter().flatten().any(|v| !v.is_finite()) {
                return Err(format!("part {i}: bad morph target"));
            }
        }
    }
    for (i, r) in m.rig.nodes.iter().enumerate() {
        if r.parent.is_some_and(|p| p >= nodes || p == i) {
            return Err(format!("node {i}: bad parent"));
        }
        if r.translation
            .iter()
            .chain(&r.rotation)
            .chain(&r.scale)
            .any(|v| !v.is_finite())
        {
            return Err(format!("node {i}: non-finite transform"));
        }
    }
    for (i, s) in m.rig.skins.iter().enumerate() {
        if s.joints.iter().any(|&j| j >= nodes) || s.inverse_bind.len() != s.joints.len() {
            return Err(format!("skin {i}: bad joints or inverse binds"));
        }
        if s.inverse_bind.iter().flatten().any(|v| !v.is_finite()) {
            return Err(format!("skin {i}: non-finite inverse bind"));
        }
    }
    for (i, c) in m.rig.clips.iter().enumerate() {
        if !c.duration.is_finite() || c.duration < 0.0 {
            return Err(format!("clip {i}: duration {}", c.duration));
        }
        for ch in &c.channels {
            let per_key = ch.width
                * if ch.interpolation == engine_assets::rig::Interpolation::CubicSpline {
                    3
                } else {
                    1
                };
            if ch.node >= nodes || ch.width == 0 || ch.values.len() != ch.times.len() * per_key {
                return Err(format!(
                    "clip {i}: channel shape ({} keys, {} values)",
                    ch.times.len(),
                    ch.values.len()
                ));
            }
            if ch.times.windows(2).any(|w| w[1] < w[0]) || ch.times.iter().any(|t| !t.is_finite()) {
                return Err(format!("clip {i}: key times not ascending and finite"));
            }
            if ch.values.iter().any(|v| !v.is_finite()) {
                return Err(format!("clip {i}: non-finite key value"));
            }
        }
    }
    for (i, mat) in m.materials.iter().enumerate() {
        let tex = [
            mat.base_color_texture,
            mat.metallic_roughness_texture,
            mat.normal_texture,
            mat.emissive_texture,
            mat.occlusion_texture,
        ];
        if tex.iter().flatten().any(|&t| t >= m.images.len()) {
            return Err(format!("material {i}: image index out of range"));
        }
        if mat.base_color.iter().any(|v| !v.is_finite()) {
            return Err(format!("material {i}: non-finite colour"));
        }
    }
    // Finite bounds: the box of every part, moved by its rest transform.
    for part in &m.parts {
        for p in &part.mesh.positions {
            if !part.transform.transform_point3((*p).into()).is_finite() {
                return Err("non-finite bounds".into());
            }
        }
    }
    Ok(())
}

fn import_one(path: &Path, scratch: &Path, id: usize) -> Outcome {
    let is_fbx = path.extension().is_some_and(|e| e.eq_ignore_ascii_case("fbx"));
    let run = || -> Outcome {
        let model_path = if is_fbx {
            let Ok(bytes) = std::fs::read(path) else {
                return Outcome::Fail("unreadable".into());
            };
            let dir = path.parent().map(Path::to_path_buf).unwrap_or_default();
            let converted = match fbx::convert(&bytes, Default::default(), &mut resolver(dir)) {
                Ok(c) => c,
                Err(e) => return Outcome::Refused(e),
            };
            // An FBX with no triangles (a skeleton, curves, a light, a camera) converts to a
            // file with nothing to draw, which the model loader refuses with a sentence.
            if converted.summary.triangles == 0 {
                return Outcome::Refused("the file has no triangle meshes".into());
            }
            let out = scratch.join(format!("{id}.glb"));
            if std::fs::write(&out, &converted.glb).is_err() {
                return Outcome::Fail("cannot write the converted file".into());
            }
            out
        } else {
            path.to_path_buf()
        };
        let model = match load_gltf(&model_path) {
            Ok(m) => m,
            // A glTF the loader refuses with a sentence is a refusal; the same on a file
            // the converter wrote is a converter bug.
            Err(e) if is_fbx => return Outcome::Fail(format!("converted file does not load: {e}")),
            Err(e) => return Outcome::Refused(e),
        };
        match check_model(&model) {
            Ok(()) => Outcome::Pass,
            Err(e) => Outcome::Fail(e),
        }
    };
    let out = catch_unwind(AssertUnwindSafe(run)).unwrap_or_else(|_| Outcome::Fail("panic".into()));
    if is_fbx {
        let _ = std::fs::remove_file(scratch.join(format!("{id}.glb")));
    }
    out
}

/// `corpus-known.txt`: one line per file that is allowed to be refused or to fail, as
/// `<source>/<path> | <reason>`. A file that now passes, or a listed one that is gone, fails
/// the test, so the list only shrinks.
fn known() -> BTreeMap<String, String> {
    let text = std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/corpus-known.txt"))
        .unwrap_or_default();
    text.lines()
        .filter(|l| !l.trim().is_empty() && !l.starts_with('#'))
        .filter_map(|l| l.split_once(" | "))
        .map(|(a, b)| (a.trim().to_string(), b.trim().to_string()))
        .collect()
}

#[test]
fn every_corpus_file_imports_or_is_refused_with_a_sentence() {
    let Some(root) = corpus_dir() else {
        assert!(
            std::env::var_os("SPROUTYARD_REQUIRE_CORPUS").is_none(),
            "SPROUTYARD_REQUIRE_CORPUS is set but SPROUTYARD_CORPUS is not"
        );
        eprintln!("corpus: SPROUTYARD_CORPUS not set; fetch with tools/corpus/fetch.py (skipped)");
        return;
    };
    let files = files_of(&root);
    let scratch = engine_host::temp_dir("corpus").unwrap();
    let next = AtomicUsize::new(0);
    let results: Mutex<Vec<(String, Outcome)>> = Mutex::new(Vec::new());
    let workers = std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(2)
        .min(8);
    std::thread::scope(|s| {
        for _ in 0..workers {
            std::thread::Builder::new()
                .stack_size(32 << 20)
                .spawn_scoped(s, || {
                    loop {
                        let i = next.fetch_add(1, Ordering::Relaxed);
                        let Some(path) = files.get(i) else { break };
                        let rel = path
                            .strip_prefix(&root)
                            .unwrap_or(path)
                            .to_string_lossy()
                            .replace('\\', "/");
                        let out = import_one(path, scratch.path(), i);
                        if let Ok(mut r) = results.lock() {
                            r.push((rel, out));
                        }
                    }
                })
                .unwrap();
        }
    });
    let mut results = results.into_inner().unwrap();
    results.sort_by(|a, b| a.0.cmp(&b.0));

    // A tab-separated report of every file, for the nightly job's artifact.
    if let Some(report) = std::env::var_os("SPROUTYARD_CORPUS_REPORT") {
        let mut text = String::new();
        for (rel, out) in &results {
            let (kind, why) = match out {
                Outcome::Pass => ("pass", ""),
                Outcome::Refused(w) => ("refused", w.as_str()),
                Outcome::Fail(w) => ("fail", w.as_str()),
            };
            let why = why
                .replace(scratch.path().to_string_lossy().as_ref(), "<tmp>")
                .replace(['\t', '\n'], " ");
            text.push_str(&format!("{rel}\t{kind}\t{why}\n"));
        }
        std::fs::write(report, text).unwrap();
    }

    let known = known();
    let (mut pass, mut refused, mut problems) = (0, 0, Vec::new());
    let mut by_source: BTreeMap<String, [usize; 3]> = BTreeMap::new();
    let mut seen_known = Vec::new();
    for (rel, out) in &results {
        let src = rel.split('/').next().unwrap_or("").to_string();
        let row = by_source.entry(src).or_default();
        match out {
            Outcome::Pass if known.contains_key(rel) => {
                problems.push(format!("{rel}: now passes, remove it from corpus-known.txt"))
            }
            Outcome::Pass => {
                pass += 1;
                row[0] += 1;
            }
            Outcome::Refused(why) | Outcome::Fail(why) if known.contains_key(rel) => {
                seen_known.push(rel.clone());
                row[1] += 1;
                refused += 1;
                let _ = why;
            }
            Outcome::Refused(_) if rel.contains("/fuzz/") || legacy(&results, rel) => row[1] += 1,
            Outcome::Refused(why) => {
                row[1] += 1;
                problems.push(format!(
                    "{rel}: refused: {why} (list it in corpus-known.txt or fix)"
                ));
            }
            Outcome::Fail(why) => {
                row[2] += 1;
                problems.push(format!("{rel}: FAIL: {why}"));
            }
        }
    }
    for k in known.keys() {
        if !seen_known.contains(k) && !results.iter().any(|(r, _)| r == k) {
            problems.push(format!("{k}: listed in corpus-known.txt but not in the corpus"));
        }
    }
    eprintln!(
        "corpus: {} files, {pass} pass, {refused} known refusals",
        results.len()
    );
    for (src, [p, r, f]) in &by_source {
        eprintln!("  {src}: {p} pass, {r} known, {f} fail");
    }
    for p in problems.iter().take(80) {
        eprintln!("  {p}");
    }
    assert!(
        problems.is_empty(),
        "{} corpus problems (first 80 above)",
        problems.len()
    );
    if std::env::var_os("SPROUTYARD_REQUIRE_CORPUS").is_some() {
        assert!(
            results.len() >= 100,
            "the corpus has {} files, at least 100 wanted",
            results.len()
        );
        assert!(
            by_source.len() >= 5,
            "the corpus has {} sources, at least 5 wanted",
            by_source.len()
        );
    }
}

/// The fixtures of `tests/fixtures/real/` each broke the importer once (see `SOURCES.md`
/// there); they must import and pass every invariant, with no network and no corpus.
#[test]
fn committed_real_world_fixtures_import() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/real");
    let scratch = engine_host::temp_dir("corpus-fixtures").unwrap();
    let files = files_of(&dir);
    assert!(files.len() >= 7, "fixtures went missing: {}", files.len());
    for (i, f) in files.iter().enumerate() {
        match import_one(f, scratch.path(), i) {
            Outcome::Pass => {}
            other => panic!("{}: {other:?}", f.display()),
        }
    }
}
