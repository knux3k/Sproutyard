//! Weather on round worlds (package PHY-15, decision 0608): a warm front goes round a world
//! over four faces in a pinned number of ticks with the same hash on 1 and 4 threads; two
//! worlds in one scene keep their own weather through a save.

use engine_core::Sim;
use engine_core::round::FACES;
use engine_jobs::Jobs;
use engine_weather::TEMP;
use engine_weather::globe::{Globes, WorldWeatherState, paint_face, sample_face};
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

const RADIUS: f64 = 1000.0;
const CELLS: usize = 8;

/// A world entity: `RoundWorld` and `WorldWeather`, at `x` metres along X.
fn globe(id: u64, x: f32, radius: f64, recipe: &str, seed: u64) -> String {
    format!(
        r#"{{"id":{id},"components":{{"RoundWorld":{{"radius_m":{radius},"face_cells":16}},
        "WorldWeather":{{"cells":{CELLS},"recipe":"{recipe}","seed":{seed},"period":4}},
        "Transform":{{"translation":{{"x":{x},"y":0.0,"z":0.0}},"rotation":{{"x":0.0,"y":0.0,"z":0.0,"w":1.0}},"scale":{{"x":1.0,"y":1.0,"z":1.0}}}}}}}}"#
    )
}

fn scene(entities: &[String]) -> String {
    format!(
        r#"{{"format":"marionette.scene","version":1,"entities":[{}],"resources":{{"FixedStep":{{"dt":0.016666668}}}}}}"#,
        entities.join(",")
    )
}

/// The warmest cell of world `w`: (face, i, j, warmth).
fn warmest(s: &Sim, w: u64) -> (usize, usize, usize, i32) {
    let side = RADIUS * std::f64::consts::FRAC_PI_2;
    let c = side / CELLS as f64;
    let mut best = (0, 0, 0, i32::MIN);
    for f in 0..FACES {
        for j in 0..CELLS {
            for i in 0..CELLS {
                let t = sample_face(&s.world, Some(w), f, (i as f64 + 0.5) * c, (j as f64 + 0.5) * c)
                    .unwrap()
                    .temperature;
                if t > best.3 {
                    best = (f, i, j, t);
                }
            }
        }
    }
    best
}

fn pass(s: &Sim, w: u64) -> u64 {
    let g = s.world.get_resource::<Globes>().unwrap();
    s.world.get::<WorldWeatherState>(g.list[&w].entity).unwrap().pass
}

/// A warm patch over the middle of the +Y face (face 2) of world `w`.
fn warm_patch(s: &mut Sim, w: u64) {
    let side = RADIUS * std::f64::consts::FRAC_PI_2;
    let mut v = [None; 6];
    v[TEMP] = Some(3000);
    paint_face(&mut s.world, Some(w), 2, [side * 0.5, side * 0.5], side / 8.0, v).unwrap();
}

/// Ticks a front takes round the world: a pass is 4 ticks and 20 s of weather (time scale
/// 300); the wind is 10 m/s, so round 2 pi 1000 m is 31.4 passes, and 31 passes bring the
/// warmest cell back to the cell it began in (cells are 196 m).
const ROUND_TICKS: u64 = 31 * 4;

#[test]
fn a_front_goes_round_the_world_over_four_faces() {
    let text = scene(&[globe(1, 0.0, RADIUS, "tracer.weather.json", 3)]);
    let mut s = load(&text, 4);
    warm_patch(&mut s, 1);
    let start = warmest(&s, 1);
    assert_eq!(start.0, 2);
    let mut faces = vec![start.0];
    let mut last = pass(&s, 1);
    for _ in 0..ROUND_TICKS {
        s.step();
        if pass(&s, 1) != last {
            last = pass(&s, 1);
            let w = warmest(&s, 1);
            if faces.last() != Some(&w.0) {
                faces.push(w.0);
            }
        }
    }
    // Over the +X face, under the world and over the -X face, back to the top.
    assert_eq!(faces, vec![2, 0, 3, 1, 2], "faces crossed");
    let end = warmest(&s, 1);
    assert_eq!(
        (end.0, end.1, end.2),
        (start.0, start.1, start.2),
        "back where it began"
    );
    // No seam ate it: the patch is still well above the 12 C around it.
    assert!(end.3 > 1500, "{end:?}");
}

#[test]
fn world_weather_hashes_alike_on_any_thread_count_and_after_a_save() {
    let text = scene(&[globe(1, 0.0, RADIUS, "", 3)]);
    let (mut a, mut b) = (load(&text, 1), load(&text, 4));
    for s in [&mut a, &mut b] {
        warm_patch(s, 1);
    }
    for _ in 0..42 {
        a.step();
        b.step();
    }
    assert_eq!(a.state_hash(), b.state_hash());
    // Saved in the middle of a pass, loaded, run on: the same as running straight on.
    let saved = a.snapshot().to_text();
    let mut c = load(&saved, 2);
    for _ in 0..50 {
        a.step();
        c.step();
    }
    assert_eq!(a.snapshot().to_text(), c.snapshot().to_text());
}

#[test]
fn two_worlds_keep_their_own_weather_through_a_save() {
    let text = scene(&[
        globe(1, 0.0, RADIUS, "tracer.weather.json", 3),
        globe(2, 5000.0, 300.0, "", 9),
    ]);
    let mut s = load(&text, 2);
    warm_patch(&mut s, 1);
    for _ in 0..40 {
        s.step();
    }
    let a = warmest(&s, 1);
    assert!(a.3 > 2000, "the warm patch is on world 1: {a:?}");
    // World 2 has no patch: nothing near 30 C there.
    let side2 = 300.0 * std::f64::consts::FRAC_PI_2;
    let c2 = side2 / CELLS as f64;
    let hottest2 = (0..FACES)
        .flat_map(|f| (0..CELLS * CELLS).map(move |k| (f, k % CELLS, k / CELLS)))
        .map(|(f, i, j)| {
            sample_face(&s.world, Some(2), f, (i as f64 + 0.5) * c2, (j as f64 + 0.5) * c2)
                .unwrap()
                .temperature
        })
        .max()
        .unwrap();
    assert!(hottest2 < 2000, "{hottest2}");
    let saved = s.snapshot().to_text();
    let mut t = load(&saved, 2);
    for _ in 0..60 {
        s.step();
        t.step();
    }
    assert_eq!(s.snapshot().to_text(), t.snapshot().to_text());
    assert_eq!(warmest(&s, 1), warmest(&t, 1));
    assert_eq!(engine_weather::globe::worlds(&t.world).len(), 2);
}

#[test]
fn world_weather_needs_a_round_world() {
    let text = scene(&[
        r#"{"id":1,"components":{"WorldWeather":{"cells":8,"recipe":"","seed":1,"period":4}}}"#.to_string(),
    ]);
    let e = Sim::with_modules(&text, Some("test.scene.json"), 1, modules(), dir())
        .err()
        .map(|e| e.to_string())
        .unwrap_or_default();
    assert!(e.contains("RoundWorld"), "{e}");
}
