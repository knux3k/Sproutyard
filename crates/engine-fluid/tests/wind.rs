//! Wind on water (decision 0372, package PHY-14): a steady wind across a closed basin piles
//! the water up downwind as the textbook setup says, volume stays exact, still air changes
//! nothing, and a windy field gives the same bytes on any thread count and after save and
//! load.

use engine_core::Sim;
use engine_fluid::{Region, summary};
use engine_jobs::Jobs;
use std::path::PathBuf;
use std::sync::Arc;

fn modules() -> engine_core::Modules {
    Arc::new(vec![
        Box::new(engine_input::InputModule) as Box<dyn engine_core::Module>,
        Box::new(engine_fluid::FluidModule),
    ])
}

fn dir() -> PathBuf {
    PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/data"))
}

fn sim(text: &str) -> Sim {
    Sim::with_modules(text, Some("test.scene.json"), 1, modules(), dir()).unwrap()
}

/// A closed flat basin of `nx` x `nz` cells of 2 m, `types` from tests/data, a wind of
/// `wind` m/s along +X with `gust` gustiness (no `Wind` at all when `wind` is negative).
fn scene(nx: u32, nz: u32, types: &str, wind: f32, gust: f32) -> String {
    let res = if wind < 0.0 {
        String::new()
    } else {
        format!(r#""Wind":{{"direction":{{"x":1.0,"y":0.0,"z":0.0}},"strength":{wind},"gustiness":{gust}}}"#)
    };
    format!(
        r#"{{"format":"marionette.scene","version":1,"resources":{{{res}}},"entities":[
        {{"id":1,"components":{{"FluidField":{{"types":"{types}","cells":{{"x":{nx},"z":{nz}}},"cell_mm":2000,"layers":2,
        "ground":{{"Flat":{{"height":0.0}}}},"edges":"Closed","every":1,"chunks":[]}}}}}}]}}"#
    )
}

/// `scene` with more components on the field's entity (`extra` starts with a comma).
fn scene_with(nx: u32, nz: u32, wind: f32, gust: f32, extra: &str) -> String {
    let base = scene(nx, nz, "water.fluids.json", wind, gust);
    base.replacen(r#""chunks":[]}"#, &format!(r#""chunks":[]}}{extra}"#), 1)
}

fn surface(s: &Sim, x: f32, z: f32) -> f32 {
    engine_fluid::sample(&s.world, None, x, z).map_or(0.0, |p| p.surface)
}

fn stored(s: &Sim, kind: &str) -> u64 {
    summary(&s.world, None)
        .unwrap()
        .types
        .into_iter()
        .find(|t| t.kind == kind)
        .map_or(0, |t| t.stored)
}

/// Textbook steady setup across a basin: the wind stress `rho_air C_d U^2` balances the
/// surface slope `rho_w g h dEta/dx`, so the rise over `l` metres is
/// `rho_air C_d U^2 l / (rho_w g h)` (the engine's water takes `1 - viscosity` of it).
fn setup(u: f32, l: f32, h: f32, viscosity: f32) -> f32 {
    1.225 * 1.3e-3 * u * u * l / (1000.0 * 9.81 * h) * (1.0 - viscosity)
}

#[test]
fn a_steady_wind_tilts_a_closed_basin_as_the_textbook_says() {
    // 64 m x 8 m, half a metre deep, 20 m/s: about 8 mm from end to end.
    let mut s = sim(&scene(32, 4, "water.fluids.json", 20.0, 0.0));
    let vol = 64 * 8 * 500_000; // cm3: 0.5 m over 512 m2.
    engine_fluid::add(&mut s.world, None, "water", Region::All, vol).unwrap();
    for _ in 0..6_000 {
        s.step();
    }
    let (lo, hi) = (surface(&s, 1.0, 4.0), surface(&s, 63.0, 4.0));
    let want = setup(20.0, 62.0, 0.5, 0.05);
    let got = hi - lo;
    println!(
        "setup over 62 m: {:.2} mm (textbook {:.2} mm)",
        got * 1000.0,
        want * 1000.0
    );
    assert!(
        ((got - want) / want).abs() < 0.2,
        "setup {got} m, textbook {want} m"
    );
    // Still settled: the tilt does not slosh on.
    for _ in 0..600 {
        s.step();
    }
    let later = surface(&s, 63.0, 4.0) - surface(&s, 1.0, 4.0);
    assert!(
        (later - got).abs() < 0.1 * want,
        "still sloshing: {got} then {later}"
    );
    assert_eq!(stored(&s, "water"), vol);
    assert!(summary(&s.world, None).unwrap().conserved);
}

#[test]
fn fine_tiles_take_the_wind_too() {
    // The same basin with fine tiles (0.5 m) over its downwind end: the tilt still matches.
    let text = scene(32, 4, "water.fluids.json", 20.0, 0.0).replace(
        r#""chunks":[]}"#,
        r#""chunks":[]},"FluidFine":{"ratio":4,"tile_cells":8,"radius":4.0,"keep_ticks":60,"tiles":[]}"#,
    );
    let focus = r#",{"id":10,"components":{"FluidFocus":{"field":1,"radius":6.0},"Transform":{"translation":{"x":58.0,"y":0.0,"z":4.0},"rotation":{"x":0.0,"y":0.0,"z":0.0,"w":1.0},"scale":{"x":1.0,"y":1.0,"z":1.0}}}}]}"#;
    let text = format!("{}{focus}", text.trim_end().trim_end_matches("]}"));
    let mut s = sim(&text);
    let vol = 64 * 8 * 500_000;
    engine_fluid::add(&mut s.world, None, "water", Region::All, vol).unwrap();
    for _ in 0..6_000 {
        s.step();
    }
    let got = surface(&s, 61.0, 4.0) - surface(&s, 1.0, 4.0);
    let want = setup(20.0, 60.0, 0.5, 0.05);
    println!(
        "setup with tiles: {:.2} mm (textbook {:.2} mm)",
        got * 1000.0,
        want * 1000.0
    );
    assert!(
        ((got - want) / want).abs() < 0.2,
        "setup {got} m, textbook {want} m"
    );
    assert_eq!(stored(&s, "water"), vol);
    assert!(summary(&s.world, None).unwrap().conserved);
}

#[test]
fn the_top_layer_takes_the_wind_and_volume_stays_exact() {
    // Oil over water in a gusty gale: the oil gathers downwind, nothing is made or lost.
    let mut s = sim(&scene(32, 4, "layers.fluids.json", 25.0, 0.6));
    engine_fluid::add(&mut s.world, None, "water", Region::All, 64 * 8 * 400_000).unwrap();
    engine_fluid::add(&mut s.world, None, "oil", Region::All, 64 * 8 * 20_000).unwrap();
    for _ in 0..4_000 {
        s.step();
    }
    let oil = |x: f32| {
        engine_fluid::sample(&s.world, None, x, 4.0)
            .and_then(|p| p.layers.into_iter().find(|l| l.kind == "oil"))
            .map_or(0.0, |l| l.depth)
    };
    let (up, down) = (oil(3.0), oil(61.0));
    assert!(down > up * 1.5, "oil {up} m upwind, {down} m downwind");
    assert_eq!(stored(&s, "water"), 64 * 8 * 400_000);
    assert_eq!(stored(&s, "oil"), 64 * 8 * 20_000);
    assert!(summary(&s.world, None).unwrap().conserved);
}

#[test]
fn still_air_changes_nothing() {
    // No `Wind`, and a `Wind` of strength 0: the same bytes, and a level pool stays level.
    let run = |wind: f32| {
        let mut s = sim(&scene(16, 4, "water.fluids.json", wind, 0.0));
        engine_fluid::add(
            &mut s.world,
            None,
            "water",
            Region::Circle {
                x: 8.0,
                z: 4.0,
                r: 3.0,
            },
            8_000_000,
        )
        .unwrap();
        for _ in 0..400 {
            s.step();
        }
        s
    };
    let (mut a, mut b) = (run(-1.0), run(0.0));
    let field = |s: &mut Sim| {
        let t = s.snapshot().to_text();
        let i = t.find("\"chunks\"").unwrap_or(0);
        let j = t.find("\"edges\"").unwrap_or(t.len());
        t[i..j].to_string()
    };
    assert_eq!(field(&mut a), field(&mut b));
}

fn blowing(threads: usize, gust: f32) -> Sim {
    let mut s = sim(&scene(32, 8, "water.fluids.json", 12.0, gust));
    engine_fluid::add(&mut s.world, None, "water", Region::All, 64 * 16 * 300_000).unwrap();
    s.world.insert_resource(Jobs::with_threads(threads));
    s
}

#[test]
fn the_same_bytes_on_any_thread_count_and_after_save_and_load() {
    let (mut a, mut b) = (blowing(1, 0.5), blowing(4, 0.5));
    for _ in 0..300 {
        a.step();
        b.step();
    }
    assert_eq!(a.state_hash(), b.state_hash());
    // A scene reloaded from its text starts its clock again, and gusts follow the clock, so
    // the reload is checked in a steady wind.
    let mut a = blowing(1, 0.0);
    for _ in 0..300 {
        a.step();
    }
    let mut c = sim(&a.snapshot().to_text());
    for _ in 0..300 {
        a.step();
        c.step();
    }
    assert_eq!(a.snapshot().to_text(), c.snapshot().to_text());
    assert!(summary(&a.world, None).unwrap().conserved);
}

/// Release only (`cargo test --release -p engine-fluid --test wind -- --ignored`): decision
/// 0719's reference size, a 256 x 256 coarse lake 1 m deep in a gusty wind, stepped every
/// tick (a field stepping every 4 ticks pays a quarter of it per tick).
#[test]
#[ignore]
fn wind_on_water_cost() {
    let cost = |wind: f32| {
        let mut s = sim(&scene(256, 256, "water.fluids.json", wind, 0.5));
        engine_fluid::add(&mut s.world, None, "water", Region::All, 512 * 512 * 1_000_000).unwrap();
        for _ in 0..20 {
            s.step();
        }
        let n = 200;
        let t = std::time::Instant::now();
        for _ in 0..n {
            s.step();
        }
        t.elapsed().as_secs_f64() * 1000.0 / f64::from(n)
    };
    // Still water sleeps; any wind keeps the whole lake stepping, so the cost is that of a
    // moving field plus reading the wind.
    let (still, windy) = (cost(0.0), cost(10.0));
    println!("256 x 256 lake: still {still:.3} ms, windy {windy:.3} ms a step");
    // With `FluidWindRest`: a light steady wind under its calm, and a strong gusty one.
    let rest = |wind: f32, gust: f32| {
        let mut s = sim(&scene_with(
            256,
            256,
            wind,
            gust,
            r#","FluidWindRest":{"calm_mps":3.0,"step_mps":1.0}"#,
        ));
        engine_fluid::add(&mut s.world, None, "water", Region::All, 512 * 512 * 1_000_000).unwrap();
        for _ in 0..20 {
            s.step();
        }
        let (n, mut awake) = (200, 0);
        let t = std::time::Instant::now();
        for _ in 0..n {
            s.step();
            awake += summary(&s.world, None).unwrap().awake;
        }
        let ms = t.elapsed().as_secs_f64() * 1000.0 / f64::from(n);
        (ms, awake as f64 / f64::from(n))
    };
    let (light, strong) = (rest(2.0, 0.0), rest(10.0, 0.5));
    println!(
        "FluidWindRest: light steady {:.3} ms ({:.1} of 64 chunks awake), strong gusty {:.3} ms ({:.1} awake)",
        light.0, light.1, strong.0, strong.1
    );
}

/// A 64 m x 32 m basin of 2 m cells (one chunk), 0.3 m deep, left in a steady wind until
/// it rests: the awake chunk-steps over the next 200 ticks.
fn awake_after_rest(extra: &str, wind: f32) -> (Sim, usize) {
    let mut s = sim(&scene_with(32, 16, wind, 0.0, extra));
    engine_fluid::add(&mut s.world, None, "water", Region::All, 64 * 32 * 300_000).unwrap();
    for _ in 0..8_000 {
        s.step();
    }
    let mut awake = 0;
    for _ in 0..200 {
        s.step();
        awake += summary(&s.world, None).unwrap().awake;
    }
    (s, awake)
}

#[test]
fn calm_water_sleeps_in_a_steady_wind_with_wind_rest() {
    // Without `FluidWindRest` the wind wakes every wet chunk every step.
    let (_, plain) = awake_after_rest("", 8.0);
    assert_eq!(plain, 200, "plain wind keeps all water awake");
    let (s, rest) = awake_after_rest(r#","FluidWindRest":{"calm_mps":3.0,"step_mps":1.0}"#, 8.0);
    assert_eq!(rest, 0, "water at rest in a steady wind sleeps");
    assert!(summary(&s.world, None).unwrap().conserved);
    // It still leans downwind as the plain wind made it, a little short: the last trickles
    // that would take more than 64 steps to move a cubic centimetre stop (about 0.7 of the
    // textbook setup here, in shallow water and a light wind).
    let (lo, hi) = (surface(&s, 1.0, 16.0), surface(&s, 63.0, 16.0));
    let want = setup(8.0, 62.0, 0.3, 0.05);
    assert!(
        hi - lo > want * 0.5 && hi - lo < want * 1.2,
        "setup {} mm, textbook {} mm",
        (hi - lo) * 1000.0,
        want * 1000.0
    );
}

#[test]
fn a_changed_wind_wakes_rested_water_and_it_rests_again() {
    let (mut s, _) = awake_after_rest(r#","FluidWindRest":{"calm_mps":3.0,"step_mps":1.0}"#, 8.0);
    let before = surface(&s, 63.0, 16.0) - surface(&s, 1.0, 16.0);
    if let Some(mut w) = s.world.get_resource_mut::<engine_core::wind::Wind>() {
        w.strength = 16.0;
    }
    s.step();
    assert!(
        summary(&s.world, None).unwrap().awake > 0,
        "a stronger wind wakes the water"
    );
    // Four times the push takes about 12,000 ticks to settle in this basin.
    for _ in 0..14_000 {
        s.step();
    }
    let after = surface(&s, 63.0, 16.0) - surface(&s, 1.0, 16.0);
    assert!(
        after > before * 3.0,
        "setup {before} then {after} m: four times the push"
    );
    let mut awake = 0;
    for _ in 0..100 {
        s.step();
        awake += summary(&s.world, None).unwrap().awake;
    }
    assert_eq!(awake, 0, "rests again under the new wind");
}

#[test]
fn no_wind_on_a_field_moves_nothing_and_matches_still_air() {
    let run = |wind: f32, extra: &str| {
        let mut s = sim(&scene_with(16, 4, wind, 0.3, extra));
        engine_fluid::add(
            &mut s.world,
            None,
            "water",
            Region::Circle {
                x: 8.0,
                z: 4.0,
                r: 3.0,
            },
            8_000_000,
        )
        .unwrap();
        for _ in 0..400 {
            s.step();
        }
        s
    };
    let (mut a, mut b) = (run(-1.0, ""), run(15.0, r#","FluidNoWind":{}"#));
    let field = |s: &mut Sim| {
        let t = s.snapshot().to_text();
        let i = t.find("\"chunks\"").unwrap_or(0);
        let j = t.find("\"edges\"").unwrap_or(t.len());
        t[i..j].to_string()
    };
    assert_eq!(field(&mut a), field(&mut b));
}

#[test]
fn wind_rest_gives_the_same_bytes_after_save_and_load_and_on_any_thread_count() {
    let make = |threads: usize| {
        let mut s = sim(&scene_with(
            32,
            8,
            12.0,
            0.0,
            r#","FluidWindRest":{"calm_mps":3.0,"step_mps":1.0}"#,
        ));
        engine_fluid::add(&mut s.world, None, "water", Region::All, 64 * 16 * 300_000).unwrap();
        s.world.insert_resource(Jobs::with_threads(threads));
        s
    };
    let (mut a, mut b) = (make(1), make(4));
    for _ in 0..3_000 {
        a.step();
        b.step();
    }
    assert_eq!(a.state_hash(), b.state_hash());
    // Reloaded while part of it sleeps: every wet chunk wakes after the load and comes to
    // the same rest.
    let mut c = sim(&a.snapshot().to_text());
    for _ in 0..3_000 {
        a.step();
        c.step();
    }
    assert_eq!(a.snapshot().to_text(), c.snapshot().to_text());
}

#[test]
fn a_light_wind_under_the_calm_leaves_water_asleep_and_as_in_still_air() {
    let run = |wind: f32, extra: &str| {
        let mut s = sim(&scene_with(32, 16, wind, 0.0, extra));
        engine_fluid::add(&mut s.world, None, "water", Region::All, 64 * 32 * 300_000).unwrap();
        let mut awake = 0;
        for _ in 0..200 {
            s.step();
            awake += summary(&s.world, None).unwrap().awake;
        }
        (s, awake)
    };
    let rest = r#","FluidWindRest":{"calm_mps":3.0,"step_mps":1.0}"#;
    let ((mut a, _), (mut b, awake)) = (run(-1.0, ""), run(2.5, rest));
    assert_eq!(awake, 0);
    let field = |s: &mut Sim| {
        let t = s.snapshot().to_text();
        let i = t.find("\"chunks\"").unwrap_or(0);
        let j = t.find("\"edges\"").unwrap_or(t.len());
        t[i..j].to_string()
    };
    assert_eq!(field(&mut a), field(&mut b));
}
