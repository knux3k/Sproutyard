//! Rows whose legs step by themselves (package ANI-16, decision 0838): only where the draw
//! entity has a `CrowdGait` and its bake lists legs, by the ground each row covers and the legs
//! of its own body, and never in the state hash. How the legs are posed is in `engine-anim`'s
//! `crowd` tests, the GPU pass in `engine-render`'s `renderer::bodies`.

use engine_core::Sim;
use engine_core::module::CrowdRowPose;
use engine_core::spatial::{Body, BodyTable, BulkDrawContext, CrowdCopy, CrowdDrawHooks, Vec3};
use engine_jobs::Jobs;
use engine_nav::crowd::{self, CrowdRowWalk};
use serde_json::{Value, json};
use std::path::Path;
use std::sync::Arc;

const CROWD: u64 = 100;
const DRAW: u64 = 200;
const DT: f32 = 1.0 / 60.0;

fn modules() -> engine_core::Modules {
    Arc::new(vec![
        Box::new(engine_anim::AnimModule) as Box<dyn engine_core::Module>,
        Box::new(engine_input::InputModule),
        Box::new(engine_physics::PhysicsModule),
        Box::new(engine_nav::NavModule),
        Box::new(engine_nav::crowd::CrowdModule),
    ])
}

fn tf(x: f32, z: f32) -> Value {
    json!({
        "translation": { "x": x, "y": 0.0, "z": z },
        "rotation": { "x": 0.0, "y": 0.0, "z": 0.0, "w": 1.0 },
        "scale": { "x": 1.0, "y": 1.0, "z": 1.0 }
    })
}

/// 20 rows walking 40 m to one goal, drawn by entity `DRAW` from `bake`.
fn field(bake: &str, gait: Option<f32>) -> Sim {
    field_of(bake, gait, 20, 1)
}

/// The same with `rows` rows, its jobs on `threads` threads.
fn field_of(bake: &str, gait: Option<f32>, rows: u32, threads: usize) -> Sim {
    let mut draw = json!({ "CrowdDraw": {
        "bake": bake, "near": 8.0, "mid": 25.0, "far": 0.0, "shadows": false, "copies": [] } });
    if let Some(arms) = gait {
        draw["CrowdGait"] = json!({ "arms": arms });
    }
    let scene = json!({
        "format": "marionette.scene", "version": 1,
        "resources": { "FixedStep": { "dt": DT } },
        "entities": [
            { "id": 10, "name": "area", "components": {
                "NavArea": { "size": { "x": 60.0, "y": 4.0, "z": 60.0 }, "cell": 1.0, "max_grade": 1.0,
                             "step_height": 0.5, "clearance": 0.5 },
                "Transform": tf(0.0, 0.0) } },
            { "id": DRAW, "name": "draw", "components": draw },
            { "id": CROWD, "name": "crowd", "components": { "Crowd": {
                "area": 10, "capacity": rows + 10, "arrive_distance": 3.0, "state": [],
                "goals": [ { "x": 0.0, "y": 0.0, "z": 20.0 } ],
                "kinds": [ { "name": "walker", "speed": 1.0, "radius": 0.3, "draw": DRAW,
                             "walk_clip": 0, "idle_clip": 0 } ] } } },
            { "id": 101, "name": "spawn", "components": { "CrowdSpawn": {
                "crowd": CROWD, "count": rows, "per_tick": rows, "at": { "x": 0.0, "y": 0.0, "z": -20.0 },
                "spread": 6.0, "goal": 0, "kind": 0, "tag": 1 } } }
        ]
    });
    let examples = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples");
    let mut sim = Sim::with_modules(
        &scene.to_string(),
        Some("walk.scene.json"),
        1,
        modules(),
        examples,
    )
    .unwrap();
    sim.world.insert_resource(Jobs::with_threads(threads));
    sim
}

/// A body whose legs have length byte `legs`.
fn body(legs: u8, stance: f32) -> Body {
    let mut channels = [0; 32];
    channels[0] = legs;
    Body {
        set: 1,
        channels,
        stance: (stance * 65535.0) as u16,
        ..Body::default()
    }
}

const LEGS: &str = "assets/knight-walk.crowd";

fn run(sim: &mut Sim, ticks: u32) {
    for _ in 0..ticks {
        sim.step();
    }
}

/// The copies the crowd hands its draw entity this frame, in row order.
fn copies(sim: &Sim) -> Vec<CrowdCopy> {
    let hooks = sim.world.resource::<CrowdDrawHooks>().0.clone();
    let ctx = BulkDrawContext {
        alpha: 1.0,
        eye: None,
        forward: None,
    };
    let mut out = Vec::new();
    for hook in hooks {
        hook(&sim.world, &ctx, &mut out);
    }
    out.into_iter()
        .filter(|c| c.entity == DRAW)
        .flat_map(|c| c.copies)
        .collect()
}

#[test]
fn only_a_crowd_gait_on_a_bake_with_legs_makes_rows_step() {
    for (bake, gait, steps) in [
        (LEGS, Some(0.0), true),
        (LEGS, None, false),
        ("assets/knight.crowd", Some(0.0), false),
        ("assets/none.crowd", Some(0.0), false),
    ] {
        let mut sim = field(bake, gait);
        run(&mut sim, 120);
        let list = copies(&sim);
        assert_eq!(list.len(), 20);
        for c in &list {
            assert_eq!(c.walk.is_some(), steps, "{bake} {gait:?}");
        }
    }
    // The steps are drawing only: the rows are where they were without them.
    let mut a = field(LEGS, Some(0.0));
    let mut b = field(LEGS, None);
    run(&mut a, 120);
    run(&mut b, 120);
    for (x, y) in copies(&a).iter().zip(copies(&b)) {
        assert_eq!(x.position, y.position);
    }
}

#[test]
fn a_row_strides_by_the_ground_it_covers_and_its_own_legs() {
    let mut sim = field(LEGS, Some(0.0));
    sim.step();
    let hash_before = sim.state_hash();
    let mut table = sim.world.get_resource_or_init::<BodyTable>();
    table.set(1, body(0, 1.0)).unwrap();
    table.set(2, body(255, 1.0)).unwrap();
    crowd::set_row_body(&mut sim.world, CROWD, 3, 1).unwrap();
    crowd::set_row_body(&mut sim.world, CROWD, 4, 2).unwrap();
    assert_eq!(sim.state_hash(), hash_before, "bodies and steps are drawing only");
    run(&mut sim, 300);
    let (mut before, mut straight) = (copies(&sim), 0);
    for _ in 0..60 {
        sim.step();
        let now = copies(&sim);
        for (row, (a, b)) in before.iter().zip(&now).enumerate() {
            let (Some(wa), Some(wb)) = (a.walk, b.walk) else {
                panic!("row {row} does not step");
            };
            let went = ((b.position.x - a.position.x).powi(2) + (b.position.z - a.position.z).powi(2)).sqrt();
            let strode = (wb.cycle - wa.cycle).rem_euclid(1.0) * wb.stride;
            // A turning row steps for its swinging hips as well.
            if (a.yaw_degrees - b.yaw_degrees).abs() < 1e-3 {
                assert!(
                    (went - strode).abs() < 2e-4,
                    "row {row}: went {went}, strode {strode}"
                );
                straight += 1;
            }
            assert!(strode > went - 2e-4, "row {row}: went {went}, strode {strode}");
        }
        before = now;
    }
    assert!(straight > 300, "{straight} steps of rows going straight");
    let stride = |row: usize| before[row].walk.unwrap().stride;
    assert!(
        stride(4) > 1.2 * stride(3),
        "long legs take longer steps: {} and {}",
        stride(4),
        stride(3)
    );
}

#[test]
fn many_rows_step_the_same_on_any_number_of_threads() {
    let [mut one, mut four] = [1, 4].map(|threads| field_of(LEGS, Some(0.0), 1_500, threads));
    for sim in [&mut one, &mut four] {
        run(sim, 40);
    }
    let (a, b) = (copies(&one), copies(&four));
    assert_eq!(a.len(), 1_500);
    assert!(
        a.iter()
            .filter(|c| c.walk.is_some_and(|w| w.stride > 0.1))
            .count()
            > 500
    );
    assert!(a == b, "the same strides on one thread and four");
}

#[test]
fn a_row_that_arrives_stands_and_keeps_facing_the_way_it_came() {
    let mut sim = field(LEGS, Some(0.0));
    run(&mut sim, 60 * 90);
    let list = copies(&sim);
    for (row, c) in list.iter().enumerate() {
        assert!(
            c.walk.unwrap().froude < 0.01,
            "row {row} still walks: {:?}",
            c.walk
        );
    }
    assert!(
        list.iter().any(|c| c.yaw_degrees != 0.0),
        "all turned back to zero"
    );
}

#[test]
fn poses_and_row_settings() {
    let mut sim = field(LEGS, Some(0.8));
    sim.world
        .get_resource_or_init::<BodyTable>()
        .set(1, body(128, 0.3))
        .unwrap();
    run(&mut sim, 60);
    crowd::set_row_body(&mut sim.world, CROWD, 5, 1).unwrap();
    crowd::set_row_pose(
        &mut sim.world,
        CROWD,
        6,
        Some(CrowdRowPose {
            clip: 0,
            yaw_degrees: 30.0,
        }),
    )
    .unwrap();
    let told = CrowdRowWalk {
        clip: Some(0),
        arms: 0.25,
        ground: Vec3::new(0.1, 1.0, 0.0),
    };
    crowd::set_row_walk(&mut sim.world, CROWD, 7, Some(told)).unwrap();
    sim.step();
    let list = copies(&sim);
    assert!(
        (list[4].walk.unwrap().arms - 0.8).abs() < 1e-6,
        "upright: the crowd's own"
    );
    assert_eq!(
        list[5].walk.unwrap().arms,
        0.0,
        "front legs that carry never follow a clip"
    );
    assert!(list[6].walk.is_none(), "a posed row holds its clip");
    let w = list[7].walk.unwrap();
    assert_eq!((w.arms, w.ground), (0.25, told.ground));
    crowd::set_row_walk(&mut sim.world, CROWD, 7, None).unwrap();
    assert!((copies(&sim)[7].walk.unwrap().arms - 0.8).abs() < 1e-6);
    let bad = CrowdRowWalk { arms: 2.0, ..told };
    assert!(crowd::set_row_walk(&mut sim.world, CROWD, 7, Some(bad)).is_err());
    assert!(
        crowd::set_row_walk(&mut sim.world, CROWD, 29, Some(told)).is_err(),
        "no such row"
    );
}
