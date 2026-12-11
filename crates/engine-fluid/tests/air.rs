//! Airborne quantities (decision 0484, package PHY-12): gases carried by the wind over a
//! field's cells. The ledger holds exactly with sources and sinks; a plume moves downwind at
//! the wind's speed; a heavy gas gathers in a valley; the same bytes on any thread count and
//! after save, load and continue.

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

fn at(x: f32, y: f32, z: f32) -> String {
    format!(
        r#""Transform":{{"translation":{{"x":{x},"y":{y},"z":{z}}},"rotation":{{"x":0.0,"y":0.0,"z":0.0,"w":1.0}},"scale":{{"x":1.0,"y":1.0,"z":1.0}}}}"#
    )
}

/// `nx` x `nz` cells of 2 m with smoke and chlorine, a wind of `wind` m/s along +X, `edges`
/// "Open" or "Closed", and `extra` entities.
fn scene(nx: u32, nz: u32, wind: f32, edges: &str, extra: &[String]) -> String {
    let mut ents = vec![format!(
        r#"{{"id":1,"components":{{"FluidField":{{"types":"gases.fluids.json","cells":{{"x":{nx},"z":{nz}}},"cell_mm":2000,"layers":1,
        "ground":{{"Flat":{{"height":0.0}}}},"edges":"{edges}","every":1,"chunks":[]}},
        "FluidAir":{{"gases":[],"chunks":[]}}}}}}"#
    )];
    ents.extend_from_slice(extra);
    format!(
        r#"{{"format":"marionette.scene","version":1,"resources":{{"Wind":{{"direction":{{"x":1.0,"y":0.0,"z":0.0}},"strength":{wind},"gustiness":0.0}}}},"entities":[{}]}}"#,
        ents.join(",")
    )
}

fn gas_at(s: &Sim, kind: &str, x: f32, z: f32) -> f32 {
    engine_fluid::sample(&s.world, None, x, z)
        .and_then(|p| p.gases.into_iter().find(|g| g.0 == kind))
        .map_or(0.0, |g| g.1)
}

fn conserved(s: &Sim) -> bool {
    summary(&s.world, None).unwrap().conserved
}

fn stored(s: &Sim, kind: &str) -> u64 {
    summary(&s.world, None)
        .unwrap()
        .types
        .into_iter()
        .find(|t| t.kind == kind)
        .map_or(0, |t| t.stored)
}

#[test]
fn sources_and_sinks_keep_the_ledger_exact() {
    let source = format!(
        r#"{{"id":5,"components":{{"FluidSource":{{"field":1,"kind":"smoke","rate":0.7,"radius":3.0}},{}}}}}"#,
        at(10.0, 0.0, 8.0)
    );
    let sink = format!(
        r#"{{"id":6,"components":{{"FluidSink":{{"field":1,"kind":"","rate":0.2,"radius":4.0}},{}}}}}"#,
        at(40.0, 0.0, 8.0)
    );
    let mut s = sim(&scene(32, 8, 3.0, "Open", &[source, sink]));
    engine_fluid::add(&mut s.world, None, "chlorine", Region::All, 5_000_000).unwrap();
    for t in 0..3_000 {
        s.step();
        if t % 100 == 0 {
            assert!(conserved(&s), "tick {t}: {:?}", summary(&s.world, None));
        }
        if t == 1_500 {
            let got = engine_fluid::remove(
                &mut s.world,
                None,
                Some("smoke"),
                Region::Circle {
                    x: 20.0,
                    z: 8.0,
                    r: 6.0,
                },
                None,
            )
            .unwrap();
            assert!(got[0].1 > 0, "{got:?}");
        }
    }
    let sum = summary(&s.world, None).unwrap();
    println!("{:?}", sum.types);
    assert!(sum.conserved);
    let smoke = sum.types.iter().find(|t| t.kind == "smoke").unwrap();
    assert!(
        smoke.added > 0 && smoke.removed > 0 && smoke.stored > 0,
        "{smoke:?}"
    );
    let vol = engine_fluid::volume(&s.world, None, Region::All, Some("smoke")).unwrap();
    assert_eq!(vol, vec![("smoke".to_string(), smoke.stored)]);
}

/// The X centre of a gas over the field's cells.
fn centre(s: &Sim, kind: &str, nx: u32, nz: u32) -> f32 {
    let (mut m, mut mx) = (0.0f64, 0.0f64);
    for i in 0..nx {
        for j in 0..nz {
            let x = i as f32 * 2.0 + 1.0;
            let v = f64::from(gas_at(s, kind, x, j as f32 * 2.0 + 1.0));
            m += v;
            mx += v * f64::from(x);
        }
    }
    (mx / m) as f32
}

#[test]
fn a_plume_moves_downwind_at_the_wind_speed() {
    let mut s = sim(&scene(80, 8, 2.0, "Closed", &[]));
    engine_fluid::add(
        &mut s.world,
        None,
        "smoke",
        Region::Circle {
            x: 20.0,
            z: 8.0,
            r: 3.0,
        },
        2_000_000,
    )
    .unwrap();
    let start = centre(&s, "smoke", 80, 8);
    // 30 seconds at 2 m/s: 60 m.
    for _ in 0..1_800 {
        s.step();
    }
    let moved = centre(&s, "smoke", 80, 8) - start;
    println!("plume centre moved {moved:.2} m in 30 s (wind 60 m)");
    assert!((moved - 60.0).abs() <= 6.0, "{moved}");
    assert!(gas_at(&s, "smoke", 20.0, 8.0) < gas_at(&s, "smoke", 80.0, 8.0));
    assert!(conserved(&s));
}

/// A row of ground along X raised to `top` metres (a `FluidBlock` standing on it).
fn terrace(id: u64, z: f32, top: f32) -> String {
    format!(
        r#"{{"id":{id},"components":{{"FluidBlock":{{"size":{{"x":32.0,"y":{top},"z":2.0}}}},{}}}}}"#,
        at(16.0, top / 2.0, z)
    )
}

#[test]
fn a_heavy_gas_gathers_in_a_valley() {
    // 32 x 32 m, a valley 8 m wide along X between slopes rising 0.5 m a cell, still air.
    let rows: Vec<String> = (0..16u32)
        .filter(|r| !(6..10).contains(r))
        .map(|r| {
            let steps = if r < 6 { 6 - r } else { r - 9 };
            terrace(10 + u64::from(r), r as f32 * 2.0 + 1.0, steps as f32 * 0.5)
        })
        .collect();
    let mut s = sim(&scene(16, 16, 0.0, "Closed", &rows));
    engine_fluid::add(&mut s.world, None, "chlorine", Region::All, 16_000_000).unwrap();
    engine_fluid::add(&mut s.world, None, "smoke", Region::All, 16_000_000).unwrap();
    // 40 seconds.
    for _ in 0..2_400 {
        s.step();
    }
    let valley = |k: &str| {
        engine_fluid::volume(
            &s.world,
            None,
            Region::Rect {
                x0: 0.0,
                z0: 12.0,
                x1: 32.0,
                z1: 20.0,
            },
            Some(k),
        )
        .unwrap()[0]
            .1
    };
    let (c, m) = (valley("chlorine") as f64 / 16e6, valley("smoke") as f64 / 16e6);
    println!(
        "in the valley (a quarter of the area): chlorine {:.0}%, smoke {:.0}%",
        c * 100.0,
        m * 100.0
    );
    assert!(c > 0.8, "{c}");
    assert!((m - 0.25).abs() < 0.05, "smoke does not settle: {m}");
    assert_eq!(stored(&s, "chlorine"), 16_000_000);
    assert!(conserved(&s));
}

fn blowing(threads: usize) -> Sim {
    let source = format!(
        r#"{{"id":5,"components":{{"FluidSource":{{"field":1,"kind":"smoke","rate":0.5,"radius":2.0}},{}}}}}"#,
        at(6.0, 0.0, 8.0)
    );
    let mut s = sim(&scene(32, 8, 4.0, "Open", &[source]));
    engine_fluid::add(
        &mut s.world,
        None,
        "chlorine",
        Region::Circle {
            x: 30.0,
            z: 8.0,
            r: 5.0,
        },
        3_000_000,
    )
    .unwrap();
    s.world.insert_resource(Jobs::with_threads(threads));
    s
}

#[test]
fn the_same_bytes_on_any_thread_count_and_after_save_and_load() {
    let (mut a, mut b) = (blowing(1), blowing(4));
    for _ in 0..300 {
        a.step();
        b.step();
    }
    assert_eq!(a.state_hash(), b.state_hash());
    let text = a.snapshot().to_text();
    assert!(text.contains("FluidAir"));
    let mut c = sim(&text);
    for _ in 0..300 {
        a.step();
        c.step();
    }
    assert_eq!(a.snapshot().to_text(), c.snapshot().to_text());
    assert!(conserved(&a));
}

/// Release only (`cargo test --release -p engine-fluid --test air -- --ignored`): decision
/// 0719's reference size for gases, a 256 x 256 coarse field with two gases everywhere in a
/// gusty wind, stepped every 4 ticks.
#[test]
#[ignore]
fn gas_step_cost() {
    let mut s = sim(&scene(256, 256, 3.0, "Open", &[]));
    engine_fluid::add(&mut s.world, None, "smoke", Region::All, 600_000_000_000).unwrap();
    engine_fluid::add(&mut s.world, None, "chlorine", Region::All, 600_000_000_000).unwrap();
    for _ in 0..20 {
        s.step();
    }
    let n = 400;
    let t = std::time::Instant::now();
    for _ in 0..n {
        s.step();
    }
    let ms = t.elapsed().as_secs_f64() * 1000.0 / f64::from(n);
    // Every tick a step here (`every` 1): every 4 ticks costs a quarter of it per tick.
    println!(
        "gas step 256 x 256, two gases: {ms:.3} ms; every 4 ticks {:.3} ms a tick",
        ms / 4.0
    );
    assert!(conserved(&s));
}
