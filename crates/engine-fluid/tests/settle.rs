//! Nearly still water comes to rest soon under `FluidSettle` (decision 0919): a pond with fine
//! tiles round sunk stones sleeps within a minute; waves and a slow filling go on as without
//! it; the volume stays exact and the bytes are the same on any thread count and after a load.

use engine_core::Sim;
use engine_fluid::{Region, summary};
use engine_jobs::Jobs;
use std::path::PathBuf;
use std::sync::Arc;

fn load(text: &str) -> Sim {
    let modules: engine_core::Modules = Arc::new(vec![
        Box::new(engine_input::InputModule) as Box<dyn engine_core::Module>,
        Box::new(engine_fluid::FluidModule),
    ]);
    let dir = PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/data"));
    Sim::with_modules(text, Some("test.scene.json"), 1, modules, dir).unwrap()
}

fn at(x: f32, y: f32, z: f32) -> String {
    format!(
        r#""Transform":{{"translation":{{"x":{x},"y":{y},"z":{z}}},"rotation":{{"x":0.0,"y":0.0,"z":0.0,"w":1.0}},"scale":{{"x":1.0,"y":1.0,"z":1.0}}}}"#
    )
}

const SETTLE: &str = r#","FluidSettle":{"level_mm":0.1,"speed_mm_s":1.0}"#;

/// `nx` x `nz` cells of 4 m stepped every 4 ticks in bands, over `ground`.
fn scene(nx: u32, nz: u32, ground: &str, on_field: &str, more: &[String]) -> String {
    let mut all = vec![format!(
        r#"{{"id":1,"components":{{"FluidField":{{"types":"","cells":{{"x":{nx},"z":{nz}}},"cell_mm":4000,"layers":1,
        "ground":{ground},"edges":"Closed","every":4,"chunks":[]}},"FluidBands":{{}}{on_field}}}}}"#
    )];
    all.extend_from_slice(more);
    format!(
        r#"{{"format":"marionette.scene","version":1,"entities":[{}]}}"#,
        all.join(",")
    )
}

/// A round pond 160 m wide and 2 m deep in the middle (bowl.png), with `stones` blocks that
/// touch, `cells` coarse cells east of its middle, in a cross of five fine tiles.
fn pond(cells: u32, stones: usize, settle: &str) -> Sim {
    let (x, z) = (130.0 + 4.0 * cells as f32, 130.0);
    let ground = 3.0 * (cells as f32 / 20.0).powi(2);
    let mut more = vec![format!(
        r#"{{"id":10,"components":{{"FluidFocus":{{"field":1,"radius":2.5}},{}}}}}"#,
        at(x, 0.0, z)
    )];
    let spots = [(0.1, 0.05, 0.7), (0.9, 0.2, 0.8), (0.5, 0.9, 0.75)];
    more.extend(spots[..stones].iter().enumerate().map(|(i, (dx, dz, h))| {
        // From 1 m under the ground to `h` metres over it.
        format!(
            r#"{{"id":{},"components":{{"FluidBlock":{{"size":{{"x":0.96,"y":{},"z":0.96}}}},{}}}}}"#,
            20 + i,
            h + 1.0,
            at(x + dx, ground + (h - 1.0) / 2.0, z + dz)
        )
    }));
    let fine = r#","FluidFine":{"ratio":16,"tile_cells":16,"radius":2.5,"keep_ticks":600,"tiles":[]}"#;
    let bowl = r#"{"Image":{"image":"bowl.png","low":0.0,"high":12.0}}"#;
    let mut s = load(&scene(64, 64, bowl, &format!("{fine}{settle}"), &more));
    engine_fluid::fill_level(&mut s.world, None, "water", Region::All, 2.0).unwrap();
    s
}

/// The tick after which nothing stepped for 100 ticks, within `limit`.
fn rests(s: &mut Sim, limit: u32) -> Option<u32> {
    let mut last = 0;
    for t in 1..=limit {
        s.step();
        let m = summary(&s.world, None).unwrap();
        if m.awake > 0 || m.fine_stepped > 0 {
            last = t;
        } else if t > last + 100 {
            assert!(m.conserved && m.tiles.len() == 5);
            return Some(last);
        }
    }
    None
}

fn surface(s: &Sim, x: f32, z: f32) -> f32 {
    engine_fluid::sample(&s.world, None, x, z).map_or(f32::NAN, |p| p.surface)
}

#[test]
fn a_pond_round_sunk_stones_rests_within_a_minute() {
    // 580 to 1,840 ticks when written; 8,000 to 22,000 without `FluidSettle`.
    for (cells, stones) in [(7, 1), (10, 3), (14, 1), (14, 3)] {
        let mut s = pond(cells, stones, SETTLE);
        let t = rests(&mut s, 3_600).expect("the pond and its tiles sleep");
        println!("{stones} stones {cells} cells out: at rest after {t} ticks");
        // Level over the pond, and between the tiles and the coarse water.
        for x in [100.0, 130.0, 160.0, 130.0 + 4.0 * cells as f32 - 1.5] {
            let off = (surface(&s, x, 130.0) - surface(&s, 130.0, 110.0)).abs();
            assert!(off < 0.002, "{off} m off level at x {x}");
        }
    }
    assert_eq!(rests(&mut pond(10, 1, ""), 3_600), None, "it needs the component");
}

/// A hump of water `high` metres over the first 40 m of a channel 1 km long and 2 m deep: the
/// highest the water stands 200 m on, metres over its level.
fn hump(high: f32, ticks: u32, settle: &str) -> f32 {
    let mut s = load(&scene(256, 4, r#"{"Flat":{"height":0.0}}"#, settle, &[]));
    engine_fluid::fill_level(&mut s.world, None, "water", Region::All, 2.0).unwrap();
    let end = Region::Rect {
        x0: 0.0,
        z0: 0.0,
        x1: 40.0,
        z1: 16.0,
    };
    engine_fluid::fill_level(&mut s.world, None, "water", end, 2.0 + high).unwrap();
    let mut top = 0.0f32;
    for _ in 0..ticks {
        s.step();
        top = top.max(surface(&s, 202.0, 8.0) - 2.0);
    }
    top
}

#[test]
fn waves_of_a_few_centimetres_go_on_as_without_it() {
    for (high, ticks) in [(0.5, 3_000), (0.05, 11_500)] {
        let (with, without) = (hump(high, ticks, SETTLE), hump(high, ticks, ""));
        println!("a hump of {high} m stands {with} m high 200 m on, {without} without");
        assert!(with > high * 0.05 && (with / without - 1.0).abs() < 0.12);
    }
}

#[test]
fn a_slow_source_still_fills_the_water_round_it() {
    let source = format!(
        r#"{{"id":30,"components":{{"FluidSource":{{"field":1,"kind":"water","rate":0.02,"radius":3.0}},{}}}}}"#,
        at(130.0, 0.0, 130.0)
    );
    let flat = r#"{"Flat":{"height":0.0}}"#;
    let mut s = load(&scene(64, 64, flat, SETTLE, &[source]));
    engine_fluid::fill_level(&mut s.world, None, "water", Region::All, 0.5).unwrap();
    s.run(6_000);
    // 2 m3 came in: on the 16 m2 they come into they would stand 125 mm high.
    let over = (surface(&s, 130.0, 130.0) - 0.5) * 1000.0;
    println!("{over} mm over the lake at the source");
    assert!(over < 3.0, "{over}");
    assert!(summary(&s.world, None).unwrap().conserved);
}

#[test]
fn threads_and_a_load_give_the_same_bytes() {
    let run = |threads: usize| {
        let mut s = pond(10, 3, SETTLE);
        s.world.insert_resource(Jobs::with_threads(threads));
        s.run(300);
        s
    };
    let mut a = run(1);
    let saved = a.save_state();
    assert_eq!(a.state_hash(), run(4).state_hash());
    let mut b = load(&saved.scene);
    b.restore(&saved).unwrap();
    a.run(900);
    b.run(900);
    assert_eq!(a.state_hash(), b.state_hash(), "after a load and 900 ticks");
}
