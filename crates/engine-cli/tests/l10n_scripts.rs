//! Scripts that join or run right to left, and local formats (decisions 0682 and 0683,
//! roadmap L10N-2), end to end on the sample game `examples/l10n-scripts` (a menu in English,
//! Arabic and Chinese, and a page of the library's own test strings):
//! - each language draws its own text, numbers and dates written its way, with one state
//!   hash; Arabic mirrors the menu, for drawing and for clicks;
//! - the glyphs of the right-to-left title and of the library page come in the order pinned
//!   here and in `engine-assets` (from rustybuzz's own tests, `item_context_001` and
//!   `bugs_001`);
//! - an image has a version per language (`banner.ar.png`), read again when the language
//!   changes;
//! - each menu and the library page match their reference images (skipped without a GPU
//!   unless `SPROUTYARD_REQUIRE_GPU=1`), and the mirrored menu is the mirror image of the
//!   English one in where its buttons are;
//! - `l10n_check` passes the sample.

use engine_agent::{Agent, engine};
use engine_render::assets::text::{Align, Fonts, TextParams};
use engine_render::assets::{decode_png, encode_png};
use engine_render::compare::{REFERENCE_THRESHOLD, diff, soften, within_reference_tolerance};
use engine_render::extract::UiLook;
use engine_render::{Gpu, Offscreen, extract, window::button_at};
use engine_settings::HostSettings;
use serde_json::json;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard};

/// The player's language for a game folder is one per process (its image and sound files are
/// chosen by it), so the tests that set it take turns.
fn one_at_a_time() -> MutexGuard<'static, ()> {
    static LOCK: Mutex<()> = Mutex::new(());
    LOCK.lock().unwrap_or_else(|e| e.into_inner())
}

const MENU: &str = "scenes/menu.scene.json";
const LIBRARY: &str = "scenes/library.scene.json";
const W: u32 = 640;
const H: u32 = 360;

fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn game() -> PathBuf {
    repo().join("examples/l10n-scripts")
}

/// The resolved text of every screen text node, by entity id.
fn texts(world: &bevy_ecs::world::World) -> Vec<(u64, String)> {
    let mut out: Vec<(u64, String)> = extract(world)
        .ui
        .iter()
        .filter_map(|u| match &u.look {
            UiLook::FontText { text, .. } | UiLook::Text { text, .. } => Some((u.entity, text.clone())),
            _ => None,
        })
        .collect();
    out.sort();
    out
}

fn text_of(world: &bevy_ecs::world::World, id: u64) -> String {
    texts(world)
        .into_iter()
        .find(|(e, _)| *e == id)
        .map(|(_, t)| t)
        .unwrap_or_default()
}

/// The menu after 5 ticks with a host whose player picked `language` (None: no host).
fn menu(language: Option<&str>) -> engine_core::Sim {
    let mut sim = engine::load_file(&game().join(MENU), MENU, 1).unwrap();
    if let Some(l) = language {
        let mut host = HostSettings::for_project(None, &game());
        assert!(host.problems.is_empty(), "{:?}", host.problems);
        host.settings.set("language", &json!(l)).unwrap();
        host.attach(&mut sim.world);
    }
    sim.run(5);
    sim
}

const TITLE: u64 = 3;
const RECORD: u64 = 11;

#[test]
fn each_language_writes_its_text_numbers_and_dates_with_one_hash() {
    let _turn = one_at_a_time();
    let mut plain = menu(None);
    let mut hashes = vec![plain.state_hash()];
    for (lang, title, record) in [
        ("en", "Lantern Tower", "Best: 1,234,567 points on 12/4/2026"),
        ("ar", "برج الفوانيس", "الأفضل: ١٬٢٣٤٬٥٦٧ نقطة في ٤/١٢/٢٠٢٦"),
        ("zh", "灯塔", "最佳：2026/12/4 获得 1,234,567 分"),
    ] {
        let mut sim = menu(Some(lang));
        assert_eq!(text_of(&sim.world, TITLE), title, "{lang}");
        assert_eq!(text_of(&sim.world, RECORD), record, "{lang}");
        let mirror = sim
            .world
            .get_resource::<engine_core::strings::Translations>()
            .is_some_and(|t| t.mirror);
        assert_eq!(mirror, lang == "ar");
        hashes.push(sim.state_hash());
    }
    assert!(hashes.iter().all(|h| *h == hashes[0]), "{hashes:?}");
}

#[test]
fn arabic_mirrors_the_menu_for_drawing_and_for_clicks() {
    let _turn = one_at_a_time();
    let mut en = menu(Some("en"));
    let mut ar = menu(Some("ar"));
    let (w, h) = (W as f32, H as f32);
    let rect = |sim: &engine_core::Sim, id: u64| {
        let u = extract(&sim.world)
            .ui
            .into_iter()
            .find(|u| u.entity == id)
            .unwrap();
        engine_core::ui::layout(&u.node, w, h)
    };
    // The start button (entity 5) and the story panel (9) swap sides; the centred title stays.
    for id in [2, 5, 9, TITLE] {
        let (x, y, bw, bh) = rect(&en, id);
        let (mx, my, mw, mh) = rect(&ar, id);
        assert_eq!((my, mw, mh), (y, bw, bh), "entity {id}");
        assert!(
            (mx - (w - x - bw)).abs() < 1e-3,
            "entity {id}: {mx} vs {}",
            w - x - bw
        );
    }
    // A click lands where the button is drawn.
    let (x, y, bw, bh) = rect(&en, 5);
    let (cx, cy) = (x + bw / 2.0, y + bh / 2.0);
    assert_eq!(
        button_at(&mut en.world, cx, cy, w, h).as_deref(),
        Some("menu_start")
    );
    assert_eq!(button_at(&mut ar.world, cx, cy, w, h), None);
    assert_eq!(
        button_at(&mut ar.world, w - cx, cy, w, h).as_deref(),
        Some("menu_start")
    );
}

/// The shaped glyphs of one text in the sample's fonts, by name.
fn glyph_names(font: &str, text: &str) -> Vec<String> {
    let mut fonts = Fonts::new();
    let base = game().join("scenes");
    let chain = fonts.chain(font, "", &base);
    let p = TextParams {
        size: 32.0,
        width: 0.0,
        wrap: false,
        align: Align::Left,
        line_height: 1.0,
    };
    let l = fonts.layout(text, &chain, &p);
    assert_eq!(l.missing, 0, "{text}");
    // Each text here is in its first font; a font without glyph names shows ids.
    l.ids
        .iter()
        .map(|g| {
            fonts
                .glyph_name(chain[0], *g)
                .unwrap_or_else(|| format!("gid{g}"))
        })
        .collect()
}

#[test]
fn glyph_orders_match_the_pinned_ones() {
    // The Arabic title: joined forms, right to left on screen (the last letter leftmost), the
    // dots as marks. The order HarfBuzz itself gives for this font, the space left out (it has
    // no ink).
    let title = glyph_names("fonts/arabic.ttf", "برج الفوانيس");
    assert_eq!(
        title,
        [
            "uni0633.fina",
            "twodotshorizontalbelowar",
            "uni066E.medi.wide",
            "dotabovear",
            "uni066E.init",
            "uni0627",
            "uni0648.fina",
            "dotabovear",
            "uni06A1.medi",
            "uni0644.init",
            "uni0627",
            "dotcenterar",
            "uni062D",
            "uni0631.fina",
            "dotbelowar",
            "uni066E.init",
        ],
        "{title:?}"
    );
    // The library page draws the strings of rustybuzz's tests `item_context_001` and
    // `bugs_001` in their own fonts, in the glyph orders those tests pin.
    assert_eq!(
        glyph_names(
            "fonts/library/kufi-subset.ttf",
            "\u{0643}\u{0650}\u{062A}\u{064E}\u{0627}\u{0628}\u{064F}\u{0646}\u{064E}\u{0627}"
        ),
        [
            "uniFE8E", "uni064E", "uniFEE8", "uni064F", "uniFE91", "uniFE8E", "uni064E", "uniFE98",
            "uni0650", "uniFEDB"
        ]
    );
    assert_eq!(
        glyph_names("fonts/library/cjk-subset.otf", "\u{4F60}\u{597D}\u{FF0C}"),
        ["gid1", "gid3", "gid6"]
    );
}

#[test]
fn an_image_has_a_version_per_language() {
    let _turn = one_at_a_time();
    for (lang, file) in [
        ("en", "banner.png"),
        ("ar", "banner.ar.png"),
        ("zh", "banner.zh.png"),
    ] {
        let _sim = menu(Some(lang));
        let read = engine_host::files::read(&game().join("scenes/banner.png")).unwrap();
        assert_eq!(
            read,
            std::fs::read(game().join("scenes").join(file)).unwrap(),
            "{lang}"
        );
    }
    engine_host::files::set_language(&game(), "");
}

#[test]
fn the_sample_passes_the_check() {
    let mut a = Agent::new(game(), true);
    let check = a.call("l10n_check", json!({})).unwrap();
    assert_eq!(check["languages"], json!(["ar", "en", "zh"]), "{check}");
    assert_eq!(check["error_count"], 0, "{check}");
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

/// `softened` compares both images through `compare::soften`. The library page needs it: its
/// 440 Han characters at 14 px are nearly all edge, and an edge's one-pixel ramp comes from
/// the GPU's `fwidth` and filtering precision, which differ between drivers (1.7% of pixels
/// on the Windows runner, decision 0682). Softened, a 1.5x or 0.66x edge width stays under
/// 0.02% of pixels while a wrong glyph still fails.
fn matches_reference(pixels: &[u8], name: &str, softened: bool) {
    let path = repo().join("examples/reference").join(name);
    if std::env::var("SPROUTYARD_UPDATE_REFERENCES").as_deref() == Ok("1") {
        std::fs::write(&path, encode_png(W, H, pixels)).unwrap();
    }
    let expected = decode_png(&std::fs::read(&path).unwrap()).unwrap();
    let d = if softened {
        diff(
            &soften(pixels, W),
            &soften(&expected.rgba, W),
            REFERENCE_THRESHOLD,
        )
    } else {
        diff(pixels, &expected.rgba, REFERENCE_THRESHOLD)
    };
    assert!(within_reference_tolerance(&d), "{name}: {d:?}");
}

fn draw(gpu: &Gpu, sim: &engine_core::Sim) -> Vec<u8> {
    let mut off = Offscreen::new(gpu, W, H, 4, game().join("scenes"));
    off.render(gpu, &extract(&sim.world), None).unwrap();
    off.read_pixels(gpu).unwrap()
}

#[test]
fn each_menu_and_the_library_page_match_their_reference_images() {
    let Some(gpu) = gpu() else { return };
    let _turn = one_at_a_time();
    for lang in ["en", "ar", "zh"] {
        let sim = menu(Some(lang));
        matches_reference(&draw(&gpu, &sim), &format!("l10n-scripts-{lang}.png"), false);
    }
    engine_host::files::set_language(&game(), "");
    let mut page = engine::load_file(&game().join(LIBRARY), LIBRARY, 1).unwrap();
    page.run(1);
    matches_reference(&draw(&gpu, &page), "l10n-scripts-library.png", true);
}
