//! Package FRM-4 (decision 0415): the lines scene runs and repeats with its pinned hash and
//! reference image, a trail keeps exactly the points of its last `seconds` and is the same
//! after save and restore, a line between two entities follows them, and a line that cannot
//! be drawn is refused with a stable code.

use engine_agent::Agent;
use engine_core::builtin::SceneRef;
use engine_core::scene::SceneId;
use engine_core::spatial::{QuadContext, Transform, Vec3};
use engine_line::{LineBetween, Trail};
use serde_json::json;
use std::path::Path;

fn root() -> std::path::PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn load(ticks: u64) -> engine_core::sim::Sim {
    let mut sim =
        engine_agent::engine::load_file(&root().join("examples/lines.scene.json"), "lines.scene.json", 1)
            .unwrap();
    sim.run(ticks);
    sim
}

fn trail_of(sim: &mut engine_core::sim::Sim, id: u64) -> Vec<Vec3> {
    let mut q = sim.world.query::<(&SceneId, &Trail)>();
    q.iter(&sim.world)
        .find(|(i, _)| i.0 == id)
        .map(|(_, t)| t.points.clone())
        .unwrap()
}

#[test]
fn the_lines_scene_runs_and_repeats() {
    let mut hashes = Vec::new();
    for _ in 0..2 {
        let mut agent = Agent::new(root(), false);
        let out = agent
            .call("test_run", json!({ "path": "examples/lines.test.json" }))
            .unwrap();
        assert_eq!(out["failed"], 0, "{out}");
        hashes.push(out["results"][0]["state_hash"].clone());
    }
    assert_eq!(hashes[0], hashes[1]);
}

#[test]
fn a_trail_holds_the_last_seconds_and_survives_save_and_restore() {
    let mut sim = load(0);
    assert!(trail_of(&mut sim, 11).is_empty(), "a scene starts with no points");
    sim.run(30);
    let early = trail_of(&mut sim, 11);
    assert_eq!(early.len(), 30, "one point a tick until it is full");
    sim.run(200);
    let full = trail_of(&mut sim, 11);
    // 1.2 s at 60 ticks a second: 72 spans plus the newest point.
    assert_eq!(full.len(), 73);
    sim.run(50);
    assert_eq!(trail_of(&mut sim, 11).len(), 73, "bounded once full");
    // Save, run on, restore: the points and the hash come back and the run repeats.
    let snap = sim.save_state();
    let at_save = trail_of(&mut sim, 11);
    let hash_save = sim.state_hash();
    sim.run(100);
    let (later, hash_later) = (trail_of(&mut sim, 11), sim.state_hash());
    assert_ne!(at_save, later);
    sim.restore(&snap).unwrap();
    assert_eq!(trail_of(&mut sim, 11), at_save);
    assert_eq!(sim.state_hash(), hash_save);
    sim.run(100);
    assert_eq!(trail_of(&mut sim, 11), later);
    assert_eq!(sim.state_hash(), hash_later);
}

#[test]
fn the_hook_draws_lines_between_links_and_trails() {
    let mut sim = load(100);
    let ctx = QuadContext {
        alpha: 1.0,
        eye: [0.0, 3.4, 9.0],
    };
    let mut out = Vec::new();
    engine_line::line_hook(&sim.world, &ctx, &mut out);
    assert_eq!(out.len(), 1, "one batch of one image");
    assert_eq!(out[0].image, "builtin:white");
    // zigzag 6 + hexagon 6 + aim guide 2 + rope 1 + trail 72 quads, four vertices each.
    assert_eq!(out[0].vertices.len(), 4 * (6 + 6 + 2 + 1 + 72));
    // The rope runs from pillar a to pillar b.
    let mut q = sim.world.query::<(&SceneId, &LineBetween)>();
    let (_, link) = q.iter(&sim.world).next().unwrap();
    assert_eq!((link.a, link.b), (SceneRef(7), SceneRef(8)));
    // Moving a pillar moves the rope's end in the next frame.
    let mut t = sim.world.query::<(&SceneId, &mut Transform)>();
    for (id, mut tf) in t.iter_mut(&mut sim.world) {
        if id.0 == 8 {
            tf.translation.y += 2.0;
        }
    }
    let mut moved = Vec::new();
    engine_line::line_hook(&sim.world, &ctx, &mut moved);
    assert_ne!(out[0].vertices, moved[0].vertices);
    // Seen from the other side the same lines still face the viewer.
    let back = QuadContext {
        alpha: 1.0,
        eye: [0.0, 3.4, -9.0],
    };
    let mut other = Vec::new();
    engine_line::line_hook(&sim.world, &back, &mut other);
    assert_eq!(other[0].vertices.len(), moved[0].vertices.len());
}

#[test]
fn a_line_that_cannot_be_drawn_is_refused() {
    let dir = std::env::temp_dir().join(format!("sproutyard-line-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let mut agent = Agent::new(&dir, false);
    let scene = "bad.scene.json";
    agent
        .call("scene_create", json!({ "scene": scene, "template": "empty" }))
        .unwrap();
    let c = json!({ "r": 1, "g": 1, "b": 1, "a": 1 });
    agent
        .call(
            "entity_create",
            json!({ "scene": scene, "id": 1, "components": {
                "Line": { "points": [], "width": -1.0, "color": c, "end_color": c, "closed": false },
                "Trail": { "seconds": 99.0, "width": 0.1, "color": c, "end_color": c, "points": [] } } }),
        )
        .unwrap();
    // Loading runs the module's checks: one diagnostic for the width, one for the 99 seconds.
    let loaded = engine_agent::engine::load_file(&dir.join(scene), scene, 1);
    let _ = std::fs::remove_dir_all(&dir);
    let Err(errors) = loaded else {
        panic!("a scene with a negative width loaded");
    };
    let fields: Vec<_> = errors
        .0
        .iter()
        .map(|d| (d.code, d.field.clone().unwrap_or_default()))
        .collect();
    assert_eq!(
        fields,
        [
            ("line.line", "width".to_string()),
            ("line.line", "seconds".to_string())
        ]
    );
}
