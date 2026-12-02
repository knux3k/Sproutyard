//! Navigation on flat areas (decision 0485, package NAV-1): a 3D room whose ground comes from
//! box casts against colliders and a 2D top-down map whose cells are blocked by colliders.
//! Agents reach goals round walls, wait in order when searches are capped, report
//! `Unreachable` for a sealed room; re-baking after a wall moves changes only the touched
//! tiles; runs repeat on any thread count and after a snapshot.

use marionette_core::Sim;
use marionette_core::scene::SceneId;
use marionette_core::spatial::Transform;
use marionette_jobs::Jobs;
use marionette_nav::{NavAgentState, NavSettings, NavStatus, NavWorld};
use std::sync::Arc;

fn modules() -> marionette_core::Modules {
    Arc::new(vec![
        Box::new(marionette_input::InputModule) as Box<dyn marionette_core::Module>,
        Box::new(marionette_physics::PhysicsModule),
        Box::new(marionette_nav::NavModule),
    ])
}

fn example(name: &str) -> Sim {
    let dir = std::path::PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/../../examples"));
    let text = std::fs::read_to_string(dir.join(name)).unwrap();
    Sim::with_modules(&text, Some(name), 1, modules(), dir).unwrap()
}

fn statuses(sim: &mut Sim) -> Vec<(u64, NavStatus)> {
    let mut q = sim.world.query::<(&SceneId, &NavAgentState)>();
    let mut v: Vec<(u64, NavStatus)> = q.iter(&sim.world).map(|(i, s)| (i.0, s.status)).collect();
    v.sort_by_key(|x| x.0);
    v
}

fn position(sim: &mut Sim, id: u64) -> [f32; 3] {
    let mut q = sim.world.query::<(&SceneId, &Transform)>();
    let t = q.iter(&sim.world).find(|(i, _)| i.0 == id).unwrap().1.translation;
    [t.x, t.y, t.z]
}

fn entity(sim: &mut Sim, id: u64) -> bevy_ecs::entity::Entity {
    let mut q = sim.world.query::<(bevy_ecs::entity::Entity, &SceneId)>();
    q.iter(&sim.world).find(|(_, i)| i.0 == id).unwrap().0
}

/// Runs until every walker arrived (agents 100..=105) and checks the locked-out agent (106).
fn walkers_arrive_and_the_sealed_room_is_unreachable(name: &str, ticks: u32) -> Sim {
    let mut sim = example(name);
    for _ in 0..ticks {
        sim.step();
    }
    let st = statuses(&mut sim);
    assert_eq!(st.len(), 7, "{st:?}");
    for (id, s) in &st[..6] {
        assert_eq!(*s, NavStatus::Arrived, "{name}: walker {id} is {s:?}: {st:?}");
    }
    assert_eq!(st[6].1, NavStatus::Unreachable, "{name}: {st:?}");
    sim
}

#[test]
fn room_3d_walkers_go_round_the_wall_and_the_sealed_room_is_unreachable() {
    let mut sim = walkers_arrive_and_the_sealed_room_is_unreachable("nav-room.scene.json", 1500);
    // Walkers crossed the middle wall (x = 0) through its gap at z > 6.
    for id in 100..106 {
        let p = position(&mut sim, id);
        assert!(p[0] > 5.0, "walker {id} at {p:?}");
        assert!((p[1] - 0.25).abs() < 0.05, "on the floor: {p:?}");
    }
    // Ground comes from the colliders: the low step is 0.2 m up, walls are blocked.
    let nav = sim.world.resource::<NavWorld>();
    let g = nav.grid(10).unwrap();
    let step = g.cell_of([-6.0, 0.0, 2.0]);
    assert!(
        (g.height[step as usize] - 0.2).abs() < 0.03,
        "{}",
        g.height[step as usize]
    );
    assert!(g.weight(step) > 0);
    assert_eq!(g.weight(g.cell_of([0.0, 0.0, 0.0])), 0, "middle wall");
    assert!(g.weight(g.cell_of([0.0, 0.0, 8.0])) > 0, "the gap is open");
}

#[test]
fn top_down_2d_walkers_go_round_the_wall_and_keep_their_z() {
    let mut sim = walkers_arrive_and_the_sealed_room_is_unreachable("nav-topdown2d.scene.json", 1500);
    for id in 100..106 {
        let p = position(&mut sim, id);
        assert!(p[0] > 5.0, "walker {id} at {p:?}");
        assert_eq!(p[2], 0.1, "2D agents keep their z");
    }
    let nav = sim.world.resource::<NavWorld>();
    let g = nav.grid(10).unwrap();
    // The area's local z is the world y in 2D.
    assert_eq!(g.weight(g.cell_of([0.0, 0.0, 0.0])), 0, "middle wall");
    assert!(g.weight(g.cell_of([0.0, 0.0, 6.0])) > 0, "the gap is open");
}

#[test]
fn capped_searches_serve_agents_in_order() {
    for name in ["nav-room.scene.json", "nav-topdown2d.scene.json"] {
        let mut sim = example(name);
        sim.world.insert_resource(NavSettings {
            searches_per_tick: 2,
            ..NavSettings::default()
        });
        // Tick 1 bakes the area after the physics step; everyone waits.
        sim.step();
        let st = statuses(&mut sim);
        assert!(st.iter().all(|s| s.1 == NavStatus::Waiting), "{name}: {st:?}");
        sim.step();
        let st = statuses(&mut sim);
        let waiting: Vec<u64> = st
            .iter()
            .filter(|s| s.1 == NavStatus::Waiting)
            .map(|s| s.0)
            .collect();
        assert_eq!(waiting, vec![102, 103, 104, 105, 106], "{name}: {st:?}");
        sim.step();
        let st = statuses(&mut sim);
        let waiting: Vec<u64> = st
            .iter()
            .filter(|s| s.1 == NavStatus::Waiting)
            .map(|s| s.0)
            .collect();
        assert_eq!(waiting, vec![104, 105, 106], "{name}: {st:?}");
        for _ in 0..1500 {
            sim.step();
        }
        let st = statuses(&mut sim);
        assert!(
            st[..6].iter().all(|s| s.1 == NavStatus::Arrived),
            "{name}: {st:?}"
        );
    }
}

/// Grid data per cell, for comparing bakes.
fn cells(sim: &Sim) -> Vec<(u8, u32, u16)> {
    let nav = sim.world.resource::<NavWorld>();
    let g = nav.grid(10).unwrap();
    (0..g.cells())
        .map(|c| (g.base[c], g.height[c].to_bits(), g.blocks[c]))
        .collect()
}

#[test]
fn rebaking_after_a_wall_moves_changes_only_the_touched_tiles() {
    for (name, wall, to) in [
        ("nav-room.scene.json", 25, [0.0, 1.0, 4.0]),
        ("nav-topdown2d.scene.json", 24, [0.0, 2.0, 0.0]),
    ] {
        let run = |threads: usize| {
            let mut sim = example(name);
            sim.world.insert_resource(Jobs::with_threads(threads));
            for _ in 0..30 {
                sim.step();
            }
            let before = cells(&sim);
            // Move the middle wall by 6 m (z in 3D, y in 2D), step so physics sees it, rebake.
            let e = entity(&mut sim, wall);
            let old = sim.world.get::<Transform>(e).unwrap().translation;
            sim.world.get_mut::<Transform>(e).unwrap().translation.x = to[0];
            sim.world.get_mut::<Transform>(e).unwrap().translation.y = to[1];
            sim.world.get_mut::<Transform>(e).unwrap().translation.z = to[2];
            sim.step();
            let spot = [old.x, old.y, old.z];
            marionette_nav::rebake(&mut sim.world, 10, spot, 9.0).unwrap();
            let after = cells(&sim);
            for _ in 0..600 {
                sim.step();
            }
            (sim.state_hash(), before, after, spot)
        };
        let (hash, before, after, spot) = run(1);
        let (hash4, _, after4, _) = run(4);
        assert_eq!(hash, hash4, "{name}: same on 1 and 4 threads");
        assert_eq!(after, after4);
        let mut sim = example(name);
        sim.step();
        let nav = sim.world.resource::<NavWorld>();
        let g = nav.grid(10).unwrap();
        let changed: Vec<usize> = (0..g.cells()).filter(|&c| before[c] != after[c]).collect();
        assert!(!changed.is_empty(), "{name}: the wall moved");
        // Every changed cell is in a tile within the rebake radius (9 m + clearance + cell +
        // a tile) of the spot; tiles far away are untouched.
        let (i0, j0, i1, j1) = match g.shape {
            marionette_nav::grid::Shape::Flat { w, cell, .. } => {
                let local = if name.contains("2d") {
                    [spot[0], 0.0, spot[1]]
                } else {
                    spot
                };
                let c = g.cell_of(local);
                let (ci, cj) = ((c % w) as i64, (c / w) as i64);
                let r = ((9.0 + 0.3 + cell) / cell).ceil() as i64 + 16 + 3;
                (ci - r, cj - r, ci + r, cj + r)
            }
            _ => unreachable!(),
        };
        let w = g.n as i64;
        for &c in &changed {
            let (i, j) = (c as i64 % w, c as i64 / w);
            assert!(
                i >= i0 && i <= i1 && j >= j0 && j <= j1,
                "{name}: cell {c} ({i}, {j}) changed"
            );
        }
        let untouched = g.tiles() - {
            let mut t: Vec<u32> = changed.iter().map(|&c| g.tile_of(c as u32)).collect();
            t.sort_unstable();
            t.dedup();
            t.len()
        };
        assert!(untouched > 0, "{name}: some tiles untouched");
    }
}

#[test]
fn flat_runs_repeat_on_any_thread_count_and_after_a_snapshot() {
    for name in ["nav-room.scene.json", "nav-topdown2d.scene.json"] {
        let run = |threads: usize| {
            let mut sim = example(name);
            sim.world.insert_resource(Jobs::with_threads(threads));
            for _ in 0..400 {
                sim.step();
            }
            sim.state_hash()
        };
        let one = run(1);
        assert_eq!(one, run(4), "{name}");
        let mut a = example(name);
        for _ in 0..150 {
            a.step();
        }
        let snap = a.save_state();
        for _ in 0..250 {
            a.step();
        }
        let mut b = example(name);
        b.restore(&snap).unwrap();
        for _ in 0..250 {
            b.step();
        }
        assert_eq!(a.state_hash(), b.state_hash(), "{name}");
        assert_eq!(a.state_hash(), one, "{name}");
    }
}

#[test]
fn nav_path_goes_through_the_gap() {
    let mut sim = example("nav-room.scene.json");
    assert!(
        marionette_nav::find_path(&sim.world, 10, [0.0; 3], [1.0, 0.0, 1.0]).is_none(),
        "baked after the first step"
    );
    sim.step();
    let (pts, complete) =
        marionette_nav::find_path(&sim.world, 10, [-8.0, 0.0, -6.0], [7.0, 0.0, -2.0]).unwrap();
    assert!(complete);
    assert!(pts.iter().any(|p| p[2] > 6.0), "through the gap: {pts:?}");
    let (_, complete) =
        marionette_nav::find_path(&sim.world, 10, [-8.0, 0.0, -6.0], [7.0, 0.0, -7.0]).unwrap();
    assert!(!complete, "sealed room");
}

#[test]
fn crowd_of_a_thousand_runs_match_on_one_and_many_threads() {
    let run = |threads: usize| {
        let mut sim = example("nav-flat-crowd.scene.json");
        sim.world.insert_resource(Jobs::with_threads(threads));
        for _ in 0..240 {
            sim.step();
        }
        sim.state_hash()
    };
    let one = run(1);
    assert_eq!(one, run(4));
}
