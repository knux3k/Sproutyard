//! Fluid at two scales (decision 0481, package PHY-9): fine tiles open around foci inside a
//! coarse field; the ledger stays exact while a focus walks through a flood; a wave crosses
//! the seam about as fast as in a field fine everywhere; two foci share tiles; the same
//! bytes on any thread count and after save, load and continue.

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

fn at(x: f32, z: f32) -> String {
    format!(
        r#""Transform":{{"translation":{{"x":{x},"y":0.0,"z":{z}}},"rotation":{{"x":0.0,"y":0.0,"z":0.0,"w":1.0}},"scale":{{"x":1.0,"y":1.0,"z":1.0}}}}"#
    )
}

/// A field of `nx` x `nz` cells of `cell_mm`, stepped every `every` ticks, with fine tiles
/// (`ratio`, `tile` fine cells a side) when `ratio` > 0, and foci at `foci` (x, z, radius).
fn scene(
    nx: u32,
    nz: u32,
    cell_mm: u32,
    every: u32,
    ratio: u32,
    tile: u32,
    foci: &[(f32, f32, f32)],
) -> String {
    let fine = if ratio > 0 {
        format!(
            r#","FluidFine":{{"ratio":{ratio},"tile_cells":{tile},"radius":4.0,"keep_ticks":60,"tiles":[]}}"#
        )
    } else {
        String::new()
    };
    let mut ents = vec![format!(
        r#"{{"id":1,"components":{{"FluidField":{{"types":"","cells":{{"x":{nx},"z":{nz}}},"cell_mm":{cell_mm},"layers":1,
        "ground":{{"Flat":{{"height":0.0}}}},"edges":"Closed","every":{every},"chunks":[]}}{fine}}}}}"#
    )];
    for (i, (x, z, r)) in foci.iter().enumerate() {
        ents.push(format!(
            r#"{{"id":{},"components":{{"FluidFocus":{{"field":1,"radius":{r}}},{}}}}}"#,
            10 + i,
            at(*x, *z)
        ));
    }
    format!(
        r#"{{"format":"marionette.scene","version":1,"entities":[{}]}}"#,
        ents.join(",")
    )
}

fn move_focus(s: &mut Sim, id: u64, x: f32, z: f32) {
    let mut q = s
        .world
        .query::<(&engine_core::scene::SceneId, &mut engine_core::spatial::Transform)>();
    for (i, mut t) in q.iter_mut(&mut s.world) {
        if i.0 == id {
            t.translation.x = x;
            t.translation.z = z;
        }
    }
}

fn surface(s: &Sim, x: f32, z: f32) -> f32 {
    engine_fluid::sample(&s.world, None, x, z).map_or(f32::NAN, |p| p.surface)
}

fn conserved(s: &Sim) -> bool {
    summary(&s.world, None).unwrap().conserved
}

/// 64 x 32 m of 2 m cells, every 4 ticks, tiles of 16 cells of 0.25 m (4 m, 2 x 2 coarse),
/// a lake 1 m deep with a 3 m high block of water at its west end.
fn flood(foci: &[(f32, f32, f32)]) -> Sim {
    let mut s = sim(&scene(32, 16, 2000, 4, 8, 16, foci));
    engine_fluid::fill_level(&mut s.world, None, "water", Region::All, 1.0).unwrap();
    let block = Region::Rect {
        x0: 0.0,
        z0: 0.0,
        x1: 10.0,
        z1: 32.0,
    };
    engine_fluid::fill_level(&mut s.world, None, "water", block, 3.0).unwrap();
    s
}

#[test]
fn tiles_open_around_a_focus_and_close_after_it_leaves() {
    let mut s = flood(&[(30.0, 16.0, 3.0)]);
    s.step();
    let open = summary(&s.world, None).unwrap().tiles;
    assert!(!open.is_empty() && open.len() <= 9, "{open:?}");
    assert!(open.contains(&[7, 4]), "the tile under the focus: {open:?}");
    move_focus(&mut s, 10, 60.0, 4.0);
    for _ in 0..70 {
        s.step();
    }
    let later = summary(&s.world, None).unwrap().tiles;
    assert!(!later.contains(&[7, 4]), "closed after keep_ticks: {later:?}");
    assert!(later.contains(&[15, 1]), "{later:?}");
    assert!(conserved(&s));
}

/// A focus that keeps only its own tile (`FluidFocusKeep { m: 0 }`) lets the tiles another
/// focus opened beside it close once that one leaves; without it they stay (decision 0875).
#[test]
fn a_focus_that_keeps_only_its_own_tile_lets_its_neighbours_close() {
    for keep in [None, Some(0.0)] {
        let mut text = scene(32, 16, 2000, 4, 8, 16, &[(30.0, 18.0, 0.05), (30.0, 18.0, 3.0)]);
        if let Some(m) = keep {
            text = text.replacen(
                r#""FluidFocus":{"field":1,"radius":0.05}"#,
                &format!(r#""FluidFocus":{{"field":1,"radius":0.05}},"FluidFocusKeep":{{"m":{m}}}"#),
                1,
            );
        }
        let mut s = sim(&text);
        engine_fluid::fill_level(&mut s.world, None, "water", Region::All, 1.0).unwrap();
        s.step();
        let open = summary(&s.world, None).unwrap().tiles;
        assert!(
            open.len() > 1,
            "the wide focus opens the tiles round the held one: {open:?}"
        );
        // The wide focus leaves for the far corner.
        move_focus(&mut s, 11, 62.0, 2.0);
        for _ in 0..70 {
            s.step();
        }
        let later = summary(&s.world, None).unwrap().tiles;
        assert!(later.contains(&[7, 4]), "the held tile stays: {later:?}");
        let near = later
            .iter()
            .filter(|t| t[0].abs_diff(7) <= 1 && t[1].abs_diff(4) <= 1)
            .count();
        match keep {
            None => assert!(near > 1, "kept one tile side round the held tile: {later:?}"),
            Some(_) => assert_eq!(near, 1, "only the held tile stays: {later:?}"),
        }
        assert!(conserved(&s));
    }
}

#[test]
fn a_focus_walking_through_a_flood_keeps_the_ledger_exact() {
    let mut s = flood(&[(2.0, 2.0, 3.0)]);
    let ticks = if cfg!(debug_assertions) { 2_000 } else { 20_000 };
    let mut seen = std::collections::BTreeSet::new();
    for t in 0..ticks {
        // Round and round the field, 8 m/s, through the front.
        let a = t as f32 / 600.0;
        let (x, z) = (32.0 + 26.0 * a.cos(), 16.0 + 12.0 * a.sin());
        move_focus(&mut s, 10, x, z);
        s.step();
        for k in summary(&s.world, None).unwrap().tiles {
            seen.insert(k);
        }
        if t % 50 == 0 {
            assert!(conserved(&s), "tick {t}: {:?}", summary(&s.world, None));
        }
    }
    assert!(conserved(&s), "{:?}", summary(&s.world, None));
    println!("{} tiles opened over the walk", seen.len());
    assert!(seen.len() > 20);
}

/// The tick a rise of 2 cm first reaches world `x` (mid channel).
fn arrival(s: &mut Sim, x: f32, max: u64) -> u64 {
    let start = surface(s, x, 2.0);
    for t in 0..max {
        s.step();
        if surface(s, x, 2.0) > start + 0.02 {
            return t;
        }
    }
    max
}

#[test]
fn a_wave_crosses_the_seam_as_in_a_field_fine_everywhere() {
    // A channel 64 m long and 4 m wide, a still lake 1 m deep, 2 m of extra water over its
    // first 8 m. The probe at 40 m is inside a tile; the wave runs 32 m of coarse cells first.
    let fill = |s: &mut Sim| {
        engine_fluid::fill_level(&mut s.world, None, "water", Region::All, 1.0).unwrap();
        let block = Region::Rect {
            x0: 0.0,
            z0: 0.0,
            x1: 8.0,
            z1: 4.0,
        };
        engine_fluid::fill_level(&mut s.world, None, "water", block, 3.0).unwrap();
    };
    let mut two = sim(&scene(32, 2, 2000, 1, 8, 16, &[(40.0, 2.0, 6.0)]));
    fill(&mut two);
    let mut all = sim(&scene(256, 16, 250, 1, 0, 0, &[]));
    fill(&mut all);
    let (a, b) = (arrival(&mut two, 41.0, 2_000), arrival(&mut all, 41.0, 2_000));
    let tiles = summary(&two.world, None).unwrap().tiles;
    println!("wave at 41 m: tick {a} with tiles {tiles:?}, tick {b} fine everywhere");
    assert!(tiles.contains(&[10, 0]), "{tiles:?}");
    assert!((a as f64 - b as f64).abs() <= 0.1 * b as f64, "{a} vs {b}");
    assert!(conserved(&two));
}

#[test]
fn two_foci_share_their_tiles_and_water_crosses_between_tiles() {
    let mut s = sim(&scene(
        16,
        8,
        2000,
        4,
        8,
        16,
        &[(10.0, 6.0, 3.0), (14.0, 6.0, 3.0)],
    ));
    engine_fluid::fill_level(&mut s.world, None, "water", Region::All, 0.5).unwrap();
    s.step();
    let tiles = summary(&s.world, None).unwrap().tiles;
    let mut sorted = tiles.clone();
    sorted.dedup();
    assert_eq!(sorted, tiles, "no tile twice");
    assert!(
        tiles.contains(&[1, 1]) && tiles.contains(&[2, 1]) && tiles.contains(&[3, 1]),
        "{tiles:?}"
    );
    // A pile of water at 7.5 m, near the east side of tile 1 (4 to 8 m), spreads at fine
    // resolution into tile 2 (8 to 12 m).
    let next = Region::Rect {
        x0: 8.0,
        z0: 4.0,
        x1: 12.0,
        z1: 8.0,
    };
    let vol = |s: &Sim| engine_fluid::volume(&s.world, None, next, Some("water")).unwrap()[0].1;
    let before = vol(&s);
    let pile = Region::Circle {
        x: 7.5,
        z: 6.0,
        r: 0.4,
    };
    engine_fluid::add(&mut s.world, None, "water", pile, 400_000).unwrap();
    for _ in 0..240 {
        s.step();
    }
    let gained = vol(&s) - before;
    println!("tile 2 gained {gained} cm3 of the 400,000 added beside it");
    assert!(gained > 20_000, "{gained}");
    assert!(conserved(&s), "{:?}", summary(&s.world, None));
}

#[test]
fn a_still_lake_stays_level_across_the_seams() {
    let mut s = sim(&scene(16, 8, 2000, 4, 8, 16, &[(14.0, 8.0, 3.0)]));
    engine_fluid::fill_level(&mut s.world, None, "water", Region::All, 1.0).unwrap();
    for _ in 0..600 {
        s.step();
    }
    for (x, z) in [
        (1.0, 1.0),
        (13.0, 7.0),
        (14.1, 8.1),
        (15.9, 9.9),
        (17.0, 8.0),
        (31.0, 15.0),
    ] {
        let h = surface(&s, x, z);
        assert!((h - 1.0).abs() < 0.001, "surface at {x},{z} is {h}");
    }
    let sum = summary(&s.world, None).unwrap();
    assert_eq!(sum.stepped, 0, "the coarse grid sleeps: {sum:?}");
    assert_eq!(sum.fine_stepped, 0, "so do the tiles: {sum:?}");
    assert!(sum.conserved);
}

fn flooded(threads: usize) -> Sim {
    let mut s = flood(&[(14.0, 16.0, 6.0)]);
    s.world.insert_resource(Jobs::with_threads(threads));
    s
}

#[test]
fn hashes_match_on_any_thread_count_and_after_save_and_load() {
    let (mut a, mut b) = (flooded(1), flooded(4));
    for t in 0..300 {
        // The focus moves, so tiles open and close on the way.
        move_focus(&mut a, 10, 14.0 + t as f32 * 0.05, 16.0);
        move_focus(&mut b, 10, 14.0 + t as f32 * 0.05, 16.0);
        a.step();
        b.step();
    }
    assert_eq!(a.state_hash(), b.state_hash());
    let text = a.snapshot().to_text();
    let mut c = sim(&text);
    c.world.insert_resource(Jobs::with_threads(2));
    for _ in 0..300 {
        a.step();
        c.step();
    }
    assert_eq!(a.snapshot().to_text(), c.snapshot().to_text());
    assert!(conserved(&a));
}

/// Fine tiles stepping fewer than `PARALLEL_MIN_CELLS` cells in a tick step on the calling
/// thread, more on the pool (decision 0860): the same bytes on 1 and 4 threads on both sides.
#[test]
fn few_tiles_step_on_one_thread_and_many_on_the_pool_with_the_same_bytes() {
    // 128 x 128 m of 2 m cells, tiles of 16 cells of 0.25 m; a pond spilling at each focus.
    let run = |foci: &[(f32, f32, f32)], threads: usize| {
        let mut s = sim(&scene(64, 64, 2000, 4, 8, 16, foci));
        s.world.insert_resource(Jobs::with_threads(threads));
        engine_fluid::fill_level(&mut s.world, None, "water", Region::All, 0.3).unwrap();
        for f in foci {
            let block = Region::Rect {
                x0: f.0 - 2.0,
                z0: f.1 - 2.0,
                x1: f.0,
                z1: f.1 + 2.0,
            };
            engine_fluid::fill_level(&mut s.world, None, "water", block, 1.0).unwrap();
        }
        let mut most = 0;
        for _ in 0..40 {
            s.step();
            most = most.max(summary(&s.world, None).unwrap().fine_stepped);
        }
        (most, s.state_hash())
    };
    let few: Vec<(f32, f32, f32)> = vec![(20.0, 20.0, 1.5), (60.0, 20.0, 1.5)];
    let many: Vec<(f32, f32, f32)> = (0..24)
        .map(|i| (10.0 + (i % 8) as f32 * 14.0, 10.0 + (i / 8) as f32 * 14.0, 1.5))
        .collect();
    let (cells_few, a1) = run(&few, 1);
    let (_, a4) = run(&few, 4);
    let (cells_many, b1) = run(&many, 1);
    let (_, b4) = run(&many, 4);
    let min = engine_fluid::fine::PARALLEL_MIN_CELLS;
    assert!(cells_few > 0 && cells_few < min, "few: {cells_few}");
    assert!(cells_many >= min, "many: {cells_many}");
    assert_eq!(a1, a4, "below the line");
    assert_eq!(b1, b4, "above the line");
}

/// A save made with fine tiles open loads with the hash it was saved with, before any tick
/// (decision 0862). Netplay sends a late joiner `Sim::save_state` bytes and compares hashes
/// from the tick it joins; a rollback returns to a checkpoint and compares too.
#[test]
fn a_restored_save_with_open_tiles_has_the_hash_it_was_saved_with() {
    let mut a = flooded(1);
    for t in 0..120 {
        move_focus(&mut a, 10, 14.0 + t as f32 * 0.05, 16.0);
        a.step();
    }
    assert!(
        !summary(&a.world, None).unwrap().tiles.is_empty(),
        "tiles are open"
    );
    let saved = a.state_hash();
    let snap = a.save_state();
    let back = a.checkpoint();
    let mut c = flooded(1);
    c.restore(&snap).unwrap();
    assert_eq!(c.state_hash(), saved, "right after the load");
    a.step();
    c.step();
    assert_eq!(c.state_hash(), a.state_hash(), "one tick on");
    for _ in 0..5 {
        a.step();
    }
    a.rewind(&back).unwrap();
    assert_eq!(a.state_hash(), saved, "right after a rollback");
}

/// A lake over sloping ground with a tile at its shore: fine cells hold whole cubic
/// centimetres, so fine water at rest over a slope stands a few hundredths of a millimetre
/// off level, and the coarse grid used to read that as a head across the seam and keep a
/// current going round the tile for ever (decision 0896). Seam faces now count heads as
/// level up to the fine tiles' own threshold, so the lake settles and both scales sleep.
#[test]
fn a_lake_over_a_slope_settles_and_its_tiles_sleep() {
    // 32 x 8 cells of 2 m; the ground climbs from 0 to 4 m along x (slope.png, 128 x 8).
    let text = scene(32, 8, 2000, 4, 8, 16, &[(30.0, 8.0, 0.05)]).replace(
        r#""ground":{"Flat":{"height":0.0}}"#,
        r#""ground":{"Image":{"image":"slope.png","low":0.0,"high":4.0}}"#,
    );
    let mut s = sim(&text);
    engine_fluid::fill_level(&mut s.world, None, "water", Region::All, 2.0).unwrap();
    let mut slept = None;
    for t in 1..=12_000u32 {
        s.step();
        let m = summary(&s.world, None).unwrap();
        assert!(!m.tiles.is_empty(), "the focus keeps its tile open");
        if m.awake == 0 && m.fine_stepped == 0 {
            slept = Some(t);
            break;
        }
    }
    assert!(conserved(&s));
    let t = slept.expect("the lake and its tiles fall asleep");
    // 6,750 ticks when written; before the seam's dead band they never slept.
    assert!(t < 10_000, "slept after {t} ticks");
}
