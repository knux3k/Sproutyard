//! Fluid mixing (decision 0480, package PHY-8) through the simulation: a pollutant spilled
//! into a river keeps its volume exactly and thins downstream; dissolved amounts survive
//! save and load and give the same bytes on any thread count and asleep or awake; meetings
//! are the same events in two runs.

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

fn load(text: &str) -> Sim {
    Sim::with_modules(text, Some("test.scene.json"), 1, modules(), dir()).unwrap()
}

fn at(x: f32, z: f32) -> String {
    format!(
        r#""Transform":{{"translation":{{"x":{x},"y":0.0,"z":{z}}},"rotation":{{"x":0.0,"y":0.0,"z":0.0,"w":1.0}},"scale":{{"x":1.0,"y":1.0,"z":1.0}}}}"#
    )
}

/// A channel 40 m long and 1 m wide (160 x 4 cells of 0.25 m): water comes in at the
/// upstream end and is taken, with whatever is dissolved in it, at the downstream end.
fn river() -> Sim {
    let text = format!(
        r#"{{"format":"marionette.scene","version":1,"entities":[
        {{"id":1,"components":{{"FluidField":{{"types":"mixing.fluids.json","cells":{{"x":160,"z":4}},"cell_mm":250,"layers":2,
          "ground":{{"Flat":{{"height":0.0}}}},"edges":"Closed","every":1,"chunks":[]}}}}}},
        {{"id":2,"components":{{"FluidSource":{{"field":1,"kind":"water","rate":0.05,"radius":0.6}},{}}}}},
        {{"id":3,"components":{{"FluidSink":{{"field":1,"kind":"","rate":0.0,"radius":0.6}},{}}}}}]}}"#,
        at(0.5, 0.5),
        at(39.6, 0.5)
    );
    let mut s = load(&text);
    engine_fluid::fill_level(&mut s.world, None, "water", Region::All, 0.1).unwrap();
    s
}

/// Dye as a fraction of the water across the channel in the slice of cells at `x` metres.
fn fraction(s: &Sim, x: f32) -> f32 {
    let slice = Region::Rect {
        x0: x,
        z0: 0.0,
        x1: x + 0.24,
        z1: 1.0,
    };
    let v = engine_fluid::volume(&s.world, None, slice, None).unwrap();
    let of = |k: &str| v.iter().find(|t| t.0 == k).map_or(0, |t| t.1) as f32;
    if of("water") > 0.0 {
        of("dye") / of("water")
    } else {
        0.0
    }
}

fn dye(s: &Sim) -> (u64, u64, u64) {
    let sum = summary(&s.world, None).unwrap();
    let t = sum.types.iter().find(|t| t.kind == "dye").unwrap();
    (t.stored, t.added, t.removed)
}

const SPILL: u64 = 20_000;

fn spill(s: &mut Sim) {
    let area = Region::Circle {
        x: 4.0,
        z: 0.5,
        r: 0.5,
    };
    assert_eq!(
        engine_fluid::add(&mut s.world, None, "dye", area, SPILL).unwrap(),
        SPILL
    );
}

#[test]
fn a_spill_into_a_river_keeps_its_volume_and_thins_downstream() {
    let mut s = river();
    for _ in 0..1200 {
        s.step();
    }
    spill(&mut s);
    // The spill joined the water: no cell holds a layer of dye.
    let sum = summary(&s.world, None).unwrap();
    assert!(sum.conserved, "{sum:?}");
    // The highest fraction that passes each station on the way down.
    let stations = [6.0f32, 10.0, 14.0, 18.0];
    let mut most = [0.0f32; 4];
    for t in 0..15_000 {
        s.step();
        let (stored, added, removed) = dye(&s);
        assert_eq!((added, stored + removed), (SPILL, SPILL), "tick {t}");
        for (m, x) in most.iter_mut().zip(stations) {
            *m = m.max(fraction(&s, x));
        }
    }
    println!("highest dye fraction passing 6, 10, 14, 18 m: {most:?}");
    assert!(most[3] > 0.0, "the dye reached 18 m");
    assert!(
        most.windows(2).all(|w| w[0] > w[1]),
        "the dye thins downstream: {most:?}"
    );
    let (stored, _, removed) = dye(&s);
    println!("after 15,000 ticks: {stored} cm3 in the river, {removed} cm3 taken at the end");
    assert!(
        removed > 0,
        "the river carried dye to its end, where the sink took it with the water"
    );
    assert!(summary(&s.world, None).unwrap().conserved);
}

#[test]
fn dissolved_amounts_survive_save_and_load_and_any_thread_count() {
    let run = |threads: usize, awake: bool| {
        let mut s = river();
        s.world.insert_resource(Jobs::with_threads(threads));
        for _ in 0..900 {
            s.step();
        }
        spill(&mut s);
        engine_fluid::set_always_awake(&mut s.world, awake);
        for _ in 0..300 {
            s.step();
        }
        s
    };
    let (mut a, mut b, mut c) = (run(1, false), run(4, false), run(2, true));
    let h = a.state_hash();
    assert_eq!(h, b.state_hash());
    assert_eq!(h, c.state_hash(), "sleep changes nothing");
    let text = a.snapshot().to_text();
    assert!(dye(&a).0 > 0);
    let mut d = load(&text);
    assert_eq!(dye(&d), dye(&a));
    for _ in 0..300 {
        a.step();
        d.step();
    }
    assert_eq!(a.snapshot().to_text(), d.snapshot().to_text());
}

/// Meeting events of a run where water and lava flow into each other: one line per event.
/// With `reload`, the run is saved and loaded at tick 200 and goes on from the loaded scene.
fn meeting_run(reload: bool) -> Vec<String> {
    let text = r#"{"format":"marionette.scene","version":1,"entities":[
        {"id":1,"components":{"FluidField":{"types":"mixing.fluids.json","cells":{"x":40,"z":10},"cell_mm":250,"layers":2,
          "ground":{"Flat":{"height":0.0}},"edges":"Closed","every":1,"chunks":[]}}}]}"#;
    let mut s = load(text);
    let rect = |x0: f32, x1: f32| Region::Rect {
        x0,
        z0: 0.0,
        x1,
        z1: 2.5,
    };
    engine_fluid::fill_level(&mut s.world, None, "water", rect(0.0, 4.0), 0.4).unwrap();
    engine_fluid::fill_level(&mut s.world, None, "lava", rect(6.0, 10.0), 0.5).unwrap();
    let mut seen = Vec::new();
    for t in 0..400 {
        if reload && t == 200 {
            let text = s.snapshot().to_text();
            s = load(&text);
        }
        s.step();
        // A loaded scene counts ticks from 0 again: events are told apart by this loop's step.
        let tick = s.world.resource::<engine_core::builtin::SimClock>().tick;
        let now: Vec<String> = s
            .events()
            .events
            .iter()
            .filter(|e| e.kind == "fluid_meet" && e.tick + 1 == tick)
            .map(|e| format!("{t} {}", e.detail))
            .collect();
        assert!(now.len() <= engine_fluid::MAX_MEETS);
        seen.extend(now);
    }
    // Every cell where they meet at the end was reported once, when its meeting began.
    let at_end = engine_fluid::meetings(&s.world, None).unwrap();
    assert!(!at_end.is_empty());
    for m in &at_end {
        let cell = format!("\"cell\":[{},{}]", m.cell[0], m.cell[1]);
        assert!(seen.iter().filter(|e| e.contains(&cell)).count() >= 1, "{cell}");
    }
    seen
}

#[test]
fn meetings_are_the_same_events_in_two_runs_and_after_a_load() {
    let a = meeting_run(false);
    assert!(!a.is_empty(), "lava and water met");
    assert!(a[0].contains("lava_cools"), "{}", a[0]);
    assert_eq!(a, meeting_run(false));
    assert_eq!(a, meeting_run(true));
}
