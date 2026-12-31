//! Packaging without a build (decision 0140): what goes into each proof game's package, and
//! the zip writer. The full build per target runs in the CI workflow `package`.

use engine_package::{read_game, zip};
use std::path::Path;

fn games() -> Vec<std::path::PathBuf> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../games");
    let mut out: Vec<_> = std::fs::read_dir(root)
        .unwrap()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.join("marionette.json").is_file())
        .collect();
    out.sort();
    out
}

#[test]
fn every_game_has_a_package_plan_without_tests_or_recipes() {
    let games = games();
    assert!(games.len() >= 6, "the six proof games and the made ones");
    for dir in games {
        let g = read_game(&dir).unwrap();
        assert!(g.files.contains(&g.entry), "{}: entry in files", g.name);
        assert!(g.files.contains(&"marionette.json".to_string()));
        for f in &g.files {
            assert!(!f.starts_with("tests/"), "{}: {f}", g.name);
            assert!(
                !f.ends_with(".recipe.json") && !f.ends_with(".approval.json"),
                "{}: {f}",
                g.name
            );
            assert!(f != "build.ops.json" && f != "providers.json", "{}: {f}", g.name);
        }
        // Every model and image a scene names is kept.
        let scene = std::fs::read_to_string(dir.join(&g.entry)).unwrap();
        for f in g.files.iter().chain(&g.left_out) {
            let name = f.rsplit('/').next().unwrap();
            if scene.contains(name) {
                assert!(g.files.contains(f), "{}: named asset {f} left out", g.name);
            }
        }
        // The games script in TypeScript; a folder of jobs adds the job compiler.
        let mut features = vec!["gamepad", "save", "physics", "audio", "anim", "ui3d", "script"];
        if dir.join("scenes/jobs").is_dir() {
            features.push("jobs-ts");
        }
        assert_eq!(g.features, features, "{}", g.name);
    }
}

#[test]
fn job_typescript_is_detected_and_unreferenced_assets_are_listed() {
    let tmp = engine_host::temp_dir("package-plan").unwrap();
    let d = tmp.path();
    std::fs::create_dir_all(d.join("scenes")).unwrap();
    std::fs::create_dir_all(d.join("assets")).unwrap();
    std::fs::write(
        d.join("marionette.json"),
        r#"{"format":"marionette.project","name":"t","version":1}"#,
    )
    .unwrap();
    std::fs::write(
        d.join("scenes/main.scene.json"),
        r#"{"JobSchedule":{},"XrRig":{},"UiPanel":{},"model":"../assets/used.glb"}"#,
    )
    .unwrap();
    std::fs::write(d.join("assets/used.glb"), b"x").unwrap();
    std::fs::write(d.join("assets/spare.png"), b"x").unwrap();
    std::fs::write(d.join("assets/spare.provenance.json"), b"{}").unwrap();
    let g = read_game(d).unwrap();
    assert_eq!(
        g.features,
        [
            "gamepad", "save", "physics", "audio", "anim", "ui3d", "jobs-ts", "xr"
        ]
        .map(String::from)
        .to_vec()
    );
    assert!(engine_package::is_vr(&g));
    // Provenance records never ship (they hold prompts and costs), so only the asset is listed.
    assert_eq!(g.left_out, vec!["assets/spare.png".to_string()]);
    assert!(!g.files.iter().any(|f| f.ends_with(".provenance.json")));
    assert!(g.files.contains(&"assets/used.glb".to_string()));
    std::fs::write(
        d.join("marionette.json"),
        r#"{"name":"t","package":{"keep_unreferenced":true,"entry":"scenes/missing.json"}}"#,
    )
    .unwrap();
    let e = read_game(d).unwrap_err();
    assert_eq!(e.0[0].code, engine_package::codes::GAME);
}

fn u16_at(b: &[u8], i: usize) -> u16 {
    u16::from_le_bytes([b[i], b[i + 1]])
}

#[test]
fn zips_are_reproducible_and_list_every_file() {
    let tmp = engine_host::temp_dir("package-zip").unwrap();
    let src = tmp.path().join("src");
    std::fs::create_dir_all(src.join("a/b")).unwrap();
    std::fs::write(src.join("a/b/c.txt"), "hello hello hello").unwrap();
    std::fs::write(src.join("top.bin"), [0u8, 1, 2, 3]).unwrap();
    let (one, two) = (tmp.path().join("1.zip"), tmp.path().join("2.zip"));
    zip::write_dir(&src, "game", &one).unwrap();
    zip::write_dir(&src, "game", &two).unwrap();
    let bytes = std::fs::read(&one).unwrap();
    assert_eq!(bytes, std::fs::read(&two).unwrap(), "same folder, same bytes");
    assert_eq!(&bytes[..4], b"PK\x03\x04");
    let end = bytes.len() - 22;
    assert_eq!(&bytes[end..end + 4], b"PK\x05\x06");
    assert_eq!(u16_at(&bytes, end + 10), 2, "two entries");
    let text = String::from_utf8_lossy(&bytes);
    assert!(text.contains("game/a/b/c.txt") && text.contains("game/top.bin"));
}

/// The name in the `asset.json` beside an asset, empty without one.
fn record_name(dir: &std::path::Path, asset: &str) -> String {
    let record = dir.join(asset).with_file_name("asset.json");
    let text = std::fs::read_to_string(record).unwrap_or_default();
    let v: serde_json::Value = serde_json::from_str(&text).unwrap_or_default();
    v["name"].as_str().unwrap_or_default().to_string()
}

/// Every asset of every proof game is named in its credits by a license record (SHP-8,
/// decision 0621), and an asset planted without one refuses the package before any build.
#[test]
fn every_proof_game_credits_every_asset_and_a_planted_asset_fails() {
    use engine_package::credits;
    let tmp = engine_host::temp_dir("package-credits").unwrap();
    for dir in games() {
        let g = read_game(&dir).unwrap();
        let c = credits::collect(&dir, &g.files);
        assert!(c.missing.is_empty(), "{}: {:?}", g.name, c.missing);
        c.check().unwrap();
        let out = tmp.path().join(&g.name);
        std::fs::create_dir_all(&out).unwrap();
        credits::write(&c, &g.name, 1, &out).unwrap();
        let text = std::fs::read_to_string(out.join(credits::CREDITS_TXT)).unwrap();
        let assets: Vec<&String> = g.files.iter().filter(|f| credits::is_asset(f)).collect();
        assert!(!assets.is_empty(), "{}: has assets", g.name);
        assert_eq!(c.assets.len(), assets.len(), "{}", g.name);
        for a in assets {
            // Generated art names its provider; art a game's own tools made names its record.
            assert!(
                text.contains(&format!("- {a}: made with "))
                    || text.contains(&format!(
                        "- {a}: \"{}\" by Marionette Contributors",
                        record_name(&dir, a)
                    )),
                "{}: {a} credited",
                g.name
            );
        }
    }

    let d = &tmp.path().join("planted");
    std::fs::create_dir_all(d.join("scenes")).unwrap();
    std::fs::create_dir_all(d.join("assets")).unwrap();
    std::fs::write(d.join("marionette.json"), r#"{"name":"planted"}"#).unwrap();
    std::fs::write(
        d.join("scenes/main.scene.json"),
        r#"{"entities":[{"components":{"Sprite":{"image":"assets/rock.png"}}}]}"#,
    )
    .unwrap();
    std::fs::write(d.join("assets/rock.png"), b"png").unwrap();
    let opts = engine_package::Options {
        workspace: Path::new(env!("CARGO_MANIFEST_DIR")).join("../.."),
        game: d.to_path_buf(),
        out: d.join("dist"),
        targets: vec![engine_package::target("linux-x64").unwrap()],
        release: false,
        archive: false,
        smoke: false,
        variant: None,
        sysroots: Default::default(),
        loose: false,
        prepared: Vec::new(),
    };
    let e = engine_package::package(&opts).unwrap_err();
    assert_eq!(e.0.len(), 1, "{e:?}");
    assert_eq!(e.0[0].code, engine_package::codes::NO_LICENSE_RECORD);
    assert_eq!(e.0[0].file.as_deref(), Some("assets/rock.png"));
    assert!(!d.join("dist").exists(), "nothing built or written");
}

/// A game with a demo variant (SHP-6, decision 0618): its own entry scene, a shorter file
/// list and a constant; the game as it is, and an unknown variant, are unchanged or refused.
#[test]
fn a_demo_variant_ships_fewer_files_with_its_own_entry_and_constant() {
    let tmp = engine_host::temp_dir("package-variant").unwrap();
    let d = tmp.path();
    std::fs::create_dir_all(d.join("scenes")).unwrap();
    std::fs::create_dir_all(d.join("levels")).unwrap();
    std::fs::write(
        d.join("marionette.json"),
        r#"{"name":"variant-game","package":{"exclude":["notes.txt"],
            "variants":{"release":{},
                        "demo":{"entry":"scenes/demo.scene.json","exclude":["levels/**"],"constant":3}}}}"#,
    )
    .unwrap();
    for f in [
        "scenes/main.scene.json",
        "scenes/demo.scene.json",
        "levels/1.json",
        "levels/2.json",
        "notes.txt",
    ] {
        std::fs::write(d.join(f), r#"{"entities":[]}"#).unwrap();
    }

    let plain = engine_package::read_game(d).unwrap();
    let release = engine_package::read_game_as(d, Some("release")).unwrap();
    let demo = engine_package::read_game_as(d, Some("demo")).unwrap();
    assert!(plain.variant.is_none());
    assert_eq!(plain.files, release.files, "an empty variant changes nothing");
    assert_eq!(plain.entry, "scenes/main.scene.json");
    assert_eq!(demo.entry, "scenes/demo.scene.json");
    assert!(demo.files.len() < release.files.len());
    assert!(release.files.contains(&"levels/2.json".to_string()));
    assert!(
        !demo.files.iter().any(|f| f.starts_with("levels/")),
        "{:?}",
        demo.files
    );
    assert_eq!(
        demo.variant.as_ref().map(|(n, v)| (n.as_str(), v.constant)),
        Some(("demo", Some(3.0)))
    );

    let e = engine_package::read_game_as(d, Some("beta")).unwrap_err();
    assert_eq!(e.0[0].code, engine_package::codes::GAME);
    assert!(e.0[0].message.contains("beta") && e.0[0].fix.as_deref().unwrap_or("").contains("demo"));
}

/// Decision 0911: a game with its own binary still plays in a headset. Its engine features
/// come from its Cargo.toml, so the headset is read from its scenes (an `XrRig`) or from
/// `package.features`, and the VR notes (the loader on Windows, the binary's `xr` feature)
/// are given.
#[test]
fn a_game_with_its_own_binary_is_vr_when_a_scene_has_a_headset_rig() {
    let tmp = engine_host::temp_dir("package-own-vr").unwrap();
    let d = tmp.path();
    std::fs::create_dir_all(d.join("scenes")).unwrap();
    std::fs::create_dir_all(d.join("src")).unwrap();
    std::fs::write(
        d.join("Cargo.toml"),
        "[package]\nname = \"own-vr\"\nversion = \"0.1.0\"\nedition = \"2024\"\n\n[workspace]\n",
    )
    .unwrap();
    std::fs::write(d.join("src/main.rs"), "fn main() {}\n").unwrap();
    std::fs::write(
        d.join("marionette.json"),
        r#"{"format":"marionette.project","name":"own-vr","version":1}"#,
    )
    .unwrap();
    std::fs::write(d.join("scenes/main.scene.json"), r#"{"XrRig":{}}"#).unwrap();
    let g = read_game(d).unwrap();
    assert_eq!(g.rust_package.as_deref(), Some("own-vr"));
    assert!(g.features.is_empty(), "{:?}", g.features);
    assert!(engine_package::is_vr(&g));

    // Settings win over the scenes either way.
    std::fs::write(
        d.join("marionette.json"),
        r#"{"format":"marionette.project","name":"own-vr","version":1,"package":{"features":["audio"]}}"#,
    )
    .unwrap();
    assert!(!engine_package::is_vr(&read_game(d).unwrap()));
    std::fs::write(d.join("scenes/main.scene.json"), r#"{"Camera":{}}"#).unwrap();
    std::fs::write(
        d.join("marionette.json"),
        r#"{"format":"marionette.project","name":"own-vr","version":1,"package":{"features":["xr"]}}"#,
    )
    .unwrap();
    assert!(engine_package::is_vr(&read_game(d).unwrap()));
    std::fs::write(
        d.join("marionette.json"),
        r#"{"format":"marionette.project","name":"own-vr","version":1}"#,
    )
    .unwrap();
    assert!(!engine_package::is_vr(&read_game(d).unwrap()));
}
