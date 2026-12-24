//! Counted water in the air (package WLD-23, decisions 0802 to 0804): vapour, cloud and the
//! fluid field's water add up to the same number after every pass; rain fills a walled basin
//! that started dry and a dry warm wind empties a lake; a warmer world (WLD-22) rains more and
//! has a heavier wettest pass, on two seeds; one hash on 1 and 4 threads and after a save and
//! load in the middle of a pass; a broken saved store is refused.

use engine_core::Sim;
use engine_core::weather::WarmthPlace;
use engine_fluid::Region;
use engine_jobs::Jobs;
use engine_weather::water::totals;
use std::path::PathBuf;
use std::sync::Arc;

fn modules() -> engine_core::Modules {
    Arc::new(vec![
        Box::new(engine_fluid::FluidModule) as Box<dyn engine_core::Module>,
        Box::new(engine_weather::WeatherModule),
    ])
}

fn dir() -> PathBuf {
    PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/data"))
}

const PERIOD: u64 = 8;

/// A walled 512 m square: weather of 8 x 8 cells of 64 m (a pass every 8 ticks) over a flat
/// fluid field of 16 x 16 cells of 32 m with closed edges, counted.
fn world(recipe: &str, seed: u64, extra: &str) -> String {
    format!(
        r#"{{"format":"marionette.scene","version":1,
        "entities":[{{"id":1,"components":{{"FluidField":{{"types":"","cells":{{"x":16,"z":16}},
          "cell_mm":32000,"layers":1,"ground":{{"Flat":{{"height":0.0}}}},"edges":"Closed",
          "every":1,"chunks":[]}}}}}}],
        "resources":{{
        "FixedStep":{{"dt":0.016666668}},
        "Weather":{{"cell_m":64,"size":{{"x":8,"z":8}},"origin":{{"x":0,"z":0}},
          "recipe":"{recipe}","seed":{seed},"period":{PERIOD}}},
        "WeatherWater":{{"field":0,"kind":""}}{extra}}}}}"#
    )
}

fn load(text: &str, threads: usize) -> Sim {
    let mut s = Sim::with_modules(text, Some("test.scene.json"), 1, modules(), dir()).unwrap();
    s.world.insert_resource(Jobs::with_threads(threads));
    s
}

fn lake(s: &Sim) -> u64 {
    engine_fluid::volume(&s.world, None, Region::All, Some("water"))
        .unwrap()
        .iter()
        .map(|t| t.1)
        .sum()
}

/// Vapour + cloud + the field's water.
fn joint(s: &Sim) -> u64 {
    let t = totals(&s.world).unwrap();
    t[0] + t[1] + lake(s)
}

fn pass(s: &mut Sim) {
    for _ in 0..PERIOD {
        s.step();
    }
}

#[test]
fn rain_fills_a_dry_basin_and_the_joint_total_never_moves() {
    let mut s = load(&world("wet.weather.json", 3, ""), 1);
    assert_eq!(lake(&s), 0, "the basin starts dry");
    let start = joint(&s);
    let t = totals(&s.world).unwrap();
    assert_eq!(t[2], t[0], "the air starts with what it holds");
    let mut wettest = 0;
    for _ in 0..120 {
        pass(&mut s);
        assert_eq!(joint(&s), start, "equal, not close");
        wettest = wettest.max(engine_weather::totals(&s.world).unwrap()[3]);
    }
    let t = totals(&s.world).unwrap();
    assert!(t[4] > 0 && lake(&s) > 0, "it rained into the basin: {t:?}");
    assert_eq!(lake(&s), t[4] - t[3], "the lake is rain less evaporation");
    assert!(wettest > 0, "rain shows in the cells");
}

#[test]
fn a_dry_warm_wind_empties_a_lake() {
    let mut s = load(&world("dry.weather.json", 1, ""), 1);
    // 50 mm over the whole basin.
    let put = engine_fluid::add(&mut s.world, None, "water", Region::All, 512 * 512 * 50_000).unwrap();
    let start = joint(&s);
    let mut last = lake(&s);
    assert_eq!(last, put);
    for _ in 0..120 {
        pass(&mut s);
        assert_eq!(joint(&s), start);
        let now = lake(&s);
        assert!(now <= last, "dry air only takes");
        last = now;
    }
    let t = totals(&s.world).unwrap();
    assert_eq!(t[4], 0, "no rain in air that never fills: {t:?}");
    // About 8 mm a day at 30 C in a 6 m/s wind: about 1.8 mm of the 50 in these 5.3 hours.
    assert!(put - last > put / 70, "the lake shrank: {last} of {put}");
}

fn year(seed: u64, warmer: bool) -> (u64, u64) {
    let mut s = load(&world("cycle.weather.json", seed, ""), 1);
    engine_fluid::add(&mut s.world, None, "water", Region::All, 512 * 512 * 200_000).unwrap();
    if warmer {
        engine_weather::warmth::set(&mut s.world, None, WarmthPlace::Shift, 300).unwrap();
    }
    let (mut all, mut wettest) = (0, 0);
    // A pass is 8 ticks of 1/60 s at 20,000: about 44 weather minutes; 600 passes about 18
    // days. The first 300 fill the air (the warmer air holds a fifth more, so it fills later).
    for p in 0..600 {
        pass(&mut s);
        let last = rained_last(&s);
        if p >= 300 {
            all += last;
            wettest = wettest.max(last);
        }
    }
    (all, wettest)
}

fn rained_last(s: &Sim) -> u64 {
    s.world
        .get_resource::<engine_weather::WeatherGrid>()
        .and_then(|g| g.water.as_ref())
        .map_or(0, |c| c.books.last_rained)
}

#[test]
fn a_warmer_world_rains_more_and_harder() {
    for seed in [1, 2] {
        let (base, base_top) = year(seed, false);
        let (warm, warm_top) = year(seed, true);
        assert!(base > 0, "seed {seed}: it rains at all");
        assert!(warm > base, "seed {seed}: {warm} > {base}");
        assert!(warm_top > base_top, "seed {seed}: {warm_top} > {base_top}");
    }
}

#[test]
fn threads_and_a_load_mid_pass_change_nothing() {
    let text = world("wet.weather.json", 5, "");
    let run = |threads: usize| {
        let mut s = load(&text, threads);
        for _ in 0..30 {
            pass(&mut s);
        }
        s.state_hash()
    };
    let (h1, h4) = (run(1), run(4));
    assert_eq!(h1, h4, "1 and 4 threads");
    // Stop halfway through pass 21, save, load, finish.
    let mut s = load(&text, 1);
    for _ in 0..20 {
        pass(&mut s);
    }
    for _ in 0..PERIOD / 2 {
        s.step();
    }
    let saved = s.snapshot().to_text();
    let mut back = load(&saved, 1);
    for _ in 0..PERIOD / 2 {
        s.step();
        back.step();
    }
    for _ in 0..9 {
        pass(&mut s);
        pass(&mut back);
    }
    assert_eq!(totals(&s.world), totals(&back.world));
    // A loaded scene restarts the clock, so the scene text is what must match.
    assert_eq!(s.snapshot().to_text(), back.snapshot().to_text());
    assert_eq!(s.state_hash(), h1);
}

#[test]
fn a_broken_store_is_refused_with_its_code() {
    let bad = r#","WeatherWaterState":{"vapour":["0:AAAA"],"cloud":[],"started_cm3":0,
        "evaporated_cm3":0,"rained_cm3":0,"last_evaporated_cm3":0,"last_rained_cm3":0,
        "sub_steps":0}"#;
    let err = Sim::with_modules(
        &world("wet.weather.json", 1, bad),
        Some("test.scene.json"),
        1,
        modules(),
        dir(),
    )
    .err()
    .unwrap();
    assert!(format!("{err:?}").contains("weather.water"), "{err:?}");
}
