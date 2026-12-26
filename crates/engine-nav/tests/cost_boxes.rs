//! Cost boxes (`NavCost`) on a flat area as they move, change, come and go (decision 0828): the
//! painted costs are always those of a whole paint, and only what changed is told.
//!
//! The timing is run by hand in release:
//! `cargo test --release -p engine-nav --test cost_boxes -- --ignored --nocapture`

use bevy_ecs::entity::Entity;
use bevy_ecs::query::With;
use engine_core::Sim;
use engine_core::module::CrowdTarget;
use engine_core::scene::SceneId;
use engine_core::spatial::{Quat, Transform};
use engine_nav::{NavCost, NavWorld, crowd};
use serde_json::{Value, json};
use std::sync::Arc;

const AREA: u64 = 10;
const CROWD: u64 = 11;

fn tf(x: f32, y: f32, z: f32) -> Value {
    json!({ "translation": { "x": x, "y": y, "z": z },
            "rotation": { "x": 0.0, "y": 0.0, "z": 0.0, "w": 1.0 },
            "scale": { "x": 1.0, "y": 1.0, "z": 1.0 } })
}

fn sim(side: f32, boxes: &[[f32; 5]]) -> Sim {
    let mut entities = vec![
        json!({ "id": AREA, "name": "area", "components": {
            "NavArea": { "size": { "x": side, "y": 4.0, "z": side }, "cell": 1.0, "max_grade": 0.9,
                         "step_height": 0.9, "clearance": 0.3 },
            "Transform": tf(0.0, 0.0, 0.0) } }),
        json!({ "id": CROWD, "name": "crowd", "components": { "Crowd": {
            "area": AREA, "capacity": 5000, "arrive_distance": 0.5, "state": [],
            "goals": [ { "x": 26.0, "y": 0.0, "z": 0.0 } ],
            "kinds": [ { "name": "walker", "speed": 1.4, "radius": 0.3, "draw": null,
                         "walk_clip": 0, "idle_clip": 0 } ] } } }),
    ];
    for (k, b) in boxes.iter().enumerate() {
        entities.push(json!({ "id": 1000 + k, "name": format!("box{k}"), "components": {
            "NavCost": { "surface": AREA, "size": { "x": b[2], "y": 2.0, "z": b[3] }, "cost": b[4] },
            "Transform": tf(b[0], 0.0, b[1]) } }));
    }
    let scene = json!({ "format": "marionette.scene", "version": 1,
        "resources": { "FixedStep": { "dt": 0.016666668 } }, "entities": entities });
    let modules: engine_core::Modules = Arc::new(vec![
        Box::new(engine_input::InputModule) as Box<dyn engine_core::Module>,
        Box::new(engine_physics::PhysicsModule),
        Box::new(engine_nav::NavModule),
        Box::new(crowd::CrowdModule),
    ]);
    Sim::with_modules(
        &scene.to_string(),
        Some("cost_boxes.scene.json"),
        1,
        modules,
        std::env::temp_dir(),
    )
    .unwrap()
}

/// A number stream for the tests (splitmix64).
fn next(state: &mut u64) -> u64 {
    *state = state.wrapping_add(0x9E37_79B9_7F4A_7C15);
    let mut z = *state;
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

fn spread(state: &mut u64, from: f32, to: f32) -> f32 {
    from + (next(state) % 10_000) as f32 / 10_000.0 * (to - from)
}

/// The boxes as the world has them, in id order: centre, size and cost.
type Placed = Vec<(u64, [f32; 3], NavCost)>;

fn placed(sim: &mut Sim) -> Placed {
    let w = &mut sim.world;
    let mut v: Placed = w
        .query::<(&SceneId, &NavCost, &Transform)>()
        .iter(w)
        .map(|(id, c, t)| (id.0, [t.translation.x, t.translation.y, t.translation.z], *c))
        .collect();
    v.sort_by_key(|b| b.0);
    v
}

/// The table a paint of every cell gives, cell by cell from the rule in the docs: the box with
/// the largest id wins. `turn`: the area's cosine and sine about Y; `at`: where it stands.
fn whole(sim: &mut Sim, at: [f32; 2], turn: [f32; 2]) -> (Vec<u16>, u16) {
    let boxes = placed(sim);
    let g = sim.world.resource::<NavWorld>().grid(AREA).unwrap();
    if boxes.is_empty() {
        return (Vec::new(), 100);
    }
    let mut pct = vec![100u16; g.cells()];
    for (_, p, b) in &boxes {
        let (dx, dz) = (p[0] - at[0], p[2] - at[1]);
        let mid = [dx * turn[0] - dz * turn[1], dx * turn[1] + dz * turn[0]];
        for (c, v) in pct.iter_mut().enumerate() {
            if (g.centre[c][0] - mid[0]).abs() <= 0.5 * b.size.x
                && (g.centre[c][2] - mid[1]).abs() <= 0.5 * b.size.z
                && (g.height[c] - p[1]).abs() <= 0.5 * b.size.y
            {
                *v = (b.cost * 100.0).round() as u16;
            }
        }
    }
    let min = pct.iter().copied().min().unwrap();
    (pct, min)
}

fn table(sim: &Sim) -> (Vec<u16>, u16) {
    let g = sim.world.resource::<NavWorld>().grid(AREA).unwrap();
    (g.cost_pct.clone(), g.min_pct)
}

/// Overlapping boxes that move, change cost and size, and go, on an area that itself moves and
/// turns once: after every tick the table is the one a whole paint gives. A run restored from
/// a snapshot in the middle keeps the same table and state.
#[test]
fn boxes_painted_where_they_changed_give_a_whole_paint() {
    let mut st = 3u64;
    let boxes: Vec<[f32; 5]> = (0..24)
        .map(|k| {
            let half = (spread(&mut st, -28.0, 28.0), spread(&mut st, -28.0, 28.0));
            [
                half.0,
                half.1,
                spread(&mut st, 0.0, 14.0),
                spread(&mut st, 0.0, 14.0),
                [0.5, 2.0, 0.3, 1.0][k % 4],
            ]
        })
        .collect();
    let mut a = sim(48.0, &boxes);
    let mut b: Option<Sim> = None;
    let (mut at, mut turn) = ([0.0f32; 2], [1.0f32, 0.0]);
    for t in 0..160u32 {
        // The same edits on both runs.
        let edit = |s: &mut Sim, st: &mut u64| {
            let w = &mut s.world;
            let mut list: Vec<(u64, Entity)> = w
                .query_filtered::<(&SceneId, Entity), With<NavCost>>()
                .iter(w)
                .map(|(id, e)| (id.0, e))
                .collect();
            list.sort_unstable();
            for _ in 0..next(st) % 4 {
                let n = next(st) as usize;
                let kind = next(st) % 8;
                let (x, z) = (spread(st, -5.0, 5.0), spread(st, 0.0, 12.0));
                let Some(&(_, e)) = list.get(n % list.len().max(1)) else {
                    continue;
                };
                match kind {
                    0..=3 => w.get_mut::<Transform>(e).unwrap().translation.x += x,
                    4 => w.get_mut::<Transform>(e).unwrap().translation.y = x * 0.4,
                    5 => w.get_mut::<NavCost>(e).unwrap().cost = 0.2 + z,
                    6 => w.get_mut::<NavCost>(e).unwrap().size.z = z,
                    _ if t > 100 || t % 9 == 0 => {
                        list.retain(|l| l.1 != e);
                        w.despawn(e);
                    }
                    _ => {}
                }
            }
            if t == 60 {
                // The area moves and turns by a quarter: one box that changes brings them all.
                if let Some(e) = list.iter().map(|l| l.1).find(|e| w.get_entity(*e).is_ok()) {
                    w.get_mut::<Transform>(e).unwrap().translation.x += 0.75;
                }
                let mut q = w.query::<(&SceneId, &mut Transform)>();
                for (id, mut p) in q.iter_mut(w) {
                    if id.0 == AREA {
                        p.translation.x = 4.0;
                        let h = std::f32::consts::FRAC_1_SQRT_2;
                        p.rotation = Quat {
                            x: 0.0,
                            y: h,
                            z: 0.0,
                            w: h,
                        };
                    }
                }
            }
        };
        let before = st;
        edit(&mut a, &mut st);
        a.step();
        if t == 60 {
            (at, turn) = ([4.0, 0.0], [0.0, 1.0]);
        }
        if let Some(b) = b.as_mut() {
            let mut st = before;
            edit(b, &mut st);
            b.step();
            assert_eq!(table(b), table(&a), "restored, tick {t}");
            assert_eq!(b.state_hash(), a.state_hash(), "tick {t}");
        }
        let want = whole(&mut a, at, turn);
        assert!(table(&a) == want, "tick {t}");
        if t == 80 {
            let snap = a.save_state();
            let mut other = sim(48.0, &boxes);
            other.restore(&snap).unwrap();
            b = Some(other);
        }
    }
    assert!(placed(&mut a).len() < 24, "some boxes went");
    // The last box gone, the table goes too.
    let w = &mut a.world;
    let rest: Vec<Entity> = w.query_filtered::<Entity, With<NavCost>>().iter(w).collect();
    for e in rest {
        w.despawn(e);
    }
    a.step();
    assert_eq!(table(&a), (Vec::new(), 100));
}

/// Mud laid across the way while rows walk, half of them by the shared field to a goal and half
/// by routes of their own: both kinds go round it. The state is the same on 1 and 4 threads
/// and after a snapshot taken on the tick after the change.
#[test]
fn rows_by_field_and_by_routes_of_their_own_go_round_new_mud() {
    // The mud lies in a corner at first.
    let mud = [-28.0, -28.0, 6.0, 6.0, 20.0];
    let build = |threads: usize| {
        let mut s = sim(64.0, &[mud]);
        s.world.insert_resource(engine_jobs::Jobs::with_threads(threads));
        for _ in 0..3 {
            s.step();
        }
        for r in 0..40u32 {
            let p = [-26.0, 0.0, (r % 10) as f32 * 0.8 - 4.0];
            crowd::add_rows(&mut s.world, CROWD, p, 0.0, 1, 0, 0, r).unwrap();
            if r % 2 == 0 {
                let to = CrowdTarget::Point([26.0, 0.0, p[2]]);
                crowd::send_row(&mut s.world, CROWD, r, to).unwrap();
            }
        }
        s
    };
    // Returns how many row ticks were spent in the mud after it was laid, by kind.
    let go = |s: &mut Sim, from: u32, to: u32| -> [u32; 2] {
        let mut wet = [0u32; 2];
        for t in from..to {
            if t == 300 {
                shift(s, 1000, 33.0);
                let w = &mut s.world;
                for (mut p, mut c) in w.query::<(&mut Transform, &mut NavCost)>().iter_mut(w) {
                    p.translation.z = 0.0;
                    c.size.z = 24.0;
                }
            }
            s.step();
            for (r, row) in s
                .world
                .resource::<crowd::CrowdWorld>()
                .rows(CROWD)
                .unwrap()
                .iter()
                .enumerate()
            {
                if t > 300 && (row.pos[0] - 5.0).abs() < 2.5 && row.pos[2].abs() < 11.5 {
                    wet[r % 2] += 1;
                }
            }
        }
        wet
    };
    let mut a = build(1);
    go(&mut a, 0, 301);
    let snap = a.save_state();
    let mut b = build(4);
    b.restore(&snap).unwrap();
    // A row others press may clip a corner for a few ticks (crossing takes one over 200).
    let wet = go(&mut a, 301, 4000);
    assert!(wet[0] < 40 && wet[1] < 40, "row ticks in the mud: {wet:?}");
    assert_eq!(go(&mut b, 301, 4000), wet);
    assert_eq!(a.state_hash(), b.state_hash());
    let mut c = build(4);
    go(&mut c, 0, 4000);
    assert_eq!(a.state_hash(), c.state_hash());
    let past = |r: &crowd::Row| r.pos[0] > 10.0;
    let rows = a.world.resource::<crowd::CrowdWorld>().rows(CROWD).unwrap();
    assert_eq!(rows.iter().filter(|r| past(r)).count(), 40, "all got past it");
}

/// A road beside the straight way, off every tile edge's middle: rows by the field and rows by
/// routes of their own both walk along it, and straight on without it.
#[test]
fn rows_take_a_road_beside_their_way() {
    let walk = |cost: f32| -> [f32; 2] {
        // 3 m wide, 9 to 12 m beside the way, from -20 to 20.
        let mut s = sim(64.0, &[[0.0, 10.5, 40.0, 3.0, cost]]);
        for _ in 0..3 {
            s.step();
        }
        for r in 0..8u32 {
            let p = [-26.0, 0.0, r as f32 * 0.8 - 3.0];
            crowd::add_rows(&mut s.world, CROWD, p, 0.0, 1, 0, 0, r).unwrap();
            if r % 2 == 0 {
                let to = CrowdTarget::Point([26.0, 0.0, 0.0]);
                crowd::send_row(&mut s.world, CROWD, r, to).unwrap();
            }
        }
        let (mut on, mut all) = ([0u32; 2], [0u32; 2]);
        for _ in 0..4000 {
            s.step();
            let rows = s.world.resource::<crowd::CrowdWorld>().rows(CROWD).unwrap();
            for (r, row) in rows.iter().enumerate() {
                if row.pos[0].abs() < 14.0 {
                    all[r % 2] += 1;
                    on[r % 2] += u32::from((row.pos[2] - 10.5).abs() < 1.8);
                }
            }
        }
        std::array::from_fn(|k| on[k] as f32 / all[k].max(1) as f32)
    };
    let road = walk(0.3);
    assert!(road[0] > 0.8 && road[1] > 0.8, "share on the road: {road:?}");
    assert_eq!(walk(1.0), [0.0, 0.0]);
}

/// The timing: one box of many steps aside every tenth tick over 512 x 512 cells, with 500 rows
/// walking to points of their own. Prints navigation's and the crowd's time a tick.
#[test]
#[ignore]
fn cost_box_changes_on_a_large_area() {
    for count in [0usize, 10, 100, 1000] {
        let mut st = 7u64;
        let boxes: Vec<[f32; 5]> = (0..count)
            .map(|_| {
                [
                    spread(&mut st, -240.0, 240.0),
                    spread(&mut st, -240.0, 240.0),
                    spread(&mut st, 2.0, 12.0),
                    spread(&mut st, 2.0, 12.0),
                    0.5,
                ]
            })
            .collect();
        let mut sim = sim(512.0, &boxes);
        sim.world.insert_resource(engine_jobs::Jobs::with_threads(4));
        for _ in 0..5 {
            sim.step();
        }
        for r in 0..500u32 {
            let p = [
                spread(&mut st, -100.0, 100.0),
                0.0,
                spread(&mut st, -100.0, 100.0),
            ];
            let to = [
                spread(&mut st, -200.0, 200.0),
                0.0,
                spread(&mut st, -200.0, 200.0),
            ];
            crowd::add_rows(&mut sim.world, CROWD, p, 0.0, 1, 0, 0, r).unwrap();
            crowd::send_row(&mut sim.world, CROWD, r, CrowdTarget::Point(to)).unwrap();
        }
        for _ in 0..200 {
            sim.step();
        }
        sim.profile_start(Default::default());
        let (mut still, mut moved, mut rows): (Vec<f64>, Vec<f64>, Vec<f64>) = Default::default();
        for t in 0..200usize {
            let step = count > 0 && t % 10 == 0;
            if step {
                shift(&mut sim, 1000 + (t / 10 * 37 % count) as u64, 3.0);
            }
            sim.step();
            let p = sim.profile().unwrap();
            let last = p.last().unwrap();
            let sum = |pre: &str| -> f64 {
                p.names()
                    .iter()
                    .zip(&last.ns)
                    .filter(|(n, _)| n.starts_with(pre))
                    .map(|(_, ns)| f64::from(*ns) / 1e6)
                    .sum()
            };
            if step {
                moved.push(sum("nav:"));
            } else {
                still.push(sum("nav:"));
            }
            rows.push(sum("crowd:"));
        }
        let show = |v: &mut Vec<f64>| -> String {
            v.sort_by(f64::total_cmp);
            let at = |q: usize| v.get(v.len() * q / 100).or(v.last()).copied().unwrap_or(0.0);
            format!("p50 {:.3} p99 {:.3}", at(50), at(99))
        };
        println!(
            "{count} boxes: nav, a box moved {}; nav, none moved {}; crowd {}",
            show(&mut moved),
            show(&mut still),
            show(&mut rows)
        );
    }
}

/// Moves the entity along x.
fn shift(sim: &mut Sim, id: u64, by: f32) {
    let w = &mut sim.world;
    let mut q = w.query::<(&SceneId, &mut Transform)>();
    for (i, mut t) in q.iter_mut(w) {
        if i.0 == id {
            t.translation.x += by;
        }
    }
}
