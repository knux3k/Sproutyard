//! Navigation that follows the ground as it changes (decision 0494, package NAV-6): an area
//! with `NavGround` reads its heights through the core ground seam, agents route round a pit
//! dug in their way and up a ramp raised for them, a large change is read a capped number of
//! cells per tick, oldest first, layer numbers become step costs, cells over no ground are
//! closed and an agent whose goal lies there stops at the edge with a `NavGroundEdge`; runs
//! repeat on 1 and 4 threads and after a snapshot taken while changes wait.
//!
//! The ground comes from a small test module that fills the seam from boxes, so these tests
//! do not depend on the terrain crate (the scenario tests in `engine-cli` use real terrain).

use bevy_ecs::prelude::*;
use engine_core::Sim;
use engine_core::ground::{GroundAccess, GroundChanges, GroundLog, GroundRead, GroundRect, NO_GROUND};
use engine_core::module::Stage;
use engine_core::scene::SceneId;
use engine_core::spatial::Transform;
use engine_jobs::Jobs;
use engine_nav::{NavAgentState, NavGroundEdge, NavStatus, NavWorld};
use std::sync::Arc;

/// Ground: `base_mm` inside `extent` (x0, x1, z0, z1 in mm; no ground outside), then each box
/// `(x0, x1, z0, z1, height)` in order sets the samples inside it (`NO_GROUND` makes a hole of
/// no ground). Layer 1 covers `paint` boxes fully. `pending` is what `changed` reports; it is
/// cleared at the end of each tick.
#[derive(Resource, Default, Clone)]
struct Boxes {
    base_mm: i64,
    extent: [i64; 4],
    boxes: Vec<[i64; 5]>,
    paint: Vec<[i64; 4]>,
    numbers: [i64; 2],
    pending: Vec<GroundRect>,
    /// Boxes put at the end of the tick, after navigation read the ground (decision 0897).
    late: Vec<[i64; 5]>,
    /// The numbered changes, for [`Numbered`].
    log: GroundLog,
}

fn inside(q: &[i64], x: i64, z: i64) -> bool {
    x >= q[0] && x < q[1] && z >= q[2] && z < q[3]
}

fn sample_centres(r: &GroundRead) -> impl Iterator<Item = (usize, i64, i64)> + '_ {
    (0..r.rows).flat_map(move |j| {
        (0..r.columns).map(move |i| {
            let x = r.x_mm + i as i64 * r.cell_mm + r.cell_mm / 2;
            let z = r.z_mm + j as i64 * r.cell_mm + r.cell_mm / 2;
            (j * r.columns + i, x, z)
        })
    })
}

fn heights(world: &World, r: &GroundRead, out: &mut [i64]) -> usize {
    let Some(b) = world.get_resource::<Boxes>() else {
        return 0;
    };
    let mut on = 0;
    for (k, x, z) in sample_centres(r) {
        let h = if inside(&b.extent, x, z) {
            b.boxes
                .iter()
                .rev()
                .find(|q| inside(&q[..], x, z))
                .map_or(b.base_mm, |q| q[4])
        } else {
            NO_GROUND
        };
        on += usize::from(h != NO_GROUND);
        out[k] = h;
    }
    on
}

fn weights(world: &World, r: &GroundRead, out: &mut [[u8; 4]]) -> usize {
    let Some(b) = world.get_resource::<Boxes>() else {
        return 0;
    };
    for (k, x, z) in sample_centres(r) {
        out[k] = if b.paint.iter().any(|q| inside(q, x, z)) {
            [0, 255, 0, 0]
        } else {
            [255, 0, 0, 0]
        };
    }
    r.len()
}

fn numbers(world: &World, _: i64, _: i64, layer: usize, out: &mut Vec<i64>) {
    if let Some(b) = world.get_resource::<Boxes>()
        && let Some(n) = b.numbers.get(layer)
    {
        out.extend_from_slice(&[7, *n]);
    }
}

fn changed(world: &World, out: &mut Vec<GroundRect>) {
    if let Some(b) = world.get_resource::<Boxes>() {
        out.extend_from_slice(&b.pending);
    }
}

fn end(mut b: ResMut<Boxes>) {
    let late = std::mem::take(&mut b.late);
    for q in late {
        let r = rect(q);
        b.boxes.push(q);
        b.pending.push(r);
        b.log.push(r);
    }
    b.pending.clear();
    b.log.end_tick();
}

fn rect(q: [i64; 5]) -> GroundRect {
    GroundRect {
        x_mm: q[0],
        z_mm: q[2],
        width_mm: q[1] - q[0],
        depth_mm: q[3] - q[2],
    }
}

/// Adds numbered changes to the test ground (decision 0897).
struct Numbered;

impl engine_core::Module for Numbered {
    fn name(&self) -> &'static str {
        "test_ground_numbered"
    }

    fn init(&self, world: &mut World) -> engine_core::Result<()> {
        world.insert_resource(GroundChanges {
            since: |w, from, out| w.get_resource::<Boxes>().map_or(0, |b| b.log.since(from, out)),
        });
        Ok(())
    }
}

struct TestGround;

impl engine_core::Module for TestGround {
    fn name(&self) -> &'static str {
        "test_ground"
    }

    fn add_systems(&self, schedule: &mut Schedule) {
        schedule.add_systems(end.in_set(Stage::End));
    }

    fn init(&self, world: &mut World) -> engine_core::Result<()> {
        world.insert_resource(Boxes {
            extent: [-20_000, 20_000, -20_000, 20_000],
            numbers: [100, 100],
            ..Boxes::default()
        });
        world.insert_resource(GroundAccess {
            heights,
            weights,
            version: |_, _, _| 0,
            changed,
            numbers,
            height_at: |_, _, _| None,
            edit: |_, _| Err("test ground".into()),
            coarse_heights: |w, r, _, out| heights(w, r, out),
        });
        Ok(())
    }
}

fn modules() -> engine_core::Modules {
    Arc::new(vec![
        Box::new(engine_input::InputModule) as Box<dyn engine_core::Module>,
        Box::new(TestGround),
        Box::new(engine_nav::NavModule),
    ])
}

fn at(x: f32, y: f32, z: f32) -> String {
    format!(
        r#""Transform":{{"translation":{{"x":{x},"y":{y},"z":{z}}},"rotation":{{"x":0.0,"y":0.0,"z":0.0,"w":1.0}},"scale":{{"x":1.0,"y":1.0,"z":1.0}}}}"#
    )
}

/// A 40 m area of 0.5 m cells following the ground (`ground` is the `NavGround` JSON), and
/// agents from `starts` to `goal`.
fn scene(ground: &str, starts: &[(f32, f32)], goal: (f32, f32, f32)) -> String {
    let mut ents = vec![format!(
        r#"{{"id":10,"components":{{"NavArea":{{"size":{{"x":40.0,"y":20.0,"z":40.0}},"cell":0.5,"max_grade":1.0,"step_height":0.3,"clearance":0.3}},
        "NavGround":{ground},{}}}}}"#,
        at(0.0, 0.0, 0.0)
    )];
    for (k, (x, z)) in starts.iter().enumerate() {
        ents.push(format!(
            r#"{{"id":{},"components":{{"NavAgent":{{"surface":10,"goal":{{"x":{},"y":{},"z":{}}},"active":true,"speed":3.0,
            "acceleration":8.0,"radius":0.3,"height":0.0,"arrive_distance":1.2,"drive":"Direct"}},{}}}}}"#,
            100 + k,
            goal.0,
            goal.1,
            goal.2,
            at(*x, 0.0, *z)
        ));
    }
    format!(
        r#"{{"format":"marionette.scene","version":1,"entities":[{}]}}"#,
        ents.join(",")
    )
}

const PLAIN: &str = r#"{"cells_per_tick":2048,"cost_number":-1}"#;

fn sim(text: &str) -> Sim {
    Sim::with_modules(text, Some("test.scene.json"), 1, modules(), std::env::temp_dir()).unwrap()
}

/// Puts box `q` (mm) on the ground and reports its rectangle changed this tick.
fn put(s: &mut Sim, q: [i64; 5]) {
    let mut b = s.world.resource_mut::<Boxes>();
    b.boxes.push(q);
    b.pending.push(rect(q));
    b.log.push(rect(q));
}

fn agents(sim: &mut Sim) -> Vec<(u64, NavStatus, [f32; 3])> {
    let mut q = sim.world.query::<(&SceneId, &NavAgentState, &Transform)>();
    let mut v: Vec<_> = q
        .iter(&sim.world)
        .map(|(i, s, t)| (i.0, s.status, [t.translation.x, t.translation.y, t.translation.z]))
        .collect();
    v.sort_by_key(|a| a.0);
    v
}

const PIT: [i64; 5] = [-3_000, 3_000, -8_000, 8_000, -3_000];
const STARTS: [(f32, f32); 3] = [(-15.0, -1.0), (-15.0, 0.0), (-15.0, 1.0)];

/// The pit run: agents set off; at tick 5 a 6 m by 16 m pit 3 m deep is dug across their way.
fn pit_run(threads: usize, ticks: u32) -> Sim {
    let mut s = sim(&scene(PLAIN, &STARTS, (15.0, 0.0, 0.0)));
    s.world.insert_resource(Jobs::with_threads(threads));
    for t in 0..ticks {
        if t == 5 {
            put(&mut s, PIT);
        }
        s.step();
    }
    s
}

#[test]
fn agents_route_round_a_pit_dug_in_their_way() {
    let mut s = sim(&scene(PLAIN, &STARTS, (15.0, 0.0, 0.0)));
    for t in 0..1500 {
        if t == 5 {
            put(&mut s, PIT);
        }
        s.step();
        for (id, _, p) in agents(&mut s) {
            let in_pit = p[0].abs() < 3.0 && p[2].abs() < 8.0;
            assert!(!in_pit, "tick {t}: agent {id} walked into the pit at {p:?}");
            assert!(p[1].abs() < 0.01, "tick {t}: agent {id} off the ground at {p:?}");
        }
    }
    for (id, st, p) in agents(&mut s) {
        assert_eq!(st, NavStatus::Arrived, "agent {id} at {p:?}");
    }
    // The pit's cells hold its depth; the cells next to its rim are closed by the step.
    let nav = s.world.resource::<NavWorld>();
    let g = nav.grid(10).unwrap();
    let c = g.cell_of([0.0, 0.0, 0.0]);
    assert!(
        (g.height[c as usize] + 3.0).abs() < 1e-3,
        "{}",
        g.height[c as usize]
    );
    assert_eq!(g.weight(g.cell_of([-3.2, 0.0, 0.0])), 0, "rim");
    assert!(g.weight(g.cell_of([-6.0, 0.0, 0.0])) > 0, "away from the rim");
    assert_eq!(nav.ground_waiting(10), Some(0));
}

#[test]
fn agents_climb_a_ramp_raised_for_them() {
    // A 2 m cliff at x = 5; the goal is on top.
    let mut s = sim(&scene(PLAIN, &STARTS, (12.0, 2.0, 0.0)));
    put(&mut s, [5_000, 20_000, -20_000, 20_000, 2_000]);
    for _ in 0..200 {
        s.step();
    }
    for (id, st, p) in agents(&mut s) {
        assert_eq!(
            st,
            NavStatus::Partial,
            "agent {id} cannot climb the cliff yet: {p:?}"
        );
        assert!(p[0] < 5.0, "{p:?}");
    }
    // A ramp from x = 1 to 5, rising 0.25 m every half metre (grade 0.5, steps under 0.3 m).
    for k in 0..8 {
        let x0 = 1_000 + k * 500;
        put(&mut s, [x0, x0 + 500, -2_500, 2_500, (k + 1) * 250]);
    }
    for _ in 0..600 {
        s.step();
    }
    for (id, st, p) in agents(&mut s) {
        assert_eq!(st, NavStatus::Arrived, "agent {id} at {p:?}");
        assert!((p[1] - 2.0).abs() < 0.01, "on top: {p:?}");
    }
}

#[test]
fn a_large_change_is_read_a_capped_number_of_cells_per_tick() {
    let ground = r#"{"cells_per_tick":1024,"cost_number":-1}"#;
    let mut s = sim(&scene(ground, &[], (0.0, 0.0, 0.0)));
    s.step();
    // A 32 m square (64 x 64 cells, plus a one-cell ring for the slope at its edge).
    put(&mut s, [-16_000, 16_000, -16_000, 16_000, 500]);
    let mut waits = Vec::new();
    for _ in 0..8 {
        s.step();
        waits.push(s.world.resource::<NavWorld>().ground_waiting(10).unwrap());
    }
    // Whole rows of 67 cells (64 and the ring, cut where the square ends on a cell's edge):
    // 15 rows, 1,005 cells, a tick.
    let all = 67 * 67;
    assert_eq!(waits[0], all - 1005, "{waits:?}");
    assert_eq!(waits[1], all - 2010, "{waits:?}");
    assert_eq!(waits[4], 0, "{waits:?}");
    // Oldest first: a later small change waits behind the large one.
    put(&mut s, [-16_000, 16_000, -16_000, 16_000, 0]);
    s.step();
    put(&mut s, [18_000, 19_000, 18_000, 19_000, 100]);
    s.step();
    let nav = s.world.resource::<NavWorld>();
    let g = nav.grid(10).unwrap();
    assert!(
        (g.height[g.cell_of([18.5, 0.0, 18.5]) as usize]).abs() < 1e-6,
        "not read yet"
    );
    assert!(nav.ground_waiting(10).unwrap() > 0);
    // Still ground costs nothing.
    for _ in 0..10 {
        s.step();
    }
    assert_eq!(s.world.resource::<NavWorld>().ground_waiting(10), Some(0));
    let g = s.world.resource::<NavWorld>().grid(10).unwrap();
    assert!((g.height[g.cell_of([18.5, 0.0, 18.5]) as usize] - 0.1).abs() < 1e-6);
}

#[test]
fn layer_numbers_become_step_costs() {
    // Layer 1 (painted in a band across the straight way) costs number 1 of its numbers.
    let run = |pct: i64| {
        let ground = r#"{"cells_per_tick":0,"cost_number":1}"#;
        let mut s = sim(&scene(ground, &[(-10.0, 0.0)], (10.0, 0.0, 0.0)));
        {
            let mut b = s.world.resource_mut::<Boxes>();
            b.paint.push([-2_000, 2_000, -6_000, 6_000]);
            b.numbers = [100, pct];
        }
        let mut most = 0.0f32;
        for _ in 0..600 {
            s.step();
            let p = agents(&mut s)[0].2;
            most = most.max(p[2].abs());
        }
        let st = agents(&mut s)[0].1;
        (st, most)
    };
    let (st, straight) = run(100);
    assert_eq!(st, NavStatus::Arrived);
    assert!(
        straight < 0.5,
        "a normal layer is walked straight over: {straight}"
    );
    let (st, round) = run(800);
    assert_eq!(st, NavStatus::Arrived);
    assert!(round > 5.0, "a dear layer is walked round: {round}");
    let (st, _) = run(0);
    assert_eq!(
        st,
        NavStatus::Arrived,
        "a layer that is not walkable is gone round"
    );
}

/// A cost box over layers that cost, on ground that is raised and painted again under it
/// (decision 0828): after each change the table is the box over the ground's own costs, where
/// the box still reaches the ground's height.
#[test]
fn a_cost_box_lies_over_ground_painted_again_under_it() {
    let text = scene(r#"{"cells_per_tick":0,"cost_number":1}"#, &[], (0.0, 0.0, 0.0));
    let boxed = format!(
        r#"{{"id":20,"components":{{"NavCost":{{"surface":10,"size":{{"x":8.0,"y":1.0,"z":8.0}},"cost":3.0}},{}}}}},"#,
        at(0.0, 0.0, 0.0)
    );
    let mut s = sim(&text.replace("\"entities\":[", &format!("\"entities\":[{boxed}")));
    s.world.resource_mut::<Boxes>().numbers = [100, 250];
    let cost = |s: &Sim, x: f32| {
        let g = s.world.resource::<NavWorld>().grid(10).unwrap();
        let v = g.cost_pct.get(g.cell_of([x, 0.0, 0.25]) as usize);
        v.copied().unwrap_or(100)
    };
    for _ in 0..3 {
        s.step();
    }
    assert_eq!([cost(&s, 0.25), cost(&s, 6.25)], [300, 100]);
    // Mud painted half under the box, half beside it: the box still wins under it.
    let mud = [2_000i64, 8_000, -6_000, 6_000];
    let rect = GroundRect {
        x_mm: mud[0],
        z_mm: mud[2],
        width_mm: mud[1] - mud[0],
        depth_mm: mud[3] - mud[2],
    };
    {
        let mut b = s.world.resource_mut::<Boxes>();
        b.paint.push(mud);
        b.pending.push(rect);
    }
    for _ in 0..4 {
        s.step();
    }
    assert_eq!([cost(&s, 0.25), cost(&s, 3.25), cost(&s, 6.25)], [300, 300, 250]);
    // The ground raised out of the box's height: its own cost shows again there only.
    put(&mut s, [2_000, 8_000, -6_000, 6_000, 2_000]);
    for _ in 0..4 {
        s.step();
    }
    assert_eq!([cost(&s, 0.25), cost(&s, 3.25), cost(&s, 6.25)], [300, 250, 250]);
}

#[test]
fn cells_over_no_ground_are_closed_and_the_route_ends_at_the_edge() {
    // The ground ends at x = 10 (a tile not loaded beyond it); the goal is past it.
    let mut s = sim(&scene(PLAIN, &[(-10.0, 0.0)], (15.0, 0.0, 0.0)));
    s.world.resource_mut::<Boxes>().extent = [-20_000, 10_000, -20_000, 20_000];
    for _ in 0..600 {
        s.step();
    }
    let (_, st, p) = agents(&mut s)[0];
    // At the closest place: no route and no closer place.
    assert_eq!(st, NavStatus::Unreachable, "{p:?}");
    assert!(p[0] > 8.5 && p[0] < 10.0, "stopped at the edge: {p:?}");
    let mut q = s.world.query::<&NavGroundEdge>();
    let edges: Vec<NavGroundEdge> = q.iter(&s.world).copied().collect();
    assert_eq!(edges.len(), 1);
    assert_eq!(edges[0].goal.x, 15.0);
    // The tile loads: the edge is gone and the agent arrives.
    s.world.resource_mut::<Boxes>().extent = [-20_000, 20_000, -20_000, 20_000];
    put(&mut s, [10_000, 20_000, -20_000, 20_000, 0]);
    for _ in 0..300 {
        s.step();
    }
    assert_eq!(agents(&mut s)[0].1, NavStatus::Arrived);
    let mut q = s.world.query::<&NavGroundEdge>();
    assert_eq!(q.iter(&s.world).count(), 0);
}

#[test]
fn runs_repeat_on_one_and_four_threads_and_after_a_snapshot_with_changes_waiting() {
    let one = pit_run(1, 400).state_hash();
    assert_eq!(one, pit_run(4, 400).state_hash());
    // A small cap leaves the pit's cells waiting when the snapshot is taken.
    let ground = r#"{"cells_per_tick":200,"cost_number":-1}"#;
    let make = || sim(&scene(ground, &STARTS, (15.0, 0.0, 0.0)));
    let mut a = make();
    for t in 0..7 {
        if t == 5 {
            put(&mut a, PIT);
        }
        a.step();
    }
    assert!(a.world.resource::<NavWorld>().ground_waiting(10).unwrap() > 0);
    let snap = a.save_state();
    let ground_then = a.world.resource::<Boxes>().clone();
    for _ in 0..1200 {
        a.step();
    }
    let mut b = make();
    b.restore(&snap).unwrap();
    b.world.insert_resource(ground_then);
    for _ in 0..1200 {
        b.step();
    }
    assert_eq!(a.state_hash(), b.state_hash());
    for (id, st, p) in agents(&mut a) {
        assert_eq!(st, NavStatus::Arrived, "agent {id} at {p:?}");
    }
}

/// Decision 0897: a pit dug at the end of a tick, after navigation read the ground, is lost
/// to a reader of the per-tick list (cleared at that same end) and read at the next tick by
/// one that holds the number of the next change.
#[test]
fn a_pit_dug_after_the_read_reaches_an_area_that_reads_numbered_changes() {
    let height_at_pit = |numbered: bool| {
        let mut list: Vec<Box<dyn engine_core::Module>> =
            vec![Box::new(engine_input::InputModule), Box::new(TestGround)];
        if numbered {
            list.push(Box::new(Numbered));
        }
        list.push(Box::new(engine_nav::NavModule));
        let text = scene(PLAIN, &STARTS, (15.0, 0.0, 0.0));
        let mut s = Sim::with_modules(
            &text,
            Some("test.scene.json"),
            1,
            Arc::new(list),
            std::env::temp_dir(),
        )
        .unwrap();
        for t in 0..20 {
            if t == 5 {
                s.world.resource_mut::<Boxes>().late.push(PIT);
            }
            s.step();
        }
        let nav = s.world.resource::<NavWorld>();
        let g = nav.grid(10).unwrap();
        g.height[g.cell_of([0.0, 0.0, 0.0]) as usize]
    };
    assert!(height_at_pit(false).abs() < 1e-3, "the per-tick list loses it");
    assert!(
        (height_at_pit(true) + 3.0).abs() < 1e-3,
        "numbered changes keep it"
    );
}

/// Decisions 0897 and 0952: a snapshot taken while such a pit waits to be read, with an
/// obstacle moved after the step as well, runs on as the world it was taken of.
#[test]
fn a_snapshot_taken_while_a_late_pit_waits_runs_on_the_same() {
    let make = || {
        let list: Vec<Box<dyn engine_core::Module>> = vec![
            Box::new(engine_input::InputModule),
            Box::new(TestGround),
            Box::new(Numbered),
            Box::new(engine_nav::NavModule),
        ];
        Sim::with_modules(
            &scene(PLAIN, &STARTS, (15.0, 0.0, 0.0)),
            Some("test.scene.json"),
            1,
            Arc::new(list),
            std::env::temp_dir(),
        )
        .unwrap()
    };
    let mut a = make();
    for t in 0..6 {
        if t == 5 {
            a.world.resource_mut::<Boxes>().late.push(PIT);
        }
        a.step();
    }
    let post = engine_nav::NavObstacle {
        surface: engine_core::builtin::SceneRef(10),
        radius: 1.0,
    };
    a.world.spawn((SceneId(900), post, Transform::default()));
    let snap = a.save_state();
    let ground_then = a.world.resource::<Boxes>().clone();
    let mut b = make();
    b.restore(&snap).unwrap();
    b.world.insert_resource(ground_then);
    let height = |s: &Sim| {
        let g = s.world.resource::<NavWorld>().grid(10).unwrap();
        g.height[g.cell_of([0.0, 0.0, 0.0]) as usize]
    };
    assert!(height(&b).abs() < 1e-3, "the pit is not read yet");
    for t in 0..200 {
        a.step();
        b.step();
        assert_eq!(a.state_hash(), b.state_hash(), "tick {t} after the snapshot");
    }
    assert!((height(&b) + 3.0).abs() < 1e-3, "the pit was read");
}
