//! Bodies in fluid (package PHY-11, decision 0483): a crate floats at the depth its density
//! predicts in a field and in a still `FluidVolume`; a float drifts with a river; a dropped
//! crate raises the level by what it displaces; the same bytes in two runs and after save,
//! load and continue.

use engine_core::Sim;
use engine_fluid::Region;
use std::path::PathBuf;
use std::sync::Arc;

fn modules() -> engine_core::Modules {
    Arc::new(vec![
        Box::new(engine_input::InputModule) as Box<dyn engine_core::Module>,
        Box::new(engine_fluid::FluidModule),
        Box::new(engine_physics::PhysicsModule),
    ])
}

fn dir() -> PathBuf {
    PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/data"))
}

fn load(text: &str) -> Sim {
    Sim::with_modules(text, Some("test.scene.json"), 1, modules(), dir()).unwrap()
}

fn at(x: f32, y: f32, z: f32) -> String {
    format!(
        r#""Transform":{{"translation":{{"x":{x},"y":{y},"z":{z}}},"rotation":{{"x":0.0,"y":0.0,"z":0.0,"w":1.0}},"scale":{{"x":1.0,"y":1.0,"z":1.0}}}}"#
    )
}

/// A dynamic box of half side `h` and `density` kg/m3 at (`x`, `y`, `z`).
fn crate_at(id: u64, x: f32, y: f32, z: f32, h: f32, density: f32, extra: &str) -> String {
    format!(
        r#"{{"id":{id},"components":{{{},"RigidBody":{{"kind":"Dynamic","linear_damping":0.0,"angular_damping":0.0,"gravity_scale":1.0,"lock_rotations":false}},
        "Collider":{{"shape":{{"Cuboid":{{"half_extents":{{"x":{h},"y":{h},"z":{h}}}}}}},"friction":0.5,"restitution":0.0,"density":{density},"sensor":false}}{extra}}}}}"#,
        at(x, y, z)
    )
}

fn scene(entities: &[String]) -> String {
    format!(
        r#"{{"format":"marionette.scene","version":1,"resources":{{"PhysicsSettings":{{"gravity":{{"x":0.0,"y":-9.81,"z":0.0}},"mode":"Dim3"}}}},"entities":[{}]}}"#,
        entities.join(",")
    )
}

fn field(id: u64, nx: u32, nz: u32, cell_mm: u32, extra: &str) -> String {
    format!(
        r#"{{"id":{id},"components":{{"FluidField":{{"types":"water.fluids.json","cells":{{"x":{nx},"z":{nz}}},"cell_mm":{cell_mm},"layers":1,
          "ground":{{"Flat":{{"height":0.0}}}},"edges":"Closed","every":1,"chunks":[]}}{extra}}}}}"#
    )
}

fn pos(s: &mut Sim, id: u64) -> [f32; 3] {
    let mut q = s
        .world
        .query::<(&engine_core::scene::SceneId, &engine_core::spatial::Transform)>();
    let t = q
        .iter(&s.world)
        .find(|(i, _)| i.0 == id)
        .expect("a body")
        .1
        .translation;
    [t.x, t.y, t.z]
}

fn surface(s: &Sim, x: f32, z: f32) -> f32 {
    engine_fluid::sample(&s.world, None, x, z).map_or(f32::NAN, |p| p.surface)
}

#[test]
fn a_crate_floats_at_its_density_in_a_still_volume() {
    let pool = format!(
        r#"{{"id":1,"components":{{{},"FluidVolume":{{"size":{{"x":10.0,"y":4.0,"z":10.0}},"density":1000.0,"drag":1.0,"flow":{{"x":0.0,"y":0.0,"z":0.0}}}}}}}}"#,
        at(0.0, -2.0, 0.0)
    );
    let mut s = load(&scene(&[pool, crate_at(2, 0.0, 1.0, 0.0, 0.5, 600.0, "")]));
    for _ in 0..900 {
        s.step();
    }
    // Top of the volume at 0; a 1 m crate of 600 kg/m3 sinks 0.6 m.
    let depth = 0.0 - (pos(&mut s, 2)[1] - 0.5);
    println!("crate in a FluidVolume sinks {depth} m (0.6 predicted)");
    assert!((depth - 0.6).abs() <= 0.03, "{depth}");
}

/// A pool 6 x 6 m filled 2 m deep, a 1 m crate dropped in.
fn pool(density: f32, extra: &str) -> Sim {
    let mut s = load(&scene(&[
        field(1, 24, 24, 250, ""),
        crate_at(2, 3.0, 3.0, 3.0, 0.5, density, extra),
    ]));
    engine_fluid::fill_level(&mut s.world, None, "water", Region::All, 2.0).unwrap();
    s
}

#[test]
fn a_crate_floats_at_its_density_in_a_field_and_raises_the_level() {
    let mut s = pool(500.0, "");
    let before: u64 = engine_fluid::volume(&s.world, None, Region::All, None).unwrap()[0].1;
    let mut lowest = f32::MAX;
    for t in 0..2400 {
        s.step();
        if t < 300 {
            lowest = lowest.min(surface(&s, 0.2, 0.2));
        }
    }
    let after: u64 = engine_fluid::volume(&s.world, None, Region::All, None).unwrap()[0].1;
    assert_eq!(before, after, "the fluid's volume is exact");
    // The level away from the crate: the mean of the cells at the pool's edge.
    let edge: Vec<f32> = (0..24)
        .flat_map(|i| {
            let c = 0.125 + 0.25 * i as f32;
            [(c, 0.125), (c, 5.875), (0.125, c), (5.875, c)]
        })
        .map(|(x, z)| surface(&s, x, z))
        .collect();
    let level = edge.iter().sum::<f32>() / edge.len() as f32;
    let depth = level - (pos(&mut s, 2)[1] - 0.5);
    let rise = level - 2.0;
    println!(
        "crate sinks {depth} m (0.5); level rose {rise} m (0.5 m3 over 36 m2 = {})",
        0.5 / 36.0
    );
    assert!((depth - 0.5).abs() <= 0.025, "floats at {depth}");
    assert!((rise - 0.5 / 36.0).abs() <= 0.02 * 0.5 / 36.0, "rose {rise}");
    assert!(lowest.is_finite());
}

#[test]
fn a_dropped_crate_makes_a_wave() {
    let mut s = pool(500.0, "");
    let mut high = 0.0f32;
    for _ in 0..240 {
        s.step();
        high = high.max(surface(&s, 0.125, 3.0) - 2.0);
    }
    println!("the wave at the pool's side stood {high} m");
    assert!(
        high > 0.5 / 36.0,
        "a wave ran out higher than the final rise: {high}"
    );
}

#[test]
fn an_ignored_crate_sinks_like_a_stone() {
    let mut s = pool(500.0, r#","FluidIgnore":{}"#);
    for _ in 0..120 {
        s.step();
    }
    assert!(
        pos(&mut s, 2)[1] < 0.6,
        "fell through the water to {:?}",
        pos(&mut s, 2)
    );
}

#[test]
fn a_float_drifts_with_the_river() {
    let src = format!(
        r#"{{"id":3,"components":{{"FluidSource":{{"field":1,"kind":"water","rate":0.15,"radius":0.6}},{}}}}}"#,
        at(0.5, 0.0, 1.0)
    );
    let sink = format!(
        r#"{{"id":4,"components":{{"FluidSink":{{"field":1,"kind":"","rate":0.0,"radius":0.6}},{}}}}}"#,
        at(29.5, 0.0, 1.0)
    );
    let mut s = load(&scene(&[field(1, 120, 8, 250, ""), src, sink]));
    engine_fluid::fill_level(&mut s.world, None, "water", Region::All, 0.4).unwrap();
    for _ in 0..1800 {
        s.step();
    }
    // A float dropped in once the river runs.
    let text = s.snapshot().to_text();
    let mut v: serde_json::Value = serde_json::from_str(&text).unwrap();
    let body: serde_json::Value = serde_json::from_str(&crate_at(5, 6.0, 0.8, 1.0, 0.2, 300.0, "")).unwrap();
    v["entities"].as_array_mut().unwrap().push(body);
    let mut s = load(&v.to_string());
    let start = pos(&mut s, 5);
    for _ in 0..600 {
        s.step();
    }
    let end = pos(&mut s, 5);
    let flow = engine_fluid::sample(&s.world, None, end[0], end[2]).unwrap().flow;
    println!(
        "float moved {:?} in 10 s; the river runs {flow:?} m/s there",
        [end[0] - start[0], end[2] - start[2]]
    );
    assert!(
        end[0] - start[0] > 1.0,
        "drifted downstream: {start:?} -> {end:?}"
    );
    assert!((end[2] - start[2]).abs() < 0.5, "stayed in its lane");
}

#[test]
fn two_runs_and_a_save_and_load_give_the_same_bytes() {
    let run = || {
        let mut s = pool(700.0, "");
        for _ in 0..200 {
            s.step();
        }
        s
    };
    let (mut a, mut b) = (run(), run());
    assert_eq!(a.state_hash(), b.state_hash());
    // A full save (scene text plus the physics module's own bytes) restored into a new sim.
    let saved = a.save_state();
    let mut c = load(&saved.scene);
    c.restore(&saved).unwrap();
    for _ in 0..200 {
        a.step();
        c.step();
    }
    let (ta, tc) = (a.snapshot().to_text(), c.snapshot().to_text());
    assert!(ta == tc, "save and load changed the run");
}

/// Two crates bobbing side by side stand in each other's ring of cells, so the buoyancy of one
/// reads what the other pushed aside on the tick before.
#[test]
fn neighbours_saved_while_they_bob_go_on_the_same() {
    let mut s = load(&scene(&[
        field(1, 24, 24, 250, ""),
        crate_at(2, 2.4, 2.2, 3.0, 0.5, 700.0, ""),
        crate_at(3, 3.7, 2.5, 3.0, 0.5, 700.0, ""),
    ]));
    engine_fluid::fill_level(&mut s.world, None, "water", Region::All, 2.0).unwrap();
    s.run(20);
    let mut saves = Vec::new();
    for _ in 0..5 {
        saves.push((s.save_state(), s.checkpoint()));
        s.run(9);
    }
    let end = s.snapshot().to_text();
    let last = s.tick();
    for (saved, checkpoint) in &saves {
        let mut c = load(&saved.scene);
        c.restore(saved).unwrap();
        let from = c.tick();
        c.run(last - from);
        assert!(c.snapshot().to_text() == end, "saved at tick {from}");
        s.rewind(checkpoint).unwrap();
        s.run(last - from);
        assert!(s.snapshot().to_text() == end, "rewound to tick {from}");
    }
}

#[test]
fn the_example_pool_sorts_its_crates_by_density() {
    let root = PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/../../examples"));
    let text = std::fs::read_to_string(root.join("fluid-floats.scene.json")).unwrap();
    let mut s = Sim::with_modules(&text, Some("fluid-floats.scene.json"), 1, modules(), root).unwrap();
    let v: serde_json::Value = serde_json::from_str(&text).unwrap();
    let ids: Vec<(String, u64)> = v["entities"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|e| Some((e["name"].as_str()?.to_string(), e["id"].as_u64()?)))
        .collect();
    let id = |n: &str| ids.iter().find(|(m, _)| m == n).expect("a crate").1;
    let buoy_start = pos(&mut s, id("buoy"));
    for _ in 0..1800 {
        s.step();
    }
    let y = |s: &mut Sim, n: &str| pos(s, id(n))[1];
    for (name, half, density) in [("cork", 0.3, 250.0), ("pine", 0.4, 500.0), ("oak", 0.35, 750.0)] {
        // Bottom below the level by the density's share of the side (the level rose a little).
        let sunk = 2.0 - (y(&mut s, name) - half);
        println!(
            "{name} sinks {sunk} m ({} predicted)",
            2.0 * half * density / 1000.0
        );
        assert!(
            (sunk - 2.0 * half * density / 1000.0).abs() < 0.08,
            "{name} {sunk}"
        );
    }
    assert!(y(&mut s, "stone") < 0.5, "stone on the floor");
    assert!(y(&mut s, "ghost") < 0.5, "the ignored crate sank");
    let buoy = pos(&mut s, id("buoy"));
    println!("buoy moved {} m", buoy[0] - buoy_start[0]);
    assert!(
        buoy[0] - buoy_start[0] > 1.5,
        "the tank's current carried the buoy"
    );
    assert!(
        buoy[0] < 14.0 && buoy[1] > -0.5,
        "still afloat in the tank: {buoy:?}"
    );
}

/// With no field and no `FluidVolume` the fluid module must leave bodies alone: a crate that
/// lands on a floor and comes to rest ends with the same bytes as in a world without the
/// module (decision 0861: the body pass then skips its probe of every body).
#[test]
fn with_no_water_the_module_leaves_bodies_as_physics_alone_does() {
    let floor = format!(
        r#"{{"id":1,"components":{{{},"RigidBody":{{"kind":"Fixed","linear_damping":0.0,"angular_damping":0.0,"gravity_scale":1.0,"lock_rotations":false}},
        "Collider":{{"shape":{{"Cuboid":{{"half_extents":{{"x":5.0,"y":0.5,"z":5.0}}}}}},"friction":0.5,"restitution":0.0,"density":1000.0,"sensor":false}}}}}}"#,
        at(0.0, -0.5, 0.0)
    );
    let text = scene(&[floor, crate_at(2, 0.0, 1.0, 0.0, 0.25, 500.0, "")]);
    let plain: engine_core::Modules = Arc::new(vec![
        Box::new(engine_input::InputModule) as Box<dyn engine_core::Module>,
        Box::new(engine_physics::PhysicsModule),
    ]);
    let mut with = load(&text);
    let mut without = Sim::with_modules(&text, Some("test.scene.json"), 1, plain, dir()).unwrap();
    for _ in 0..600 {
        with.step();
        without.step();
    }
    assert!(pos(&mut with, 2)[1] < 0.3, "the crate rests on the floor");
    assert_eq!(pos(&mut with, 2), pos(&mut without, 2));
    assert_eq!(with.snapshot().to_text(), without.snapshot().to_text());
}

/// A fixed box: `half` sides about (`x`, `y`, `z`).
fn fixed(id: u64, at_m: [f32; 3], half: [f32; 3]) -> String {
    format!(
        r#"{{"id":{id},"components":{{{},"RigidBody":{{"kind":"Fixed","linear_damping":0.0,"angular_damping":0.0,"gravity_scale":1.0,"lock_rotations":false}},
        "Collider":{{"shape":{{"Cuboid":{{"half_extents":{{"x":{},"y":{},"z":{}}}}}}},"friction":0.5,"restitution":0.0,"density":1.0,"sensor":false}}}}}}"#,
        at(at_m[0], at_m[1], at_m[2]),
        half[0],
        half[1],
        half[2]
    )
}

fn awake_bodies(s: &Sim) -> u32 {
    engine_physics::observe(&s.world, 0).expect("physics").0.awake
}

/// Eight stones dropped in a heap in a walled corner of a pool 1.5 m deep.
fn heap() -> Sim {
    let mut all = vec![
        field(1, 24, 24, 250, ""),
        fixed(90, [3.0, -0.5, 3.0], [20.0, 0.5, 20.0]),
        fixed(91, [1.5, 1.0, 3.0], [0.5, 2.0, 3.0]),
        fixed(92, [4.5, 1.0, 3.0], [0.5, 2.0, 3.0]),
        fixed(93, [3.0, 1.0, 1.5], [3.0, 2.0, 0.5]),
        fixed(94, [3.0, 1.0, 4.5], [3.0, 2.0, 0.5]),
    ];
    all.extend((0..8u64).map(|i| {
        let x = 2.74 + (i * 7 % 5) as f32 * 0.13;
        let z = 2.73 + (i * 11 % 7) as f32 * 0.09;
        crate_at(2 + i, x, 0.4 + 0.55 * i as f32, z, 0.25, 2600.0, "")
    }));
    let mut s = load(&scene(&all));
    engine_fluid::fill_level(&mut s.world, None, "water", Region::All, 1.5).unwrap();
    s
}

/// The lift of the water once woke every body in it each tick: a heap of sunk stones never
/// slept, crept by a hair for ever and kept the water awake (decision 0895).
#[test]
fn a_heap_of_sunk_stones_sleeps_and_so_does_the_water() {
    let mut s = heap();
    s.run(600);
    assert_eq!(awake_bodies(&s), 0, "the stones sleep");
    let at: Vec<_> = (2..10).map(|id| pos(&mut s, id)).collect();
    s.run(5400);
    assert_eq!(at, (2..10).map(|id| pos(&mut s, id)).collect::<Vec<_>>());
    assert_eq!(engine_fluid::summary(&s.world, None).unwrap().awake, 0);
}

/// Saved or checkpointed while the stones fall, settle and sleep, a run goes on the same.
#[test]
fn a_sinking_heap_saved_at_any_time_goes_on_the_same() {
    let mut s = heap();
    let mut saves = Vec::new();
    for _ in 0..7 {
        s.run(43);
        saves.push((s.save_state(), s.checkpoint()));
    }
    s.run(120);
    assert_eq!(awake_bodies(&s), 0);
    let (end, last) = (s.snapshot().to_text(), s.tick());
    for (saved, checkpoint) in &saves {
        let mut c = load(&saved.scene);
        c.restore(saved).unwrap();
        let from = c.tick();
        c.run(last - from);
        assert!(c.snapshot().to_text() == end, "saved at tick {from}");
        s.rewind(checkpoint).unwrap();
        s.run(last - from);
        assert!(s.snapshot().to_text() == end, "rewound to tick {from}");
    }
}

/// A sleeping body wakes when the water it lies in rises enough to carry it, slowly or not,
/// and when water that held it up is gone.
#[test]
fn a_body_asleep_in_water_wakes_when_the_water_changes() {
    let floor = fixed(90, [3.0, -0.5, 3.0], [20.0, 0.5, 20.0]);
    let level = |s: &mut Sim, y: f32| {
        engine_fluid::fill_level(&mut s.world, None, "water", Region::All, y).unwrap();
    };
    // Aground in 0.3 m of water: it would float in 0.7 m.
    let mut s = load(&scene(&[
        field(1, 24, 24, 250, ""),
        floor.clone(),
        crate_at(2, 3.0, 0.5, 3.0, 0.5, 700.0, ""),
    ]));
    level(&mut s, 0.3);
    s.run(300);
    assert_eq!(awake_bodies(&s), 0, "aground and asleep");
    for i in 1..=90 {
        level(&mut s, 0.3 + 0.01 * i as f32);
        s.run(10);
    }
    s.run(300);
    let bottom = pos(&mut s, 2)[1] - 0.5;
    assert!(bottom > 0.4, "it floats again: {bottom}");
    // Held against a ceiling by its lift, then the water is taken away.
    let mut s = load(&scene(&[
        field(1, 24, 24, 250, ""),
        floor,
        fixed(91, [3.0, 1.7, 3.0], [1.0, 0.2, 1.0]),
        crate_at(2, 3.0, 1.0, 3.0, 0.5, 300.0, ""),
    ]));
    level(&mut s, 2.5);
    s.run(300);
    assert_eq!(awake_bodies(&s), 0, "asleep against the ceiling");
    assert!(pos(&mut s, 2)[1] > 0.9);
    engine_fluid::remove(&mut s.world, None, None, Region::All, None).unwrap();
    s.run(300);
    let y = pos(&mut s, 2)[1];
    assert!(y < 0.55, "it fell: {y}");
}

/// A stream drags bodies slowly along its bed for as long as it flows: physics lets a slow body
/// fall asleep, and one that did so on its way would stop for good (decision 0967).
#[test]
fn a_slow_stream_keeps_dragging_what_lies_on_its_bed() {
    let floor = format!(
        r#"{{"id":1,"components":{{{},"RigidBody":{{"kind":"Fixed","linear_damping":0.0,"angular_damping":0.0,"gravity_scale":1.0,"lock_rotations":false}},
        "Collider":{{"shape":{{"Cuboid":{{"half_extents":{{"x":50.0,"y":0.5,"z":50.0}}}}}},"friction":0.5,"restitution":0.0,"density":1000.0,"sensor":false}}}}}}"#,
        at(0.0, -0.5, 0.0)
    );
    // Each stream: flow m/s, depth m. Each box: 0.5 m wide, kg/m3, and whether it moves.
    let cases = [
        (0.3, 0.28, 600.0, true),
        (0.3, 1.0, 1100.0, true),
        (0.5, 1.0, 1200.0, true),
        (0.3, 1.0, 1500.0, false),
    ];
    let mut list = vec![floor];
    for (i, (flow, deep, density, _)) in cases.iter().enumerate() {
        let (id, z) = (10 + i as u64, i as f32 * 6.0);
        list.push(format!(
            r#"{{"id":{},"components":{{{},"FluidVolume":{{"size":{{"x":80.0,"y":{},"z":4.0}},"density":1000.0,"drag":2.0,"flow":{{"x":{flow},"y":0.0,"z":0.0}}}}}}}}"#,
            id + 100,
            at(0.0, 0.0, z),
            2.0 * deep
        ));
        list.push(crate_at(id, 0.0, 0.25, z, 0.25, *density, ""));
    }
    let mut s = load(&scene(&list));
    let mut along = |ticks: u32| -> Vec<f32> {
        for _ in 0..ticks {
            s.step();
        }
        (0..cases.len()).map(|i| pos(&mut s, 10 + i as u64)[0]).collect()
    };
    let (early, late) = (along(300), along(900));
    println!("after 300 ticks {early:?}, after 1200 {late:?}");
    for (i, (flow, deep, density, moves)) in cases.iter().enumerate() {
        let gone = late[i] - early[i];
        assert!(
            if *moves { gone > 0.1 } else { gone.abs() < 0.001 },
            "{density} kg/m3 in {deep} m at {flow} m/s went {gone} m"
        );
    }
}
