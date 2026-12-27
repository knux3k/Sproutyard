//! The game's own face (SHP-3, decision 0614): the settings are checked, a Windows executable
//! carries the icon and version (read back from the written bytes), a Linux package gets its
//! desktop entry. No build runs: the executable is a tiny fixture.

use editpe::Image;
use engine_package::face;
use engine_package::read_game;
use std::path::Path;

/// A PNG header of `side` x `side` pixels: signature, IHDR and IEND. The packager reads only
/// the header; the engine's decoder reads the rest at run time.
fn png(side: u32) -> Vec<u8> {
    let mut out = b"\x89PNG\r\n\x1a\n".to_vec();
    let mut chunk = |kind: &[u8; 4], data: &[u8]| {
        out.extend_from_slice(&(data.len() as u32).to_be_bytes());
        out.extend_from_slice(kind);
        out.extend_from_slice(data);
        out.extend_from_slice(&[0, 0, 0, 0]);
    };
    let mut ihdr = Vec::new();
    ihdr.extend_from_slice(&side.to_be_bytes());
    ihdr.extend_from_slice(&side.to_be_bytes());
    ihdr.extend_from_slice(&[8, 6, 0, 0, 0]);
    chunk(b"IHDR", &ihdr);
    chunk(b"IEND", &[]);
    out
}

fn game(settings: &str) -> (engine_host::TempDir, engine_package::Game, std::path::PathBuf) {
    let tmp = engine_host::temp_dir("package-face").unwrap();
    let d = tmp.path().to_path_buf();
    std::fs::create_dir_all(d.join("scenes")).unwrap();
    std::fs::write(d.join("scenes/main.scene.json"), r#"{"entities":[]}"#).unwrap();
    std::fs::write(d.join("icon.png"), png(256)).unwrap();
    std::fs::write(d.join("small.png"), png(32)).unwrap();
    std::fs::write(d.join("wide.png"), {
        let mut b = png(256);
        b[16..20].copy_from_slice(&512u32.to_be_bytes());
        b
    })
    .unwrap();
    std::fs::write(d.join("splash.png"), png(512)).unwrap();
    std::fs::write(d.join("notes.txt"), b"not a png").unwrap();
    std::fs::write(
        d.join("marionette.json"),
        format!(r#"{{"name":"facegame","version":3,"package":{{"title":"Face Game"{settings}}}}}"#),
    )
    .unwrap();
    let g = read_game(&d);
    (tmp, g.unwrap_or_else(|e| panic!("{e:?}")), d)
}

fn refused(settings: &str) -> String {
    let tmp = engine_host::temp_dir("package-face-bad").unwrap();
    let d = tmp.path();
    std::fs::create_dir_all(d.join("scenes")).unwrap();
    std::fs::write(d.join("scenes/main.scene.json"), r#"{"entities":[]}"#).unwrap();
    for (name, bytes) in [("small.png", png(32)), ("icon.png", png(256))] {
        std::fs::write(d.join(name), bytes).unwrap();
    }
    std::fs::write(d.join("notes.txt"), b"not a png").unwrap();
    std::fs::write(
        d.join("marionette.json"),
        format!(r#"{{"name":"facegame","package":{{{settings}}}}}"#),
    )
    .unwrap();
    let e = read_game(d).unwrap_err();
    assert_eq!(e.0[0].code, engine_package::codes::GAME);
    e.0[0].message.clone()
}

#[test]
fn a_game_without_the_settings_has_none() {
    let (_t, g, _d) = game("");
    assert!(g.settings.icon.is_none() && g.settings.splash.is_none() && g.settings.version_name.is_none());
}

/// Decision 0915: `package.keep_escape` is read (off unless set) and only listed when set.
#[test]
fn keep_escape_is_off_unless_the_game_sets_it() {
    let (_t, g, _d) = game("");
    assert!(!g.settings.keep_escape);
    let listed = serde_json::to_value(&g.settings).unwrap();
    assert!(listed.get("keep_escape").is_none(), "{listed}");
    let (_t, g, _d) = game(r#","keep_escape":true"#);
    assert!(g.settings.keep_escape);
}

/// Decision 0940: the start card is on unless `package.title_card` is false, and only a
/// `false` is listed.
#[test]
fn the_title_card_is_on_unless_the_game_turns_it_off() {
    let (_t, g, _d) = game("");
    assert_eq!(g.settings.title_card, None);
    let listed = serde_json::to_value(&g.settings).unwrap();
    assert!(listed.get("title_card").is_none(), "{listed}");
    let (_t, g, _d) = game(r#","title_card":false"#);
    assert_eq!(g.settings.title_card, Some(false));
}

#[test]
fn bad_settings_are_refused_with_the_reason() {
    assert!(refused(r#""icon":"small.png""#).contains("must be square, 64 to 256"));
    assert!(refused(r#""icon":"notes.txt""#).contains("not a PNG"));
    assert!(refused(r#""icon":"missing.png""#).contains("not among the game's files"));
    assert!(refused(r#""splash":"notes.txt""#).contains("not a PNG"));
    assert!(refused(r#""version_name":"one.two""#).contains("dotted numbers"));
    assert!(refused(r#""version_name":"1.2.3.4.5""#).contains("dotted numbers"));
}

#[test]
fn version_text_is_numbers_or_the_games_own_number() {
    assert_eq!(face::version_numbers("1.2"), Some([1, 2, 0, 0]));
    assert_eq!(face::version_numbers("65536"), None);
    let (_t, g, _d) = game("");
    assert_eq!(face::version_text(&g), "3.0.0");
    let (_t, g, _d) = game(r#","version_name":"1.4.2""#);
    assert_eq!(face::version_text(&g), "1.4.2");
}

#[test]
fn windows_executable_carries_the_icon_and_version() {
    let fixture =
        std::fs::read(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/empty-pe.exe")).unwrap();
    let before = Image::parse(fixture.clone()).unwrap();
    assert!(
        before
            .resource_directory()
            .is_none_or(|r| r.get_main_icon().unwrap().is_none())
    );
    let (_t, g, d) = game(r#","icon":"icon.png","version_name":"1.4.2""#);
    let icon = std::fs::read(d.join("icon.png")).unwrap();
    let out = face::windows(fixture, &g, Some(&icon)).unwrap();
    // Read back from the bytes, as Explorer would.
    let image = Image::parse(out).unwrap();
    let res = image.resource_directory().unwrap();
    let main = res.get_main_icon().unwrap().unwrap();
    assert!(
        main.windows(icon.len()).any(|w| w == icon.as_slice()),
        "the PNG is in the icon"
    );
    let info = res.get_version_info().unwrap().unwrap();
    let strings = &info.strings[0].strings;
    assert_eq!(strings["ProductName"], "Face Game");
    assert_eq!(strings["ProductVersion"], "1.4.2");
    assert_eq!(strings["FileVersion"], "1.4.2");
    assert_eq!(strings["OriginalFilename"], "facegame.exe");
    assert_eq!(info.info.file_version.major, (1 << 16) | 4);
    assert_eq!(info.info.file_version.minor, 2 << 16);
}

#[test]
fn linux_gets_a_desktop_entry_naming_the_icon() {
    let (_t, g, _d) = game(r#","icon":"icon.png","version_name":"2.0""#);
    let text = face::desktop_entry(&g, "facegame");
    assert!(text.contains("Name=Face Game\n"), "{text}");
    assert!(
        text.contains("Exec=facegame\n") && text.contains("Icon=facegame\n"),
        "{text}"
    );
    assert!(text.contains("Categories=Game;"), "{text}");
}
