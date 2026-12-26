//! Calm bodies (package WLD-23, decision 0802): a bulk trade with `calm` lays rain and
//! evaporation over water at rest as one even change per lake, so it stays asleep; separate
//! lakes keep their own water, a lake that joins or splits between trades is found again,
//! a shallow edge dries first, a sea over all six faces of a round world rises evenly, and
//! every cubic centimetre is booked.

use engine_core::Sim;
use engine_core::module::BulkGrid;
use engine_fluid::{Region, bulk_trade, summary};
use std::path::PathBuf;
use std::sync::Arc;

fn modules() -> engine_core::Modules {
    Arc::new(vec![
        Box::new(engine_fluid::FluidModule) as Box<dyn engine_core::Module>
    ])
}

fn sim(text: &str) -> Sim {
    let dir = PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/data"));
    Sim::with_modules(text, Some("test.scene.json"), 1, modules(), dir).unwrap()
}

fn at(x: f32, y: f32, z: f32) -> String {
    format!(
        r#""Transform":{{"translation":{{"x":{x},"y":{y},"z":{z}}},"rotation":{{"x":0.0,"y":0.0,"z":0.0,"w":1.0}},"scale":{{"x":1.0,"y":1.0,"z":1.0}}}}"#
    )
}

/// 32 x 32 cells of 1 m (one chunk), closed, every tick, filled to 0.1 m, with a 2 m wall
/// whose top is 0.11 m down the middle (entity 2) and a 4 m shelf whose top is 0.08 m in the
/// right lake's far corner (entity 3), at rest.
fn two_lakes() -> Sim {
    let text = format!(
        r#"{{"format":"marionette.scene","version":1,"entities":[
        {{"id":1,"components":{{"FluidField":{{"types":"","cells":{{"x":32,"z":32}},"cell_mm":1000,
          "layers":1,"ground":{{"Flat":{{"height":0.0}}}},"edges":"Closed","every":1,"chunks":[]}}}}}},
        {{"id":2,"components":{{"FluidBlock":{{"size":{{"x":2.0,"y":0.22,"z":32.0}}}},{}}}}},
        {{"id":3,"components":{{"FluidBlock":{{"size":{{"x":4.0,"y":0.16,"z":4.0}}}},{}}}}}]}}"#,
        at(16.0, 0.0, 16.0),
        at(30.0, 0.0, 30.0)
    );
    let mut s = sim(&text);
    engine_fluid::fill_level(&mut s.world, None, "water", Region::All, 0.1).unwrap();
    sleep(&mut s);
    s
}

/// Steps until no chunk is awake (at most 20,000 ticks).
fn sleep(s: &mut Sim) {
    for _ in 0..20_000 {
        s.step();
        if summary(&s.world, None).unwrap().awake == 0 {
            return;
        }
    }
    panic!("the water never came to rest");
}

fn water(s: &Sim, r: Region) -> u64 {
    engine_fluid::volume(&s.world, None, r, Some("water"))
        .unwrap()
        .iter()
        .map(|t| t.1)
        .sum()
}

fn left() -> Region {
    Region::Rect {
        x0: 0.0,
        z0: 0.0,
        x1: 14.9,
        z1: 32.0,
    }
}

fn right() -> Region {
    Region::Rect {
        x0: 17.1,
        z0: 0.0,
        x1: 32.0,
        z1: 32.0,
    }
}

/// Four bulk cells of 8 m along X over the first 8 m of Z: the first lies on the left
/// lake only, the last on the right lake only, the second takes in the wall's left half.
fn strip(calm: bool) -> BulkGrid {
    BulkGrid {
        origin: [0, 0],
        cell_m: 8,
        n: [4, 1],
        faces: 0,
        calm,
    }
}

/// One lake's surface, cm2.
const LAKE_CM2: u64 = 15 * 32 * 10_000;

fn trade(s: &mut Sim, g: &BulkGrid, take: &[u64], give: &[u64]) -> Vec<[u64; 2]> {
    let mut out = Vec::new();
    bulk_trade(&mut s.world, None, "", g, take, give, &mut out).unwrap();
    out
}

/// The spread of the water's surface over cells deeper than 0.1 m whose centres are in
/// `x0..x1` by `0..z1` metres, `l` metres apart, in micrometres (an even change keeps it).
fn spread(s: &Sim, (x0, x1, z1, l): (f32, f32, f32, f32)) -> f32 {
    let (mut lo, mut hi) = (f32::MAX, f32::MIN);
    let mut z = l / 2.0;
    while z < z1 {
        let mut x = x0 + l / 2.0;
        while x < x1 {
            if let Some(p) = engine_fluid::sample(&s.world, None, x, z)
                && p.depth > 0.05
            {
                lo = lo.min(p.surface);
                hi = hi.max(p.surface);
            }
            x += l;
        }
        z += l;
    }
    (hi - lo) * 1e6
}

#[test]
fn rain_on_calm_lakes_stays_with_each_lake_and_wakes_nothing() {
    let mut s = two_lakes();
    let (l0, r0) = (water(&s, left()), water(&s, right()));
    let deep = (0.0, 15.0, 32.0, 1.0);
    let before = spread(&s, deep);
    let out = trade(&mut s, &strip(true), &[0, 0, 0, 300_000], &[1_234_567, 0, 0, 0]);
    assert_eq!(out, vec![[0, 1_234_567], [0, 0], [0, 0], [300_000, 0]]);
    assert_eq!(summary(&s.world, None).unwrap().awake, 0, "still asleep");
    assert_eq!(
        water(&s, left()),
        l0 + 1_234_567,
        "the rain spread over the whole left lake"
    );
    assert_eq!(water(&s, right()), r0 - 300_000);
    let after = spread(&s, deep);
    assert!(after <= before + 1.0, "evenly: {before} um then {after} um");
    assert!(summary(&s.world, None).unwrap().conserved);
    // Without `calm` the same rain wakes the lake.
    trade(&mut s, &strip(false), &[0; 4], &[1_234_567, 0, 0, 0]);
    assert!(summary(&s.world, None).unwrap().awake > 0);
}

#[test]
fn lakes_that_join_and_split_between_trades_lose_nothing_and_count_nothing_twice() {
    let mut s = two_lakes();
    let all = water(&s, Region::All);
    let wall = Region::Rect {
        x0: 15.1,
        z0: 0.0,
        x1: 16.9,
        z1: 32.0,
    };
    let g = strip(true);
    let (mut given, mut taken) = (0u64, 0u64);
    let mut book = |out: &[[u64; 2]]| {
        for [t, gv] in out {
            taken += t;
            given += gv;
        }
    };
    // 2 cm on each lake lifts both over the wall: their shores wake and they run together.
    let out = trade(&mut s, &g, &[0; 4], &[2 * LAKE_CM2, 0, 0, 2 * LAKE_CM2]);
    book(&out);
    assert!(summary(&s.world, None).unwrap().awake > 0, "the shores woke");
    sleep(&mut s);
    assert!(water(&s, wall) > 0, "one lake over the wall");
    // Rain on the left now raises both sides, and still wakes nothing.
    let (l0, r0) = (water(&s, left()), water(&s, right()));
    let out = trade(&mut s, &g, &[0; 4], &[4_000_000, 0, 0, 0]);
    book(&out);
    assert_eq!(summary(&s.world, None).unwrap().awake, 0);
    let (l1, r1) = (water(&s, left()), water(&s, right()));
    assert!(
        r1 > r0 && l1 > l0,
        "one lake rose on both sides: {l0}->{l1}, {r0}->{r1}"
    );
    // 3 cm off the joined lake: the water over the wall, its shallowest part, dries first and
    // the lakes part again, at rest.
    let out = trade(&mut s, &g, &[3 * LAKE_CM2, 0, 0, 3 * LAKE_CM2], &[0; 4]);
    book(&out);
    assert_eq!(out[0][0] + out[3][0], 6 * LAKE_CM2, "all of it was there to take");
    assert_eq!(water(&s, wall), 0);
    assert_eq!(summary(&s.world, None).unwrap().awake, 0);
    // Split again: the left's rain stays left.
    let r2 = water(&s, right());
    let out = trade(&mut s, &g, &[0; 4], &[777_777, 0, 0, 0]);
    book(&out);
    assert_eq!(water(&s, right()), r2);
    assert_eq!(summary(&s.world, None).unwrap().awake, 0);
    assert_eq!(
        water(&s, Region::All),
        all + given - taken,
        "nothing lost, nothing twice"
    );
    assert!(summary(&s.world, None).unwrap().conserved);
}

#[test]
fn evaporation_dries_a_shallow_edge_first_and_takes_exactly_what_it_asked() {
    let mut s = two_lakes();
    // The shelf holds 2 cm over 4 x 4 cells.
    let shelf = Region::Rect {
        x0: 28.5,
        z0: 28.5,
        x1: 31.5,
        z1: 31.5,
    };
    let on_shelf = water(&s, shelf);
    assert!(on_shelf > 0 && on_shelf < 16 * 30_000, "{on_shelf}");
    let r0 = water(&s, right());
    // 3 cm over the whole right lake: more than the shelf holds.
    let want = 3 * LAKE_CM2;
    let out = trade(&mut s, &strip(true), &[0, 0, 0, want], &[0; 4]);
    assert_eq!(out[3], [want, 0]);
    assert_eq!(water(&s, right()), r0 - want);
    assert_eq!(water(&s, shelf), 0, "the shelf ran dry");
    assert_eq!(summary(&s.world, None).unwrap().awake, 0);
    assert!(summary(&s.world, None).unwrap().conserved);
    // A take larger than the lake reports what was there.
    let rest = water(&s, right());
    let out = trade(&mut s, &strip(true), &[0, 0, 0, rest + 5], &[0; 4]);
    assert_eq!(out[3], [rest, 0]);
    assert_eq!(water(&s, right()), 0);
    assert!(summary(&s.world, None).unwrap().conserved);
}

#[test]
fn a_sea_over_all_six_faces_rises_evenly_and_sleeps() {
    // Radius 100 m: faces of 16 cells of 9,817 mm (157.07 m, the quarter circle's 157.08).
    let text = r#"{"format":"marionette.scene","version":1,"entities":[
        {"id":1,"components":{"RoundWorld":{"radius_m":100.0,"face_cells":16},
          "FluidField":{"types":"","cells":{"x":96,"z":16},"cell_mm":9817,"layers":1,
          "ground":{"Flat":{"height":0.0}},"edges":"Closed","every":1,"chunks":[]}}}]}"#;
    let mut s = sim(text);
    engine_fluid::fill_level(&mut s.world, None, "water", Region::All, 1.0).unwrap();
    sleep(&mut s);
    let all = water(&s, Region::All);
    let side = 16.0 * 9.817;
    let sea = (0.0, 6.0 * side, side, 9.817);
    let before = spread(&s, sea);
    let g = BulkGrid {
        origin: [0, 0],
        cell_m: 0,
        n: [12, 2],
        faces: 2,
        calm: true,
    };
    // Rain on one weather cell of face 0 and evaporation from one of face 5.
    let mut give = vec![0; 24];
    let mut take = vec![0; 24];
    give[0] = 5_000_000;
    take[23] = 1_000_000;
    let out = trade(&mut s, &g, &take, &give);
    assert_eq!(out[0], [0, 5_000_000]);
    assert_eq!(out[23], [1_000_000, 0]);
    assert_eq!(summary(&s.world, None).unwrap().awake, 0, "the sea sleeps");
    assert_eq!(water(&s, Region::All), all + 4_000_000);
    let after = spread(&s, sea);
    assert!(
        after <= before + 1.0,
        "evenly over every face: {before} um then {after} um"
    );
    for _ in 0..200 {
        s.step();
    }
    assert_eq!(summary(&s.world, None).unwrap().stepped, 0);
}

#[test]
fn bodies_kept_between_trades_match_a_fresh_search_beside_moving_water_and_fine_tiles() {
    // A 96 x 64 m lake (six chunks) with a source pouring into one corner and a moving focus
    // opening and closing fine tiles: the trades keep the bodies and rebuild only touched
    // chunks; a debug build checks each against a whole search. Everything stays counted.
    let src = format!(
        r#"{{"id":2,"components":{{"FluidSource":{{"field":1,"kind":"water","rate":0.05,"radius":1.0}},{}}}}},
        {{"id":3,"components":{{"FluidFocus":{{"field":1,"radius":3.0}},{}}}}}"#,
        at(4.0, 0.0, 4.0),
        at(80.0, 0.0, 40.0)
    );
    let text = format!(
        r#"{{"format":"marionette.scene","version":1,"entities":[
        {{"id":1,"components":{{"FluidField":{{"types":"","cells":{{"x":96,"z":64}},"cell_mm":1000,
          "layers":1,"ground":{{"Flat":{{"height":0.0}}}},"edges":"Closed","every":1,"chunks":[]}},
          "FluidFine":{{"ratio":2,"tile_cells":8,"radius":4.0,"keep_ticks":10,"tiles":[]}}}}}},{src}]}}"#
    );
    let mut s = sim(&text);
    engine_fluid::fill_level(&mut s.world, None, "water", Region::All, 0.2).unwrap();
    let g = BulkGrid {
        origin: [0, 0],
        cell_m: 16,
        n: [6, 4],
        faces: 0,
        calm: true,
    };
    let mut q = s
        .world
        .query::<(&engine_core::scene::SceneId, &mut engine_core::spatial::Transform)>();
    for round in 0..40u64 {
        for _ in 0..5 {
            s.step();
        }
        // The focus walks along the lake, so tiles open and close.
        for (id, mut t) in q.iter_mut(&mut s.world) {
            if id.0 == 3 {
                t.translation.x = 20.0 + (round % 10) as f32 * 6.0;
            }
        }
        let mut give = vec![0u64; 24];
        let mut take = vec![0u64; 24];
        give[(round % 24) as usize] = 200_000 + round * 1_000;
        take[((round * 7) % 24) as usize] = 150_000;
        trade(&mut s, &g, &take, &give);
        assert!(summary(&s.world, None).unwrap().conserved, "round {round}");
    }
}
