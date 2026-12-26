//! Paces of crowd rows (decision 0950): a row walks at its pace times its kind's speed in every
//! band, by a shared field and by a route of its own; its walk clip follows; the pace is part
//! of the state, survives a snapshot and a stay outside the crowd, and goes with the row.

use engine_core::Sim;
use engine_core::module::CrowdTarget;
use engine_core::spatial::{BulkDrawContext, CrowdCopy, CrowdDrawHooks};
use engine_jobs::Jobs;
use engine_nav::crowd;
use serde_json::{Value, json};
use std::sync::Arc;

const CROWD: u64 = 100;
const DRAW: u64 = 200;
const SPEED: f32 = 2.0;
const PACES: [f32; 4] = [0.0, 0.5, 1.0, 2.0];
/// Where each group of rows starts: in band 0, 1 and 2 of the anchor at the first.
const GROUPS: [f32; 3] = [-80.0, -30.0, 60.0];

fn tf(x: f32, z: f32) -> Value {
    json!({ "translation": { "x": x, "y": 0.0, "z": z },
            "rotation": { "x": 0.0, "y": 0.0, "z": 0.0, "w": 1.0 },
            "scale": { "x": 1.0, "y": 1.0, "z": 1.0 } })
}

fn empty() -> Sim {
    let goals: Vec<Value> = GROUPS
        .iter()
        .map(|x| json!({ "x": x, "y": 0.0, "z": 90.0 }))
        .collect();
    let scene = json!({ "format": "marionette.scene", "version": 1,
        "resources": {
            "FixedStep": { "dt": 0.016666668 },
            "WorldCells": { "folder": "pace-cells", "cell_m": 40.0, "bands": [35.0, 70.0], "lead": 0, "per_tick": 100 } },
        "entities": [
            { "id": 10, "name": "area", "components": {
                "NavArea": { "size": { "x": 200.0, "y": 4.0, "z": 200.0 }, "cell": 1.0, "max_grade": 1.0,
                             "step_height": 0.5, "clearance": 0.5 },
                "Transform": tf(0.0, 0.0) } },
            { "id": 11, "name": "anchor", "components": {
                "StreamAnchor": { "radius": 10.0, "keep": 5.0 }, "Transform": tf(-80.0, -60.0) } },
            { "id": DRAW, "name": "draw", "components": { "CrowdDraw": {
                "bake": "assets/none.crowd", "near": 8.0, "mid": 25.0, "far": 0.0, "shadows": false,
                "copies": [] } } },
            { "id": CROWD, "name": "crowd", "components": { "Crowd": {
                "area": 10, "capacity": 60, "arrive_distance": 1.0, "state": [], "goals": goals,
                "kinds": [ { "name": "walker", "speed": SPEED, "radius": 0.3, "draw": DRAW,
                             "walk_clip": 3, "idle_clip": 1 } ] } } }
        ] });
    let modules: engine_core::Modules = Arc::new(vec![
        Box::new(engine_anim::AnimModule) as Box<dyn engine_core::Module>,
        Box::new(engine_input::InputModule),
        Box::new(engine_physics::PhysicsModule),
        Box::new(engine_nav::NavModule),
        Box::new(crowd::CrowdModule),
        Box::new(engine_cells::CellsModule),
    ]);
    let dir = std::env::temp_dir();
    let mut sim = Sim::with_modules(&scene.to_string(), Some("pace.scene.json"), 1, modules, dir).unwrap();
    sim.world.insert_resource(Jobs::with_threads(2));
    sim.step();
    sim
}

/// Rows 0 to 23: by group, then by pace, first to the group's goal, then straight ahead to a
/// point of their own.
fn walkers(paced: bool) -> Sim {
    let mut sim = empty();
    for (g, x) in GROUPS.iter().enumerate() {
        for own in [false, true] {
            for (k, pace) in PACES.iter().enumerate() {
                let at = [
                    x + k as f32 * 3.0 - 10.0 + f32::from(u8::from(own)) * 12.0,
                    0.0,
                    -60.0,
                ];
                let row = crowd::add_rows(&mut sim.world, CROWD, at, 0.0, 1, g as u32, 0, 0).unwrap()[0];
                if own {
                    let to = CrowdTarget::Point([at[0], 0.0, 90.0]);
                    crowd::send_row(&mut sim.world, CROWD, row, to).unwrap();
                }
                if paced {
                    crowd::set_row_pace(&mut sim.world, CROWD, row, *pace).unwrap();
                }
            }
        }
    }
    sim
}

fn row(sim: &Sim, r: u32) -> crowd::Row {
    sim.world.resource::<crowd::CrowdWorld>().rows(CROWD).unwrap()[r as usize]
}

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
    out.into_iter().flat_map(|c| c.copies).collect()
}

#[test]
fn rows_walk_at_their_pace_in_every_band_and_their_clip_follows() {
    let mut sim = walkers(true);
    for _ in 0..200 {
        sim.step();
    }
    let from: Vec<crowd::Row> = (0..24).map(|r| row(&sim, r)).collect();
    for _ in 0..300 {
        sim.step();
    }
    let drawn = copies(&sim);
    for r in 0..24u32 {
        let (a, b) = (from[r as usize], row(&sim, r));
        let pace = PACES[r as usize % 4];
        assert_eq!(b.band as u32, r / 8, "row {r}");
        let gap = [b.pos[0] - a.pos[0], b.pos[2] - a.pos[2]];
        let walked = (gap[0] * gap[0] + gap[1] * gap[1]).sqrt();
        // A far row moves a pass at a time: by the ticks between its own last moves.
        let want = (b.last - a.last) as f32 / 60.0 * SPEED * pace;
        assert!(
            (walked - want).abs() <= 0.03 * want + 0.01,
            "row {r}: {walked} for {want}"
        );
        let c = &drawn[r as usize];
        if pace == 0.0 {
            assert_eq!((c.clip, c.speed), (1, 1.0), "row {r} stands in its idle clip");
        } else {
            assert_eq!(c.clip, 3);
            assert!((c.speed - pace).abs() < 0.02, "row {r}: clip at {}", c.speed);
        }
    }
}

#[test]
fn a_pace_is_state_and_goes_with_the_row() {
    let hash = |mut s: Sim| s.state_hash();
    let plain = hash(walkers(false));
    assert_ne!(hash(walkers(true)), plain, "a pace is in the hash");
    // Set back to 1 the state is what it was without paces, to the byte.
    let mut back = walkers(true);
    for r in 0..24 {
        crowd::set_row_pace(&mut back.world, CROWD, r, 1.0).unwrap();
    }
    assert_eq!(hash(back), plain);

    // A snapshot mid-walk goes on the same.
    let mut a = walkers(true);
    for _ in 0..90 {
        a.step();
    }
    let snap = a.save_state();
    let mut b = empty();
    b.restore(&snap).unwrap();
    for t in 0..120 {
        // A row changes pace on the way.
        for s in [&mut a, &mut b] {
            crowd::set_row_pace(&mut s.world, CROWD, t % 24, 0.25 * (t % 9) as f32).unwrap();
            s.step();
        }
    }
    assert_eq!(a.state_hash(), b.state_hash());

    // Kept while the row is out as an entity; a new row in its slot walks as its kind.
    crowd::set_row_pace(&mut a.world, CROWD, 3, 2.5).unwrap();
    let e = crowd::take(&mut a.world, CROWD, 3).unwrap();
    crowd::put(&mut a.world, e).unwrap();
    assert_eq!(crowd::row_view(&a.world, CROWD, 3).unwrap().pace, 2.5);
    crowd::remove_rows(&mut a.world, CROWD, &[3], &Default::default()).unwrap();
    let new = crowd::add_rows(&mut a.world, CROWD, [0.0; 3], 0.0, 1, 0, 0, 0).unwrap();
    assert_eq!(new, [3]);
    assert_eq!(crowd::row_view(&a.world, CROWD, 3).unwrap().pace, 1.0);

    for bad in [-0.1, 10.1, f32::NAN, f32::INFINITY] {
        assert!(crowd::set_row_pace(&mut a.world, CROWD, 3, bad).is_err(), "{bad}");
    }
    assert!(
        crowd::set_row_pace(&mut a.world, CROWD, 59, 1.0).is_err(),
        "no such row"
    );
    assert!(
        crowd::set_row_pace(&mut a.world, 7, 0, 1.0).is_err(),
        "no such crowd"
    );
}

/// What a call costs beside 500 rows: a timing, run by hand in release.
#[test]
#[ignore]
fn pace_calls_cost() {
    let mut sim = empty();
    crowd::add_rows(&mut sim.world, CROWD, [0.0; 3], 20.0, 60, 0, 0, 0).unwrap();
    let start = std::time::Instant::now();
    for k in 0..170_000u32 {
        crowd::set_row_pace(&mut sim.world, CROWD, k % 60, 1.0 + (k % 7) as f32 * 0.1).unwrap();
    }
    println!("{:.1} ns a call", start.elapsed().as_nanos() as f64 / 170_000.0);
}
