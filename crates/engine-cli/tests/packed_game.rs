//! Packed games (roadmap package AST-12, decisions 0558 to 0560): a game whose files sit in
//! one pack beside the binary runs exactly as the loose game does, a change to one file
//! changes one blob, and a damaged pack is reported, never crashed on.
//!
//! The package folders here are made by hand from the library calls `package_build` uses
//! (`engine_agent::package::prepare`, `engine_package::pack::write`) with the test's own CLI
//! binary, so no release build runs; the build itself is covered by the package workflow.
#![cfg(all(feature = "package", feature = "script"))]

use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::process::Command;

fn examples() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples")
}

fn fresh(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("sproutyard-packed-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

/// A package folder of `game_dir`: the CLI binary, the pack, the files that stay loose and a
/// manifest naming the pack. Returns the folder and the game.
fn package(game_dir: &Path, tag: &str) -> (PathBuf, engine_package::Game) {
    let game = engine_package::read_game(game_dir).unwrap();
    let out = fresh(tag);
    let prepared = engine_agent::package::prepare(
        game_dir,
        &game.files,
        &[engine_render::assets::compress::Codec::Bc7],
    )
    .unwrap();
    let scripts = game.files.iter().filter(|f| f.ends_with(".ts")).count();
    assert_eq!(
        prepared.iter().filter(|p| p.what == "js").count(),
        scripts,
        "every script is prepared"
    );
    let stats = engine_package::pack::write(game_dir, &game, &prepared, &["bc7"], &out).unwrap();
    assert_eq!(stats.files, game.files.len());
    for f in game
        .files
        .iter()
        .filter(|f| engine_package::pack::stays_loose(&game, f))
    {
        let to = out.join(f);
        std::fs::create_dir_all(to.parent().unwrap()).unwrap();
        std::fs::copy(game_dir.join(f), to).unwrap();
    }
    let manifest = json!({
        "format": engine_package::FORMAT, "version": 1, "game": game.name, "entry": game.entry,
        "pack": engine_package::pack::PACK_FILE,
    });
    std::fs::write(out.join(engine_package::MANIFEST), manifest.to_string()).unwrap();
    let bin = out.join(Path::new(env!("CARGO_BIN_EXE_sproutyard")).file_name().unwrap());
    // A link where the file system allows one: a debug binary is hundreds of megabytes.
    if std::fs::hard_link(env!("CARGO_BIN_EXE_sproutyard"), &bin).is_err() {
        std::fs::copy(env!("CARGO_BIN_EXE_sproutyard"), &bin).unwrap();
    }
    (out, game)
}

fn bin_in(dir: &Path) -> PathBuf {
    dir.join(Path::new(env!("CARGO_BIN_EXE_sproutyard")).file_name().unwrap())
}

/// Runs `scene` headless for `ticks` with `bin` in `dir`; the JSON answer and stderr.
fn run(bin: &Path, dir: &Path, scene: &str, ticks: u32) -> (Value, String, bool) {
    let out = Command::new(bin)
        .current_dir(dir)
        .args([
            "--json",
            "run",
            scene,
            "--headless",
            "--ticks",
            &ticks.to_string(),
            "--seed",
            "3",
        ])
        .output()
        .unwrap();
    let v = serde_json::from_slice(&out.stdout).unwrap_or(Value::Null);
    (
        v,
        String::from_utf8_lossy(&out.stderr).into_owned(),
        out.status.success(),
    )
}

#[test]
fn a_packed_game_runs_every_scene_to_the_same_state_hash() {
    let game_dir = examples().join("starter-adventure");
    let (packed, game) = package(&game_dir, "same-hash");
    // Only the files opened by path are loose: every scene and script is in the pack.
    assert!(!packed.join(&game.entry).exists());
    let scenes: Vec<&String> = game.files.iter().filter(|f| f.ends_with(".scene.json")).collect();
    assert!(scenes.len() >= 2, "{scenes:?}");
    for scene in scenes {
        let (loose, err_l, ok_l) = run(Path::new(env!("CARGO_BIN_EXE_sproutyard")), &game_dir, scene, 90);
        let (inpack, err_p, ok_p) = run(&bin_in(&packed), &packed, scene, 90);
        assert!(
            ok_l && ok_p,
            "{scene}: loose {loose} {err_l}\npacked {inpack} {err_p}"
        );
        assert_eq!(loose["state_hash"], inpack["state_hash"], "{scene}");
    }
}

fn copy_tree(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for e in std::fs::read_dir(from).unwrap().flatten() {
        let (p, t) = (e.path(), to.join(e.file_name()));
        if p.is_dir() {
            copy_tree(&p, &t);
        } else {
            std::fs::copy(&p, &t).unwrap();
        }
    }
}

/// A game folder of its own: one scene split into cells, one with a custom fluid types file,
/// and one drawn from a world recipe.
fn game_of_many_files(tag: &str, rules: Value) -> PathBuf {
    let dir = fresh(tag);
    copy_tree(&examples().join("world-cells"), &dir);
    copy_tree(&examples().join("world-recipe"), &dir.join("recipe"));
    std::fs::create_dir_all(dir.join("assets")).unwrap();
    for f in [
        "fluid-gases.scene.json",
        "fluid-gases.fluids.json",
        "assets/fluid-basin.png",
    ] {
        std::fs::copy(examples().join(f), dir.join(f)).unwrap();
    }
    let mut project = json!({
        "format": "marionette.project", "version": 1, "name": "many-files",
        "package": { "entry": "world.scene.json" },
    });
    project["mods"] = rules;
    std::fs::write(dir.join("marionette.json"), project.to_string()).unwrap();
    dir
}

/// A cell that is not found is an empty cell, so a pack that hides them gives another world and
/// no error; a fluid types file that is not found refuses the scene (decision 0776).
#[test]
fn a_packed_game_finds_its_cells_and_its_fluid_types() {
    let game_dir = game_of_many_files("many-files", json!({}));
    let (packed, _) = package(&game_dir, "many-files-packed");
    assert!(!packed.join("cells").exists());
    for scene in [
        "world.scene.json",
        "fluid-gases.scene.json",
        "recipe/world.scene.json",
    ] {
        let (loose, err_l, ok_l) = run(Path::new(env!("CARGO_BIN_EXE_sproutyard")), &game_dir, scene, 120);
        let (inpack, err_p, ok_p) = run(&bin_in(&packed), &packed, scene, 120);
        assert!(
            ok_l && ok_p,
            "{scene}: loose {loose} {err_l}\npacked {inpack} {err_p}"
        );
        assert_eq!(loose["state_hash"], inpack["state_hash"], "{scene}");
    }
}

/// The device check asks for a picture of a packaged game's scene, which is in the pack.
#[test]
fn the_device_check_renders_a_packed_game() {
    let (packed, _) = package(&examples().join("starter-maze"), "device-check");
    let out = Command::new(bin_in(&packed))
        .current_dir(&packed)
        .args(["--json", "device-check", "--ticks", "30"])
        .output()
        .unwrap();
    let v: Value = serde_json::from_slice(&out.stdout).unwrap_or(Value::Null);
    let err = String::from_utf8_lossy(&out.stderr);
    let stability = v["checks"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|c| c["name"] == "stability")
        .unwrap_or_else(|| panic!("no stability check: {v} {err}"));
    let modes = stability["detail"]["modes"].as_array().unwrap();
    assert!(
        modes
            .iter()
            .any(|m| m["mode"].as_str().is_some_and(|m| m.contains("render"))),
        "{stability}"
    );
}

#[test]
fn a_damaged_pack_is_reported_not_crashed_on() {
    let game_dir = examples().join("starter-maze");
    let (packed, game) = package(&game_dir, "damaged");
    let pack_path = packed.join(engine_package::pack::PACK_FILE);
    let good = std::fs::read(&pack_path).unwrap();
    let pack = engine_host::pack::Pack::open(&pack_path).unwrap();
    let entry = pack
        .find(engine_host::pack::Kind::File, &game.entry)
        .unwrap()
        .clone();
    let blob = pack.blobs()[entry.blob as usize].clone();
    drop(pack);

    // One byte of the entry scene's blob: the pack opens, the scene does not load.
    let mut bytes = good.clone();
    bytes[(blob.offset + blob.stored / 2) as usize] ^= 0x20;
    std::fs::write(&pack_path, &bytes).unwrap();
    let (v, err, ok) = run(&bin_in(&packed), &packed, &game.entry, 10);
    let all = format!("{v} {err}");
    assert!(!ok && all.contains("pack.corrupt"), "{all}");
    assert!(!err.contains("panicked"), "{err}");
    let mut agent = engine_agent::Agent::new(&packed, true);
    let check = agent.call("package_pack_check", json!({ "pack": "." })).unwrap();
    assert_eq!(check["ok"], false, "{check}");
    assert!(
        check["damaged"][0].as_str().unwrap().starts_with(&game.entry),
        "{check}"
    );

    // The table: the pack is refused before anything runs.
    let mut bytes = good.clone();
    let at = bytes.len() - 3;
    bytes[at] ^= 0x01;
    std::fs::write(&pack_path, &bytes).unwrap();
    let (v, err, ok) = run(&bin_in(&packed), &packed, &game.entry, 10);
    assert!(
        !ok && err.contains("pack.corrupt") && err.contains("table"),
        "{v} {err}"
    );
    assert!(!err.contains("panicked"), "{err}");

    // Whole again: it runs, and the check passes.
    std::fs::write(&pack_path, &good).unwrap();
    let (v, err, ok) = run(&bin_in(&packed), &packed, &game.entry, 10);
    assert!(ok, "{v} {err}");
    let check = agent
        .call("package_pack_check", json!({ "pack": "game.pack" }))
        .unwrap();
    assert_eq!(check["ok"], true, "{check}");
    assert!(check["files"].as_u64().unwrap() > 0 && check["prepared"].as_u64().unwrap() > 0);
}

#[test]
fn changing_one_texture_changes_one_blob() {
    // A small game: a scene and two textures.
    let game_dir = fresh("one-blob-game");
    std::fs::write(game_dir.join("marionette.json"), r#"{"name": "blobs"}"#).unwrap();
    std::fs::create_dir_all(game_dir.join("scenes")).unwrap();
    std::fs::write(
        game_dir.join("scenes/main.scene.json"),
        r#"{"format":"marionette.scene","version":1,"entities":[]}"#,
    )
    .unwrap();
    std::fs::create_dir_all(game_dir.join("assets")).unwrap();
    let png = |c: u8| engine_render::assets::encode_png(8, 8, &[c, 40, 80, 255].repeat(64));
    std::fs::write(game_dir.join("assets/a.png"), png(10)).unwrap();
    std::fs::write(game_dir.join("assets/b.png"), png(200)).unwrap();
    let blobs = |tag: &str| -> Vec<[u8; 32]> {
        let mut game = engine_package::read_game(&game_dir).unwrap();
        // Unreferenced assets are dropped from a plan; this test packs them all.
        game.files.append(&mut game.left_out);
        game.files.sort();
        let out = fresh(tag);
        engine_package::pack::write(&game_dir, &game, &[], &["bc7"], &out).unwrap();
        let pack = engine_host::pack::Pack::open(&out.join(engine_package::pack::PACK_FILE)).unwrap();
        pack.blobs().iter().map(|b| b.sha256).collect()
    };
    let before = blobs("one-blob-before");
    std::fs::write(game_dir.join("assets/a.png"), png(11)).unwrap();
    let after = blobs("one-blob-after");
    assert_eq!(before.len(), after.len());
    let changed = before.iter().zip(&after).filter(|(a, b)| a != b).count();
    assert_eq!(changed, 1, "one blob differs");
}

/// A copy of the example material ball whose textures are `size` x `size`: a stand-in for a
/// game's own art (the repository keeps no large fixtures).
fn big_textured_glb(size: u32) -> Vec<u8> {
    use engine_render::assets::glb_clips::{join_glb, split_glb};
    let bytes = std::fs::read(examples().join("assets/material-ball.glb")).unwrap();
    let (mut doc, mut bin) = split_glb(&bytes).unwrap();
    let count = doc["images"].as_array().map_or(0, Vec::len);
    for i in 0..count {
        // Smooth color with a little noise: compresses about like a photo.
        let mut seed = 0x9e37_79b9u32.wrapping_mul(i as u32 + 1);
        let mut rgba = Vec::with_capacity((size * size * 4) as usize);
        for y in 0..size {
            for x in 0..size {
                seed ^= seed << 13;
                seed ^= seed >> 17;
                seed ^= seed << 5;
                let n = (seed & 31) as u8;
                rgba.extend([
                    (x / 8) as u8 ^ n,
                    (y / 8) as u8 ^ n,
                    ((x + y) / 16) as u8 ^ n,
                    255,
                ]);
            }
        }
        let png = engine_render::assets::encode_png(size, size, &rgba);
        while !bin.len().is_multiple_of(4) {
            bin.push(0);
        }
        let views = doc["bufferViews"].as_array_mut().unwrap();
        views.push(json!({ "buffer": 0, "byteOffset": bin.len(), "byteLength": png.len() }));
        let view = views.len() - 1;
        bin.extend_from_slice(&png);
        doc["images"][i] = json!({ "bufferView": view, "mimeType": "image/png" });
    }
    doc["buffers"][0]["byteLength"] = json!(bin.len());
    join_glb(&doc, &bin)
}

/// Seconds from start to exit of `<bin> screenshot <scene>` in `dir`, with the texture cache
/// off (a player's first start). `None` without a GPU.
fn first_start(bin: &Path, dir: &Path, scene: &str) -> Option<(f64, String)> {
    let started = std::time::Instant::now();
    let out = Command::new(bin)
        .current_dir(dir)
        .env("SPROUTYARD_TEXTURE_CACHE", "off")
        .args(["--json", "screenshot", scene, "--ticks", "1", "--out", "shot.png"])
        .output()
        .unwrap();
    let secs = started.elapsed().as_secs_f64();
    let v: Value = serde_json::from_slice(&out.stdout).unwrap_or(Value::Null);
    if !out.status.success() {
        assert!(
            std::env::var("SPROUTYARD_REQUIRE_GPU").as_deref() != Ok("1"),
            "{v} {}",
            String::from_utf8_lossy(&out.stderr)
        );
        return None;
    }
    Some((secs, v["sha256"].as_str().unwrap_or_default().to_string()))
}

/// Cold start, loose against packed, of the showcase scene and of the same scene with three
/// 2048x2048 textures under `TextureCompression`. Prints the numbers; the packed pictures must
/// be the loose ones. Ignored: it takes minutes in a debug build and needs a GPU
/// (`cargo test --release -p engine-cli --features package --test packed_game -- --ignored`).
#[test]
#[ignore = "timing: run in release on a machine with a GPU"]
fn cold_start_numbers() {
    let game_dir = fresh("cold-start-game");
    std::fs::create_dir_all(game_dir.join("assets")).unwrap();
    std::fs::write(game_dir.join("assets/big.glb"), big_textured_glb(2048)).unwrap();
    std::fs::copy(examples().join("assets/gem.glb"), game_dir.join("assets/gem.glb")).unwrap();
    std::fs::write(
        game_dir.join("assets/art.license.json"),
        r#"{"format":"marionette.license_declaration/1","store":"this test","product":"test art","license_type":"CC0","other_engines_allowed":"yes","covers":[]}"#,
    )
    .unwrap();
    let mut show: Value =
        serde_json::from_str(&std::fs::read_to_string(examples().join("showcase.scene.json")).unwrap())
            .unwrap();
    std::fs::write(game_dir.join("showcase.scene.json"), show.to_string()).unwrap();
    show["resources"]["TextureCompression"] = json!({ "normal_maps": true });
    for e in show["entities"].as_array_mut().unwrap() {
        if e["name"] == "gem" {
            e["components"]["Model"]["asset"] = json!("assets/big.glb");
        }
    }
    std::fs::write(game_dir.join("textured.scene.json"), show.to_string()).unwrap();
    std::fs::write(
        game_dir.join("marionette.json"),
        r#"{"name": "coldstart", "package": {"entry": "showcase.scene.json"}}"#,
    )
    .unwrap();
    let (packed, _) = package(&game_dir, "cold-start-packed");
    let loose_bin = Path::new(env!("CARGO_BIN_EXE_sproutyard"));
    for scene in ["showcase.scene.json", "textured.scene.json"] {
        let mut loose = Vec::new();
        let mut inpack = Vec::new();
        for _ in 0..3 {
            let Some(l) = first_start(loose_bin, &game_dir, scene) else {
                eprintln!("no GPU: no numbers");
                return;
            };
            let Some(p) = first_start(&bin_in(&packed), &packed, scene) else {
                return;
            };
            assert_eq!(l.1, p.1, "{scene}: the packed picture is the loose one");
            loose.push(l.0);
            inpack.push(p.0);
        }
        loose.sort_by(f64::total_cmp);
        inpack.sort_by(f64::total_cmp);
        println!(
            "{scene}: loose {:.2} s, packed {:.2} s (medians of 3), {:.1}x",
            loose[1],
            inpack[1],
            loose[1] / inpack[1]
        );
    }
}
