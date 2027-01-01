//! Saves whose bytes are made after the tick goes on (decision 1006): a save holds on to the
//! physics and shares the fluids' text, and neither the save nor the game may notice.
#![cfg(all(feature = "save", feature = "physics", feature = "fluid"))]

use engine_agent::engine;
use engine_core::{Sim, SimSnapshot, StateCapture};
use engine_save::{Pending, SaveInfo};
use std::path::{Path, PathBuf};
use std::time::Instant;

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn load(scene: &str) -> Sim {
    engine::load_file(&root().join(scene), scene, 1).unwrap_or_else(|e| panic!("{scene}: {e}"))
}

/// Boxes: `fixed` on the ground and `moving` that fell onto them.
fn boxes(fixed: u32, moving: u32) -> Sim {
    let list: Vec<serde_json::Value> = (0..fixed + moving)
        .map(|i| {
            let falls = i >= fixed;
            let (x, z) = if falls {
                ((i - fixed) % 60, (i - fixed) / 60)
            } else {
                (i % 64, i / 64)
            };
            let kind = if falls { "Dynamic" } else { "Fixed" };
            serde_json::json!({ "id": i + 1, "components": {
                "Transform": {
                    "translation": { "x": f64::from(x), "y": if falls { 3.0 } else { 0.0 }, "z": f64::from(z) },
                    "rotation": { "x": 0.0, "y": 0.0, "z": 0.0, "w": 1.0 },
                    "scale": { "x": 1.0, "y": 1.0, "z": 1.0 } },
                "RigidBody": { "kind": kind, "linear_damping": 0.0, "angular_damping": 0.0,
                    "gravity_scale": 1.0, "lock_rotations": false },
                "Collider": { "shape": { "Cuboid": { "half_extents": { "x": 0.5, "y": 0.5, "z": 0.5 } } },
                    "friction": 0.5, "restitution": 0.0, "density": 1.0, "sensor": false },
            }})
        })
        .collect();
    let scene = serde_json::json!({ "format": "marionette.scene", "version": 1, "entities": list,
        "resources": { "PhysicsSettings": { "mode": "Dim3", "gravity": { "x": 0.0, "y": -9.81, "z": 0.0 } } } });
    Sim::with_modules(&scene.to_string(), None, 1, engine::modules(), PathBuf::new())
        .unwrap_or_else(|e| panic!("{e}"))
}

/// A name and what makes its world.
type Scene = (&'static str, fn() -> Sim);

/// A field of 1024 x 1024 cells, all wet: waves of 1 to 2 m in strips of `strip` cells.
fn lake(strip: u32) -> Sim {
    let scene = r#"{"format":"marionette.scene","version":1,"resources":{},"entities":[
        {"id":1,"components":{"FluidField":{"types":"","cells":{"x":1024,"z":1024},"cell_mm":1000,
        "layers":1,"ground":{"Flat":{"height":0.0}},"edges":"Closed","every":4,"chunks":[]}}}]}"#;
    let mut sim = Sim::with_modules(scene, None, 1, engine::modules(), PathBuf::new())
        .unwrap_or_else(|e| panic!("{e}"));
    for i in 0..1024 / strip {
        let (x0, x1) = ((i * strip) as f32, ((i + 1) * strip) as f32);
        let strip = engine_fluid::Region::Rect {
            x0,
            z0: 0.0,
            x1,
            z1: 1024.0,
        };
        let level = 1.0 + (i * 37 % 101) as f32 / 101.0;
        engine_fluid::fill_level(&mut sim.world, None, "water", strip, level).unwrap();
    }
    sim
}

fn same(a: &SimSnapshot, b: &SimSnapshot, what: &str) {
    assert!(a.scene == b.scene, "{what}: scene text");
    assert_eq!((a.tick, a.rng), (b.tick, b.rng), "{what}");
    assert!(a.modules.keys().eq(b.modules.keys()), "{what}: modules");
    for (name, bytes) in &a.modules {
        assert!(*bytes == b.modules[name], "{what}: bytes of `{name}`");
    }
}

/// The game steps on while the save still holds the state; the save comes out as it was when
/// it was taken, and the game goes on as if there had been none.
#[test]
fn a_late_save_holds_its_moment_and_leaves_the_game_alone() {
    let scenes: &[Scene] = &[
        ("boxes", || boxes(60, 60)),
        ("floats", || load("examples/fluid-floats.scene.json")),
        ("fine water", || load("examples/fluid-fine.scene.json")),
        ("world cells", || load("examples/world-cells/world.scene.json")),
        ("gases", || load("examples/fluid-gases.scene.json")),
    ];
    for (name, make) in scenes {
        let (mut sim, mut other) = (make(), make());
        sim.run(40);
        other.run(40);
        let now = other.save_state();
        let capture: StateCapture = sim.capture_state();
        sim.run(5);
        other.run(5);
        let registry = engine_core::module::registry_with(sim.modules());
        let late = std::thread::spawn(move || capture.into_snapshot(&registry))
            .join()
            .unwrap();
        same(&late, &now, name);
        same(&sim.save_state(), &other.save_state(), &format!("{name}, after"));
    }
}

/// The fluids' state is a plain list of strings in scene files and saves. These hashes of the
/// whole scene text were taken before the lists held shared text: they may not move.
#[test]
fn fluid_text_is_written_as_before() {
    for (scene, list, hash) in [
        (
            "examples/fluid-terrain.scene.json",
            "FluidField/chunks",
            "8bf74f6cb3e8ac787adc8f40fbb0a371b4c7b71c65ea23be766cb96891df2685",
        ),
        (
            "examples/fluid-fine.scene.json",
            "FluidFine/tiles",
            "2d95eb8d4c5392b9fc6f65bd8dacf61dbf48c805e5894a7cf36954633638c3ae",
        ),
        (
            "examples/fluid-gases.scene.json",
            "FluidAir/chunks",
            "76a036c5f7fc63b4901a8195eb9a4460cb45bd6e04c12925c7d3933ca6637099",
        ),
    ] {
        let mut sim = load(scene);
        sim.run(60);
        assert_eq!(sim.state_hash(), hash, "{scene}");
        let text = sim.save_state().scene;
        let read: serde_json::Value = serde_json::from_str(&text).unwrap();
        let (component, field) = list.split_once('/').unwrap();
        let strings = read["entities"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|e| e["components"][component][field].as_array())
            .flatten()
            .filter(|t| t.is_string())
            .count();
        assert!(strings > 0, "{scene} has no text in {list}");
        // Read back from a file, the same text again.
        let mut again =
            Sim::with_modules(&text, None, 1, engine::modules(), root().join("examples")).unwrap();
        assert!(again.save_state().scene == text, "{scene} read back");
    }
}

/// Times a save on the thread that ticks, and the tick after it while the save still holds the
/// state. By hand, in a release build:
/// `cargo test --release -p engine-cli --test save_later -- --ignored --nocapture cost_of`.
#[test]
#[ignore = "prints timings"]
fn cost_of_a_save_on_the_tick() {
    let ms = |t: Instant| t.elapsed().as_secs_f64() * 1e3;
    let mid = |mut v: Vec<f64>| {
        v.sort_by(f64::total_cmp);
        (v[v.len() / 2], v[v.len() - 1])
    };
    let scenes: &[Scene] = &[
        ("4000 fixed and 200 moving boxes", || boxes(4000, 200)),
        ("3000 boxes in heaps", || boxes(200, 3000)),
        ("a lake in waves", || lake(8)),
        ("round-world/whole", || {
            load("examples/round-world/whole.scene.json")
        }),
        ("fluid-terrain", || load("examples/fluid-terrain.scene.json")),
        ("fluid-valley", || load("examples/fluid-valley.scene.json")),
        ("weather-water", || load("examples/weather-water.scene.json")),
    ];
    for (name, make) in scenes {
        let mut sim = make();
        sim.run(60);
        let registry = std::sync::Arc::new(engine_core::module::registry_with(sim.modules()));
        let (mut copy, mut after) = (vec![], [vec![], vec![], vec![]]);
        // Seven ticks a round, so a module that works every second or fourth tick does so in
        // every kind of round alike.
        for round in 0..45 {
            sim.run(6);
            let t = Instant::now();
            let save = Pending::capture(&mut sim, SaveInfo::default());
            copy.push(ms(t));
            let r = std::sync::Arc::clone(&registry);
            let write = move || drop(save.into_file(&r, 0).unwrap());
            // 0: the save is written before the next tick, as if there were none. 1: a writer
            // thread has had 11 ms. 2: nothing is written yet, the worst case.
            let (mut writer, mut late) = (None, None);
            match round % 3 {
                0 => write(),
                1 => {
                    writer = Some(std::thread::spawn(write));
                    std::thread::sleep(std::time::Duration::from_millis(11));
                }
                _ => late = Some(write),
            }
            let t = Instant::now();
            sim.step();
            after[round % 3].push(ms(t));
            if let Some(w) = writer {
                w.join().unwrap();
            }
            if let Some(write) = late {
                write();
            }
        }
        let show = |v| {
            let (m, top) = mid(v);
            format!("{m:.2} (most {top:.2})")
        };
        // Nothing changed since the last save: the copy alone.
        drop(Pending::capture(&mut sim, SaveInfo::default()));
        let again = (0..15)
            .map(|_| {
                let t = Instant::now();
                let save = Pending::capture(&mut sim, SaveInfo::default());
                let took = ms(t);
                drop(save);
                took
            })
            .collect();
        let text = sim.snapshot().to_text().len();
        let [written, soon, late] = after.map(show);
        eprintln!(
            "{name} ({text} bytes of text): the save {}, again with nothing changed {}; the tick after it: written {written}, 11 ms old {soon}, not begun {late}",
            show(copy),
            show(again)
        );
    }
}
