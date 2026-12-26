//! What changes an area between a tick and a save (a script moved it after navigation's step)
//! counts on the loaded world's first tick as it does in the world that ran on (decision 0952).

use bevy_ecs::prelude::*;
use engine_core::Sim;
use engine_core::builtin::SceneRef;
use engine_core::module::CrowdTarget;
use engine_core::scene::SceneId;
use engine_core::spatial::{Transform, Vec3};
use engine_nav::{NavAgent, NavCost, NavDeck, NavLink, NavObstacle, crowd};
use serde_json::{Value, json};
use std::sync::Arc;

const AREA: u64 = 10;
const CROWD: u64 = 11;
const POST: u64 = 20;
const MUD: u64 = 21;
const DOOR: u64 = 22;
const DECK: u64 = 23;

fn tf(p: [f32; 3]) -> Value {
    json!({ "translation": { "x": p[0], "y": p[1], "z": p[2] },
            "rotation": { "x": 0.0, "y": 0.0, "z": 0.0, "w": 1.0 },
            "scale": { "x": 1.0, "y": 1.0, "z": 1.0 } })
}

/// Twelve rows, half with places of their own, and an agent on their way along X; a post, a
/// box of mud, a shut door and a deck beside or on it.
fn yard() -> Sim {
    let entity =
        |id: u64, components: Value| json!({ "id": id, "name": format!("e{id}"), "components": components });
    let scene = json!({ "format": "marionette.scene", "version": 1,
        "resources": { "FixedStep": { "dt": 0.016666668 } }, "entities": [
        entity(AREA, json!({
            "NavArea": { "size": { "x": 48.0, "y": 8.0, "z": 48.0 }, "cell": 1.0, "max_grade": 0.9,
                         "step_height": 0.5, "clearance": 0.3 },
            "Transform": tf([0.0; 3]) })),
        entity(CROWD, json!({ "Crowd": {
            "area": AREA, "capacity": 100, "arrive_distance": 0.5, "state": [],
            "goals": [ { "x": 20.0, "y": 0.0, "z": 0.0 } ],
            "kinds": [ { "name": "walker", "speed": 2.0, "radius": 0.3, "draw": null,
                         "walk_clip": 0, "idle_clip": 0 } ] } })),
        entity(12, json!({ "Transform": tf([-20.0, 0.0, 3.0]), "NavAgent": {
            "surface": AREA, "goal": { "x": 20.0, "y": 0.0, "z": 3.0 }, "speed": 2.0,
            "acceleration": 10.0, "radius": 0.3, "height": 0.0, "arrive_distance": 0.5,
            "active": true, "drive": "Direct" } })),
        entity(POST, json!({ "Transform": tf([0.0, 0.0, -20.0]),
            "NavObstacle": { "surface": AREA, "radius": 5.0 } })),
        entity(MUD, json!({ "Transform": tf([0.0, 0.0, 20.0]), "NavCost": {
            "surface": AREA, "size": { "x": 5.0, "y": 4.0, "z": 9.0 }, "cost": 20.0 } })),
        entity(DOOR, json!({ "NavLink": { "surface": AREA, "from": { "x": 6.0, "y": 0.0, "z": -7.0 },
            "to": { "x": 6.0, "y": 0.0, "z": 5.0 }, "kind": "Door", "cost": 0.0, "both_ways": true,
            "open": false } })),
        entity(DECK, json!({ "Transform": tf([-4.0, 2.0, -20.0]), "NavDeck": {
            "surface": AREA, "width": 3.0, "length": 9.0, "top": 0.0 } })),
    ] });
    let modules: engine_core::Modules = Arc::new(vec![
        Box::new(engine_input::InputModule) as Box<dyn engine_core::Module>,
        Box::new(engine_nav::NavModule),
        Box::new(crowd::CrowdModule),
    ]);
    let mut s = Sim::with_modules(
        &scene.to_string(),
        Some("yard.scene.json"),
        1,
        modules,
        std::env::temp_dir(),
    )
    .unwrap();
    for r in 0..12u32 {
        let p = [-20.0, 0.0, r as f32 * 0.8 - 4.0];
        crowd::add_rows(&mut s.world, CROWD, p, 0.0, 1, 0, 0, r).unwrap();
        if r % 2 == 0 {
            let to = CrowdTarget::Point([20.0, 0.0, p[2]]);
            crowd::send_row(&mut s.world, CROWD, r, to).unwrap();
        }
    }
    s
}

fn entity(w: &mut World, id: u64) -> Entity {
    let mut q = w.query::<(&SceneId, Entity)>();
    q.iter(w).find(|(i, _)| i.0 == id).unwrap().1
}

/// Runs 60 ticks, edits, saves, and runs on beside a world loaded from the save, and one loaded
/// from a save of that before it ran a tick. Returns the state after it, to tell edits apart.
fn check(name: &str, edit: impl Fn(&mut World)) -> String {
    let mut a = yard();
    for _ in 0..60 {
        a.step();
    }
    edit(&mut a.world);
    let snap = a.save_state();
    let mut b = yard();
    b.restore(&snap).unwrap();
    let mut c = yard();
    c.restore(&b.save_state()).unwrap();
    for t in 0..300 {
        a.step();
        b.step();
        c.step();
        let want = a.state_hash();
        assert_eq!(b.state_hash(), want, "{name}: loaded, tick {t}");
        assert_eq!(c.state_hash(), want, "{name}: loaded, saved and loaded, tick {t}");
    }
    let rows = a.world.resource::<crowd::CrowdWorld>().rows(CROWD).unwrap();
    let at: Vec<[f32; 3]> = rows.iter().map(|r| r.pos).collect();
    let agent = entity(&mut a.world, 12);
    format!(
        "{at:?} {:?}",
        a.world.get::<Transform>(agent).unwrap().translation
    )
}

fn shift(w: &mut World, id: u64, by: [f32; 3]) {
    let e = entity(w, id);
    let mut t = w.get_mut::<Transform>(e).unwrap();
    t.translation.x += by[0];
    t.translation.y += by[1];
    t.translation.z += by[2];
}

/// A save of a world in which nothing moved since the step holds nothing more for it.
#[test]
fn a_save_without_a_change_keeps_its_size() {
    let mut a = yard();
    for _ in 0..60 {
        a.step();
    }
    let size = |s: &mut Sim| s.save_state().modules["nav"].len();
    let still = size(&mut a);
    shift(&mut a.world, POST, [1.0, 0.0, 0.0]);
    let moved = size(&mut a);
    shift(&mut a.world, POST, [-1.0, 0.0, 0.0]);
    assert_eq!(size(&mut a), still);
    assert!(moved > still && moved < still + 64, "{still} then {moved}");
}

/// Each edit also changes how the walkers go, or it would prove nothing.
fn check_edit(name: &str, edit: impl Fn(&mut World)) {
    let still = check("no edit", |_| {});
    assert_ne!(check(name, edit), still, "{name}: walkers go another way");
}

#[test]
fn an_obstacle_moved_added_or_gone_counts_after_a_load() {
    check_edit("post moved", |w| shift(w, POST, [-6.0, 0.0, 20.0]));
    check_edit("post added", |w| {
        let post = NavObstacle {
            surface: SceneRef(AREA),
            radius: 4.0,
        };
        w.spawn((SceneId(40), Transform::default(), post));
        shift(w, 40, [-10.0, 0.0, 0.0]);
    });
    check_edit("door post gone", |w| {
        let e = entity(w, DOOR);
        w.despawn(e);
    });
}

#[test]
fn a_cost_box_moved_or_changed_counts_after_a_load() {
    check_edit("mud moved", |w| shift(w, MUD, [-4.0, 0.0, -20.0]));
    check_edit("mud moved and dearer", |w| {
        shift(w, MUD, [0.0, 0.0, -20.0]);
        let e = entity(w, MUD);
        w.get_mut::<NavCost>(e).unwrap().cost = 40.0;
    });
}

#[test]
fn a_door_opened_counts_after_a_load() {
    check_edit("door opened", |w| {
        let e = entity(w, DOOR);
        w.get_mut::<NavLink>(e).unwrap().open = true;
    });
    check_edit("goal changed", |w| {
        let e = entity(w, 12);
        w.get_mut::<NavAgent>(e).unwrap().goal = Vec3::new(20.0, 0.0, -9.0);
    });
}

#[test]
fn a_deck_moved_counts_after_a_load() {
    check_edit("deck moved into the way", |w| shift(w, DECK, [0.0, 0.0, 20.0]));
    check_edit("deck and post", |w| {
        shift(w, DECK, [0.0, 0.0, 20.0]);
        shift(w, POST, [8.0, 0.0, 9.0]);
        let e = entity(w, DECK);
        w.get_mut::<NavDeck>(e).unwrap().width = 5.0;
    });
}
