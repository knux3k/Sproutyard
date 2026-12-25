//! A field stepped in bands (decision 0863): with `FluidBands` the coarse step is cut into
//! `every` bands of chunk rows and one steps each tick. Water stays exactly counted through
//! the band edges; a dam break across them runs as the whole step does; a still sea stays
//! level and asleep; a long low wave shows no step at the band edges seen from above; the
//! same bytes on any thread count and after a save in the middle of a cycle.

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

/// A field of `x` by `z` cells of `cell_mm`, stepped every `every` ticks, in bands or not.
fn sim(types: &str, x: u32, z: u32, cell_mm: u32, every: u32, bands: bool) -> Sim {
    let extra = if bands { r#","FluidBands":{}"# } else { "" };
    let text = format!(
        r#"{{"format":"marionette.scene","version":1,"entities":[{{"id":1,"components":{{"FluidField":{{"types":"{types}","cells":{{"x":{x},"z":{z}}},"cell_mm":{cell_mm},"layers":1,"ground":{{"Flat":{{"height":0.0}}}},"edges":"Closed","every":{every},"chunks":[]}}{extra}}}}}]}}"#
    );
    Sim::with_modules(&text, Some("test.scene.json"), 1, modules(), dir()).unwrap()
}

fn stored(s: &Sim) -> u64 {
    let sum = summary(&s.world, None).unwrap();
    assert!(sum.conserved, "{sum:?}");
    sum.types.iter().map(|t| t.stored).sum()
}

fn depth(s: &Sim, x: f32, z: f32) -> f32 {
    engine_fluid::sample(&s.world, None, x, z).map_or(0.0, |p| p.depth)
}

/// A dam break along the rows, across every band edge: 4 cells wide, 400 rows of 0.5 m (13
/// chunk rows, so four bands of three or four), 100 m of water 0.5 m deep behind the dam.
fn dam(bands: bool) -> Sim {
    let mut s = sim("inviscid.fluids.json", 4, 400, 500, 4, bands);
    let rect = Region::Rect {
        x0: 0.0,
        z0: 0.0,
        x1: 2.0,
        z1: 100.0,
    };
    engine_fluid::fill_level(&mut s.world, None, "water", rect, 0.5).unwrap();
    s
}

/// The front (first row from the dam under 10 % of the depth), metres past the dam, and
/// the water past the dam, m2 of the section.
fn front_and_passed(s: &Sim) -> (f32, f32) {
    let mut front = 100.0;
    while depth(s, 1.0, front + 0.25) >= 0.05 {
        front += 0.5;
    }
    let passed = (0..200)
        .map(|i| depth(s, 1.0, 100.0 + 0.5 * i as f32 + 0.25) * 0.5)
        .sum();
    (front - 100.0, passed)
}

#[test]
fn a_dam_break_across_the_bands_keeps_every_cm3_and_runs_like_the_whole_step() {
    let (mut a, mut b) = (dam(false), dam(true));
    let total = stored(&a);
    assert_eq!(stored(&b), total);
    let mut seen = Vec::new();
    for t in 1..=480 {
        a.step();
        b.step();
        assert_eq!(stored(&b), total, "tick {t}");
        if t % 120 == 0 {
            seen.push((t, front_and_passed(&a), front_and_passed(&b)));
        }
    }
    println!("(tick, (front m, passed m2) whole, in bands): {seen:?}");
    for (_, (fa, pa), (fb, pb)) in &seen {
        assert!((fa - fb).abs() <= 0.1 * fa.max(1.0), "front: {seen:?}");
        assert!((pa - pb).abs() <= 0.1 * pa, "passed: {seen:?}");
    }
}

/// 8 cells wide, 256 rows of 2 m (eight chunk rows, two a band), 4 m deep.
fn sea(bands: bool) -> Sim {
    let mut s = sim("", 8, 256, 2000, 4, bands);
    engine_fluid::fill_level(&mut s.world, None, "water", Region::All, 4.0).unwrap();
    s
}

#[test]
fn a_still_sea_stays_level_and_falls_asleep() {
    let mut s = sea(true);
    for _ in 0..240 {
        s.step();
    }
    let sum = summary(&s.world, None).unwrap();
    assert_eq!(sum.stepped, 0, "{sum:?}");
    assert_eq!(sum.awake, 0, "{sum:?}");
    for z in 0..256 {
        let d = depth(&s, 8.0, z as f32 * 2.0 + 1.0);
        assert!((d - 4.0).abs() < 1e-4, "row {z}: {d}");
    }
}

/// The surface along the middle column, one sample a row.
fn profile(s: &Sim) -> Vec<f32> {
    (0..256)
        .map(|z| {
            engine_fluid::sample(&s.world, None, 8.0, z as f32 * 2.0 + 1.0).map_or(f32::NAN, |p| p.surface)
        })
        .collect()
}

#[test]
fn a_long_low_wave_shows_no_step_at_the_band_edges() {
    let (mut a, mut b) = (sea(false), sea(true));
    // A smooth hump 5 cm high and 64 m long (half a cosine) at the south end, let go.
    for s in [&mut a, &mut b] {
        for row in 0..32 {
            let level = 4.0 + 0.025 * (1.0 + (std::f32::consts::PI * row as f32 / 32.0).cos());
            let r = Region::Rect {
                x0: 0.0,
                z0: row as f32 * 2.0,
                x1: 16.0,
                z1: row as f32 * 2.0 + 2.0,
            };
            engine_fluid::fill_level(&mut s.world, None, "water", r, level).unwrap();
        }
    }
    let total = stored(&b);
    // Band edges at rows 64, 128 and 192.
    let edges = [64usize, 128, 192];
    // Seen from above a step at a band edge is a kink in the surface: a bend between three
    // rows (second difference). The whole step's own surface is not smooth either (the
    // model's ripples of a few millimetres under a moving wave), so a band edge must bend no
    // more than that.
    let bend = |p: &[f32], z: usize| (p[z + 1] - 2.0 * p[z] + p[z - 1]).abs();
    let (mut at_edges, mut whole, mut whole_edges, mut banded_inside) = (0.0f32, 0.0f32, 0.0f32, 0.0f32);
    for t in 1..=1200 {
        a.step();
        b.step();
        if t % 5 != 0 {
            continue;
        }
        assert_eq!(stored(&b), total);
        let (pa, pb) = (profile(&a), profile(&b));
        for z in 1..255 {
            whole = whole.max(bend(&pa, z));
            if edges.iter().any(|e| z == *e || z + 1 == *e) {
                at_edges = at_edges.max(bend(&pb, z));
                whole_edges = whole_edges.max(bend(&pa, z));
            } else {
                banded_inside = banded_inside.max(bend(&pb, z));
            }
        }
    }
    println!(
        "most bend at band edges {at_edges:.5} m (whole step there {whole_edges:.5}); inside bands {banded_inside:.5} m; anywhere in the whole step {whole:.5} m"
    );
    assert!(
        at_edges <= whole,
        "a kink at an edge: {at_edges} m against {whole} m"
    );
}

#[test]
fn the_same_bytes_on_any_thread_count_and_after_a_save_mid_cycle() {
    let (mut a, mut b) = (dam(true), dam(true));
    a.world.insert_resource(Jobs::with_threads(1));
    b.world.insert_resource(Jobs::with_threads(4));
    for _ in 0..121 {
        a.step();
        b.step();
    }
    assert_eq!(a.state_hash(), b.state_hash());
    // 121 is band 1 of 4: the save is in the middle of a cycle.
    let snap = a.save_state();
    let mut c = dam(true);
    c.restore(&snap).unwrap();
    assert_eq!(c.state_hash(), a.state_hash());
    for _ in 0..123 {
        a.step();
        c.step();
    }
    assert_eq!(a.state_hash(), c.state_hash());
}

/// With fine tiles open round a walking focus (PHY-9) the coarse grid in bands still keeps
/// every cm3: the seams between tiles and coarse cells take only what band cells send.
#[test]
fn fine_tiles_over_a_field_in_bands_keep_every_cm3() {
    let text = r#"{"format":"marionette.scene","version":1,"entities":[
        {"id":1,"components":{"FluidField":{"types":"","cells":{"x":32,"z":128},"cell_mm":2000,"layers":1,
          "ground":{"Flat":{"height":0.0}},"edges":"Closed","every":4,"chunks":[]},
          "FluidFine":{"ratio":8,"tile_cells":16,"radius":4.0,"keep_ticks":60,"tiles":[]},"FluidBands":{}}},
        {"id":10,"components":{"FluidFocus":{"field":1,"radius":6.0},
          "Transform":{"translation":{"x":30.0,"y":0.0,"z":60.0},"rotation":{"x":0.0,"y":0.0,"z":0.0,"w":1.0},"scale":{"x":1.0,"y":1.0,"z":1.0}}}}]}"#;
    let mut s = Sim::with_modules(text, Some("test.scene.json"), 1, modules(), dir()).unwrap();
    engine_fluid::fill_level(&mut s.world, None, "water", Region::All, 1.0).unwrap();
    let block = Region::Rect {
        x0: 0.0,
        z0: 0.0,
        x1: 64.0,
        z1: 40.0,
    };
    engine_fluid::fill_level(&mut s.world, None, "water", block, 3.0).unwrap();
    let total = stored(&s);
    for t in 0..600u32 {
        // The focus walks north across the band edges at rows 32, 64 and 96.
        let mut q = s
            .world
            .query::<(&engine_core::scene::SceneId, &mut engine_core::spatial::Transform)>();
        for (id, mut tr) in q.iter_mut(&mut s.world) {
            if id.0 == 10 {
                tr.translation.z = 40.0 + t as f32 * 0.3;
            }
        }
        s.step();
        assert_eq!(stored(&s), total, "tick {t}");
    }
    assert!(!summary(&s.world, None).unwrap().tiles.is_empty(), "tiles open");
}

/// A round world's field in bands (PHY-15): the strip's rows are cut into bands, and a face
/// edge links cells of different rows, so water crosses band edges there too: still exact.
#[test]
fn a_round_sea_in_bands_keeps_every_cm3() {
    const N: u32 = 128;
    let r = f64::from(N) / std::f64::consts::FRAC_PI_2;
    let text = format!(
        r#"{{"format":"marionette.scene","version":1,"entities":[{{"id":1,"components":{{"RoundWorld":{{"radius_m":{r},"face_cells":{N}}},"FluidField":{{"types":"","cells":{{"x":{x},"z":{N}}},"cell_mm":1000,"layers":1,"ground":{{"Flat":{{"height":0.0}}}},"edges":"Closed","every":4,"chunks":[]}},"FluidBands":{{}},"Transform":{{"translation":{{"x":0.0,"y":0.0,"z":0.0}},"rotation":{{"x":0.0,"y":0.0,"z":0.0,"w":1.0}},"scale":{{"x":1.0,"y":1.0,"z":1.0}}}}}}}}]}}"#,
        x = 6 * N
    );
    let mut s = Sim::with_modules(&text, Some("test.scene.json"), 1, modules(), dir()).unwrap();
    engine_fluid::fill_level(&mut s.world, None, "water", Region::All, 1.0).unwrap();
    // A raised square on face 0 that spills over its edges into every band.
    let hump = Region::Rect {
        x0: 40.0,
        z0: 40.0,
        x1: 128.0,
        z1: 128.0,
    };
    engine_fluid::fill_level(&mut s.world, None, "water", hump, 1.5).unwrap();
    let total = stored(&s);
    for t in 0..400 {
        s.step();
        assert_eq!(stored(&s), total, "tick {t}");
    }
    assert!(summary(&s.world, None).unwrap().stepped > 0, "still moving");
}

/// A sea of 64 x 160 cells of 2 m (five chunk rows: bands of one or two) in a gusty wind,
/// stepped every 4 ticks in bands.
fn windy_sea(threads: usize) -> Sim {
    let text = r#"{"format":"marionette.scene","version":1,"resources":{"Wind":{"direction":{"x":0.6,"y":0.0,"z":0.8},"strength":12.0,"gustiness":0.5}},"entities":[{"id":1,"components":{"FluidField":{"types":"water.fluids.json","cells":{"x":64,"z":160},"cell_mm":2000,"layers":1,"ground":{"Flat":{"height":0.0}},"edges":"Closed","every":4,"chunks":[]},"FluidBands":{}}}]}"#;
    let mut s = Sim::with_modules(text, Some("test.scene.json"), 1, modules(), dir()).unwrap();
    s.world.insert_resource(Jobs::with_threads(threads));
    engine_fluid::fill_level(&mut s.world, None, "water", Region::All, 1.0).unwrap();
    s
}

#[test]
fn a_gusty_sea_in_bands_reads_the_wind_band_by_band_with_the_same_bytes() {
    // Each tick only the stepping band reads the wind and wakes. Stepping every chunk every
    // tick (as the wind used to wake them) gives the same bytes, on any thread count.
    let (mut a, mut b) = (windy_sea(1), windy_sea(4));
    engine_fluid::set_always_awake(&mut b.world, true);
    for t in 0..403 {
        a.step();
        b.step();
        if t % 50 == 0 {
            assert_eq!(a.state_hash(), b.state_hash(), "tick {t}");
        }
    }
    assert_eq!(a.state_hash(), b.state_hash());
    // Saved in the middle of a cycle (tick 403: band 3 next) and restored: the same bytes on.
    let saved = a.save_state();
    let mut c = windy_sea(2);
    c.restore(&saved).unwrap();
    for _ in 0..200 {
        a.step();
        c.step();
    }
    assert_eq!(a.state_hash(), c.state_hash());
    stored(&a);
}
