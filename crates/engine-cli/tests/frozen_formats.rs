//! Old files keep loading (roadmap TLS-9, decision 0643). `tests/frozen/` holds one file per
//! format and version, copied from a real file when that version was current. The manifest
//! pins each one by SHA-256 so a fixture is append-only, every format constant in the code
//! must have a fixture, and the engine loads each fixture and reproduces the pinned hashes.

// Needs the readers of every format: a build without them skips this file; the default build
// (and so the CI gate's feature set) runs it.
#![cfg(all(feature = "generate", feature = "package", feature = "save"))]

use engine_agent::Agent;
use serde_json::{Value, json};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::process::Command;

fn frozen() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/frozen")
}

fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn manifest() -> Value {
    let text = std::fs::read_to_string(frozen().join("manifest.json")).unwrap();
    serde_json::from_str(&text).unwrap()
}

fn fixtures() -> Vec<Value> {
    manifest()["fixtures"].as_array().unwrap().clone()
}

fn bytes(file: &str) -> Vec<u8> {
    std::fs::read(frozen().join(file)).unwrap_or_else(|e| panic!("{file}: {e}"))
}

fn text(file: &str) -> String {
    String::from_utf8(bytes(file)).unwrap_or_else(|e| panic!("{file}: {e}"))
}

fn file_of(format: &str) -> String {
    fixtures()
        .iter()
        .find(|f| f["format"] == format)
        .unwrap_or_else(|| panic!("no fixture for `{format}`"))["file"]
        .as_str()
        .unwrap()
        .to_string()
}

#[test]
fn the_manifest_pins_every_fixture_and_lists_all_of_them() {
    let mut listed = BTreeSet::new();
    for f in fixtures() {
        let file = f["file"].as_str().unwrap();
        assert!(listed.insert(file.to_string()), "{file} is listed twice");
        let want = f["sha256"].as_str().unwrap();
        let got = engine_generate::sha256_hex(&bytes(file));
        assert_eq!(
            got, want,
            "{file} was edited. Fixtures are append-only: restore it and add a new version \
             with a migration instead (tests/frozen/README.md)"
        );
        let version = f["version"].as_u64().unwrap();
        assert!(
            file.contains(&format!(".v{version}.")),
            "{file}: the file name must carry `.v{version}.`"
        );
    }
    let on_disk: BTreeSet<String> = std::fs::read_dir(frozen())
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .filter(|n| n != "manifest.json" && n != "README.md")
        .collect();
    assert_eq!(
        on_disk, listed,
        "every file in tests/frozen is listed, and the reverse"
    );
}

/// Every string constant named `*FORMAT` or `*MAGIC` that names a file format, as written in
/// the code (`marionette.scene`, `marionette.recipe/1`, `MARIONETTE-SAVE`).
fn format_constants() -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    let mut stack = vec![repo().join("crates")];
    while let Some(dir) = stack.pop() {
        for e in std::fs::read_dir(&dir).unwrap().flatten() {
            let p = e.path();
            let name = e.file_name().to_string_lossy().into_owned();
            if p.is_dir() {
                if name != "target" && name != "tests" && name != "examples" {
                    stack.push(p);
                }
            } else if name.ends_with(".rs") && p.components().any(|c| c.as_os_str() == "src") {
                let src = std::fs::read_to_string(&p).unwrap();
                for line in src.lines() {
                    let l = line.trim_start();
                    let named = l.contains("FORMAT") || l.contains("MAGIC");
                    if !(l.contains("const ") && named && l.contains("&str = \"")) {
                        continue;
                    }
                    let value = l.split("&str = \"").nth(1).and_then(|r| r.split('"').next());
                    if let Some(v) = value
                        && starts_with_a_brand(v)
                    {
                        out.insert(v.to_string());
                    }
                }
            }
        }
    }
    out
}

/// A format id begins with the current name or the one before the last rename (frozen ids keep
/// the old spelling, decision 0720).
fn starts_with_a_brand(v: &str) -> bool {
    use engine_core::brand::{LEGACY_SLUG, SLUG};
    let v = v.to_lowercase();
    v.starts_with(SLUG) || (!LEGACY_SLUG.is_empty() && v.starts_with(LEGACY_SLUG))
}

#[test]
fn every_format_constant_has_a_fixture() {
    let constants = format_constants();
    // The scan itself must keep seeing the formats it exists for.
    for known in ["marionette.scene", "MARIONETTE-SAVE", "marionette.recipe/1"] {
        assert!(
            constants.contains(known),
            "the scan lost `{known}`: {constants:?}"
        );
    }
    let m = manifest();
    let have: BTreeSet<String> = fixtures()
        .iter()
        .map(|f| f["format"].as_str().unwrap().to_string())
        .collect();
    let exempt: BTreeSet<String> = m["exempt"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| e["format"].as_str().unwrap().to_string())
        .collect();
    for c in &constants {
        assert!(
            have.contains(c) || exempt.contains(c),
            "format `{c}` has no fixture. Copy a real file of it into tests/frozen/ and add \
             its row to manifest.json (tests/frozen/README.md), or add an `exempt` row that \
             says why not"
        );
    }
    for e in &exempt {
        assert!(
            constants.contains(e),
            "exempt `{e}` is no longer a format constant: remove the row"
        );
        assert!(
            !have.contains(e),
            "`{e}` has a fixture now: remove its exempt row"
        );
    }
    // A format whose version is part of its name must have a fixture of that very version.
    for f in fixtures() {
        if let Some((_, n)) = f["format"].as_str().unwrap().split_once('/') {
            assert_eq!(f["version"].as_u64(), n.parse::<u64>().ok(), "{f}");
        }
    }
}

/// Bumping a numeric version constant needs a fixture of the new number (and keeps the old).
#[test]
fn every_current_version_has_a_fixture_and_none_is_skipped() {
    let by_format = |format: &str| -> BTreeSet<u64> {
        fixtures()
            .iter()
            .filter(|f| f["format"] == format)
            .map(|f| f["version"].as_u64().unwrap())
            .collect()
    };
    for (format, current) in [
        ("marionette.scene", engine_core::scene::VERSION),
        ("marionette.prefab", engine_core::prefab::VERSION),
        ("MARIONETTE-SAVE", u64::from(engine_save::format::FORMAT_FOLDER)),
        // Mod packs are written by one engine and read by later ones (decision 0629).
        ("SYPACK", u64::from(engine_host::pack::VERSION)),
    ] {
        let have = by_format(format);
        assert_eq!(
            have,
            (1..=current).collect::<BTreeSet<u64>>(),
            "`{format}` is at version {current}: one fixture per version, 1 to {current}"
        );
    }
}

/// Every fixture is JSON that says its own format (the save is checked by its header).
#[test]
fn fixtures_name_their_format() {
    for f in fixtures() {
        let file = f["file"].as_str().unwrap();
        let fmt = f["format"].as_str().unwrap();
        if file.ends_with(".msave") || file.ends_with(".pack") || fmt == "scenario" {
            continue;
        }
        let v: Value = serde_json::from_str(&text(file)).unwrap_or_else(|e| panic!("{file}: {e}"));
        let found = v.get("format").and_then(Value::as_str);
        let plain = fmt.split('/').next().unwrap();
        // The importer's prefab and the stability report name their format inside, or in
        // their results, not at the top.
        let nested = v["results"][0]["format"].as_str();
        assert!(
            found == Some(fmt) || found == Some(plain) || nested == Some(fmt),
            "{file} says `{found:?}`, the manifest says `{fmt}`"
        );
    }
}

fn project_dir(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("sproutyard-frozen-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(d.join("scenes")).unwrap();
    std::fs::create_dir_all(d.join("tests")).unwrap();
    std::fs::create_dir_all(d.join("prefabs")).unwrap();
    d
}

/// The project operations load the scene, prefab, test and project files of every version,
/// and the scenario passes against the pinned drift hash.
#[test]
fn project_files_of_every_version_load_and_pass() {
    let d = project_dir("project");
    let put = |from: &str, to: &str| std::fs::write(d.join(to), bytes(from)).unwrap();
    put(&file_of("marionette.project"), "marionette.json");
    put(&file_of("marionette.scene"), "scenes/main.scene.json");
    put(&file_of("marionette.prefab"), "prefabs/frozen.prefab.json");
    put(&file_of("scenario"), "tests/frozen.test.json");
    put(&file_of("marionette.animgraph"), "scenes/frozen.animgraph.json");
    put(&file_of("sproutyard.animevents"), "scenes/frozen.animevents.json");
    put(&file_of("sproutyard.timeline"), "scenes/frozen.timeline.json");
    // A humanoid file (decision 0458) beside no model: it parses, and the check only warns.
    put(&file_of("sproutyard.humanoid"), "scenes/frozen.humanoid.json");
    let mut agent = Agent::new(&d, false);
    let v = agent.call("project_validate", json!({})).unwrap();
    assert_eq!(v["ok"], json!(true), "{v}");
    let t = agent
        .call("test_run", json!({ "path": "tests/frozen.test.json" }))
        .unwrap();
    assert_eq!(
        (t["passed"].as_u64(), t["failed"].as_u64()),
        (Some(1), Some(0)),
        "{t}"
    );
}

/// A fixed run of each pinned scene gives the pinned state hash, with the recorded input.
#[test]
fn pinned_runs_give_the_same_hash() {
    let d = project_dir("runs");
    // The scene names its action map by file name, so the pair keeps the names it was made with.
    std::fs::write(
        d.join("playground2d.actions.json"),
        bytes(&file_of("marionette.input-map")),
    )
    .unwrap();
    for run in manifest()["runs"].as_array().unwrap() {
        let scene = run["scene"].as_str().unwrap();
        let shown = "run.scene.json";
        std::fs::write(d.join(shown), bytes(scene)).unwrap();
        let mut args = vec![
            "run".to_string(),
            shown.into(),
            "--headless".into(),
            "--ticks".into(),
            run["ticks"].to_string(),
            "--seed".into(),
            run["seed"].to_string(),
            "--json".into(),
        ];
        if let Some(input) = run["input"].as_str() {
            std::fs::write(d.join(input), bytes(input)).unwrap();
            args.extend(["--input".into(), input.to_string()]);
        }
        let out = Command::new(env!("CARGO_BIN_EXE_sproutyard"))
            .current_dir(&d)
            .args(&args)
            .output()
            .unwrap();
        let v: Value = serde_json::from_slice(&out.stdout)
            .unwrap_or_else(|e| panic!("{scene}: {e}: {}", String::from_utf8_lossy(&out.stdout)));
        assert_eq!(v["ok"], json!(true), "{scene}: {v}");
        assert_eq!(
            v["state_hash"], run["state_hash"],
            "{scene}: the engine no longer reproduces the pinned run"
        );
    }
}

#[test]
fn input_settings_save_and_asset_files_load() {
    let file = |f: &str| format!("tests/frozen/{f}");

    let map = engine_input::parse_map(&text(&file_of("marionette.input-map")), "input-map").unwrap();
    assert!(!map.actions.is_empty());
    let events = engine_input::parse_events(&text(&file_of("marionette.input-events")), "events").unwrap();
    assert!(!events.is_empty());
    let bindings = text(&file_of("marionette.input-bindings"));
    engine_input::bindings::parse(&bindings, &file("bindings")).unwrap();

    let save = engine_save::format::SaveFile::from_bytes(&bytes(&file_of("MARIONETTE-SAVE"))).unwrap();
    assert_eq!(save.header.format, 1);
    // A save in parts (decision 0623): the manifest and its part list read.
    let parts = engine_save::format::SaveFile::from_bytes(&bytes("save.v2.msave")).unwrap();
    assert_eq!((parts.header.format, parts.parts.len()), (2, 1));
    // A save that names its scene folder (decision 0888).
    let folder = engine_save::format::SaveFile::from_bytes(&bytes("save.v3.msave")).unwrap();
    assert_eq!(
        (folder.header.format, folder.header.scene_folder.as_deref()),
        (3, Some("../b"))
    );

    let dir = project_dir("settings");
    std::fs::write(dir.join("settings.json"), bytes(&file_of("marionette.settings"))).unwrap();
    let (_, notes) = engine_settings::Settings::read(Vec::new(), &dir.join("settings.json"), "settings.json");
    assert!(notes.is_empty(), "{notes:?}");

    // A game's ask file (decision 0665): it reads, budget and fallbacks checked.
    let ask = engine_ask::parse(&text(&file_of("sproutyard.ask")), "ask").unwrap();
    assert!(!ask.file.fallback.is_empty());

    // A string table (decision 0680): it reads, plural forms and all, and writes back the same.
    let strings = text(&file_of("marionette.strings"));
    let table = engine_l10n::Table::parse(&strings, "strings").unwrap();
    assert_eq!(table.to_text(), strings);

    let recipe =
        engine_generate::recipe::Recipe::parse(&text(&file_of("marionette.recipe/1")), "recipe").unwrap();
    assert!(!recipe.format.is_empty());
    let prov: Result<engine_generate::provenance::Provenance, _> =
        serde_json::from_str(&text(&file_of("marionette.generated_asset/1")));
    assert!(prov.is_ok(), "{prov:?}");

    // A replay (decision 0573) still plays: the file reads and its final hash comes back.
    // (Through the tool, like the pinned runs: a test binary's own engine may list other modules.)
    let out = Command::new(env!("CARGO_BIN_EXE_sproutyard"))
        .current_dir(frozen())
        .args(["--json", "op", "replay_play", r#"{"path":"replay.v1.json"}"#])
        .output()
        .unwrap();
    let v: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(v["result"]["verified"], json!(true), "{v}");
    assert_eq!(v["result"]["tick"], json!(1000), "{v}");

    let package: Value = serde_json::from_str(&text(&file_of("marionette.package"))).unwrap();
    assert_eq!(package["format"], engine_package::FORMAT);
    assert!(package["entry"].is_string());
}

/// The cache key of a generated asset is the SHA-256 of this document: if the derivation
/// changes, every game's cache misses and pays again, so the fixture pins it.
#[test]
fn the_generate_cache_key_derivation_is_unchanged() {
    let doc = text(&file_of("marionette.generate_key/1"));
    let key = engine_generate::cache::key(&engine_generate::cache::KeyInput {
        provider: "mock",
        model: "default",
        kind: engine_providers::Kind::Image,
        prompt: Some("a red brick wall"),
        size: Some([256, 256]),
        image_sha256: None,
        rig: false,
    });
    assert_eq!(
        key,
        engine_generate::sha256_hex(doc.trim_end().as_bytes()),
        "{doc}"
    );
}

/// A verdict file of version 1 still reads (decision 0628), and a version 1 verdict for an
/// older file is stale, not an error.
#[test]
fn a_frozen_verdict_still_reads() {
    let dir = engine_host::temp_dir("frozen-verdict").unwrap();
    let asset = dir.path().join("crate.gltf");
    std::fs::write(&asset, b"{}").unwrap();
    std::fs::write(
        engine_agent::asset_verdict::verdict_path(&asset),
        bytes(&file_of("sproutyard.verdict")),
    )
    .unwrap();
    let v = engine_agent::asset_verdict::read(&asset).unwrap().unwrap();
    assert_eq!(v.verdict, engine_agent::asset_verdict::Verdict::NeedsWork);
    assert!(engine_agent::asset_verdict::current(&asset).unwrap().stale);
}

/// A mod manifest of version 1 still reads (decision 0619).
#[test]
fn a_frozen_mod_manifest_still_reads() {
    let dir = engine_host::temp_dir("frozen-mod").unwrap();
    let folder = dir.path().join("night-garden");
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(folder.join("mod.json"), bytes(&file_of("sproutyard.mod"))).unwrap();
    let m = engine_mods::manifest::Manifest::read(&folder, "night-garden").unwrap();
    assert_eq!(
        (m.id.as_str(), m.title.as_str(), m.version.as_str()),
        ("night-garden", "Night garden", "1.0")
    );
}

/// A mod pack of pack version 1 still opens, checks whole, and is taken by the game it was
/// made for (decision 0629).
#[test]
fn a_frozen_mod_pack_still_reads() {
    let pack = engine_host::pack::Pack::from_bytes("mod-pack", bytes(&file_of("SYPACK"))).unwrap();
    assert_eq!(pack.check(), Vec::<String>::new());
    let dir = engine_host::temp_dir("frozen-mod-pack").unwrap();
    let file = dir.path().join("cool-hud.pack");
    std::fs::write(&file, bytes(&file_of("SYPACK"))).unwrap();
    let game = repo().join("examples/modded-lantern");
    let rules = engine_mods::GameRules::read(&game).unwrap();
    let m = engine_mods::check::check(&game, &rules, "cool-hud", &file).unwrap();
    assert!(m.is_pack());
    assert_eq!(m.manifest.id, "cool-hud");
    assert_eq!(m.patches.len(), 1);
}

/// A data patch of version 1 still reads (decision 0625).
#[test]
fn a_frozen_data_patch_still_reads() {
    let p = engine_mods::patch::parse(&bytes(&file_of("sproutyard.patch"))).unwrap();
    assert_eq!(p.file, "scenes/main.scene.json");
    assert_eq!(p.ops.len(), 1);
    assert_eq!(p.ops[0].kind, engine_mods::patch::Kind::Set);
}

/// Scripted eyes for a headset game's tests (decision 0990).
#[test]
fn a_frozen_gaze_script_still_reads() {
    use engine_xr::gaze::{GazeScript, GazeStatus};
    let s = GazeScript::parse(&text(&file_of("sproutyard.gaze")), "frozen").unwrap();
    let status: Vec<_> = [0, 10, 90, 96, 100, 110].map(|t| s.at(t).status).into();
    use GazeStatus::{Lost, NotGiven, NotOffered, Off, Tracked};
    assert_eq!(status, [NotGiven, Tracked, Lost, Off, NotGiven, NotOffered]);
    assert_eq!(s.at(10).direction, [0.0, 0.0, -1.0]);
}
