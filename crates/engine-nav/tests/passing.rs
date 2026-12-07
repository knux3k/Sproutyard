//! Crowds that pass each other (decision 0490, package NAV-4).

use engine_core::Sim;
use engine_core::scene::SceneId;
use engine_jobs::Jobs;
use engine_nav::{NavAgent, NavAgentState, NavPassRule, NavPassing, NavSide, NavStatus};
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

fn arrived(sim: &mut Sim) -> usize {
    let mut q = sim.world.query::<&NavAgentState>();
    q.iter(&sim.world)
        .filter(|s| s.status == NavStatus::Arrived)
        .count()
}

/// Gives every agent of the crowd scene `pass` (None: the shared rule).
fn crowd(pass: Option<NavPassing>, threads: usize) -> Sim {
    let mut sim = example("nav-flat-crowd.scene.json");
    sim.world.insert_resource(Jobs::with_threads(threads));
    if let Some(p) = pass {
        let mut q = sim
            .world
            .query_filtered::<bevy_ecs::entity::Entity, bevy_ecs::query::With<NavAgent>>();
        let es: Vec<_> = q.iter(&sim.world).collect();
        for e in es {
            sim.world.entity_mut(e).insert(p);
        }
    }
    sim
}

/// Measuring run for the decision: share arrived over time and the mean tick, per rule.
/// `cargo test --release -p engine-nav --test passing measure -- --ignored --nocapture`
#[test]
#[ignore = "measurement: release build, minutes"]
fn measure() {
    let rules: Vec<(&str, Option<NavPassing>)> = vec![
        ("shared", None),
        (
            "sidestep",
            Some(NavPassing {
                rule: NavPassRule::KeepSide,
                side: NavSide::Either,
            }),
        ),
        (
            "keep-right",
            Some(NavPassing {
                rule: NavPassRule::KeepSide,
                side: NavSide::Right,
            }),
        ),
        (
            "reciprocal",
            Some(NavPassing {
                rule: NavPassRule::Reciprocal,
                side: NavSide::Either,
            }),
        ),
        (
            "reciprocal-right",
            Some(NavPassing {
                rule: NavPassRule::Reciprocal,
                side: NavSide::Right,
            }),
        ),
        (
            "yield-by-id",
            Some(NavPassing {
                rule: NavPassRule::YieldById,
                side: NavSide::Either,
            }),
        ),
        (
            "yield-by-id-right",
            Some(NavPassing {
                rule: NavPassRule::YieldById,
                side: NavSide::Right,
            }),
        ),
    ];
    let only = std::env::var("NAV_RULE").ok();
    for (name, pass) in rules {
        if only.as_deref().is_some_and(|o| o != name) {
            continue;
        }
        let mut sim = crowd(pass, 4);
        let mut marks = Vec::new();
        let mut spent = std::time::Duration::ZERO;
        let mut first = 0.0;
        let mut all = None;
        for t in 1..=12_000u32 {
            let s = std::time::Instant::now();
            sim.step();
            spent += s.elapsed();
            if t == 3600 {
                first = spent.as_secs_f64() * 1000.0 / 3600.0;
            }
            if t % 600 == 0 {
                let a = arrived(&mut sim);
                marks.push(format!("{}s:{}", t / 60, a));
                if a == 1000 && all.is_none() {
                    all = Some(t / 60);
                    break;
                }
            }
        }
        let ticks = marks.len() as f64 * 600.0;
        println!(
            "{name}: all arrived at {:?} s, mean tick {:.3} ms (first 60 s {:.3} ms); {}",
            all,
            spent.as_secs_f64() * 1000.0 / ticks,
            first,
            marks.join(" ")
        );
    }
}

#[test]
#[ignore = "diagnosis"]
fn diagnose() {
    use engine_core::spatial::Transform;
    let rule = std::env::var("NAV_RULE").unwrap_or_default();
    let pass = match rule.as_str() {
        "reciprocal" => Some(NavPassing {
            rule: NavPassRule::Reciprocal,
            side: NavSide::Either,
        }),
        "yield-by-id" => Some(NavPassing {
            rule: NavPassRule::YieldById,
            side: NavSide::Either,
        }),
        "keep-right" => Some(NavPassing {
            rule: NavPassRule::KeepSide,
            side: NavSide::Right,
        }),
        "sidestep" => Some(NavPassing {
            rule: NavPassRule::KeepSide,
            side: NavSide::Either,
        }),
        _ => None,
    };
    let mut sim = crowd(pass, 4);
    let mut out = String::new();
    for t in 1..=12_000u32 {
        sim.step();
        if t % 1200 == 0 {
            let mut q = sim
                .world
                .query::<(&SceneId, &NavAgent, &NavAgentState, &Transform)>();
            for (id, a, s, tr) in q.iter(&sim.world) {
                out += &format!(
                    "{t},{},{:?},{:.2},{:.2},{:.2},{:.2},{:.2},{:.2}\n",
                    id.0,
                    s.status,
                    tr.translation.x,
                    tr.translation.z,
                    a.goal.x,
                    a.goal.z,
                    s.velocity.x,
                    s.velocity.z
                );
            }
        }
    }
    std::fs::write(format!("/tmp/dump-{rule}.csv"), out).unwrap();
}

#[test]
#[ignore = "diagnosis"]
fn trace() {
    use engine_core::spatial::Transform;
    let who: u64 = std::env::var("NAV_WHO").unwrap().parse().unwrap();
    let mut sim = crowd(
        Some(NavPassing {
            rule: NavPassRule::KeepSide,
            side: NavSide::Either,
        }),
        4,
    );
    for t in 1..=7_000u32 {
        sim.step();
        if t >= 6_000 && t % 10 == 0 {
            let mut q = sim.world.query::<(&SceneId, &NavAgentState, &Transform)>();
            let (_, s, tr) = q.iter(&sim.world).find(|r| r.0.0 == who).unwrap();
            println!(
                "{t} {:?} c{} ({:.2},{:.2}) v ({:.2},{:.2})",
                s.status, s.corners, tr.translation.x, tr.translation.z, s.velocity.x, s.velocity.z
            );
        }
    }
}
