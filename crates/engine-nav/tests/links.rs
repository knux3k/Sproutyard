//! Package NAV-2 (decisions 0487 and 0488): links, costs, size classes and floors. A
//! two-floor building (`examples/nav-floors.scene.json`): agents climb a ladder link, walk
//! through a doorway a door link can close, walk under the upper floor and come down; one
//! too large for the doorway is `Unreachable`. In `examples/nav-costs.scene.json` routes
//! bend round a mud box and along a road. Runs repeat on any thread count and after a
//! snapshot.

use engine_core::Sim;
use engine_core::scene::SceneId;
use engine_core::spatial::Transform;
use engine_jobs::Jobs;
use engine_nav::{NavAgentState, NavCrossing, NavLink, NavLinkKind, NavStatus, NavWorld};
use std::sync::Arc;

fn modules() -> engine_core::Modules {
    Arc::new(vec![
        Box::new(engine_input::InputModule) as Box<dyn engine_core::Module>,
        Box::new(engine_physics::PhysicsModule),
        Box::new(engine_nav::NavModule),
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

#[test]
fn two_floors_ladder_and_doorway() {
    let mut sim = example("nav-floors.scene.json");
    sim.step();
    {
        // Under the upper floor a column holds two floors: its top at 3 m and the ground.
        let nav = sim.world.resource::<NavWorld>();
        let g = nav.grid(10).unwrap();
        assert_eq!(g.layers(), 2);
        let up = g.cell_of([-3.0, 3.0, 4.0]);
        let down = g.cell_of([-3.0, 0.0, 4.0]);
        assert_ne!(up, down);
        assert!(
            (g.height[up as usize] - 3.0).abs() < 0.05,
            "{}",
            g.height[up as usize]
        );
        assert!(
            g.height[down as usize].abs() < 0.05,
            "{}",
            g.height[down as usize]
        );
        assert!(g.weight(up) > 0 && g.weight(down) > 0);
        assert_eq!(g.column(up), g.column(down));
    }
    sim.step();
    assert!(
        !sim.world
            .resource::<NavWorld>()
            .grid(10)
            .unwrap()
            .links
            .is_empty(),
        "the ladder is an edge once the area is baked"
    );
    let mut crossed = std::collections::BTreeSet::new();
    let mut st = Vec::new();
    for _ in 0..2400 {
        sim.step();
        let mut q = sim.world.query::<(&SceneId, &NavCrossing)>();
        for (id, c) in q.iter(&sim.world) {
            assert_eq!(c.kind, NavLinkKind::Ladder);
            crossed.insert(id.0);
        }
        st = statuses(&mut sim);
        if st[..4].iter().all(|s| s.1 == NavStatus::Arrived) && st[4].1 == NavStatus::Unreachable {
            break;
        }
    }
    for (id, s) in &st[..4] {
        assert_eq!(*s, NavStatus::Arrived, "agent {id}: {st:?}");
    }
    assert_eq!(st[4].1, NavStatus::Unreachable, "too big for the doorway: {st:?}");
    assert_eq!(
        crossed,
        [100, 101, 103].into(),
        "climbers and the one coming down"
    );
    for id in [100, 101] {
        let p = position(&mut sim, id);
        assert!(
            p[0] < -5.5 && (p[1] - 3.25).abs() < 0.05,
            "agent {id} upstairs, west: {p:?}"
        );
    }
    for id in [102, 103] {
        let p = position(&mut sim, id);
        assert!((p[1] - 0.25).abs() < 0.05, "agent {id} on the ground: {p:?}");
    }
    let p = position(&mut sim, 104);
    assert!(
        p[0] > -5.0 && p[1] > 3.0,
        "the big one stays east of the doorway: {p:?}"
    );
}

#[test]
fn a_closed_door_link_blocks_its_doorway_until_it_opens() {
    let mut sim = example("nav-floors.scene.json");
    let door = entity(&mut sim, 31);
    sim.world.get_mut::<NavLink>(door).unwrap().open = false;
    for _ in 0..900 {
        sim.step();
    }
    let st = statuses(&mut sim);
    assert_eq!(st[0].1, NavStatus::Unreachable, "{st:?}");
    assert_eq!(
        st[2].1,
        NavStatus::Arrived,
        "the ground floor is not behind the door: {st:?}"
    );
    let p = position(&mut sim, 100);
    assert!(
        p[0] > -5.0 || p[1] < 1.0,
        "not in the room behind the door: {p:?}"
    );
    sim.world.get_mut::<NavLink>(door).unwrap().open = true;
    for _ in 0..900 {
        sim.step();
    }
    let st = statuses(&mut sim);
    assert_eq!(st[0].1, NavStatus::Arrived, "{st:?}");
}

#[test]
fn a_closed_ladder_is_not_taken() {
    let mut sim = example("nav-floors.scene.json");
    let ladder = entity(&mut sim, 30);
    sim.world.get_mut::<NavLink>(ladder).unwrap().open = false;
    sim.step();
    sim.step();
    let (_, complete) = engine_nav::find_path(&sim.world, 10, [6.0, 0.0, 4.0], [-8.0, 3.0, 0.0]).unwrap();
    assert!(!complete, "no way up");
    sim.world.get_mut::<NavLink>(ladder).unwrap().open = true;
    sim.step();
    let (pts, complete) = engine_nav::find_path(&sim.world, 10, [6.0, 0.0, 4.0], [-8.0, 3.0, 0.0]).unwrap();
    assert!(complete);
    // The ladder's two ends are corners.
    assert!(
        pts.iter().any(|p| (p[0] - 1.0).abs() < 0.01 && p[1].abs() < 0.05),
        "{pts:?}"
    );
    assert!(
        pts.iter()
            .any(|p| (p[0] + 1.0).abs() < 0.01 && (p[1] - 3.0).abs() < 0.05),
        "{pts:?}"
    );
    let (_, complete) =
        engine_nav::find_path_for(&mut sim.world, 10, [-2.0, 3.0, -6.0], [-8.0, 3.0, -6.0], 0.8).unwrap();
    assert!(!complete, "too big for the doorway");
    let (_, complete) =
        engine_nav::find_path_for(&mut sim.world, 10, [-2.0, 3.0, -6.0], [-8.0, 3.0, -6.0], 0.2).unwrap();
    assert!(complete, "small enough");
}

#[test]
fn costs_bend_routes_round_mud_and_onto_a_road() {
    let mut sim = example("nav-costs.scene.json");
    let (mut widest, mut south) = (0.0f32, 0.0f32);
    for _ in 0..900 {
        sim.step();
        widest = widest.max(position(&mut sim, 100)[2].abs());
        south = south.min(position(&mut sim, 101)[2]);
    }
    let st = statuses(&mut sim);
    assert!(st.iter().all(|s| s.1 == NavStatus::Arrived), "{st:?}");
    assert!(widest > 5.0, "round the mud (|z| up to {widest})");
    assert!(south < -7.0, "along the road (z down to {south})");
    // Without the boxes the same route is straight.
    let (pts, _) = engine_nav::find_path(&sim.world, 10, [-8.0, 0.0, 0.0], [8.0, 0.0, 0.0]).unwrap();
    assert!(pts.iter().any(|p| p[2].abs() > 5.0), "{pts:?}");
    for id in [50, 51] {
        let e = entity(&mut sim, id);
        sim.world.despawn(e);
    }
    sim.step();
    let (pts, _) = engine_nav::find_path(&sim.world, 10, [-8.0, 0.0, 0.0], [8.0, 0.0, 0.0]).unwrap();
    assert_eq!(pts.len(), 2, "{pts:?}");
}

#[test]
fn link_runs_repeat_on_any_thread_count_and_after_a_snapshot() {
    for name in ["nav-floors.scene.json", "nav-costs.scene.json"] {
        let run = |threads: usize| {
            let mut sim = example(name);
            sim.world.insert_resource(Jobs::with_threads(threads));
            for _ in 0..600 {
                sim.step();
            }
            sim.state_hash()
        };
        let one = run(1);
        assert_eq!(one, run(4), "{name}");
        let mut a = example(name);
        for _ in 0..300 {
            a.step();
        }
        let snap = a.save_state();
        for _ in 0..300 {
            a.step();
        }
        let mut b = example(name);
        b.restore(&snap).unwrap();
        for _ in 0..300 {
            b.step();
        }
        assert_eq!(a.state_hash(), b.state_hash(), "{name}");
        assert_eq!(a.state_hash(), one, "{name}");
    }
}
