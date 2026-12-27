//! Fluid core (decision 0719, package PHY-5) through the simulation: volume kept exactly
//! with sources, sinks and edits; level water; the dam-break front; layering by density;
//! the same bytes on any thread count and after save, load and continue; still water costs
//! no chunks.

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

/// A scene with one field (entity 1) and `extra` entities (JSON objects, comma separated).
fn scene(field: &str, extra: &str) -> String {
    let sep = if extra.is_empty() { "" } else { "," };
    format!(
        r#"{{"format":"marionette.scene","version":1,"entities":[{{"id":1,"components":{{"FluidField":{field}}}}}{sep}{extra}]}}"#
    )
}

fn field(types: &str, x: u32, z: u32, cell_mm: u32, layers: u32, ground: &str, edges: &str) -> String {
    format!(
        r#"{{"types":"{types}","cells":{{"x":{x},"z":{z}}},"cell_mm":{cell_mm},"layers":{layers},"ground":{ground},"edges":"{edges}","every":1,"chunks":[]}}"#
    )
}

fn flat() -> &'static str {
    r#"{"Flat":{"height":0.0}}"#
}

fn conserved(sim: &Sim) -> bool {
    summary(&sim.world, None).unwrap().conserved
}

#[test]
fn the_ledger_holds_every_tick_through_sources_sinks_and_edits() {
    let src = r#"{"id":2,"components":{"FluidSource":{"field":1,"kind":"water","rate":0.02,"radius":0.6},
        "Transform":{"translation":{"x":2.0,"y":0.0,"z":2.0},"rotation":{"x":0.0,"y":0.0,"z":0.0,"w":1.0},"scale":{"x":1.0,"y":1.0,"z":1.0}}}},
        {"id":3,"components":{"FluidSink":{"field":1,"kind":"","rate":0.005,"radius":0.4},
        "Transform":{"translation":{"x":6.0,"y":0.0,"z":5.0},"rotation":{"x":0.0,"y":0.0,"z":0.0,"w":1.0},"scale":{"x":1.0,"y":1.0,"z":1.0}}}}"#;
    let f = field("", 36, 28, 250, 1, flat(), "Open");
    let mut s = sim(&scene(&f, src));
    // A fixed pseudo-random sequence of edits (LCG), so the test is the same every run.
    let mut r: u64 = 12345;
    let mut next = |m: u64| {
        r = r
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        (r >> 33) % m
    };
    for t in 0..10_000 {
        s.step();
        if t % 7 == 0 {
            let (x, z) = (next(900) as f32 / 100.0, next(700) as f32 / 100.0);
            let area = Region::Circle {
                x,
                z,
                r: 0.3 + next(100) as f32 / 100.0,
            };
            if next(2) == 0 {
                engine_fluid::add(&mut s.world, None, "water", area, next(50_000)).unwrap();
            } else {
                engine_fluid::remove(&mut s.world, None, None, area, Some(next(30_000))).unwrap();
            }
        }
        assert!(conserved(&s), "tick {t}: {:?}", summary(&s.world, None));
    }
    let sum = summary(&s.world, None).unwrap();
    let w = &sum.types[0];
    assert!(w.added > 0 && w.removed > 0 && w.stored > 0, "{w:?}");
}

#[test]
fn a_u_tube_settles_to_equal_levels() {
    // Two basins 1 m deep joined by a channel along the bottom row; water poured in one.
    let f = field(
        "",
        12,
        5,
        250,
        1,
        r#"{"Image":{"image":"u-tube.png","low":0.0,"high":1.0}}"#,
        "Closed",
    );
    let mut s = sim(&scene(&f, ""));
    engine_fluid::add(
        &mut s.world,
        None,
        "water",
        Region::Rect {
            x0: 0.0,
            z0: 0.0,
            x1: 0.75,
            z1: 1.25,
        },
        300_000,
    )
    .unwrap();
    for _ in 0..4000 {
        s.step();
    }
    let a = engine_fluid::sample(&s.world, None, 0.3, 0.5).unwrap();
    let b = engine_fluid::sample(&s.world, None, 2.7, 0.5).unwrap();
    assert!(a.depth > 0.05 && b.depth > 0.05, "{a:?} {b:?}");
    assert!(
        (a.surface - b.surface).abs() < 0.001,
        "{} vs {}",
        a.surface,
        b.surface
    );
    assert!(conserved(&s));
}

/// Ritter's dam break: water `h0` deep released at x = 0 onto a dry bed. Analytically the
/// depth is `h0 / 9 * (2 - x / (t c))^2` with `c = sqrt(g h0)` between the back of the
/// rarefaction at `-t c` and a thin tip at `2 t c`, so the volume past the dam per metre of
/// width is `8/27 h0 c t` and the tenth-depth point runs at `(2 - sqrt(0.9)) c t`. Ritter has
/// no friction, so the water here has no viscosity. With momentum carried along with the
/// water (PHY-13, decision 0468) the wave back into the reservoir, the volume through and the
/// tenth-depth front all hold within 10% at two, three and four seconds (decision 0468
/// records the numbers; the pipe model alone ran the front at about 60%).
#[test]
fn a_dam_break_runs_as_ritter_says() {
    let (h0, l) = (0.5f32, 0.1f32);
    let f = field("inviscid.fluids.json", 400, 1, 100, 1, flat(), "Closed");
    let mut s = sim(&scene(&f, ""));
    let dam = 20.0; // metres of water behind the dam
    let cm3 = (h0 as f64 * f64::from(dam) * f64::from(l) * 1e6) as u64;
    engine_fluid::add(
        &mut s.world,
        None,
        "water",
        Region::Rect {
            x0: 0.0,
            z0: 0.0,
            x1: dam,
            z1: l,
        },
        cm3,
    )
    .unwrap();
    let c = (9.81 * h0).sqrt();
    let depth = |s: &Sim, x: f32| engine_fluid::sample(&s.world, None, x, l / 2.0).map_or(0.0, |p| p.depth);
    let mut checks = Vec::new();
    for _ in 0..60 {
        s.step();
    }
    for t in 61..=240 {
        s.step();
        if t % 60 == 0 {
            let secs = t as f32 / 60.0;
            // Back of the rarefaction: the first cell, from the dam back, still 95% full,
            // which Ritter puts at (3 sqrt(0.95) - 2) t c behind the dam.
            let mut back = dam - l / 2.0;
            while depth(&s, back) < 0.95 * h0 {
                back -= l;
            }
            let passed: f32 = (0..200).map(|i| depth(&s, dam + l * (i as f32 + 0.5)) * l).sum();
            let mut front = dam;
            while depth(&s, front + l / 2.0) >= 0.1 * h0 {
                front += l;
            }
            checks.push((
                secs,
                dam - back,
                (3.0 * 0.95f32.sqrt() - 2.0) * secs * c,
                passed,
                8.0 / 27.0 * h0 * c * secs,
                front - dam,
                (2.0 - 0.9f32.sqrt()) * secs * c,
            ));
        }
    }
    println!("(t, back run, Ritter, passed m2, Ritter, 10% front, Ritter): {checks:?}");
    for (_, back, want_back, passed, want_passed, front, want_front) in &checks {
        assert!(
            (back - want_back).abs() <= 0.1 * want_back,
            "rarefaction: {checks:?}"
        );
        assert!(
            (passed - want_passed).abs() <= 0.1 * want_passed,
            "volume through: {checks:?}"
        );
        assert!(
            (front - want_front).abs() <= 0.1 * want_front,
            "front: {checks:?}"
        );
    }
}

#[test]
fn oil_ends_above_water() {
    let f = field("layers.fluids.json", 20, 20, 250, 2, flat(), "Closed");
    let mut s = sim(&scene(&f, ""));
    let all = Region::All;
    engine_fluid::add(
        &mut s.world,
        None,
        "oil",
        Region::Circle {
            x: 2.5,
            z: 2.5,
            r: 0.8,
        },
        400_000,
    )
    .unwrap();
    engine_fluid::add(&mut s.world, None, "water", all, 20 * 20 * 62_500 / 10).unwrap();
    for _ in 0..1200 {
        s.step();
    }
    let p = engine_fluid::sample(&s.world, None, 2.5, 2.5).unwrap();
    let kinds: Vec<&str> = p.layers.iter().map(|l| l.kind.as_str()).collect();
    assert_eq!(kinds, ["water", "oil"], "{p:?}");
    // The oil spread out over the water, away from where it was poured.
    let far = engine_fluid::volume(
        &s.world,
        None,
        Region::Rect {
            x0: 3.5,
            z0: 0.0,
            x1: 5.0,
            z1: 5.0,
        },
        Some("oil"),
    )
    .unwrap();
    assert!(far[0].1 > 0, "{far:?}");
    assert!(conserved(&s));
}

fn flood_scene() -> String {
    let f = field(
        "layers.fluids.json",
        70,
        50,
        250,
        2,
        r#"{"Image":{"image":"u-tube.png","low":0.0,"high":0.6}}"#,
        "Open",
    );
    let src = r#"{"id":2,"components":{"FluidSource":{"field":1,"kind":"oil","rate":0.01,"radius":0.5},
        "Transform":{"translation":{"x":3.0,"y":0.0,"z":3.0},"rotation":{"x":0.0,"y":0.0,"z":0.0,"w":1.0},"scale":{"x":1.0,"y":1.0,"z":1.0}}}}"#;
    scene(&f, src)
}

fn flooded(threads: usize) -> Sim {
    let mut s = sim(&flood_scene());
    s.world.insert_resource(Jobs::with_threads(threads));
    engine_fluid::add(
        &mut s.world,
        None,
        "water",
        Region::Rect {
            x0: 0.0,
            z0: 0.0,
            x1: 4.0,
            z1: 12.0,
        },
        3_000_000,
    )
    .unwrap();
    s
}

#[test]
fn hashes_match_on_any_thread_count_and_after_save_and_load() {
    let (mut a, mut b) = (flooded(1), flooded(4));
    for _ in 0..300 {
        a.step();
        b.step();
    }
    assert_eq!(a.state_hash(), b.state_hash());
    // Save the scene at tick 300, load it, run on: the same as running straight on.
    let text = a.snapshot().to_text();
    let mut c = Sim::with_modules(&text, Some("test.scene.json"), 1, modules(), dir()).unwrap();
    c.world.insert_resource(Jobs::with_threads(2));
    for _ in 0..300 {
        a.step();
        c.step();
    }
    assert_eq!(a.snapshot().to_text(), c.snapshot().to_text());
}

#[test]
fn still_water_steps_no_chunks() {
    let f = field("", 128, 128, 250, 1, flat(), "Closed");
    let mut s = sim(&scene(&f, ""));
    engine_fluid::fill_level(&mut s.world, None, "water", Region::All, 0.5).unwrap();
    s.step();
    let sum = summary(&s.world, None).unwrap();
    assert_eq!((sum.wet, sum.stepped, sum.awake), (128 * 128, 16, 0), "{sum:?}");
    s.step();
    assert_eq!(summary(&s.world, None).unwrap().stepped, 0);
    // A splash wakes only the chunks round it.
    engine_fluid::add(
        &mut s.world,
        None,
        "water",
        Region::Circle {
            x: 4.0,
            z: 4.0,
            r: 0.3,
        },
        50_000,
    )
    .unwrap();
    s.step();
    let sum = summary(&s.world, None).unwrap();
    assert!(sum.stepped > 0 && sum.stepped <= 4, "{sum:?}");
}

#[test]
fn a_scene_without_a_field_gets_nothing() {
    let mut s = sim(r#"{"format":"marionette.scene","version":1,"entities":[{"id":1,"components":{}}]}"#);
    s.step();
    assert!(s.world.get_resource::<engine_fluid::FluidLedger>().is_none());
    assert!(engine_fluid::fields(&s.world).is_empty());
}

#[test]
fn a_bad_types_file_is_refused_with_its_code() {
    let f = field("bad.fluids.json", 4, 4, 250, 1, flat(), "Closed");
    let err = Sim::with_modules(&scene(&f, ""), Some("t.scene.json"), 1, modules(), dir())
        .err()
        .unwrap();
    let text = format!("{err:?}");
    assert!(
        text.contains("fluid.types") && text.contains("bad.fluids.json"),
        "{text}"
    );
}

/// The fluid-valley example with momentum carried (PHY-13): the flood runs down the valley
/// and up the far end, and the water never stands above the reservoir it was let out of
/// (3.4 m). The far end's run-up peaks near tick 1,300; 4,000 ticks keep the debug test
/// short (decision 0468 records a 20,000-tick release run). Counting both pipes of a face
/// at full speed ran it up to 4.9 m.
#[test]
fn the_valley_flood_never_rises_above_its_reservoir() {
    let root = PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/../../examples"));
    let text = std::fs::read_to_string(root.join("fluid-valley.scene.json")).unwrap();
    let mut s = Sim::with_modules(&text, Some("fluid-valley.scene.json"), 1, modules(), root).unwrap();
    let mut top = 0.0f32;
    for t in 0..4_000 {
        s.step();
        if t % 50 == 0 {
            for z in 0..128 {
                for x in 0..64 {
                    let (px, pz) = (0.5 * x as f32 + 0.25, 0.5 * z as f32 + 0.25);
                    if let Some(p) = engine_fluid::sample(&s.world, None, px, pz)
                        && p.depth > 0.01
                    {
                        top = top.max(p.surface);
                    }
                }
            }
        }
    }
    println!("highest surface {top} m");
    assert!(top <= 3.45, "the flood stood at {top} m");
    assert!(conserved(&s));
}

/// 96 x 96 cells of 1 m (3 x 3 chunks): a column of water in the middle chunk by its +X
/// edge runs into the dry chunk beside it and on, while a pond rests in a corner chunk.
fn spill(always: bool) -> Sim {
    let mut s = sim(&scene(&field("", 96, 96, 1000, 1, flat(), "Closed"), ""));
    engine_fluid::set_always_awake(&mut s.world, always);
    let rect = |x0: f32, z0: f32, x1: f32, z1: f32| Region::Rect { x0, z0, x1, z1 };
    engine_fluid::fill_level(&mut s.world, None, "water", rect(56.0, 40.0, 64.0, 56.0), 1.5).unwrap();
    engine_fluid::fill_level(&mut s.world, None, "water", rect(4.0, 4.0, 12.0, 12.0), 0.2).unwrap();
    s
}

#[test]
fn skipping_dry_neighbour_chunks_gives_the_same_bytes_as_stepping_every_chunk() {
    let (mut a, mut b) = (spill(false), spill(true));
    let text = |s: &mut Sim| {
        let t = s.snapshot().to_text();
        let i = t.find("\"chunks\"").unwrap_or(0);
        let j = t.find("\"edges\"").unwrap_or(t.len());
        t[i..j].to_string()
    };
    let mut fewer = false;
    for t in 0..1500 {
        a.step();
        b.step();
        // Early on the water has not reached the dry chunks round the middle one: they are
        // left out (all nine would be stepped before).
        if t < 5 {
            fewer |= summary(&a.world, None).unwrap().stepped < 9;
        }
        if t % 100 == 0 || t == 1499 {
            assert_eq!(text(&mut a), text(&mut b), "tick {t}");
        }
    }
    assert!(fewer, "dry neighbour chunks were stepped");
    // The water crossed into the chunk beside it, and on to the far edge.
    let depth = |x: f32, z: f32| engine_fluid::sample(&a.world, None, x, z).map_or(0.0, |p| p.depth);
    assert!(depth(70.0, 48.0) > 0.0 && depth(94.0, 48.0) > 0.0);
    assert!(conserved(&a));
}

/// Pools poured here and there on a wide field: the chunks awake lie in a few strips of a
/// step's pieces, which are cut down to them (only the awake chunks' cells are copied in and
/// out). The bytes are pinned from before that cut and match on 1 and 4 threads.
fn scattered_pools(threads: usize, ticks: u32) -> Sim {
    let mut s = sim(&scene(
        &field("water.fluids.json", 256, 256, 4000, 2, flat(), "Closed"),
        "",
    ));
    s.world.insert_resource(Jobs::with_threads(threads));
    let spots = [
        (100.0, 100.0),
        (450.0, 300.0),
        (750.0, 550.0),
        (150.0, 850.0),
        (900.0, 950.0),
    ];
    for t in 0..ticks {
        if t % 2 == 0 {
            for &(x, z) in &spots {
                engine_fluid::add(
                    &mut s.world,
                    None,
                    "water",
                    Region::Circle { x, z, r: 6.0 },
                    20_000,
                )
                .unwrap();
            }
        }
        s.step();
    }
    s
}

#[test]
fn scattered_pools_on_a_wide_field_step_as_before_on_any_thread_count() {
    let (mut a, mut b) = (scattered_pools(1, 120), scattered_pools(4, 120));
    assert!(summary(&a.world, None).unwrap().awake < 16);
    assert!(conserved(&a));
    assert_eq!(a.state_hash(), b.state_hash());
    assert_eq!(
        a.state_hash(),
        "b29ae95d6a98feda1423081eb13db39d85cdb0d7657838753d42235131cbad70"
    );
}

/// Release only (`cargo test --release -p engine-fluid --test fluid -- --ignored`): the step
/// of a 512 x 512 field of 4 m cells (256 chunks) with a few pools awake.
#[test]
#[ignore]
fn a_few_awake_chunks_on_a_wide_field_cost() {
    for layers in [1u32, 2] {
        let mut s = sim(&scene(
            &field("water.fluids.json", 512, 512, 4000, layers, flat(), "Closed"),
            "",
        ));
        let spots = [
            (200.0, 200.0),
            (900.0, 600.0),
            (1500.0, 1100.0),
            (300.0, 1700.0),
            (1800.0, 1900.0),
        ];
        let (mut ms, mut n, mut awake) = (0.0, 0, 0);
        for t in 0..400 {
            if t % 2 == 0 {
                for &(x, z) in &spots {
                    engine_fluid::add(
                        &mut s.world,
                        None,
                        "water",
                        Region::Circle { x, z, r: 6.0 },
                        20_000,
                    )
                    .unwrap();
                }
            }
            let t0 = std::time::Instant::now();
            s.step();
            if t >= 100 {
                ms += t0.elapsed().as_secs_f64() * 1000.0;
                n += 1;
                awake += summary(&s.world, None).unwrap().awake;
            }
        }
        println!(
            "{layers} layer(s): {:.3} ms a step, {:.1} of 256 chunks awake",
            ms / f64::from(n),
            awake as f64 / f64::from(n)
        );
    }
}

/// The field's entity (scene id 1).
fn field_entity(s: &mut Sim) -> bevy_ecs::entity::Entity {
    let mut q = s
        .world
        .query::<(bevy_ecs::entity::Entity, &engine_core::scene::SceneId)>();
    q.iter(&s.world)
        .find(|(_, id)| id.0 == 1)
        .map(|(e, _)| e)
        .unwrap()
}

fn depth_at(s: &Sim, x: f32, z: f32) -> f32 {
    engine_fluid::sample(&s.world, None, x, z).map_or(0.0, |p| p.depth)
}

/// Decision 0894: under `FluidRest` water poured in stays where it was put and edits and
/// samples work; once the marker is off what changed steps, as if poured then.
#[test]
fn a_resting_field_holds_its_water_and_steps_what_changed_once_lifted() {
    let base = field("water.fluids.json", 64, 64, 1000, 1, flat(), "Closed");
    let pour = Region::Circle {
        x: 32.0,
        z: 32.0,
        r: 3.0,
    };
    let mut a = sim(&scene(
        &base.replace("\"chunks\":[]", "\"chunks\":[]},\"FluidRest\":{"),
        "",
    ));
    engine_fluid::add(&mut a.world, None, "water", pour, 30_000_000).unwrap();
    let held = depth_at(&a, 32.0, 32.0);
    for _ in 0..200 {
        a.step();
    }
    assert!(held > 0.5);
    assert_eq!(depth_at(&a, 32.0, 32.0), held, "the water did not move");
    assert_eq!(depth_at(&a, 40.0, 32.0), 0.0);
    assert!(conserved(&a));
    // An edit while resting: taken in, and still held.
    engine_fluid::add(
        &mut a.world,
        None,
        "water",
        Region::Circle {
            x: 10.0,
            z: 10.0,
            r: 2.0,
        },
        5_000_000,
    )
    .unwrap();
    a.step();
    assert!(depth_at(&a, 10.0, 10.0) > 0.2);
    // A scene saved while resting loads resting, with the same bytes.
    let text = a.snapshot().to_text();
    assert!(text.contains("FluidRest"));
    let mut c = sim(&text);
    for _ in 0..50 {
        a.step();
        c.step();
    }
    assert_eq!(a.snapshot().to_text(), c.snapshot().to_text());
    // Lifted: the pools spread, the same as pools poured into a field that never rested.
    let e = field_entity(&mut a);
    a.world.entity_mut(e).remove::<engine_fluid::FluidRest>();
    let mut b = sim(&scene(&base, ""));
    engine_fluid::add(&mut b.world, None, "water", pour, 30_000_000).unwrap();
    engine_fluid::add(
        &mut b.world,
        None,
        "water",
        Region::Circle {
            x: 10.0,
            z: 10.0,
            r: 2.0,
        },
        5_000_000,
    )
    .unwrap();
    for _ in 0..300 {
        a.step();
        b.step();
    }
    assert!(depth_at(&a, 40.0, 32.0) > 0.0, "the pool spread once lifted");
    assert!(conserved(&a));
    let (sa, sb) = (a.snapshot().to_text(), b.snapshot().to_text());
    let chunks = |t: &str| t[t.find("\"chunks\"").unwrap()..t.find("\"edges\"").unwrap()].to_string();
    assert_eq!(chunks(&sa), chunks(&sb));
}
