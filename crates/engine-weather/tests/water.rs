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
        "WeatherWater":{{"field":0,"kind":"","hold_um":0,"calm":false}}{extra}}}}}"#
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
    t[0] + t[1] + t[5] + lake(s)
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
    let bad = r#","WeatherWaterState":{"vapour":["0:AAAA"],"cloud":[],"held_rain":[],"owed_vapour":[],"started_cm3":0,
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

// ---- Round worlds ------------------------------------------------------------------------

const RPERIOD: u64 = 8;

/// A round world of radius 1,000 m: weather of 8 cells a face (196 m cells), and a fluid
/// field over the same faces of 49 cells of 32 m a face (1,568 m, within 2 % of the face's
/// 1,571 m), stepped every 2 ticks, counted.
fn round_world(recipe: &str, seed: u64, extra: &str) -> String {
    round_world_of(recipe, seed, extra, (49, 32_000, 2), (0, false))
}

/// [`round_world`] with a fluid field of `cells` cells of `cell_mm` a face, every `every`,
/// and cells holding back `hold` micrometres.
fn round_world_of(
    recipe: &str,
    seed: u64,
    extra: &str,
    (cells, cell_mm, every): (u32, u32, u32),
    (hold, calm): (u32, bool),
) -> String {
    let strip = 6 * cells;
    format!(
        r#"{{"format":"marionette.scene","version":1,
        "entities":[{{"id":1,"components":{{"RoundWorld":{{"radius_m":1000.0,"face_cells":16}},
          "WorldWeather":{{"cells":8,"recipe":"{recipe}","seed":{seed},"period":{RPERIOD}}},
          "WorldWeatherWater":{{"field":0,"kind":"","hold_um":{hold},"calm":{calm}}}{extra},
          "FluidField":{{"types":"","cells":{{"x":{strip},"z":{cells}}},
          "cell_mm":{cell_mm},"layers":1,"ground":{{"Flat":{{"height":0.0}}}},"edges":"Closed",
          "every":{every},"chunks":[]}}}}}}],
        "resources":{{"FixedStep":{{"dt":0.016666668}}}}}}"#
    )
}

fn round_totals(s: &Sim) -> ([u64; 6], u64) {
    let g = s.world.get_resource::<engine_weather::globe::Globes>().unwrap();
    engine_weather::water::totals_round(g.list.values().next().unwrap()).unwrap()
}

fn round_joint(s: &Sim) -> u64 {
    let (t, _) = round_totals(s);
    t[0] + t[1] + t[5] + lake(s)
}

fn round_pass(s: &mut Sim) {
    for _ in 0..RPERIOD {
        s.step();
    }
}

#[test]
fn on_a_round_world_rain_fills_the_faces_and_the_joint_total_never_moves() {
    let mut s = load(&round_world("wet.weather.json", 3, ""), 1);
    assert_eq!(lake(&s), 0, "the world starts dry");
    let start = round_joint(&s);
    let mut faces_wet = [false; 6];
    for _ in 0..80 {
        round_pass(&mut s);
        assert_eq!(round_joint(&s), start, "equal, not close");
    }
    let (t, _) = round_totals(&s);
    assert!(t[4] > 0 && lake(&s) > 0, "it rained: {t:?}");
    assert_eq!(lake(&s), t[4] - t[3], "the water is rain less evaporation");
    // Rain reached every face, through the trade by share of a face.
    let side = 49.0 * 32.0;
    for (f, wet) in faces_wet.iter_mut().enumerate() {
        let r = engine_fluid::Region::Rect {
            x0: f as f32 * side,
            z0: 0.0,
            x1: (f + 1) as f32 * side,
            z1: side,
        };
        let v: u64 = engine_fluid::volume(&s.world, None, r, Some("water"))
            .unwrap()
            .iter()
            .map(|t| t.1)
            .sum();
        *wet = v > 0;
    }
    assert!(faces_wet.iter().all(|&w| w), "{faces_wet:?}");
}

#[test]
fn on_a_round_world_threads_and_a_load_mid_pass_change_nothing() {
    let text = round_world("wet.weather.json", 5, "");
    let run = |threads: usize| {
        let mut s = load(&text, threads);
        for _ in 0..20 {
            round_pass(&mut s);
        }
        s.state_hash()
    };
    let (h1, h4) = (run(1), run(4));
    assert_eq!(h1, h4, "1 and 4 threads");
    let mut s = load(&text, 1);
    for _ in 0..12 {
        round_pass(&mut s);
    }
    for _ in 0..RPERIOD / 2 {
        s.step();
    }
    let saved = s.snapshot().to_text();
    assert!(saved.contains("WorldWeatherWaterState"), "the stores are saved");
    let mut back = load(&saved, 1);
    for _ in 0..RPERIOD / 2 {
        s.step();
        back.step();
    }
    for _ in 0..7 {
        round_pass(&mut s);
        round_pass(&mut back);
    }
    assert_eq!(round_totals(&s), round_totals(&back));
    assert_eq!(s.snapshot().to_text(), back.snapshot().to_text());
    assert_eq!(s.state_hash(), h1);
}

#[test]
fn on_a_round_world_a_broken_store_is_refused_with_its_code() {
    let bad = r#","WorldWeatherWaterState":{"vapour":["0:AAAA"],"cloud":[],"held_rain":[],"owed_vapour":[],"started_cm3":0,
        "evaporated_cm3":0,"rained_cm3":0,"last_evaporated_cm3":0,"last_rained_cm3":0,
        "sub_steps":0}"#;
    let err = Sim::with_modules(
        &round_world("wet.weather.json", 1, bad),
        Some("test.scene.json"),
        1,
        modules(),
        dir(),
    )
    .err()
    .unwrap();
    assert!(format!("{err:?}").contains("weather.water"), "{err:?}");
}

/// Rain of passes 300 to 600 on a round world with 200 mm of water everywhere, and the
/// wettest of those passes. The fluid is 16 cells of 98 m a face, stepped once a pass: the
/// air's water is what is measured, and a finer sea made this test take minutes.
fn round_year(seed: u64, warmer: bool) -> (u64, u64) {
    let mut s = load(
        &round_world_of("cycle.weather.json", seed, "", (16, 98_000, 8), (0, false)),
        1,
    );
    let side = 16 * 98;
    engine_fluid::add(
        &mut s.world,
        None,
        "water",
        Region::All,
        6 * side * side * 200_000,
    )
    .unwrap();
    if warmer {
        engine_weather::warmth::set(&mut s.world, Some(1), WarmthPlace::Shift, 300).unwrap();
    }
    let (mut all, mut wettest) = (0, 0);
    for p in 0..600 {
        round_pass(&mut s);
        let (_, last) = round_totals(&s);
        if p >= 300 {
            all += last;
            wettest = wettest.max(last);
        }
    }
    (all, wettest)
}

#[test]
fn a_warmer_round_world_rains_more_and_harder() {
    for seed in [1, 2] {
        let (base, base_top) = round_year(seed, false);
        let (warm, warm_top) = round_year(seed, true);
        eprintln!("seed {seed}: rain {base} -> {warm} cm3, wettest pass {base_top} -> {warm_top}");
        assert!(base > 0, "seed {seed}: it rains at all");
        assert!(warm > base, "seed {seed}: {warm} > {base}");
        assert!(warm_top > base_top, "seed {seed}: {warm_top} > {base_top}");
    }
}

#[test]
fn held_back_water_stays_counted_through_a_load_and_trades_in_lumps() {
    // 2 mm held back: a cell trades only once its rain or owed evaporation reaches it.
    let text = round_world_of("cycle.weather.json", 4, "", (49, 32_000, 2), (2_000, false));
    let mut s = load(&text, 1);
    let side = 49 * 32;
    engine_fluid::add(
        &mut s.world,
        None,
        "water",
        Region::All,
        6 * side * side * 500_000,
    )
    .unwrap();
    let start = round_joint(&s);
    let mut lumps = 0;
    for _ in 0..30 {
        round_pass(&mut s);
        assert_eq!(round_joint(&s), start, "equal, not close");
        let (t, last) = round_totals(&s);
        lumps += u64::from(last > 0 && t[5] > 0);
    }
    assert!(lumps > 0, "some rain was held while some was given");
    for _ in 0..RPERIOD / 2 {
        s.step();
    }
    let saved = s.snapshot().to_text();
    let state = &s
        .world
        .query::<&engine_weather::water::WorldWeatherWaterState>()
        .single(&s.world)
        .unwrap();
    assert!(!state.held_rain.is_empty(), "held rain is saved");
    let mut back = load(&saved, 1);
    for _ in 0..RPERIOD / 2 {
        s.step();
        back.step();
    }
    for _ in 0..6 {
        round_pass(&mut s);
        round_pass(&mut back);
    }
    assert_eq!(round_totals(&s), round_totals(&back));
    assert_eq!(s.snapshot().to_text(), back.snapshot().to_text());
}

#[test]
fn a_calm_sea_takes_rain_and_evaporation_asleep_and_a_save_while_water_is_owed_continues() {
    // A sea 0.5 m deep over all six faces, its deposits laid evenly (`calm`), with 0.5 mm
    // held back so some cells owe evaporation at any moment.
    let text = round_world_of("cycle.weather.json", 4, "", (49, 32_000, 2), (500, true));
    let mut s = load(&text, 1);
    let side = 49 * 32;
    engine_fluid::add(
        &mut s.world,
        None,
        "water",
        Region::All,
        6 * side * side * 500_000,
    )
    .unwrap();
    for _ in 0..2_000 {
        s.step();
        if engine_fluid::summary(&s.world, None).unwrap().awake == 0 {
            break;
        }
    }
    assert_eq!(
        engine_fluid::summary(&s.world, None).unwrap().awake,
        0,
        "the sea is at rest"
    );
    let start = round_joint(&s);
    let mut traded = 0;
    for _ in 0..30 {
        let before = lake(&s);
        round_pass(&mut s);
        assert_eq!(round_joint(&s), start, "equal, not close");
        assert_eq!(
            engine_fluid::summary(&s.world, None).unwrap().awake,
            0,
            "still asleep"
        );
        traded += u64::from(lake(&s) != before);
    }
    assert!(traded > 0, "the sea gained or lost water");
    for _ in 0..RPERIOD / 2 {
        s.step();
    }
    let saved = s.snapshot().to_text();
    let state = &s
        .world
        .query::<&engine_weather::water::WorldWeatherWaterState>()
        .single(&s.world)
        .unwrap();
    assert!(!state.owed_vapour.is_empty(), "owed evaporation is saved");
    let mut back = load(&saved, 1);
    assert_eq!(round_joint(&back), start, "the load keeps what is owed");
    for _ in 0..RPERIOD / 2 {
        s.step();
        back.step();
    }
    for _ in 0..6 {
        round_pass(&mut s);
        round_pass(&mut back);
    }
    assert_eq!(round_totals(&s), round_totals(&back));
    assert_eq!(s.snapshot().to_text(), back.snapshot().to_text());
    assert_eq!(engine_fluid::summary(&back.world, None).unwrap().awake, 0);
    // Saved one tick before a pass ends: the load wakes every wet chunk, and the trade that
    // follows still finds the same bodies (they are read from the state, not the flags).
    for _ in 0..RPERIOD - 1 {
        s.step();
    }
    let mut back = load(&s.snapshot().to_text(), 1);
    for _ in 0..3 {
        round_pass(&mut s);
        round_pass(&mut back);
    }
    assert_eq!(round_totals(&s), round_totals(&back));
    assert_eq!(s.snapshot().to_text(), back.snapshot().to_text());
}
