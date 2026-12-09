//! Crowds in the thousands (decisions 0492 and 0493, package NAV-5).

use engine_core::Sim;
use engine_core::module::CrowdFilter;
use engine_nav::crowd;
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

fn example(name: &str) -> Sim {
    let dir = std::path::PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/../../examples"));
    let text = std::fs::read_to_string(dir.join(name)).unwrap();
    // `CrowdDraw` belongs to the animation module, which these tests leave out: drawing
    // never changes the simulation.
    let mut v: serde_json::Value = serde_json::from_str(&text).unwrap();
    for e in v["entities"].as_array_mut().unwrap() {
        e["components"].as_object_mut().unwrap().remove("CrowdDraw");
    }
    let text = v.to_string();
    Sim::with_modules(&text, Some(name), 1, modules(), dir).unwrap()
}

const TEN_K: &str = "nav-crowd-10k.scene.json";
const CROWD: u64 = 1000;

#[test]
#[ignore = "measurement"]
fn measure_ten_thousand() {
    let mut sim = example(TEN_K);
    let mut slow = 0.0f64;
    let t0 = std::time::Instant::now();
    for t in 1..=60_000u32 {
        let s = std::time::Instant::now();
        sim.step();
        slow += s.elapsed().as_secs_f64();
        if t % 1200 == 0 {
            let sm = crowd::summary(&sim.world, CROWD, &CrowdFilter::default(), 3).unwrap();
            println!(
                "t={} s={} mean={:.3}ms status={:?} bands={:?} fields={:?} cells={:?}",
                t,
                t / 60,
                slow * 1000.0 / 1200.0,
                sm.status,
                sm.bands,
                sm.fields
                    .iter()
                    .map(|f| (f.goal, f.builds, f.building))
                    .collect::<Vec<_>>(),
                sm.cells.iter().map(|c| c.rows).collect::<Vec<_>>()
            );
            slow = 0.0;
            if sm.status.get("arrived").copied().unwrap_or(0) == 10_000 {
                break;
            }
        }
    }
    println!("total {:?}", t0.elapsed());
}
