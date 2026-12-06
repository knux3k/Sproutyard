//! PHY-4 (decisions 0475, 0476): compound bodies from child colliders, `ColliderOffset`,
//! `HeightField` and `ConvexParts`, each dropped, hit by rays and overlapped, in 3D and in 2D
//! where the shape exists there.

use marionette_core::hierarchy::ChildOf;
use marionette_core::mesh::{GameMesh, GameMeshes};
use marionette_core::module::{RayCaster, RayFilter};
use marionette_core::scene::SceneId;
use marionette_core::spatial::{Transform, Vec3};
use marionette_core::{Module, Sim};
use marionette_physics::components::{CharacterState, ColliderShape};
use marionette_physics::{PhysicsModule, QueryOptions, Target, overlap, shape_cast};
use serde_json::{Value, json};
use std::sync::Arc;

const UP: [f32; 4] = [0.0, 0.0, 0.0, 1.0];

fn v(x: f32, y: f32, z: f32) -> Value {
    json!({ "x": x, "y": y, "z": z })
}

fn at(p: [f32; 3]) -> Value {
    json!({ "translation": v(p[0], p[1], p[2]), "rotation": { "x": 0, "y": 0, "z": 0, "w": 1 },
            "scale": v(1.0, 1.0, 1.0) })
}

fn child(parent: u64, p: [f32; 3]) -> Value {
    let mut c = at(p);
    c["parent"] = json!(parent);
    c
}

fn body(kind: &str, lock: bool) -> Value {
    json!({ "kind": kind, "linear_damping": 0, "angular_damping": 0, "gravity_scale": 1, "lock_rotations": lock })
}

fn collider(shape: Value) -> Value {
    json!({ "shape": shape, "friction": 0.7, "restitution": 0, "density": 1, "sensor": false })
}

fn cuboid(x: f32, y: f32, z: f32) -> Value {
    collider(json!({ "Cuboid": { "half_extents": v(x, y, z) } }))
}

fn ball(r: f32) -> Value {
    collider(json!({ "Ball": { "radius": r } }))
}

/// A fixed slab whose top is at y = 0.
fn ground() -> Value {
    json!({ "id": 1, "components": { "Transform": at([0.0, -0.5, 0.0]), "Collider": cuboid(20.0, 0.5, 20.0) } })
}

fn sim(mode: &str, gravity: f32, entities: Vec<Value>) -> Sim {
    let text = json!({
        "format": "marionette.scene", "version": 1,
        "resources": { "PhysicsSettings": { "mode": mode, "gravity": v(0.0, -gravity, 0.0) } },
        "entities": entities,
    })
    .to_string();
    let modules = Arc::new(vec![Box::new(PhysicsModule) as Box<dyn Module>]);
    Sim::with_modules(&text, None, 1, modules, Default::default()).unwrap()
}

fn entity(sim: &mut Sim, id: u64) -> bevy_ecs::entity::Entity {
    let mut q = sim.world.query::<(bevy_ecs::entity::Entity, &SceneId)>();
    q.iter(&sim.world).find(|(_, i)| i.0 == id).unwrap().0
}

fn pos(sim: &mut Sim, id: u64) -> [f32; 3] {
    let e = entity(sim, id);
    let t = sim.world.get::<Transform>(e).unwrap().translation;
    [t.x, t.y, t.z]
}

/// The entity a ray from `from` straight down (or along `dir`) hits, and how far.
fn ray(sim: &Sim, from: [f32; 3], dir: [f32; 3]) -> Option<(u64, f32)> {
    let cast = sim.world.resource::<RayCaster>().0;
    cast(&sim.world, from, dir, 50.0, RayFilter::default()).map(|h| (h.entity, h.distance))
}

fn down(sim: &Sim, x: f32, z: f32) -> Option<(u64, f32)> {
    ray(sim, [x, 10.0, z], [0.0, -1.0, 0.0])
}

fn ball_overlap(sim: &Sim, p: [f32; 3], r: f32) -> Vec<Target> {
    overlap(
        &sim.world,
        &ColliderShape::Ball { radius: r },
        p,
        UP,
        QueryOptions::default(),
    )
    .unwrap()
}

fn close(a: f32, b: f32, tol: f32) -> bool {
    (a - b).abs() <= tol
}

// ---- Compound bodies (child colliders) ----

/// A table: body 10 (no collider of its own) with a top and four legs as child colliders.
fn table(mode: &str, gravity: f32) -> Sim {
    let leg = |id: u64, x: f32, z: f32| json!({ "id": id, "components": { "ChildOf": child(10, [x, -0.5, z]), "Collider": cuboid(0.05, 0.45, 0.05) } });
    sim(
        mode,
        gravity,
        vec![
            ground(),
            json!({ "id": 10, "components": { "Transform": at([0.0, 2.0, 0.0]), "RigidBody": body("Dynamic", false),
                     "Velocity": v(0.0, 0.0, 0.0), "AngularVelocity": v(0.0, 0.0, 0.0) } }),
            json!({ "id": 11, "components": { "ChildOf": child(10, [0.0, 0.0, 0.0]), "Collider": cuboid(1.0, 0.05, 0.5) } }),
            leg(12, 0.9, 0.4),
            leg(13, -0.9, 0.4),
            leg(14, 0.9, -0.4),
            leg(15, -0.9, -0.4),
        ],
    )
}

#[test]
fn a_table_of_five_child_colliders_lands_on_its_legs_as_one_body() {
    let mut s = table("Dim3", 9.81);
    s.run(240);
    // The legs reach 0.95 m below the body's origin, so it stands with its origin there.
    let p = pos(&mut s, 10);
    assert!(
        close(p[1], 0.95, 0.02) && close(p[0], 0.0, 0.01),
        "table at {p:?}"
    );
    // Each part keeps its place on the body: a leg stays as far from the body's origin.
    let leg = pos(&mut s, 15);
    let d = ((leg[0] - p[0]).powi(2) + (leg[1] - p[1]).powi(2) + (leg[2] - p[2]).powi(2)).sqrt();
    assert!(close(d, (0.81f32 + 0.25 + 0.16).sqrt(), 1e-4), "leg at {leg:?}");
    assert!(close(leg[1], p[1] - 0.5, 0.01), "level: {leg:?}");
    // Rays and overlaps name the part they meet.
    assert_eq!(down(&s, 0.0, 0.0).map(|h| h.0), Some(11), "the top");
    let l12 = pos(&mut s, 12);
    let side = ray(&s, [l12[0], 0.3, 5.0], [0.0, 0.0, -1.0]).unwrap();
    assert_eq!(side.0, 12, "a leg from the side");
    assert!(close(side.1, 5.0 - (l12[2] + 0.05), 0.02), "{side:?}");
    assert_eq!(
        ball_overlap(&s, [leg[0], 0.3, leg[2]], 0.04),
        vec![Target::Entity(15)]
    );
    assert_eq!(
        ball_overlap(&s, [0.0, 0.3, 0.0], 0.1),
        vec![],
        "nothing under the top"
    );
}

#[test]
fn a_compound_body_weighs_the_sum_of_its_parts() {
    use marionette_core::builtin::Velocity;
    use marionette_physics::components::ExternalImpulse;
    let mut s = table("Dim3", 0.0);
    s.step();
    // Top 2 x 0.1 x 1 m and four legs 0.1 x 0.9 x 0.1 m at density 1: 0.236 kg.
    let e = entity(&mut s, 10);
    s.world.entity_mut(e).insert(ExternalImpulse {
        linear: Vec3::new(0.236, 0.0, 0.0),
        angular: Vec3::new(0.0, 0.0, 0.0),
    });
    let before: Vec<[f32; 3]> = (11..=15).map(|id| pos(&mut s, id)).collect();
    s.run(60);
    let vel = *s.world.get::<Velocity>(e).unwrap();
    assert!(close(vel.x, 1.0, 1e-3), "one metre per second, got {}", vel.x);
    // Every part moved the same distance with the body.
    for (i, id) in (11..=15).enumerate() {
        let now = pos(&mut s, id);
        assert!(
            close(now[0] - before[i][0], 1.0, 0.02),
            "part {id} moved {}",
            now[0] - before[i][0]
        );
        assert!(close(now[1], before[i][1], 1e-4), "part {id} stayed level");
    }
}

#[test]
fn a_two_d_table_of_child_colliders_lands_on_its_legs() {
    let mut s = table("Dim2", 9.81);
    s.run(240);
    let p = pos(&mut s, 10);
    assert!(close(p[1], 0.95, 0.02), "table at {p:?}");
    assert_eq!(down(&s, 0.5, 0.0).map(|h| h.0), Some(11));
    let found = ball_overlap(&s, [0.9, 0.3, 0.0], 0.04);
    assert!(
        found.contains(&Target::Entity(12)) || found.contains(&Target::Entity(14)),
        "{found:?}"
    );
}

#[test]
fn a_restored_compound_body_continues_exactly() {
    let mut a = table("Dim3", 9.81);
    a.run(20);
    let snap = a.save_state();
    let mut b = table("Dim3", 9.81);
    b.restore(&snap).unwrap();
    a.run(120);
    b.run(120);
    assert_eq!(a.state_hash(), b.state_hash());
}

#[test]
fn a_part_follows_its_chain_when_it_changes_at_run_time() {
    // Body 2 drifts along +X with a ball part 2 m above it; body 3 waits at x = -5.
    let mut s = sim(
        "Dim3",
        0.0,
        vec![
            json!({ "id": 2, "components": { "Transform": at([0.0, 0.0, 0.0]), "RigidBody": body("Dynamic", true),
                     "Collider": ball(0.25), "Velocity": v(1.0, 0.0, 0.0) } }),
            json!({ "id": 3, "components": { "Transform": at([-5.0, 0.0, 0.0]), "RigidBody": body("Kinematic", true),
                     "Collider": ball(0.25) } }),
            json!({ "id": 4, "components": { "ChildOf": child(2, [0.0, 2.0, 0.0]), "Collider": ball(0.5) } }),
        ],
    );
    s.run(60);
    let x = pos(&mut s, 2)[0];
    assert!(close(x, 1.0, 0.02), "body at {x}");
    assert_eq!(
        down(&s, x, 0.0).map(|h| h.0),
        Some(4),
        "the part rides on the body"
    );
    // Detached: the part stays where it was as a fixed collider; the body moves on.
    let e = entity(&mut s, 4);
    s.world.entity_mut(e).remove::<ChildOf>();
    s.run(60);
    assert_eq!(down(&s, x, 0.0).map(|h| h.0), Some(4), "the part stayed");
    let x2 = pos(&mut s, 2)[0];
    assert!(close(x2, 2.0, 0.02), "body at {x2}");
    assert_eq!(down(&s, x2, 0.0).map(|h| h.0), Some(2), "the body alone");
    // Attached to body 3: it joins it there.
    s.world.entity_mut(e).insert(ChildOf {
        parent: marionette_core::builtin::SceneRef(3),
        translation: Vec3::new(0.0, 1.0, 0.0),
        rotation: Default::default(),
        scale: Vec3::new(1.0, 1.0, 1.0),
    });
    s.run(2);
    assert_eq!(down(&s, x, 0.0), None, "gone from where it was");
    let hit = down(&s, -5.0, 0.0).unwrap();
    assert_eq!(hit.0, 4);
    assert!(close(hit.1, 10.0 - 1.5, 0.01), "{hit:?}");
}

#[test]
fn a_body_without_a_collider_or_parts_is_still_refused() {
    let text = json!({
        "format": "marionette.scene", "version": 1,
        "resources": { "PhysicsSettings": { "mode": "Dim3", "gravity": v(0.0, 0.0, 0.0) } },
        "entities": [ { "id": 2, "components": { "Transform": at([0.0, 0.0, 0.0]), "RigidBody": body("Dynamic", false) } } ],
    })
    .to_string();
    let modules = Arc::new(vec![Box::new(PhysicsModule) as Box<dyn Module>]);
    let errs = Sim::with_modules(&text, None, 1, modules, Default::default())
        .err()
        .unwrap();
    assert_eq!(errs.0[0].code, "physics.missing_collider");
}

// ---- ColliderOffset ----

fn offset(t: [f32; 3], q: [f32; 4]) -> Value {
    json!({ "translation": v(t[0], t[1], t[2]), "rotation": { "x": q[0], "y": q[1], "z": q[2], "w": q[3] } })
}

#[test]
fn an_offset_collider_lands_and_is_hit_where_it_sits() {
    for mode in ["Dim3", "Dim2"] {
        let mut s = sim(
            mode,
            9.81,
            vec![
                ground(),
                json!({ "id": 2, "components": { "Transform": at([0.0, 3.0, 0.0]), "RigidBody": body("Dynamic", true),
                         "Collider": cuboid(0.5, 0.5, 0.5), "ColliderOffset": offset([0.0, 1.0, 0.0], UP) } }),
            ],
        );
        s.run(180);
        // The box sits 1 m above the origin: the origin rests 0.5 m below the ground's top.
        let p = pos(&mut s, 2);
        assert!(close(p[1], -0.5, 0.02), "{mode}: origin at {p:?}");
        let hit = down(&s, 0.0, 0.0).unwrap();
        assert_eq!(hit.0, 2);
        assert!(close(hit.1, 9.0, 0.02), "{mode}: top of the box at 1 m, {hit:?}");
        assert_eq!(
            ball_overlap(&s, [0.0, 0.5, 0.0], 0.1),
            vec![Target::Entity(2)],
            "{mode}"
        );
        assert_eq!(ball_overlap(&s, [0.0, 1.3, 0.0], 0.1), vec![], "{mode}");
    }
}

#[test]
fn a_turned_offset_stands_a_long_box_on_end() {
    let s45 = std::f32::consts::FRAC_1_SQRT_2;
    let mut s = sim(
        "Dim3",
        9.81,
        vec![
            ground(),
            json!({ "id": 2, "components": { "Transform": at([0.0, 3.0, 0.0]), "RigidBody": body("Dynamic", true),
                     "Collider": cuboid(1.0, 0.25, 0.25), "ColliderOffset": offset([0.0, 0.0, 0.0], [0.0, 0.0, s45, s45]) } }),
        ],
    );
    s.run(180);
    let p = pos(&mut s, 2);
    assert!(
        close(p[1], 1.0, 0.02),
        "the 2 m long box stands with its centre at 1 m: {p:?}"
    );
    assert!(close(down(&s, 0.0, 0.0).unwrap().1, 8.0, 0.02));
    assert_eq!(
        down(&s, 0.6, 0.0).map(|h| h.0),
        Some(1),
        "only 0.25 m wide across x"
    );
}

#[test]
fn a_character_with_an_offset_capsule_stands_with_its_origin_at_its_feet() {
    // The same capsule twice, its bottom 1.1 m up: centred on the origin, and lifted 0.9 m by
    // an offset so the origin is at its feet. Both land the same way, 0.9 m apart.
    let mut y = Vec::new();
    for lift in [0.0, 0.9] {
        let mut c = json!({ "Transform": at([0.0, 2.0 - lift, 0.0]),
            "Collider": collider(json!({ "Capsule": { "half_height": 0.5, "radius": 0.4 } })),
            "CharacterController": { "speed": 4, "jump_speed": 5, "gravity": 9.81, "mass": 70,
                                     "move_x": "", "move_forward": "", "jump": "" } });
        if lift > 0.0 {
            c["ColliderOffset"] = offset([0.0, lift, 0.0], UP);
        }
        let mut s = sim("Dim3", 9.81, vec![ground(), json!({ "id": 2, "components": c })]);
        s.run(40);
        let e = entity(&mut s, 2);
        assert!(s.world.get::<CharacterState>(e).unwrap().grounded, "lift {lift}");
        y.push(pos(&mut s, 2)[1]);
    }
    assert!(close(y[0] - y[1], 0.9, 0.01), "{y:?}");
    assert!(close(y[1], 0.0, 0.03), "feet on the ground: {y:?}");
}

// ---- HeightField ----

/// Puts a greyscale image in the generated-image registry: `value(column, row)` is 0 to 1.
fn heights_image(key: &str, cols: u32, rows: u32, value: impl Fn(u32, u32) -> f32) -> String {
    let mut rgba = Vec::new();
    for r in 0..rows {
        for c in 0..cols {
            let g = (value(c, r) * 255.0).round() as u8;
            rgba.extend_from_slice(&[g, g, g, 255]);
        }
    }
    let img = marionette_assets::Image {
        width: cols,
        height: rows,
        rgba,
        srgb: false,
    };
    marionette_assets::generated::put(key, Arc::new(img));
    format!("generated:{key}")
}

fn field(id: u64, heights: &str, size: [f32; 3]) -> Value {
    json!({ "id": id, "components": { "Transform": at([0.0, 0.0, 0.0]),
        "Collider": collider(json!({ "HeightField": { "heights": heights, "size": v(size[0], size[1], size[2]) } })) } })
}

#[test]
fn height_field_columns_run_along_x_and_rows_along_z() {
    let along_x = heights_image("phy4-along-x", 5, 5, |c, _| c as f32 / 4.0);
    let along_z = heights_image("phy4-along-z", 5, 5, |_, r| r as f32 / 4.0);
    let mut s = sim("Dim3", 0.0, vec![field(1, &along_x, [8.0, 2.0, 8.0])]);
    s.step();
    // Heights 0 to 2 m from x = -4 to 4: 1.5 m at x = 2.
    // 8-bit heights: 0.75 is stored as 191 / 255.
    let hit = down(&s, 2.0, 1.0).unwrap();
    assert!(close(hit.1, 10.0 - 1.5, 0.01), "{hit:?}");
    let mut s = sim("Dim3", 0.0, vec![field(1, &along_z, [8.0, 2.0, 8.0])]);
    s.step();
    let hit = down(&s, 1.0, 2.0).unwrap();
    assert!(close(hit.1, 10.0 - 1.5, 0.01), "{hit:?}");
    assert_eq!(ball_overlap(&s, [0.0, 1.5, 2.0], 0.2), vec![Target::Entity(1)]);
    assert_eq!(ball_overlap(&s, [0.0, 2.2, 2.0], 0.2), vec![]);
}

#[test]
fn a_ball_settles_in_a_height_field_valley() {
    let valley = heights_image("phy4-valley", 5, 5, |c, _| (c as f32 - 2.0).abs() / 2.0);
    for mode in ["Dim3", "Dim2"] {
        let mut s = sim(
            mode,
            9.81,
            vec![
                field(1, &valley, [8.0, 2.0, 8.0]),
                json!({ "id": 2, "components": { "Transform": at([0.0, 4.0, 0.0]), "RigidBody": body("Dynamic", true),
                         "Collider": ball(0.5) } }),
            ],
        );
        s.run(240);
        // Slopes of 1 in 2 on both sides: the centre rests r / cos(atan(0.5)) = 0.559 m up.
        let p = pos(&mut s, 2);
        assert!(
            close(p[1], 0.559, 0.02) && close(p[0], 0.0, 0.02),
            "{mode}: ball at {p:?}"
        );
        let hit = down(&s, 3.0, 0.0).unwrap();
        assert_eq!(hit.0, 1, "{mode}");
        // 8-bit heights: 0.5 is stored as 128 / 255.
        assert!(close(hit.1, 10.0 - 1.5, 0.01), "{mode}: {hit:?}");
    }
}

#[test]
fn a_height_field_from_a_game_mesh_follows_the_mesh() {
    let mut s = sim("Dim3", 0.0, vec![field(1, "mesh:hills", [8.0, 1.0, 8.0])]);
    s.step();
    assert_eq!(down(&s, 2.0, 0.0), None, "waits for the mesh");
    let hills = GameMesh::grid(4, 4, 8.0, 8.0, |x, _| x.abs() * 0.5);
    GameMeshes::set_in(&mut s.world, "hills", hills).unwrap();
    s.step();
    let hit = down(&s, 2.0, 0.0).unwrap();
    assert!(close(hit.1, 10.0 - 1.0, 1e-3), "{hit:?}");
    GameMeshes::set_in(&mut s.world, "hills", GameMesh::grid(4, 4, 8.0, 8.0, |_, _| 3.0)).unwrap();
    s.step();
    let hit = down(&s, 2.0, 0.0).unwrap();
    assert!(
        close(hit.1, 10.0 - 3.0, 1e-3),
        "rebuilt when stored again: {hit:?}"
    );
}

#[test]
fn bad_height_fields_are_refused() {
    let tiny = heights_image("phy4-tiny", 1, 4, |_, _| 0.5);
    for (heights, kind) in [
        (tiny.as_str(), "Fixed"),
        ("generated:phy4-valley-missing", "Fixed"),
    ] {
        let mut e = field(2, heights, [8.0, 2.0, 8.0]);
        e["components"]["RigidBody"] = body(kind, false);
        let text = json!({ "format": "marionette.scene", "version": 1,
            "resources": { "PhysicsSettings": { "mode": "Dim3", "gravity": v(0.0, 0.0, 0.0) } }, "entities": [e] })
        .to_string();
        let modules = Arc::new(vec![Box::new(PhysicsModule) as Box<dyn Module>]);
        let errs = Sim::with_modules(&text, None, 1, modules, Default::default())
            .err()
            .unwrap();
        assert_eq!(errs.0[0].code, "physics.shape", "{heights}");
    }
    let flat = heights_image("phy4-flat", 3, 3, |_, _| 0.5);
    let mut e = field(2, &flat, [8.0, 2.0, 8.0]);
    e["components"]["RigidBody"] = body("Dynamic", false);
    let text = json!({ "format": "marionette.scene", "version": 1,
        "resources": { "PhysicsSettings": { "mode": "Dim3", "gravity": v(0.0, 0.0, 0.0) } }, "entities": [e] })
    .to_string();
    let modules = Arc::new(vec![Box::new(PhysicsModule) as Box<dyn Module>]);
    let errs = Sim::with_modules(&text, None, 1, modules, Default::default())
        .err()
        .unwrap();
    assert!(
        errs.0[0].message.contains("HeightField on a dynamic body"),
        "{}",
        errs.0[0].message
    );
}

// ---- ConvexParts ----

/// A U: a floor 2 m wide and 0.2 m thick with two walls 1 m high, as three closed boxes in
/// one mesh. Its convex hull would fill the hollow; its convex parts keep it open.
fn u_mesh() -> GameMesh {
    let mut m = GameMesh::default();
    let mut cube = |lo: [f32; 3], hi: [f32; 3]| {
        let base = m.positions.len() as u32;
        for i in 0..8u32 {
            let pick = |axis: usize| if i >> axis & 1 == 0 { lo[axis] } else { hi[axis] };
            m.positions.push([pick(0), pick(1), pick(2)]);
        }
        // Counter-clockwise from outside, two triangles per face.
        for f in [
            [0, 2, 3, 1],
            [4, 5, 7, 6],
            [0, 1, 5, 4],
            [2, 6, 7, 3],
            [0, 4, 6, 2],
            [1, 3, 7, 5],
        ] {
            m.indices
                .extend([f[0], f[1], f[2], f[0], f[2], f[3]].map(|k| base + k));
        }
    };
    cube([-1.0, 0.0, -0.5], [1.0, 0.2, 0.5]);
    cube([-1.0, 0.2, -0.5], [-0.8, 1.0, 0.5]);
    cube([0.8, 0.2, -0.5], [1.0, 1.0, 0.5]);
    m
}

fn u_scene() -> Sim {
    let mut s = sim(
        "Dim3",
        9.81,
        vec![
            ground(),
            json!({ "id": 2, "components": { "Transform": at([0.0, 2.0, 0.0]), "RigidBody": body("Dynamic", true),
                "Collider": collider(json!({ "ConvexParts": { "model": "mesh:u", "max_parts": 8 } })) } }),
        ],
    );
    GameMeshes::set_in(&mut s.world, "u", u_mesh()).unwrap();
    s
}

#[test]
fn a_concave_body_falls_lands_and_keeps_its_hollow() {
    let mut s = u_scene();
    s.run(180);
    let y = pos(&mut s, 2)[1];
    assert!(close(y, 0.0, 0.03), "the U rests on its floor: {y}");
    // A ray down the middle meets the floor, not the top of a hull.
    let hit = down(&s, 0.0, 0.0).unwrap();
    assert_eq!(hit.0, 2);
    assert!(close(hit.1, 10.0 - (y + 0.2), 0.03), "{hit:?}");
    assert_eq!(down(&s, 0.9, 0.0).map(|h| h.0), Some(2), "a wall");
    assert_eq!(
        ball_overlap(&s, [0.0, y + 0.6, 0.0], 0.2),
        vec![],
        "the hollow is empty"
    );
    assert_eq!(
        ball_overlap(&s, [0.9, y + 0.6, 0.0], 0.05),
        vec![Target::Entity(2)]
    );
}

#[test]
fn a_concave_body_lands_on_a_height_field() {
    let flat = heights_image("phy4-ground", 3, 3, |_, _| 0.0);
    let mut s = sim(
        "Dim3",
        9.81,
        vec![
            field(1, &flat, [20.0, 1.0, 20.0]),
            json!({ "id": 2, "components": { "Transform": at([0.0, 2.0, 0.0]), "RigidBody": body("Dynamic", true),
                "Collider": collider(json!({ "ConvexParts": { "model": "mesh:u", "max_parts": 8 } })) } }),
        ],
    );
    GameMeshes::set_in(&mut s.world, "u", u_mesh()).unwrap();
    s.run(180);
    let y = pos(&mut s, 2)[1];
    assert!(close(y, 0.0, 0.03), "the U rests on the field: {y}");
}

/// The split is the same on every machine: this hash is pinned on Linux and checked on
/// Windows by the full suite (decision 0476). If it ever differs, the split must move to an
/// offline operation that stores its result.
#[test]
fn the_convex_split_lands_the_same_everywhere() {
    let mut s = u_scene();
    s.run(120);
    assert_eq!(
        s.state_hash(),
        "6dc5deb7b49e7f837005a5bf54bce449ab3c3e31edf949377794158e1013474e"
    );
}

#[test]
fn queries_take_the_new_shapes() {
    let mut s = u_scene();
    s.run(180);
    // A U-shaped query around a ball that sits in its hollow does not overlap it.
    let mut s2 = sim(
        "Dim3",
        0.0,
        vec![json!({ "id": 5, "components": { "Transform": at([0.0, 0.6, 0.0]), "Collider": ball(0.2) } })],
    );
    GameMeshes::set_in(&mut s2.world, "u", u_mesh()).unwrap();
    s2.step();
    let u = ColliderShape::ConvexParts {
        model: "mesh:u".to_string(),
        max_parts: 8,
    };
    assert_eq!(
        overlap(&s2.world, &u, [0.0, 0.0, 0.0], UP, QueryOptions::default()).unwrap(),
        vec![]
    );
    assert_eq!(
        overlap(&s2.world, &u, [0.9, 0.0, 0.0], UP, QueryOptions::default()).unwrap(),
        vec![Target::Entity(5)],
        "a wall overlaps it"
    );
    // Swept down onto the resting U, it stops on the U's walls.
    let hit = shape_cast(
        &s.world,
        &u,
        [0.0, 5.0, 0.0],
        UP,
        [0.0, -1.0, 0.0],
        10.0,
        QueryOptions::default(),
    )
    .unwrap()
    .unwrap();
    assert_eq!(hit.target, Target::Entity(2));
    assert!(close(hit.distance, 4.0, 0.05), "{hit:?}");
    // A height field as the query shape finds the ball its surface passes through.
    let flat = heights_image("phy4-query", 3, 3, |_, _| 0.5);
    let hf = ColliderShape::HeightField {
        heights: flat,
        size: Vec3::new(4.0, 1.2, 4.0),
    };
    let at_ball = |y: f32| overlap(&s2.world, &hf, [0.0, y, 0.0], UP, QueryOptions::default()).unwrap();
    assert_eq!(at_ball(0.0), vec![Target::Entity(5)]);
    assert_eq!(at_ball(1.0), vec![]);
}
