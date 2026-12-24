//! Warmth a game holds (package WLD-22, decision 0801): a shift moves the mean warmth by its
//! amount in a stated number of passes, the same on 1 and 4 threads; a change made in the
//! middle of a pass waits for its end and is saved while it waits; a field warms only its
//! cells, on flat weather and on one face of a round world; a broken saved field is refused.

use engine_core::Sim;
use engine_core::round::FACES;
use engine_core::weather::{WarmthPlace, WeatherArea};
use engine_jobs::Jobs;
use engine_weather::globe::sample_face;
use engine_weather::warmth::{self, WeatherWarmth};
use engine_weather::{WeatherState, totals};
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

fn load(text: &str, threads: usize) -> Sim {
    let mut s = Sim::with_modules(text, Some("test.scene.json"), 1, modules(), dir()).unwrap();
    s.world.insert_resource(Jobs::with_threads(threads));
    s
}

/// A 32 km square map of 1 km cells, a pass every 16 ticks: 160 weather seconds, so the
/// recipe's warm rate of 1/400 a second moves warmth 0.4 of the way each pass.
fn map(extra: &str) -> String {
    format!(
        r#"{{"format":"marionette.scene","version":1,"entities":[],"resources":{{
        "FixedStep":{{"dt":0.016666668}},
        "Weather":{{"cell_m":1000,"size":{{"x":32,"z":32}},"origin":{{"x":0,"z":0}},
          "recipe":"warmth.weather.json","seed":7,"period":16}}{extra}}}}}"#
    )
}

const PERIOD: u64 = 16;
/// Passes to come within 0.05 C of a 3 C step. `ln(60) / -ln(1 - 0.4)` gives at most 9; the
/// blend of carried air makes each pass move a little more than 0.4, so it takes 8.
const PASSES: u64 = 8;

fn mean(s: &Sim) -> i64 {
    totals(&s.world).unwrap()[4]
}

#[test]
fn a_shift_moves_the_mean_warmth_by_its_amount_in_the_stated_passes() {
    let run = |shift: Option<i32>, threads: usize| {
        let mut s = load(&map(""), threads);
        if let Some(v) = shift {
            let cells = warmth::set(&mut s.world, None, WarmthPlace::Shift, v).unwrap();
            assert_eq!(cells, 32 * 32);
        }
        let mut means = Vec::new();
        for _ in 0..PASSES {
            for _ in 0..PERIOD {
                s.step();
            }
            means.push(mean(&s));
        }
        (means, s.state_hash())
    };
    let (base, _) = run(None, 1);
    let (warm, h1) = run(Some(300), 1);
    let (_, h4) = run(Some(300), 4);
    assert_eq!(h1, h4, "1 and 4 threads give the same weather");
    let gap: Vec<i64> = warm.iter().zip(&base).map(|(w, b)| w - b).collect();
    // Hundredths of a degree after each pass: 0.4 of the way, then 0.4 of what is left.
    assert!(gap[0] >= 110 && gap[0] <= 130, "{gap:?}");
    assert!(gap[PASSES as usize - 2] < 295, "not there a pass early: {gap:?}");
    assert!((295..=305).contains(&gap[PASSES as usize - 1]), "{gap:?}");
}

#[test]
fn a_change_in_the_middle_of_a_pass_waits_and_is_saved_while_it_waits() {
    let straight = {
        let mut s = load(&map(""), 1);
        for t in 0..200u64 {
            if t == 40 {
                warmth::set(&mut s.world, None, WarmthPlace::Shift, -250).unwrap();
            }
            s.step();
        }
        s.snapshot().to_text()
    };
    let mut s = load(&map(""), 1);
    for _ in 0..40 {
        s.step();
    }
    assert!(s.world.resource::<WeatherState>().row > 0);
    warmth::set(&mut s.world, None, WarmthPlace::Shift, -250).unwrap();
    let held = s.world.resource::<WeatherWarmth>();
    assert_eq!(
        (held.shift_c, held.pending.len()),
        (0, 1),
        "waits for the pass's end"
    );
    let mut back = load(&s.snapshot().to_text(), 4);
    for _ in 40..200 {
        back.step();
    }
    assert!(
        back.snapshot().to_text() == straight,
        "a save mid-pass changed the weather"
    );
    assert_eq!(back.world.resource::<WeatherWarmth>().shift_c, -250);
}

#[test]
fn a_field_warms_only_its_cells() {
    let mut s = load(&map(""), 1);
    let east = WeatherArea::Rect {
        x0: 16_000.0,
        z0: 0.0,
        x1: 32_000.0,
        z1: 32_000.0,
    };
    let field = WarmthPlace::Field { area: east, face: 0 };
    assert_eq!(warmth::set(&mut s.world, None, field, 400).unwrap(), 16 * 32);
    assert_eq!(warmth::get(&s.world, None, 0, 20_500.0, 500.0), Some([0, 400]));
    assert_eq!(warmth::get(&s.world, None, 0, 500.0, 500.0), Some([0, 0]));
    // A pass more than the shift took: air at the field's middle came from its west part.
    for _ in 0..(PASSES + 1) * PERIOD {
        s.step();
    }
    let at = |x: f64| engine_weather::sample(&s.world, x, 16_500.0).unwrap().temperature;
    // West of the field the air is the recipe's 12 C; well inside it, 4 C warmer. The wind
    // blows east, so the field's west edge is still warming air that came from outside.
    assert_eq!(at(4_500.0), 1200);
    assert!((1595..=1605).contains(&at(28_500.0)), "{}", at(28_500.0));
    // The field is saved: a load gives the same values.
    let back = load(&s.snapshot().to_text(), 1);
    assert_eq!(warmth::get(&back.world, None, 0, 20_500.0, 500.0), Some([0, 400]));
}

#[test]
fn a_broken_saved_field_is_refused_with_its_code() {
    let bad = map(r#","WeatherWarmth":{"shift_c":9000,"rows":[],"pending":[]}"#);
    let err = Sim::with_modules(&bad, Some("t.scene.json"), 1, modules(), dir())
        .err()
        .unwrap();
    assert!(format!("{err:?}").contains("weather.warmth"));
    let bad = map(r#","WeatherWarmth":{"shift_c":0,"rows":["0:AA"],"pending":[]}"#);
    assert!(Sim::with_modules(&bad, Some("t.scene.json"), 1, modules(), dir()).is_err());
    assert!(warmth::set(&mut load(&map(""), 1).world, None, WarmthPlace::Shift, 5001).is_err());
}

const RADIUS: f64 = 1000.0;
const CELLS: usize = 8;

fn round_scene() -> String {
    format!(
        r#"{{"format":"marionette.scene","version":1,"entities":[{{"id":1,"components":{{
        "RoundWorld":{{"radius_m":{RADIUS},"face_cells":16}},
        "WorldWeather":{{"cells":{CELLS},"recipe":"still.weather.json","seed":3,"period":4}},
        "Transform":{{"translation":{{"x":0.0,"y":0.0,"z":0.0}},"rotation":{{"x":0.0,"y":0.0,"z":0.0,"w":1.0}},"scale":{{"x":1.0,"y":1.0,"z":1.0}}}}}}}}],
        "resources":{{"FixedStep":{{"dt":0.016666668}}}}}}"#
    )
}

/// Mean warmth of each face, hundredths of a degree.
fn faces(s: &Sim) -> Vec<i64> {
    let c = RADIUS * std::f64::consts::FRAC_PI_2 / CELLS as f64;
    (0..FACES)
        .map(|f| {
            let mut sum = 0i64;
            for j in 0..CELLS {
                for i in 0..CELLS {
                    let p = sample_face(&s.world, Some(1), f, (i as f64 + 0.5) * c, (j as f64 + 0.5) * c);
                    sum += i64::from(p.unwrap().temperature);
                }
            }
            sum / (CELLS * CELLS) as i64
        })
        .collect()
}

#[test]
fn a_field_on_one_face_of_a_round_world_warms_only_that_face() {
    let run = |warm: bool, threads: usize| {
        let mut s = load(&round_scene(), threads);
        if warm {
            let side = RADIUS * std::f64::consts::FRAC_PI_2;
            let place = WarmthPlace::Field {
                area: WeatherArea::Circle {
                    x: side / 2.0,
                    z: side / 2.0,
                    radius: side,
                },
                face: 2,
            };
            assert_eq!(warmth::set(&mut s.world, Some(1), place, 300).unwrap(), 64);
        }
        // No wind: the warmth stays on the face that holds it.
        for _ in 0..12 * 4 {
            s.step();
        }
        (faces(&s), s.state_hash(), s.snapshot().to_text())
    };
    let (base, _, _) = run(false, 1);
    let (warm, h1, text) = run(true, 1);
    let (_, h4, _) = run(true, 4);
    assert_eq!(h1, h4);
    for f in 0..FACES {
        let gap = warm[f] - base[f];
        if f == 2 {
            assert!(gap > 150, "face 2 warmed by {gap}");
        } else {
            assert_eq!(gap, 0, "face {f} warmed");
        }
    }
    // Saved with the world and read back the same.
    let back = load(&text, 1);
    assert_eq!(warmth::get(&back.world, Some(1), 2, 10.0, 10.0), Some([0, 300]));
}
