//! Water depth and bridges on a walking area (`NavWater`, `NavDeck`, decision 0951), over a sea
//! made of numbers that fills the core fluid seam the way the fluid module does.
//!
//! The timing is run by hand in release:
//! `cargo test --release -p engine-nav --test water -- --ignored --nocapture`

use bevy_ecs::prelude::*;
use engine_core::builtin::SimClock;
use engine_core::module::{CrowdFilter, CrowdTarget, FluidAccess};
use engine_core::scene::SceneId;
use engine_core::spatial::{Quat, Transform};
use engine_core::{Module, Sim};
use engine_nav::{NavDeck, NavWater, NavWaterBand, NavWorld, crowd, grid};
use serde_json::{Value, json};
use std::sync::Arc;

const AREA: u64 = 10;
const CROWD: u64 = 11;
const DECK: u64 = 50;

/// Water at one height everywhere, which rises and falls by `wave` every `period` ticks.
#[derive(Resource, Clone, Copy, Default)]
struct Sea {
    level: f32,
    wave: f32,
    period: u64,
    /// Where the bed is.
    shape: Bed,
}

#[derive(Clone, Copy, Default, PartialEq)]
enum Bed {
    /// Level ground at 0 with a river 3 m deep and 10 m wide along Z.
    #[default]
    River,
    /// The same along X.
    RiverX,
    /// A beach that sinks by 0.1 a metre toward +X, 0 at x = 0.
    Beach,
}

impl Bed {
    fn at(self, x: f32, z: f32) -> f32 {
        match self {
            Bed::River if x.abs() < 5.0 => -3.0,
            Bed::RiverX if z.abs() < 5.0 => -3.0,
            Bed::River | Bed::RiverX => 0.0,
            Bed::Beach => -0.1 * x,
        }
    }
}

fn sample(w: &World, x: f32, z: f32) -> Option<[f32; 2]> {
    let sea = w.get_resource::<Sea>()?;
    let t = w.resource::<SimClock>().tick % sea.period.max(1);
    let up = (2 * t) as f32 / sea.period.max(1) as f32;
    let level = sea.level + sea.wave * (1.0 - (up - 1.0).abs());
    Some([(level - sea.shape.at(x, z)).max(0.0), level])
}

fn depths(w: &World, points: &[[f32; 2]], out: &mut [Option<f32>]) -> usize {
    for (p, o) in points.iter().zip(out) {
        *o = sample(w, p[0], p[1]).map(|v| v[0]);
    }
    points.len()
}

fn surfaces(w: &World, points: &[[f32; 2]], out: &mut [Option<f32>]) -> usize {
    for (p, o) in points.iter().zip(out) {
        *o = sample(w, p[0], p[1]).map(|v| v[1]);
    }
    points.len()
}

struct TestSea;

impl Module for TestSea {
    fn name(&self) -> &'static str {
        "test_sea"
    }

    fn init(&self, world: &mut World) -> engine_core::Result<()> {
        world.insert_resource(FluidAccess {
            sample,
            depths,
            surfaces,
            volume: |_, _, _| 0.0,
            add: |_, _, _, _| Err("test sea".into()),
            remove: |_, _, _, _| Err("test sea".into()),
            add_cm3: |_, _, _, _| Err("test sea".into()),
            remove_cm3: |_, _, _, _| Err("test sea".into()),
            flow: |_, _, _| None,
            ledger: |_, _| None,
        });
        Ok(())
    }
}

fn sim(side: f32, sea: Sea, threads: usize) -> Sim {
    sim_to(side, sea, threads, [20.0, 0.0])
}

/// `goal`: where rows without a target of their own go (x, z).
fn sim_to(side: f32, sea: Sea, threads: usize, goal: [f32; 2]) -> Sim {
    let scene = json!({ "format": "marionette.scene", "version": 1,
        "resources": { "FixedStep": { "dt": 0.016666668 } }, "entities": [
        { "id": AREA, "name": "area", "components": {
            "NavArea": { "size": { "x": side, "y": 12.0, "z": side }, "cell": 1.0,
                         "max_grade": 0.9, "step_height": 0.5, "clearance": 0.3 },
            "Transform": tf([0.0; 3]) } },
        { "id": CROWD, "name": "crowd", "components": { "Crowd": {
            "area": AREA, "capacity": 1000, "arrive_distance": 0.5, "state": [],
            "goals": [ { "x": goal[0], "y": 0.0, "z": goal[1] } ],
            "kinds": [ { "name": "walker", "speed": 2.0, "radius": 0.3, "draw": null,
                         "walk_clip": 0, "idle_clip": 0 } ] } } } ] });
    let modules: engine_core::Modules = Arc::new(vec![
        Box::new(TestSea) as Box<dyn Module>,
        Box::new(engine_input::InputModule),
        Box::new(engine_nav::NavModule),
        Box::new(crowd::CrowdModule),
    ]);
    let mut s = Sim::with_modules(
        &scene.to_string(),
        Some("water.scene.json"),
        1,
        modules,
        std::env::temp_dir(),
    )
    .unwrap();
    s.world.insert_resource(engine_jobs::Jobs::with_threads(threads));
    s.world.insert_resource(sea);
    engine_nav::bake_with(&mut s.world, AREA, |p| (sea.shape.at(p[0], p[2]), 1)).unwrap();
    s
}

fn tf(p: [f32; 3]) -> Value {
    json!({ "translation": { "x": p[0], "y": p[1], "z": p[2] },
            "rotation": { "x": 0.0, "y": 0.0, "z": 0.0, "w": 1.0 },
            "scale": { "x": 1.0, "y": 1.0, "z": 1.0 } })
}

fn entity(s: &mut Sim, id: u64) -> Entity {
    let w = &mut s.world;
    let mut q = w.query::<(&SceneId, Entity)>();
    q.iter(w).find(|(i, _)| i.0 == id).unwrap().1
}

fn add_water(s: &mut Sim, water: NavWater) {
    let e = entity(s, AREA);
    s.world.entity_mut(e).insert(water);
}

/// A deck `size` (width, length) with its middle at `p`, turned about Y by `turn` (radians).
fn add_deck(s: &mut Sim, id: u64, p: [f32; 3], size: [f32; 2], turn: f32) -> Entity {
    let mut t = Transform::default();
    (t.translation.x, t.translation.y, t.translation.z) = (p[0], p[1] - 0.2, p[2]);
    t.rotation = Quat {
        x: 0.0,
        y: (0.5 * turn).sin(),
        z: 0.0,
        w: (0.5 * turn).cos(),
    };
    let deck = NavDeck {
        surface: engine_core::builtin::SceneRef(AREA),
        width: size[0],
        length: size[1],
        top: 0.2,
    };
    s.world.spawn((SceneId(id), t, deck)).id()
}

fn grid(s: &Sim) -> &grid::Grid {
    s.world.resource::<NavWorld>().grid(AREA).unwrap()
}

fn cell(s: &Sim, x: f32, z: f32) -> usize {
    grid(s).cell_of([x, 0.0, z]) as usize
}

/// A cell's weight (0 closed) and cost in percent.
fn cost(s: &Sim, x: f32, z: f32) -> (u8, u16) {
    let (g, c) = (grid(s), cell(s, x, z));
    (g.weight(c as u32), g.cost_pct.get(c).copied().unwrap_or(100))
}

type Walk = (Vec<f32>, Vec<u8>, Vec<u16>);

/// Everything a route is made of: heights, weights and costs.
fn walk(s: &Sim) -> Walk {
    let g = grid(s);
    let weights = (0..g.cells() as u32).map(|c| g.weight(c)).collect();
    let costs = (0..g.cells()).map(|c| g.cost_pct.get(c).copied().unwrap_or(100));
    (g.height.clone(), weights, costs.collect())
}

fn steps(s: &mut Sim, n: u32) {
    for _ in 0..n {
        s.step();
    }
}

fn bands(list: &[(f32, f32)]) -> Vec<NavWaterBand> {
    list.iter()
        .map(|&(depth, cost)| NavWaterBand { depth, cost })
        .collect()
}

fn rows(s: &Sim) -> &[crowd::Row] {
    s.world.resource::<crowd::CrowdWorld>().rows(CROWD).unwrap()
}

fn builds(s: &Sim) -> u32 {
    let sum = crowd::summary(&s.world, CROWD, &CrowdFilter::default(), 0).unwrap();
    sum.fields.iter().map(|f| f.builds).sum()
}

/// On a beach the bands lie side by side; the sea rises and they move up at once, falls and
/// they move down after the settling time; the component gone, the beach is dry ground.
#[test]
fn bands_follow_the_depth() {
    let still = Sea {
        level: -0.05,
        shape: Bed::Beach,
        ..Sea::default()
    };
    let mut s = sim(48.0, still, 1);
    add_water(
        &mut s,
        NavWater {
            bands: bands(&[(0.3, 2.0), (0.6, 4.0), (1.2, 0.0)]),
            settle: 0.5,
            ..NavWater::default()
        },
    );
    steps(&mut s, 3);
    // Depth at x is 0.1 x - 0.05.
    let look = |s: &Sim| [-10.0, 2.5, 4.5, 8.5, 14.5].map(|x| cost(s, x, 3.0));
    let low = [(1, 100), (1, 100), (1, 200), (1, 400), (0, 100)];
    assert_eq!(look(&s).map(|c| c.0), low.map(|c| c.0));
    assert_eq!(look(&s)[..4], low[..4]);
    s.world.resource_mut::<Sea>().level = 0.95;
    steps(&mut s, 3);
    assert_eq!(look(&s).map(|c| c.0), [1, 0, 0, 0, 0]);
    s.world.resource_mut::<Sea>().level = -0.05;
    steps(&mut s, 20);
    assert_eq!(look(&s).map(|c| c.0), [1, 0, 0, 0, 0], "not settled yet");
    steps(&mut s, 20);
    assert_eq!(look(&s)[..4], low[..4]);
    // Another set of bands is read at once.
    let e = entity(&mut s, AREA);
    s.world.get_mut::<NavWater>(e).unwrap().bands = bands(&[(0.3, 0.0)]);
    steps(&mut s, 3);
    assert_eq!(look(&s).map(|c| c.0), [1, 1, 0, 0, 0]);
    s.world.entity_mut(e).remove::<NavWater>();
    s.step();
    assert_eq!(look(&s), [(1, 100); 5]);
}

/// Waves run up a beach without end while a crowd walks: once they have been everywhere they
/// reach, nothing of the area changes any more, so no route is asked for again. The same waves
/// without a settling time change it all the time.
#[test]
fn waves_on_a_shore_do_not_make_routes_again() {
    let run = |settle: f32| -> (u32, u32) {
        let sea = Sea {
            wave: 0.6,
            // Two seconds from crest to crest.
            period: 120,
            shape: Bed::Beach,
            ..Sea::default()
        };
        let mut s = sim_to(48.0, sea, 4, [-20.0, 20.0]);
        add_water(
            &mut s,
            NavWater {
                settle,
                cells_per_tick: 512,
                ..NavWater::default()
            },
        );
        crowd::add_rows(&mut s.world, CROWD, [-20.0, 0.0, 0.0], 3.0, 20, 0, 0, 0).unwrap();
        steps(&mut s, 200);
        let (mut last, mut changes, first) = (walk(&s), 0, builds(&s));
        for _ in 0..600 {
            s.step();
            let now = walk(&s);
            changes += u32::from(now != last);
            last = now;
        }
        (changes, builds(&s) - first)
    };
    assert_eq!(run(5.0), (0, 0));
    let (changes, fields) = run(0.0);
    assert!(changes > 20 && fields > 5, "{changes} changes, {fields} fields");
}

/// A bridge 2 m wide across a deep river, at every place against the 16-cell tiles, along both
/// axes: rows with routes of their own and rows of the shared field cross it, at its height.
/// The places are shared out over four threads, each with worlds of its own.
#[test]
fn rows_cross_a_bridge_wherever_it_stands() {
    let places: Vec<(bool, f32)> = (0..34).map(|k| (k % 2 == 0, (k / 2) as f32 - 8.0)).collect();
    std::thread::scope(|threads| {
        for share in 0..4 {
            let mine = places.iter().skip(share).step_by(4);
            threads.spawn(move || mine.for_each(|&(along_x, at)| cross(along_x, at)));
        }
    });
}

/// Six rows cross the bridge at `at` beside the straight way.
fn cross(along_x: bool, at: f32) {
    let sea = Sea {
        level: -0.5,
        shape: if along_x { Bed::River } else { Bed::RiverX },
        ..Sea::default()
    };
    // `along` the way over the river, `side` beside it.
    let p = |along: f32, y: f32, side: f32| {
        if along_x {
            [along, y, side]
        } else {
            [side, y, along]
        }
    };
    let along = |r: &crowd::Row| if along_x { r.pos[0] } else { r.pos[2] };
    let goal = p(9.0, 0.0, at);
    let mut s = sim_to(32.0, sea, 1, [goal[0], goal[2]]);
    add_water(&mut s, NavWater::default());
    let turn = if along_x { std::f32::consts::FRAC_PI_2 } else { 0.0 };
    add_deck(&mut s, DECK, p(0.0, 0.4, at), [2.0, 13.0], turn);
    steps(&mut s, 3);
    for r in 0..6u32 {
        let from = p(-8.0, 0.0, r as f32 - 2.5);
        crowd::add_rows(&mut s.world, CROWD, from, 0.0, 1, 0, 0, r).unwrap();
        if r % 2 == 0 {
            let to = CrowdTarget::Point(p(9.0, 0.0, r as f32));
            crowd::send_row(&mut s.world, CROWD, r, to).unwrap();
        }
    }
    let mut over = 0;
    for _ in 0..2400 {
        s.step();
        for r in rows(&s).iter().filter(|r| along(r).abs() < 4.0) {
            over += 1;
            assert!((r.pos[1] - 0.4).abs() < 0.01, "at {at}: {:?}", r.pos);
        }
        if rows(&s).iter().all(|r| along(r) > 6.0) {
            break;
        }
    }
    for r in rows(&s) {
        assert!(along(r) > 6.0, "bridge at {at}, along x: {along_x}: {:?}", r.pos);
    }
    assert!(over > 0);
}

/// A bridge over the river closes with the water over it, opens as it falls, and gives the
/// river back when it goes. The way is open two steps after the bridge stands and closed two
/// steps after it went, not a settling time later.
#[test]
fn a_bridge_comes_and_goes() {
    let mut s = sim(
        48.0,
        Sea {
            level: -0.5,
            ..Sea::default()
        },
        1,
    );
    add_water(
        &mut s,
        NavWater {
            settle: 0.2,
            ..NavWater::default()
        },
    );
    steps(&mut s, 3);
    let river = walk(&s);
    let way = |s: &Sim| {
        let path = engine_nav::find_path(&s.world, AREA, [-10.0, 0.0, 0.5], [10.0, 0.0, 0.5]);
        path.is_some_and(|p| p.1)
    };
    assert!(!way(&s));
    let deck = add_deck(
        &mut s,
        DECK,
        [0.0, 0.3, 1.0],
        [2.0, 13.0],
        std::f32::consts::FRAC_PI_2,
    );
    steps(&mut s, 2);
    assert!(way(&s));
    let bridge = walk(&s);
    let differ = |a: &Walk, b: &Walk| -> Vec<usize> {
        let same = |c: &usize| a.0[*c] == b.0[*c] && a.1[*c] == b.1[*c] && a.2[*c] == b.2[*c];
        (0..a.0.len()).filter(|c| !same(c)).collect()
    };
    // 12 cells long and 2 wide: only those, and none beside it.
    assert_eq!(differ(&river, &bridge).len(), 24);
    // Flood over the deck, then down.
    s.world.resource_mut::<Sea>().level = 1.5;
    steps(&mut s, 3);
    assert!(!way(&s));
    s.world.resource_mut::<Sea>().level = -0.5;
    steps(&mut s, 30);
    assert_eq!(walk(&s), bridge);
    // It moves along the river: what it leaves is river again.
    s.world.get_mut::<Transform>(deck).unwrap().translation.z += 9.0;
    steps(&mut s, 2);
    assert_eq!(differ(&river, &walk(&s)).len(), 24);
    s.world.despawn(deck);
    steps(&mut s, 2);
    assert_eq!(walk(&s), river);
    // An arch of two tilted decks on dry ground; one too steep to walk is closed.
    for (id, x, lean) in [(60, -3.0, 0.3f32), (61, 3.0, -0.3), (62, 14.0, 1.2)] {
        let e = add_deck(&mut s, id, [x, 0.95, 0.5], [6.4, 2.0], 0.0);
        s.world.get_mut::<Transform>(e).unwrap().rotation = Quat {
            x: 0.0,
            y: 0.0,
            z: (0.5 * lean).sin(),
            w: (0.5 * lean).cos(),
        };
    }
    steps(&mut s, 2);
    let top = grid(&s).height[cell(&s, 0.5, 0.5)];
    assert!((1.5..1.9).contains(&top), "{top}");
    assert_eq!(cost(&s, 14.5, 0.5).0, 0);
}

/// Waves, a bridge that moves every so often, mud on it and a crowd: the state is the same on 1
/// and 4 threads, and in runs restored from a snapshot of any tick round a change.
#[test]
fn threads_and_snapshots_change_nothing() {
    let build = |threads: usize| {
        let sea = Sea {
            level: -0.6,
            wave: 0.5,
            period: 90,
            shape: Bed::River,
        };
        let mut s = sim(48.0, sea, threads);
        add_water(
            &mut s,
            NavWater {
                settle: 0.5,
                cells_per_tick: 700,
                bands: bands(&[(0.2, 3.0), (2.8, 0.0)]),
                ..NavWater::default()
            },
        );
        add_deck(
            &mut s,
            DECK,
            [0.0, 0.3, 0.5],
            [2.0, 13.0],
            std::f32::consts::FRAC_PI_2,
        );
        s.world.spawn((
            SceneId(70),
            Transform::default(),
            engine_nav::NavCost {
                surface: engine_core::builtin::SceneRef(AREA),
                size: engine_core::spatial::Vec3 {
                    x: 4.0,
                    y: 2.0,
                    z: 30.0,
                },
                cost: 2.0,
            },
        ));
        for r in 0..30u32 {
            let p = [-12.0 - (r / 10) as f32, 0.0, (r % 10) as f32 - 4.5];
            crowd::add_rows(&mut s.world, CROWD, p, 0.0, 1, 0, 0, r).unwrap();
            if r % 2 == 0 {
                let to = CrowdTarget::Point([12.0, 0.0, p[2]]);
                crowd::send_row(&mut s.world, CROWD, r, to).unwrap();
            }
        }
        s
    };
    // The bridge moves after the step of every 50th tick, so a snapshot can fall between.
    let step = |s: &mut Sim, t: u32| {
        s.step();
        if t % 50 == 49 {
            let e = entity(s, DECK);
            let z = if t % 100 == 99 { 0.5 } else { 4.5 };
            s.world.get_mut::<Transform>(e).unwrap().translation.z = z;
        }
        if t == 200 {
            // Other bands, which the world loaded from that tick's save must see as new.
            let e = entity(s, AREA);
            s.world.get_mut::<NavWater>(e).unwrap().bands = bands(&[(0.4, 2.0), (2.5, 0.0)]);
        }
    };
    let mut a = build(1);
    let mut hashes = Vec::new();
    let mut snaps = Vec::new();
    for t in 0..420 {
        step(&mut a, t);
        hashes.push(a.state_hash());
        if (196..204).contains(&t) || t == 0 || t == 1 {
            snaps.push((t, a.save_state()));
        }
    }
    let mut b = build(4);
    for t in 0..420 {
        step(&mut b, t);
        assert_eq!(b.state_hash(), hashes[t as usize], "4 threads, tick {t}");
    }
    let want = walk(&a);
    for (at, snap) in snaps {
        let mut c = build(4);
        let sea = *c.world.resource::<Sea>();
        c.restore(&snap).unwrap();
        // The sea is no part of the state (the fluid module saves its own).
        c.world.insert_resource(sea);
        for t in at + 1..420 {
            step(&mut c, t);
            assert_eq!(c.state_hash(), hashes[t as usize], "from tick {at}, tick {t}");
        }
        assert_eq!(walk(&c), want, "from tick {at}");
    }
}

/// The timing: navigation's and a crowd's time a tick on 512 x 512 cells with 500 rows walking
/// to places of their own, by what the water does; and how often routes were made again.
#[test]
#[ignore]
fn water_and_decks_on_a_large_area() {
    let run = |name: &str, water: Option<f32>, wave: f32, bridge: bool| {
        let sea = Sea {
            level: -4.0,
            wave,
            period: 240,
            shape: Bed::Beach,
        };
        let mut s = sim_to(512.0, sea, 4, [-200.0, 0.0]);
        if let Some(settle) = water {
            add_water(
                &mut s,
                NavWater {
                    settle,
                    ..NavWater::default()
                },
            );
        }
        let deck = bridge.then(|| add_deck(&mut s, DECK, [-60.0, 0.5, 0.0], [4.0, 40.0], 0.0));
        s.step();
        for r in 0..500u32 {
            let p = [(r % 25) as f32 * 2.0 - 30.0, 0.0, (r / 25) as f32 * 2.0 - 20.0];
            crowd::add_rows(&mut s.world, CROWD, p, 0.0, 1, 0, 0, r).unwrap();
            let to = CrowdTarget::Point([-200.0, 0.0, p[2] * 8.0]);
            crowd::send_row(&mut s.world, CROWD, r, to).unwrap();
        }
        // The rows' first routes, and every wave's reach.
        steps(&mut s, if wave > 0.0 { 2400 } else { 700 });
        let (mut before, mut changes) = (walk(&s), 0);
        s.profile_start(Default::default());
        let (mut nav, mut rows): (Vec<f64>, Vec<f64>) = Default::default();
        for t in 0..640 {
            let step = t % 10 == 0;
            if let Some(e) = deck.filter(|_| step) {
                s.world.get_mut::<Transform>(e).unwrap().translation.x += 0.7;
            }
            s.step();
            let p = s.profile().unwrap();
            let last = p.last().unwrap();
            let sum = |pre: &str| -> f64 {
                let both = p.names().iter().zip(&last.ns);
                both.filter(|(n, _)| n.starts_with(pre))
                    .map(|(_, ns)| f64::from(*ns) / 1e6)
                    .sum()
            };
            if deck.is_none() || step {
                nav.push(sum("nav:"));
            }
            rows.push(sum("crowd:"));
            let now = walk(&s);
            changes += u32::from(now != before);
            before = now;
        }
        let show = |v: &mut Vec<f64>| -> String {
            v.sort_by(f64::total_cmp);
            let at = |q: usize| v.get(v.len() * q / 100).or(v.last()).copied().unwrap_or(0.0);
            format!("p50 {:.3} p99 {:.3} most {:.3}", at(50), at(99), at(100))
        };
        println!(
            "{name}: nav {}; crowd {}; changed in {changes} of 640 ticks",
            show(&mut nav),
            show(&mut rows)
        );
    };
    // What asking for one tick's cells costs by itself here.
    let s = sim(32.0, Sea::default(), 1);
    let points = vec![[3.0f32, 4.0]; 4096];
    let mut out = vec![None; 4096];
    let t = std::time::Instant::now();
    for _ in 0..1000 {
        depths(&s.world, &points, &mut out);
        surfaces(&s.world, std::hint::black_box(&points), &mut out);
    }
    println!("the reads of a tick alone: {:.3} ms", t.elapsed().as_secs_f64());
    run("no water", None, 0.0, false);
    run("still water", Some(5.0), 0.0, false);
    run("waves, settled", Some(5.0), 0.8, false);
    run("waves, no settling", Some(0.0), 0.8, false);
    run("bridge, ticks it moved", None, 0.0, true);
    run("bridge and still water", Some(5.0), 0.0, true);
}
