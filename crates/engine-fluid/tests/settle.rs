//! Nearly still water comes to rest soon under `FluidSettle` (decision 0960): a pond with fine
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
    pond_with(cells, stones, settle, &[])
}

fn pond_with(cells: u32, stones: usize, settle: &str, extra: &[String]) -> Sim {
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
    more.extend_from_slice(extra);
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
            assert!(m.conserved && m.tiles.len() == 5, "{m:?}");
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

/// `litres` poured on the shore slope `cells` coarse cells east of the pond's middle.
fn poured(cells: u32, litres: u64, settle: &str) -> Sim {
    let mut s = pond(cells, 0, settle);
    s.run(100);
    let shore = Region::Circle {
        x: 133.0 + 4.0 * cells as f32,
        z: 130.0,
        r: 1.5,
    };
    engine_fluid::add(&mut s.world, None, "water", shore, litres * 1000).unwrap();
    s
}

/// A shore whose tiles stand still with films on them.
fn standing() -> Sim {
    let mut s = poured(16, 200, SETTLE);
    rests(&mut s, 5_000).expect("the shore rests");
    s
}

/// Ticks of the next `ticks` in which fine cells stepped.
fn stepped(s: &mut Sim, ticks: u32) -> u32 {
    (0..ticks)
        .filter(|_| {
            s.step();
            summary(&s.world, None).unwrap().fine_stepped > 0
        })
        .count() as u32
}

/// Decision 0965: water left on a slope creeps down it a cubic centimetre at a time, and each
/// kept the tile stepping for good.
#[test]
fn films_on_a_shore_and_on_a_bare_slope_come_to_rest() {
    for (cells, litres) in [(15, 200), (16, 200), (18, 200), (22, 2_000)] {
        let mut s = poured(cells, litres, SETTLE);
        let t = rests(&mut s, 8_000).expect("the slope and its tiles rest");
        println!("{litres} litres {cells} cells out: at rest after {t} ticks");
    }
    assert_eq!(
        rests(&mut poured(16, 200, ""), 8_000),
        None,
        "it needs the component"
    );
}

#[test]
fn a_standing_tile_wakes_for_water_and_ground_but_not_for_nothing() {
    let shore = |r: f32| Region::Circle {
        x: 194.0,
        z: 130.0,
        r,
    };
    let mut s = standing();
    assert_eq!(stepped(&mut s, 200), 0);
    engine_fluid::add(&mut s.world, None, "water", shore(0.0), 5_000).unwrap();
    assert!(stepped(&mut s, 10) > 0, "water poured into it");

    // A dam put in it and taken away again.
    let mut s = standing();
    let dam = engine_fluid::FluidBlock {
        size: engine_core::spatial::Vec3 {
            x: 0.5,
            y: 8.0,
            z: 6.0,
        },
    };
    let id = engine_core::scene::SceneId(77);
    let at = engine_core::spatial::Transform {
        translation: engine_core::spatial::Vec3 {
            x: 192.0,
            y: 0.0,
            z: 130.0,
        },
        ..Default::default()
    };
    let e = s.world.spawn((id, dam, at)).id();
    assert!(stepped(&mut s, 10) > 0, "a dam");
    rests(&mut s, 5_000).expect("it rests beside the dam");
    s.world.despawn(e);
    assert!(stepped(&mut s, 10) > 0, "the dam gone");

    // A wave from the coarse water across the seam.
    let mut s = standing();
    let far = Region::Circle {
        x: 130.0,
        z: 130.0,
        r: 20.0,
    };
    engine_fluid::fill_level(&mut s.world, None, "water", far, 2.3).unwrap();
    let before = surface(&s, 188.0, 130.0);
    assert!(stepped(&mut s, 900) > 300, "a wave");
    println!(
        "the wave moved the shore {} m",
        surface(&s, 188.0, 130.0) - before
    );
    assert!(summary(&s.world, None).unwrap().conserved);
}

#[test]
fn a_loaded_standing_tile_stands_and_wakes_the_same() {
    // Counting calm steps, standing, and in a wind that turns later.
    let wind = |v: f32| engine_core::wind::Wind {
        direction: engine_core::spatial::Vec3 {
            x: 1.0,
            y: 0.0,
            z: 0.0,
        },
        strength: v,
        gustiness: 0.0,
    };
    let rest = format!(r#"{SETTLE},"FluidWindRest":{{"calm_mps":3.0,"step_mps":1.0}}"#);
    for (ticks, air) in [(1_500, 0.0), (2_700, 0.0), (1_500, 6.0), (6_000, 6.0)] {
        let mut a = poured(16, 200, &rest);
        a.world.insert_resource(wind(air));
        a.run(ticks);
        let saved = a.save_state();
        let mut b = load(&saved.scene);
        b.restore(&saved).unwrap();
        assert_eq!(a.state_hash(), b.state_hash(), "right after the load");
        println!("{ticks} ticks, wind {air}: stepped {}", stepped(&mut a, 200));
        b.run(200);
        assert_eq!(a.state_hash(), b.state_hash(), "200 ticks on");
        for s in [&mut a, &mut b] {
            s.world.insert_resource(wind(9.0));
        }
        assert!(stepped(&mut a, 200) > 0, "a stronger wind");
        b.run(200);
        assert_eq!(a.state_hash(), b.state_hash(), "with more wind");
    }
}

#[test]
fn a_long_running_stream_goes_on_through_fine_tiles() {
    // A spring in the coarse grid just above the tiles, which lie across its way to the pond.
    let run = |rate: f32, settle: &str| {
        let spring = format!(
            r#"{{"id":30,"components":{{"FluidSource":{{"field":1,"kind":"water","rate":{rate},"radius":0.0}},{}}}}}"#,
            at(218.0, 0.0, 130.0)
        );
        let mut s = pond_with(20, 0, settle, &[spring]);
        let pond = Region::Rect {
            x0: 0.0,
            z0: 0.0,
            x1: 200.0,
            z1: 256.0,
        };
        let held = |s: &Sim| engine_fluid::volume(&s.world, None, pond, None).unwrap()[0].1;
        let had = held(&s);
        s.run(12_000);
        let m = summary(&s.world, None).unwrap();
        assert!(m.conserved, "{m:?}");
        held(&s) - had
    };
    for rate in [0.001, 0.005] {
        let (with, without) = (run(rate, SETTLE), run(rate, ""));
        println!("{rate} m3/s: {with} cm3 through in 12,000 ticks, {without} without");
        assert!(without > 50_000 && with as f64 > without as f64 * 0.95);
    }
}

#[test]
fn taking_the_component_away_and_back_wakes_the_tiles() {
    let mut s = standing();
    let field = s
        .world
        .query_filtered::<bevy_ecs::prelude::Entity, bevy_ecs::prelude::With<engine_fluid::FluidField>>()
        .single(&s.world)
        .unwrap();
    let had = s
        .world
        .entity_mut(field)
        .take::<engine_fluid::FluidSettle>()
        .unwrap();
    assert!(stepped(&mut s, 10) > 0, "without it the films creep on");
    s.world.entity_mut(field).insert(had);
    rests(&mut s, 5_000).expect("it rests again");
}
