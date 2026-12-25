//! No loader opens a game file except through `engine_host::files` (decision 0563, roadmap
//! package AST-15). Greps the crates that load what a game ships (scenes, prefabs, images,
//! models, sounds, music, scripts, jobs, shaders, graphs, fonts, input files) for the ways a
//! file can be opened around the layer. Test modules at the end of a file are skipped.

use std::path::{Path, PathBuf};

/// Crates whose code loads a game's own files while it runs, and the runner in the agent.
const LOADERS: &[&str] = &[
    "crates/engine-core/src",
    "crates/engine-assets/src",
    "crates/engine-anim/src",
    "crates/engine-audio/src",
    "crates/engine-synth/src",
    "crates/engine-script/src",
    "crates/engine-jobs-ts/src",
    "crates/engine-render/src",
    "crates/engine-input/src",
    "crates/engine-ui3d/src",
    "crates/engine-tilemap/src",
    "crates/engine-physics/src",
    "crates/engine-xr/src",
    "crates/engine-openxr/src",
    "crates/engine-net/src",
    "crates/engine-cells/src",
    "crates/engine-fluid/src",
    "crates/engine-l10n/src",
    "crates/engine-nav/src",
    "crates/engine-path/src",
    "crates/engine-scatter/src",
    "crates/engine-terrain/src",
    "crates/engine-timeline/src",
    "crates/engine-weather/src",
    "crates/engine-ask/src",
    "crates/engine-agent/src/engine.rs",
];

/// Ways to open or look at a file without the layer.
const AROUND: &[&str] = &[
    "fs::read(",
    "fs::read_to_string(",
    "File::open(",
    "fs::metadata(",
    "read_dir(",
    "Gltf::open(",
    "gltf::import(",
    "import_buffers(",
    "from_file(",
    ".exists()",
    ".is_file()",
];

/// Files that read something other than a game's own files, with why.
const ALLOWED: &[(&str, &str, &str)] = &[
    (
        "crates/engine-assets/src/disk_cache.rs",
        "fs::read(",
        "the texture and STEP model caches in the per-user cache folder",
    ),
    (
        "crates/engine-assets/src/disk_cache.rs",
        "read_dir(",
        "evicting from those caches",
    ),
    (
        "crates/engine-core/src/brand.rs",
        ".exists()",
        "per-user config folders under the old and new engine name",
    ),
    (
        "crates/engine-input/src/bindings.rs",
        "fs::read_to_string(",
        "the player's own key bindings in the per-user folder",
    ),
    (
        "crates/engine-script/src/imports.rs",
        ".is_file()",
        "finding the project's root by its manifest, not reading game content",
    ),
    (
        "crates/engine-openxr/src/lib.rs",
        ".exists()",
        "an OpenXR runtime's manifest on the machine",
    ),
    (
        "crates/engine-cells/src/ahead.rs",
        "fs::metadata(",
        "the size and time of the loose file the layer picked, to see it change while editing",
    ),
    (
        "crates/engine-cells/src/far.rs",
        "fs::read_to_string(",
        "baking far views from a source folder",
    ),
    (
        "crates/engine-cells/src/far.rs",
        "read_dir(",
        "baking far views in a source folder",
    ),
    (
        "crates/engine-l10n/src/extract.rs",
        "read_dir(",
        "scanning a source folder for text to translate",
    ),
    (
        "crates/engine-l10n/src/extract.rs",
        "fs::metadata(",
        "the same scan",
    ),
    (
        "crates/engine-l10n/src/extract.rs",
        "fs::read_to_string(",
        "the same scan",
    ),
];

fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn rust_files(path: &Path, out: &mut Vec<PathBuf>) {
    if path.is_file() {
        if path.extension().is_some_and(|e| e == "rs") {
            out.push(path.to_path_buf());
        }
        return;
    }
    let mut entries: Vec<_> = std::fs::read_dir(path)
        .unwrap()
        .flatten()
        .map(|e| e.path())
        .collect();
    entries.sort();
    for e in entries {
        rust_files(&e, out);
    }
}

/// The text before a file's test module.
fn code_part(text: &str) -> &str {
    let mut at = 0;
    while let Some(i) = text[at..].find("#[cfg(test)]") {
        let start = at + i;
        let rest = text[start + "#[cfg(test)]".len()..].trim_start();
        if rest.starts_with("mod ") {
            return &text[..start];
        }
        at = start + 1;
    }
    text
}

#[test]
fn no_loader_opens_a_game_file_around_the_layer() {
    let root = repo();
    let mut files = Vec::new();
    for dir in LOADERS {
        let path = root.join(dir);
        assert!(path.exists(), "{dir} is gone: correct LOADERS");
        rust_files(&path, &mut files);
    }
    assert!(files.len() > 50, "found only {} files", files.len());
    let mut found = Vec::new();
    let mut used = vec![false; ALLOWED.len()];
    for file in &files {
        let shown = file
            .strip_prefix(&root)
            .unwrap()
            .to_string_lossy()
            .replace('\\', "/");
        let text = std::fs::read_to_string(file).unwrap();
        for (n, line) in code_part(&text).lines().enumerate() {
            if line.trim_start().starts_with("//") {
                continue;
            }
            for way in AROUND {
                if !line.contains(way) {
                    continue;
                }
                match ALLOWED.iter().position(|(f, w, _)| *f == shown && w == way) {
                    Some(i) => used[i] = true,
                    None => found.push(format!("{shown}:{}: `{way}`", n + 1)),
                }
            }
        }
    }
    assert!(
        found.is_empty(),
        "read game files through engine_host::files (read, read_to_string, open, size, exists), \
         or add the file to ALLOWED with why it is not a game file:\n{}",
        found.join("\n")
    );
    for (i, (f, w, _)) in ALLOWED.iter().enumerate() {
        assert!(
            used[i],
            "ALLOWED lists `{w}` in {f}, which no longer has it: remove the line"
        );
    }
}
