//! Rows with places of their own (package NAV-8, decisions 0821 and 0822): rows sent to
//! points, to other rows and to an entity find routes round a wall through the crowd's
//! route queue and arrive; the same state on 1 and 4 threads and after a snapshot taken
//! while rows wait; a shared goal ends a target; flat and round ground. The 2,000-row proof
//! (`examples/nav-crowd-own.scene.json`) is timed in release by `engine_budgets
//! crowd_own_budgets`.

use engine_core::Sim;
use engine_core::module::{CROWD_OWN_GOAL, CrowdFilter, CrowdTarget};
use engine_core::spatial::{Transform, Vec3};
use engine_jobs::Jobs;
use engine_nav::crowd::{self, CrowdRouteSettings};
use serde_json::{Value, json};
use std::sync::Arc;

fn modules() -> engine_core::Modules {
    Arc::new(vec![
        Box::new(engine_input::InputModule) as Box<dyn engine_core::Module>,
        Box::new(engine_physics::PhysicsModule),
        Box::new(engine_nav::NavModule),
        Box::new(engine_nav::crowd::CrowdModule),
        Box::new(engine_cells::CellsModule),
    ])
}

fn tf(x: f32, y: f32, z: f32) -> Value {
    json!({
        "translation": { "x": x, "y": y, "z": z },
        "rotation": { "x": 0.0, "y": 0.0, "z": 0.0, "w": 1.0 },
        "scale": { "x": 1.0, "y": 1.0, "z": 1.0 }
    })
}

const AREA: u64 = 10;
const CROWD: u64 = 100;
const MARK: u64 = 12;

/// An 80 m square area (1 m cells) with a wall across it at z = 0 from x = -40 to 24, `rows`
/// rows spawned south of the wall heading for the shared goal, an anchor in the south-west
/// (bands 0, 1 and 2 beyond 30 and 60 m) and a mark entity north of the wall.
fn yard(rows: u32) -> Sim {
    let mut entities = vec![
        json!({ "id": AREA, "name": "area", "components": {
            "NavArea": { "size": { "x": 80.0, "y": 4.0, "z": 80.0 }, "cell": 1.0, "max_grade": 1.0,
                         "step_height": 0.5, "clearance": 0.5 },
            "Transform": tf(0.0, 0.0, 0.0) } }),
        json!({ "id": 11, "name": "anchor", "components": {
            "StreamAnchor": { "radius": 10.0, "keep": 5.0 }, "Transform": tf(-30.0, 0.0, -30.0) } }),
        json!({ "id": MARK, "name": "mark", "components": { "Transform": tf(-20.0, 0.0, 25.0) } }),
        json!({ "id": CROWD, "name": "crowd", "components": { "Crowd": {
            "area": AREA, "capacity": rows + 10, "arrive_distance": 1.5, "state": [],
            "goals": [ { "x": 0.0, "y": 0.0, "z": -30.0 } ],
            "kinds": [ { "name": "runner", "speed": 4.0, "radius": 0.3, "draw": null, "walk_clip": 0, "idle_clip": 0 } ] } } }),
        json!({ "id": 101, "name": "south", "components": { "CrowdSpawn": {
            "crowd": CROWD, "count": rows, "per_tick": 200, "at": { "x": -10.0, "y": 0.0, "z": -20.0 },
            "spread": 15.0, "goal": 0, "kind": 0, "tag": 1 } } }),
    ];
    for k in 0..27 {
        let x = -40.0 + 2.5 * k as f32;
        entities.push(json!({ "id": 20 + k, "name": format!("wall {k}"), "components": {
            "NavObstacle": { "surface": AREA, "radius": 1.5 }, "Transform": tf(x, 0.0, 0.0) } }));
    }
    let scene = json!({
        "format": "marionette.scene", "version": 1, "entities": entities,
        "resources": {
            "FixedStep": { "dt": 0.016666668 },
            "WorldCells": { "folder": "yard-cells", "cell_m": 20.0, "bands": [30.0, 60.0], "lead": 0, "per_tick": 100 }
        }
    });
    let dir = std::env::temp_dir();
    Sim::with_modules(&scene.to_string(), Some("yard.scene.json"), 1, modules(), dir).unwrap()
}

/// A point north of the wall for row `r` (a seeded scatter over a 60 by 20 m strip).
fn north(r: u32, round: u32) -> [f32; 3] {
    let h = (r.wrapping_add(1).wrapping_mul(0x9E37_79B1) ^ round.wrapping_mul(0x85EB_CA6B))
        .wrapping_mul(0xC2B2_AE35);
    let x = (h & 0xffff) as f32 / 65535.0;
    let z = (h >> 16) as f32 / 65535.0;
    [-30.0 + 60.0 * x, 0.0, 10.0 + 20.0 * z]
}

fn status(sim: &Sim, name: &str) -> u64 {
    let s = crowd::summary(&sim.world, CROWD, &CrowdFilter::default(), 0).unwrap();
    s.status.get(name).copied().unwrap_or(0)
}

/// Sends every row to a point of its own north of the wall at tick 5; rows 0 to 9 follow the
/// mark entity and rows 10 to 19 follow row 0 instead. Each second until `changes` seconds a
/// tenth of the rows change their minds.
fn run(sim: &mut Sim, rows: u32, ticks: u32, changes: u32) {
    for t in 0..ticks {
        if t == 5 {
            for r in 0..rows {
                let to = match r {
                    0..10 => CrowdTarget::Entity(MARK),
                    10..20 => CrowdTarget::Row(0),
                    _ => CrowdTarget::Point(north(r, 0)),
                };
                crowd::send_row(&mut sim.world, CROWD, r, to).unwrap();
            }
        }
        let k = t / 60;
        if t > 5 && t % 60 == 5 && k <= changes {
            for i in 0..rows / 10 {
                let r = (k * (rows / 10) + i) % rows;
                if r >= 20 {
                    crowd::send_row(&mut sim.world, CROWD, r, CrowdTarget::Point(north(r, k))).unwrap();
                }
            }
        }
        sim.step();
    }
}

fn rows_of(sim: &Sim) -> Vec<crowd::Row> {
    sim.world
        .resource::<crowd::CrowdWorld>()
        .rows(CROWD)
        .unwrap_or_default()
        .to_vec()
}

/// Every row reaches its own point, its followed row or the mark round the wall, while a tenth
/// change their minds each second; none ends in the wall's cells.
#[test]
fn rows_with_places_of_their_own_arrive_round_a_wall() {
    let mut sim = yard(300);
    run(&mut sim, 300, 5 * 60, 3);
    // Routes in flight: rows wait in the queue, walk, and some have arrived.
    let mut t = 0;
    while status(&sim, "arrived") < 300 {
        sim.step();
        t += 1;
        assert!(
            t < 60 * 60,
            "{:?}",
            crowd::summary(&sim.world, CROWD, &CrowdFilter::default(), 0)
                .unwrap()
                .status
        );
    }
    let rows = rows_of(&sim);
    for (i, r) in rows.iter().enumerate() {
        assert_eq!(u32::from(r.goal), CROWD_OWN_GOAL, "row {i}");
        // North of the wall (or at the mark, also north).
        assert!(r.pos[2] > 1.0, "row {i} stands at {:?}", r.pos);
    }
    // The followers stand near what they follow.
    let mark = [-20.0, 0.0, 25.0];
    for r in &rows[0..10] {
        let d = ((r.pos[0] - mark[0]).powi(2) + (r.pos[2] - mark[2]).powi(2)).sqrt();
        assert!(d <= 1.6, "{d}");
    }
    for r in &rows[10..20] {
        let d = ((r.pos[0] - rows[0].pos[0]).powi(2) + (r.pos[2] - rows[0].pos[2]).powi(2)).sqrt();
        assert!(d <= 1.6, "{d}");
    }
    let s = crowd::summary(&sim.world, CROWD, &CrowdFilter::default(), 0).unwrap();
    assert_eq!(s.goals.get(&CROWD_OWN_GOAL), Some(&300));
}

/// A followed entity that moves takes its followers along: they ask for a new route and stand
/// by it again.
#[test]
fn followers_follow_an_entity_that_moves() {
    let mut sim = yard(30);
    for _ in 0..5 {
        sim.step();
    }
    for r in 0..30 {
        crowd::send_row(&mut sim.world, CROWD, r, CrowdTarget::Entity(MARK)).unwrap();
    }
    let mut t = 0;
    while status(&sim, "arrived") < 30 {
        sim.step();
        t += 1;
        assert!(t < 60 * 40);
    }
    // The mark moves 30 m east; the rows walk after it.
    let e = sim
        .world
        .query::<(bevy_ecs::entity::Entity, &engine_core::scene::SceneId)>()
        .iter(&sim.world)
        .find(|(_, id)| id.0 == MARK)
        .map(|(e, _)| e)
        .unwrap();
    sim.world.get_mut::<Transform>(e).unwrap().translation = Vec3::new(10.0, 0.0, 25.0);
    sim.step();
    assert!(status(&sim, "arrived") < 30);
    let mut t = 0;
    while status(&sim, "arrived") < 30 {
        sim.step();
        t += 1;
        assert!(t < 60 * 40);
    }
    for r in rows_of(&sim) {
        let d = ((r.pos[0] - 10.0).powi(2) + (r.pos[2] - 25.0).powi(2)).sqrt();
        assert!(d <= 1.6, "{d}");
    }
    // Gone: the rows stand blocked.
    sim.world.despawn(e);
    sim.step();
    assert_eq!(status(&sim, "blocked"), 30);
}

/// A shared goal ends a target; bad targets are refused; a crowd that never had a target
/// writes the same state text as before (its goal and fields unchanged).
#[test]
fn a_shared_goal_ends_a_target_and_bad_targets_are_refused() {
    let mut sim = yard(20);
    for _ in 0..5 {
        sim.step();
    }
    crowd::send_row(&mut sim.world, CROWD, 3, CrowdTarget::Point([0.0, 0.0, 20.0])).unwrap();
    assert_eq!(
        crowd::row_view(&sim.world, CROWD, 3).unwrap().goal,
        CROWD_OWN_GOAL
    );
    assert_eq!(
        crowd::row_target(&sim.world, CROWD, 3),
        Some(CrowdTarget::Point([0.0, 0.0, 20.0]))
    );
    crowd::set_row_goal(&mut sim.world, CROWD, 3, 0).unwrap();
    assert_eq!(crowd::row_view(&sim.world, CROWD, 3).unwrap().goal, 0);
    assert_eq!(crowd::row_target(&sim.world, CROWD, 3), None);
    assert!(crowd::send_row(&mut sim.world, CROWD, 3, CrowdTarget::Row(3)).is_err());
    assert!(crowd::send_row(&mut sim.world, CROWD, 3, CrowdTarget::Row(999)).is_err());
    assert!(crowd::send_row(&mut sim.world, CROWD, 3, CrowdTarget::Entity(4242)).is_err());
    assert!(crowd::send_row(&mut sim.world, CROWD, 3, CrowdTarget::Point([f32::NAN, 0.0, 0.0])).is_err());
    assert!(crowd::send_row(&mut sim.world, CROWD, 999, CrowdTarget::Point([0.0; 3])).is_err());
    // By filter: every row of tag 1 (all of them).
    let tag1 = CrowdFilter {
        tag: Some(1),
        ..CrowdFilter::default()
    };
    let n = crowd::send_rows(
        &mut sim.world,
        CROWD,
        &[],
        &tag1,
        CrowdTarget::Point([5.0, 0.0, 30.0]),
    )
    .unwrap();
    assert_eq!(n, 20);
    // Removing a row drops its target; the slot is reused without one.
    crowd::remove_rows(&mut sim.world, CROWD, &[4], &CrowdFilter::default()).unwrap();
    assert_eq!(crowd::row_target(&sim.world, CROWD, 4), None);
    let again = crowd::add_rows(&mut sim.world, CROWD, [0.0, 0.0, -20.0], 0.0, 1, 0, 0, 1).unwrap();
    assert_eq!(again, vec![4]);
    assert_eq!(crowd::row_target(&sim.world, CROWD, 4), None);
}

/// The same state on 1 and 4 job threads, and after a snapshot taken while rows wait in the
/// route queue (two searches a tick, so most wait).
#[test]
fn own_routes_match_on_one_and_four_threads_and_after_a_snapshot() {
    let slow = |threads: usize| {
        let mut sim = yard(200);
        sim.world.insert_resource(Jobs::with_threads(threads));
        sim.world.insert_resource(CrowdRouteSettings {
            searches_per_tick: 2,
            ..CrowdRouteSettings::default()
        });
        sim
    };
    let go = |sim: &mut Sim, from: u32, to: u32| {
        for t in from..to {
            if t == 5 {
                for r in 0..200 {
                    let target = if r < 10 {
                        CrowdTarget::Entity(MARK)
                    } else if r < 20 {
                        CrowdTarget::Row(r - 10)
                    } else {
                        CrowdTarget::Point(north(r, 0))
                    };
                    crowd::send_row(&mut sim.world, CROWD, r, target).unwrap();
                }
            }
            if t == 400 {
                for r in 20..40 {
                    crowd::send_row(&mut sim.world, CROWD, r, CrowdTarget::Point(north(r, 1))).unwrap();
                }
            }
            sim.step();
        }
    };
    let mut one = slow(1);
    go(&mut one, 0, 900);
    let mut four = slow(4);
    go(&mut four, 0, 900);
    assert_eq!(one.state_hash(), four.state_hash());
    // A snapshot at tick 60: about 100 rows still wait for their routes.
    let mut a = slow(4);
    go(&mut a, 0, 60);
    assert!(status(&a, "waiting") > 50, "{}", status(&a, "waiting"));
    let snap = a.save_state();
    let mut b = slow(1);
    b.restore(&snap).unwrap();
    go(&mut a, 60, 900);
    go(&mut b, 60, 900);
    assert_eq!(a.state_hash(), b.state_hash());
    assert_eq!(a.state_hash(), one.state_hash());
}

/// On a round world: rows sent to points of their own on the far side of a planet, and to
/// another row, arrive; the same on 1 and 4 threads.
#[test]
fn rows_with_places_of_their_own_arrive_on_round_ground() {
    const R: f32 = 60.0;
    let planet = |threads: usize| {
        let entities = vec![
            json!({ "id": AREA, "name": "planet", "components": {
                "RoundWorld": { "radius_m": R, "face_cells": 3 },
                "NavSurface": { "radius": R, "resolution": 24, "max_grade": 1.0, "probe": 0.0,
                                "sea_level": 0.0, "clearance": 0.0 },
                "Transform": tf(0.0, 0.0, 0.0) } }),
            json!({ "id": CROWD, "name": "crowd", "components": { "Crowd": {
                "area": AREA, "capacity": 100, "arrive_distance": 3.0, "state": [],
                "goals": [ { "x": 0.0, "y": R, "z": 0.0 } ],
                "kinds": [ { "name": "runner", "speed": 8.0, "radius": 0.3, "draw": null, "walk_clip": 0, "idle_clip": 0 } ] } } }),
            json!({ "id": 101, "name": "top", "components": { "CrowdSpawn": {
                "crowd": CROWD, "count": 60, "per_tick": 60, "at": { "x": 0.0, "y": R, "z": 0.0 },
                "spread": 10.0, "goal": 0, "kind": 0, "tag": 1 } } }),
        ];
        let scene = json!({ "format": "marionette.scene", "version": 1, "entities": entities,
            "resources": { "FixedStep": { "dt": 0.016666668 } } });
        let mut sim = Sim::with_modules(
            &scene.to_string(),
            Some("own-planet.scene.json"),
            1,
            modules(),
            std::env::temp_dir(),
        )
        .unwrap();
        sim.world.insert_resource(Jobs::with_threads(threads));
        for _ in 0..5 {
            sim.step();
        }
        for r in 0..60u32 {
            let to = if r % 10 == 9 {
                CrowdTarget::Row(r - 1)
            } else {
                // Round the equator and below it, each row its own longitude.
                let a = r as f32 * 0.37;
                let p = [a.cos(), -0.5, a.sin()];
                let l = (p[0] * p[0] + p[1] * p[1] + p[2] * p[2]).sqrt();
                CrowdTarget::Point([R * p[0] / l, R * p[1] / l, R * p[2] / l])
            };
            crowd::send_row(&mut sim.world, CROWD, r, to).unwrap();
        }
        let mut t = 0;
        while status(&sim, "arrived") < 60 {
            sim.step();
            t += 1;
            assert!(
                t < 60 * 60,
                "{:?}",
                crowd::summary(&sim.world, CROWD, &CrowdFilter::default(), 0)
                    .unwrap()
                    .status
            );
        }
        for r in rows_of(&sim).iter().filter(|r| r.goal == crowd::OWN_GOAL) {
            // Below the top's cap: they left it.
            assert!(r.pos[1] < R * 0.2, "{:?}", r.pos);
        }
        (t, sim.state_hash())
    };
    let one = planet(1);
    assert_eq!(one, planet(4));
}

/// A save made right after a load, before any tick, keeps the tick the loaded route graph is
/// used from: a second restore runs on exactly as the first.
#[test]
fn a_save_right_after_a_load_keeps_the_route_graph() {
    let mut a = yard(100);
    a.world.insert_resource(Jobs::with_threads(1));
    // Rows sent at tick 5 start the graph; saved at tick 8, before it is used.
    for t in 0..8 {
        if t == 5 {
            for r in 0..100 {
                crowd::send_row(&mut a.world, CROWD, r, CrowdTarget::Point(north(r, 0))).unwrap();
            }
        }
        a.step();
    }
    let first = a.save_state();
    let mut b = yard(100);
    b.world.insert_resource(Jobs::with_threads(1));
    b.restore(&first).unwrap();
    // Saved again before b runs a tick: the graph b restored is still pending.
    let second = b.save_state();
    let mut c = yard(100);
    c.world.insert_resource(Jobs::with_threads(1));
    c.restore(&second).unwrap();
    for _ in 0..600 {
        a.step();
        c.step();
    }
    assert_eq!(a.state_hash(), c.state_hash());
}

/// A wall post moved while rows walk: the graph is made again only round it, and a snapshot
/// taken while that part is made runs on as the world it came from, on 1 and 4 threads (the
/// restored world builds its graph whole, so the part made again must be the whole graph).
#[test]
fn a_graph_made_again_round_a_moved_post_matches_after_a_snapshot() {
    let make = |threads: usize| {
        let mut sim = yard(100);
        sim.world.insert_resource(Jobs::with_threads(threads));
        sim
    };
    let go = |sim: &mut Sim, from: u32, to: u32| {
        for t in from..to {
            if t == 5 {
                for r in 0..100 {
                    crowd::send_row(&mut sim.world, CROWD, r, CrowdTarget::Point(north(r, 0))).unwrap();
                }
            }
            if t == 60 {
                // Post 3 of the wall steps 3 m aside: a gap opens where it stood.
                let e = sim
                    .world
                    .query::<(bevy_ecs::entity::Entity, &engine_core::scene::SceneId)>()
                    .iter(&sim.world)
                    .find(|(_, id)| id.0 == 23)
                    .map(|(e, _)| e)
                    .unwrap();
                sim.world.get_mut::<Transform>(e).unwrap().translation = Vec3::new(-32.5, 0.0, 3.0);
            }
            sim.step();
        }
    };
    let mut a = make(4);
    go(&mut a, 0, 62);
    let snap = a.save_state();
    let mut b = make(1);
    b.restore(&snap).unwrap();
    go(&mut a, 62, 1500);
    go(&mut b, 62, 1500);
    assert_eq!(a.state_hash(), b.state_hash());
    let s = crowd::summary(&a.world, CROWD, &CrowdFilter::default(), 0).unwrap();
    assert!(status(&a, "arrived") > 90, "{:?}", s.status);
}

/// Posts of the wall moved while the graph is still being made again round another: a snapshot
/// taken at any tick of that runs on as the world it came from. (A post moved between the
/// snapshot and the restored world's first tick is stamped there without counting as a change.)
#[test]
fn posts_moved_one_after_another_match_after_a_snapshot() {
    let go = |sim: &mut Sim, from: u32, to: u32| {
        for t in from..to {
            if t == 5 {
                for r in 0..100 {
                    crowd::send_row(&mut sim.world, CROWD, r, CrowdTarget::Point(north(r, 0))).unwrap();
                }
            }
            if let Some(k) = [60, 62, 64].iter().position(|&at| at == t) {
                let mut q = sim
                    .world
                    .query::<(&engine_core::scene::SceneId, &mut Transform)>();
                let post = q
                    .iter_mut(&mut sim.world)
                    .find(|(id, _)| id.0 == 23 + 4 * k as u64);
                post.unwrap().1.translation.z += 3.0;
            }
            sim.step();
        }
    };
    let mut a = yard(100);
    a.world.insert_resource(Jobs::with_threads(2));
    let mut snaps = Vec::new();
    for t in 0..70 {
        go(&mut a, t, t + 1);
        if t >= 60 && t != 61 && t != 63 {
            snaps.push((t + 1, a.save_state()));
        }
    }
    go(&mut a, 70, 300);
    for (at, snap) in snaps {
        let mut b = yard(100);
        b.world.insert_resource(Jobs::with_threads(2));
        b.restore(&snap).unwrap();
        go(&mut b, at, 300);
        assert_eq!(a.state_hash(), b.state_hash(), "from tick {at}");
    }
}
