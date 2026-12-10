//! Weather through the simulation (decisions 0423 and 0424, package WLD-14): a front crosses
//! a 256 km map in a pinned number of ticks with the same state hash on 1 and 4 threads, and
//! the same state after a save in the middle of a pass; reads at different cell sizes sum to the same rain;
//! watched cells raise events; a scene without `Weather` is unchanged.

use engine_core::Sim;
use engine_core::module::EventLog;
use engine_core::weather::{WeatherArea, WeatherQuantity, WeatherRect};
use engine_jobs::Jobs;
use engine_weather::{CLOUD, HUMID, WeatherState};
use std::path::PathBuf;
use std::sync::Arc;

fn modules() -> engine_core::Modules {
    Arc::new(vec![
        Box::new(engine_weather::WeatherModule) as Box<dyn engine_core::Module>
    ])
}

fn dir() -> PathBuf {
    PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/data"))
}

fn load(text: &str) -> Sim {
    Sim::with_modules(text, Some("test.scene.json"), 1, modules(), dir()).unwrap()
}

/// A 256 km square map of 1 km cells, a pass every `period` ticks.
fn map(recipe: &str, period: u32, extra: &str) -> String {
    format!(
        r#"{{"format":"marionette.scene","version":1,"entities":[{extra}],"resources":{{
        "FixedStep":{{"dt":0.016666668}},
        "Weather":{{"cell_m":1000,"size":{{"x":256,"z":256}},"origin":{{"x":0,"z":0}},
          "recipe":"{recipe}","seed":7,"period":{period}}}}}}}"#
    )
}

/// A line of wet, cloudy air 16 km wide along the west edge.
fn front(s: &mut Sim) {
    let mut v = [None; 6];
    v[CLOUD] = Some(950);
    v[HUMID] = Some(1000);
    let area = WeatherArea::Line {
        x0: 8000.0,
        z0: 0.0,
        x1: 8000.0,
        z1: 256_000.0,
        width: 16_000.0,
    };
    assert_eq!(engine_weather::paint(&mut s.world, area, &v).unwrap(), 16 * 256);
}

fn rain_at(s: &Sim, x: f64, z: f64) -> i32 {
    engine_weather::sample(&s.world, x, z).map_or(0, |c| c.rain)
}

/// Ticks until rain reaches the cell 250 km east of the map's corner, on the middle row.
const FRONT_TICKS: u64 = 1200;

#[test]
fn a_front_crosses_the_map_in_pinned_ticks_on_any_thread_count() {
    let run = |threads: usize| {
        let mut s = load(&map("front.weather.json", 16, ""));
        s.world.insert_resource(Jobs::with_threads(threads));
        front(&mut s);
        let mut arrived = None;
        for _ in 0..1600 {
            s.step();
            if arrived.is_none() && rain_at(&s, 250_500.0, 128_500.0) > 0 {
                arrived = Some(s.world.resource::<engine_core::builtin::SimClock>().tick);
            }
        }
        (arrived, s.state_hash())
    };
    let (a1, h1) = run(1);
    let (a4, h4) = run(4);
    assert_eq!((a1, &h1), (a4, &h4), "1 and 4 threads give the same weather");
    // The rain's edge starts 16 km in: 234 km at 20 m/s is 11,700 weather seconds, 73 passes
    // of 160 s; the edge spreading ahead of the wind and the rain threshold make it 75.
    assert_eq!(a1, Some(FRONT_TICKS));
}

#[test]
fn a_save_in_the_middle_of_a_pass_changes_nothing() {
    let mut paint = [None; 6];
    paint[CLOUD] = Some(990);
    let squall = WeatherArea::Circle {
        x: 60_000.0,
        z: 60_000.0,
        radius: 9000.0,
    };
    let straight = {
        let mut s = load(&map("storm.weather.json", 16, ""));
        front(&mut s);
        for t in 0..700u64 {
            if t == 405 {
                engine_weather::paint(&mut s.world, squall, &paint).unwrap();
            }
            s.step();
        }
        s.snapshot().to_text()
    };
    let mut s = load(&map("storm.weather.json", 16, ""));
    front(&mut s);
    for _ in 0..405 {
        s.step();
    }
    // Mid-pass: the paint waits for the pass's end, and is saved while it waits.
    assert_eq!(s.world.resource::<WeatherState>().row, 5 * 16);
    engine_weather::paint(&mut s.world, squall, &paint).unwrap();
    assert_eq!(s.world.resource::<WeatherState>().pending.len(), 1);
    let text = s.snapshot().to_text();
    let mut back = load(&text);
    for _ in 405..700 {
        back.step();
    }
    // A loaded scene counts ticks from 0, so the scene text is compared, not the state hash
    // (which includes the tick counter).
    assert!(
        back.snapshot().to_text() == straight,
        "the same weather after a save mid-pass"
    );
    assert!(back.world.resource::<WeatherState>().pass >= 43);
}

#[test]
fn a_scene_saved_before_the_first_pass_ends_keeps_paints_not_the_grid() {
    let straight = {
        let mut s = load(&map("storm.weather.json", 16, ""));
        front(&mut s);
        for _ in 0..40 {
            s.step();
        }
        s.snapshot().to_text()
    };
    let mut s = load(&map("storm.weather.json", 16, ""));
    front(&mut s);
    for _ in 0..3 {
        s.step();
    }
    let text = s.snapshot().to_text();
    assert!(
        text.len() < 8000,
        "no grid text before the first pass ends: {} bytes",
        text.len()
    );
    let mut back = load(&text);
    for _ in 3..40 {
        back.step();
    }
    assert!(back.snapshot().to_text() == straight);
}

#[test]
fn whole_grid_slices_run_on_threads_with_the_same_bits() {
    let run = |threads: usize| {
        let mut s = load(&map("storm.weather.json", 1, ""));
        s.world.insert_resource(Jobs::with_threads(threads));
        front(&mut s);
        for _ in 0..40 {
            s.step();
        }
        s.state_hash()
    };
    assert_eq!(run(1), run(4));
}

#[test]
fn reads_at_two_cell_sizes_sum_to_the_same_rain() {
    let mut s = load(&map("storm.weather.json", 4, ""));
    front(&mut s);
    for _ in 0..200 {
        s.step();
    }
    let sum = |cell_m: u32, n: u32, x: i64| {
        let mut out = Vec::new();
        let rect = WeatherRect {
            x,
            z: x,
            cell_m,
            nx: n,
            nz: n,
        };
        engine_weather::read(&s.world, rect, WeatherQuantity::Rain, &mut out).unwrap();
        assert_eq!(out.len(), (n * n) as usize);
        out.iter().sum::<i64>()
    };
    let whole = engine_weather::totals(&s.world).unwrap()[2];
    assert!(whole > 0, "it rains somewhere");
    assert_eq!(sum(1000, 256, 0), whole);
    assert_eq!(sum(8000, 32, 0), whole);
    assert_eq!(sum(500, 512, 0), whole);
    // Read cells that do not line up with the grid, over a larger rectangle.
    assert_eq!(sum(700, 380, -2100), whole);
    // A mean over a coarse cell lies between the fine values it covers.
    let mut fine = Vec::new();
    let mut coarse = Vec::new();
    let r = |cell_m, n| WeatherRect {
        x: 0,
        z: 0,
        cell_m,
        nx: n,
        nz: n,
    };
    engine_weather::read(&s.world, r(1000, 2), WeatherQuantity::Temperature, &mut fine).unwrap();
    engine_weather::read(&s.world, r(2000, 1), WeatherQuantity::Temperature, &mut coarse).unwrap();
    let (lo, hi) = (fine.iter().min().unwrap(), fine.iter().max().unwrap());
    assert!(coarse[0] >= *lo && coarse[0] <= *hi);
}

#[test]
fn a_watched_cell_raises_an_event_when_the_front_arrives() {
    let watch = r#"{"id":5,"components":{"WeatherWatch":{"quantity":"rain","above":1},
        "Position":{"x":250500.0,"y":0.0,"z":128500.0}}}"#;
    let mut s = load(&map("front.weather.json", 16, watch));
    front(&mut s);
    for _ in 0..1600 {
        s.step();
    }
    let log = s.world.resource::<EventLog>();
    let above: Vec<_> = log.since(0).filter(|e| e.kind == "weather_above").collect();
    assert_eq!(above.len(), 1);
    assert_eq!(above[0].entity, Some(5));
    assert_eq!(above[0].tick + 1, FRONT_TICKS);
}

#[test]
fn a_scene_without_weather_is_unchanged() {
    let text = r#"{"format":"marionette.scene","version":1,"entities":[
        {"id":1,"components":{"Position":{"x":1.0,"y":2.0,"z":3.0}}}]}"#;
    let mut with = load(text);
    let mut without = Sim::with_modules(text, Some("t.scene.json"), 1, Arc::new(Vec::new()), dir()).unwrap();
    for _ in 0..50 {
        with.step();
        without.step();
    }
    assert_eq!(with.state_hash(), without.state_hash());
    assert!(!with.snapshot().to_text().contains("Weather"));
}

#[test]
fn bad_settings_and_recipes_are_refused_with_their_codes() {
    let bad_size = map("", 16, "").replace(r#""x":256,"z":256"#, r#""x":0,"z":256"#);
    assert!(Sim::with_modules(&bad_size, Some("t.scene.json"), 1, modules(), dir()).is_err());
    let missing = map("nope.weather.json", 16, "");
    let err = Sim::with_modules(&missing, Some("t.scene.json"), 1, modules(), dir())
        .err()
        .unwrap();
    assert!(format!("{err:?}").contains("weather.recipe"));
    let watch = r#"{"id":5,"components":{"WeatherWatch":{"quantity":"fog","above":1}}}"#;
    let err = Sim::with_modules(&map("", 16, watch), Some("t.scene.json"), 1, modules(), dir())
        .err()
        .unwrap();
    assert!(format!("{err:?}").contains("weather.watch"));
}

/// A camera entity at (`x`, `z`), the anchor of the global wind.
fn camera(x: f32, z: f32) -> String {
    format!(
        r#"{{"id":2,"name":"cam","components":{{"Camera":{{"clear_color":{{"r":0,"g":0,"b":0,"a":1}},
        "projection":{{"Perspective":{{"fov_y_degrees":60,"near":0.1,"far":100}}}}}},
        "Transform":{{"translation":{{"x":{x},"y":5,"z":{z}}},"rotation":{{"x":0,"y":0,"z":0,"w":1}},
        "scale":{{"x":1,"y":1,"z":1}}}}}}}}"#
    )
}

fn gale(s: &mut Sim) {
    let mut v = [None; 6];
    v[engine_weather::WX] = Some(6000);
    v[engine_weather::WZ] = Some(8000);
    let area = WeatherArea::Line {
        x0: 0.0,
        z0: 0.0,
        x1: 0.0,
        z1: 256_000.0,
        width: 600_000.0,
    };
    engine_weather::paint(&mut s.world, area, &v).unwrap();
}

#[test]
fn the_weather_writes_the_global_wind_at_the_camera_and_keeps_its_gustiness() {
    use engine_core::wind::Wind;
    let text = map("front.weather.json", 8, &camera(40_000.0, 90_000.0)).replace(
        r#""resources":{"#,
        r#""resources":{"Wind":{"direction":{"x":1,"y":0,"z":0},"strength":0,"gustiness":0.3},"#,
    );
    let mut s = load(&text);
    gale(&mut s);
    s.run(40);
    let w = *s.world.resource::<Wind>();
    // The wind of the cell under the camera as the last pass left it, in m/s.
    let c = engine_weather::sample(&s.world, 40_000.0, 90_000.0).unwrap();
    let (cx, cz) = (c.wind[0] as f32 / 1000.0, c.wind[1] as f32 / 1000.0);
    let speed = (cx * cx + cz * cz).sqrt();
    assert!(speed > 1.0, "the painted gale is gone: {c:?}");
    assert!(
        (w.strength - speed).abs() < 1e-3,
        "speed {} against the cell's {speed}",
        w.strength
    );
    assert!(
        (w.direction.x - cx / speed).abs() < 1e-4 && (w.direction.z - cz / speed).abs() < 1e-4,
        "{w:?}"
    );
    assert_eq!(w.direction.y, 0.0);
    assert_eq!(w.gustiness, 0.3);
    // The same on a second run.
    let mut again = load(&text);
    gale(&mut again);
    again.run(40);
    assert_eq!(s.state_hash(), again.state_hash());
}

#[test]
fn a_scene_without_wind_gets_none_and_a_camera_off_the_map_leaves_it_alone() {
    use engine_core::wind::Wind;
    let mut s = load(&map("front.weather.json", 8, &camera(40_000.0, 90_000.0)));
    gale(&mut s);
    s.run(40);
    assert!(
        !s.world.contains_resource::<Wind>(),
        "weather must not add a Wind by itself"
    );
    let text = map("front.weather.json", 8, &camera(-9_000_000.0, 0.0)).replace(
        r#""resources":{"#,
        r#""resources":{"Wind":{"direction":{"x":0,"y":0,"z":1},"strength":3,"gustiness":0},"#,
    );
    let mut off = load(&text);
    gale(&mut off);
    off.run(40);
    let w = *off.world.resource::<Wind>();
    assert_eq!((w.strength, w.direction.z), (3.0, 1.0));
}
