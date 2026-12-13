//! The high-contrast option (A11Y-2, decision 0688) on `examples/ui-settings.scene.json`: the
//! player's colours lie over the scene's theme without moving anything. Layouts, clicks and
//! the state hash are those of the scene as its author made it, text reads at 7 to 1 or
//! better, and the screen matches a reference image.

use engine_agent::Engine;
use engine_core::Sim;
use engine_core::access::{AccessOptions, HIGH_CONTRAST, contrast_ratio, luminance};
use engine_core::scene::SceneId;
use engine_render::compare::{REFERENCE_THRESHOLD, diff, within_reference_tolerance};
use engine_render::{Offscreen, extract};
use engine_ui3d::*;
use std::path::{Path, PathBuf};

const PANEL: u64 = 2;

fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn sim(high_contrast: bool) -> Sim {
    let text = std::fs::read_to_string(repo().join("examples/ui-settings.scene.json")).unwrap();
    let mut s = Engine::builder()
        .replace(Ui3dModule)
        .build()
        .unwrap()
        .load_text(&text, None, 1, &repo().join("examples"))
        .unwrap();
    if high_contrast {
        s.world.insert_resource(AccessOptions {
            high_contrast,
            ..AccessOptions::default()
        });
    }
    s.run(60);
    s
}

fn panel(s: &mut Sim) -> (UiPanel, UiContent) {
    let (p, c) = s
        .world
        .query::<(&SceneId, &UiPanel, &UiContent)>()
        .iter(&s.world)
        .find(|(id, ..)| id.0 == PANEL)
        .map(|(_, p, c)| (p.clone(), c.clone()))
        .unwrap();
    (p, c)
}

#[test]
fn high_contrast_changes_colours_and_nothing_else() {
    let (mut plain, mut high) = (sim(false), sim(true));
    assert_eq!(plain.state_hash(), high.state_hash());
    let ((pp, pc), (hp, hc)) = (panel(&mut plain), panel(&mut high));
    let lay = |s: &Sim, p: &UiPanel, c: &UiContent| s.world.resource::<UiRuntime>().layout(PANEL, p, c);
    assert_eq!(
        lay(&plain, &pp, &pc).rects,
        lay(&high, &hp, &hc).rects,
        "layout moved"
    );
    let drawn = high.world.resource::<UiRuntime>().drawn(&hp);
    assert_eq!(drawn.background, HIGH_CONTRAST.background);
    assert_eq!(drawn.text_color, HIGH_CONTRAST.text);
    assert_eq!(
        drawn.text_size,
        plain.world.resource::<UiRuntime>().drawn(&pp).text_size
    );
    let l = |c: &engine_core::spatial::Color| luminance([c.r, c.g, c.b]);
    for fill in [&drawn.background, &drawn.widget, &drawn.hover, &drawn.accent] {
        assert!(contrast_ratio(l(&drawn.text_color), l(fill)) >= 7.0);
    }
    // Turned off again, the scene's own colours are back.
    high.world.remove_resource::<AccessOptions>();
    high.run(2);
    assert_eq!(
        high.world.resource::<UiRuntime>().drawn(&hp),
        plain.world.resource::<UiRuntime>().drawn(&pp)
    );
}

#[test]
fn the_high_contrast_screen_matches_its_reference_image() {
    let gpu = match engine_render::Gpu::headless() {
        Ok(g) => g,
        Err(e) if std::env::var("SPROUTYARD_REQUIRE_GPU").as_deref() != Ok("1") => {
            eprintln!("skipping GPU test: {e}");
            return;
        }
        Err(e) => panic!("GPU required but unavailable: {e}"),
    };
    let s = sim(true);
    let size = (640, 480);
    let mut off = Offscreen::new(&gpu, size.0, size.1, 4, repo().join("examples"));
    off.render(&gpu, &extract(&s.world), None).unwrap();
    let pixels = off.read_pixels(&gpu).unwrap();
    let path = repo().join("examples/reference/ui-settings-high-contrast.png");
    if std::env::var("SPROUTYARD_UPDATE_REFERENCES").as_deref() == Ok("1") {
        std::fs::write(&path, engine_render::assets::encode_png(size.0, size.1, &pixels)).unwrap();
        return;
    }
    let reference =
        engine_render::assets::decode_png(&std::fs::read(&path).expect("reference exists")).unwrap();
    let d = diff(&pixels, &reference.rgba, REFERENCE_THRESHOLD);
    assert!(within_reference_tolerance(&d), "{d:?} on {}", gpu.describe());
}
