//! Physics debug layers (package TLS-2, decision 0631): `colliders`, `triggers`, `contacts`,
//! `joints` and `velocity`, registered in `PhysicsModule::init`. Each reads the world and
//! fills a `DebugList`; none changes anything.
//!
//! Boxes, balls and capsules are drawn as they are. A cylinder is drawn as its box. Shapes
//! that come from a model (hulls, meshes, terrain) have no size here without loading the
//! model, so they show as their transform box in magenta.
//!
//! Ownership: the layer functions borrow the world and append to the caller's list.

use crate::components::{BodyKind, Collider, ColliderOffset, ColliderShape, Joint, RigidBody};
use bevy_ecs::prelude::*;
use engine_core::active::Off;
use engine_core::debug::{DebugLayers, DebugList, colors};
use engine_core::module::EventLog;
use engine_core::scene::SceneId;
use engine_core::spatial::Transform;
use engine_core::vmath::{add, qmul, qrot, scale};

/// Most colliders, joints or contacts one layer draws.
const MAX: usize = 2048;

pub(crate) fn install(world: &mut World) {
    DebugLayers::add(
        world,
        "colliders",
        "solid colliders: green dynamic, cyan kinematic, white fixed",
        colliders,
    );
    DebugLayers::add(world, "triggers", "sensor colliders (orange)", triggers);
    DebugLayers::add(
        world,
        "contacts",
        "pairs touching now (red line, dot at the middle)",
        contacts,
    );
    DebugLayers::add(
        world,
        "joints",
        "joint anchors and the line between them (yellow)",
        joints,
    );
    DebugLayers::add(
        world,
        "velocity",
        "an arrow per dynamic body along its velocity (a second per meter)",
        velocity,
    );
}

fn q(t: &Transform) -> [f32; 4] {
    [t.rotation.x, t.rotation.y, t.rotation.z, t.rotation.w]
}

fn v3(t: &Transform) -> [f32; 3] {
    [t.translation.x, t.translation.y, t.translation.z]
}

type Row<'a> = (
    &'a SceneId,
    &'a Collider,
    &'a Transform,
    Option<&'a ColliderOffset>,
    Option<&'a RigidBody>,
);

fn draw(world: &World, sensors: bool, out: &mut DebugList) {
    let Some(mut query) = world.try_query_filtered::<Row<'_>, Without<Off>>() else {
        return;
    };
    let mut rows: Vec<Row<'_>> = query.iter(world).filter(|r| r.1.sensor == sensors).collect();
    rows.sort_by_key(|r| r.0.0);
    rows.truncate(MAX);
    for (_, c, t, offset, body) in rows {
        let s = t.scale;
        let big = s.x.abs().max(s.y.abs()).max(s.z.abs());
        let mut rot = q(t);
        let mut at = v3(t);
        if let Some(o) = offset {
            at = add(
                at,
                qrot(
                    rot,
                    [
                        o.translation.x * s.x,
                        o.translation.y * s.y,
                        o.translation.z * s.z,
                    ],
                ),
            );
            rot = qmul(rot, [o.rotation.x, o.rotation.y, o.rotation.z, o.rotation.w]);
        }
        let color = if sensors {
            colors::ORANGE
        } else {
            match body.map(|b| b.kind) {
                Some(BodyKind::Dynamic) => colors::GREEN,
                Some(BodyKind::Kinematic) => colors::CYAN,
                _ => colors::WHITE,
            }
        };
        match &c.shape {
            ColliderShape::Cuboid { half_extents: h }
            | ColliderShape::RoundCuboid { half_extents: h, .. } => {
                out.boxed(
                    at,
                    [h.x * s.x.abs(), h.y * s.y.abs(), h.z * s.z.abs()],
                    rot,
                    color,
                );
            }
            ColliderShape::Ball { radius } => out.sphere(at, radius * big, color),
            ColliderShape::Capsule { half_height, radius } => {
                let axis = qrot(rot, [0.0, half_height * s.y.abs(), 0.0]);
                out.capsule(
                    add(at, scale(axis, -1.0)),
                    add(at, axis),
                    radius * s.x.abs().max(s.z.abs()),
                    color,
                );
            }
            ColliderShape::Cylinder { half_height, radius } => {
                let r = radius * s.x.abs().max(s.z.abs());
                out.boxed(at, [r, half_height * s.y.abs(), r], rot, color);
            }
            _ => out.boxed(at, [s.x * 0.5, s.y * 0.5, s.z * 0.5], rot, colors::MAGENTA),
        }
    }
}

fn colliders(world: &World, out: &mut DebugList) {
    draw(world, false, out);
}

fn triggers(world: &World, out: &mut DebugList) {
    draw(world, true, out);
}

/// The place of each entity by scene id, sorted for lookup.
fn places(world: &World) -> Vec<(u64, Transform)> {
    let Some(mut query) = world.try_query_filtered::<(&SceneId, &Transform), Without<Off>>() else {
        return Vec::new();
    };
    let mut v: Vec<_> = query.iter(world).map(|(i, t)| (i.0, *t)).collect();
    v.sort_by_key(|p| p.0);
    v
}

fn find(places: &[(u64, Transform)], id: u64) -> Option<&Transform> {
    places
        .binary_search_by_key(&id, |p| p.0)
        .ok()
        .map(|i| &places[i].1)
}

/// Pairs that started touching and have not stopped, from the event log (which keeps the
/// last 16,384 events).
fn contacts(world: &World, out: &mut DebugList) {
    let Some(log) = world.get_resource::<EventLog>() else {
        return;
    };
    let mut touching: std::collections::BTreeSet<(u64, u64)> = std::collections::BTreeSet::new();
    for e in &log.events {
        let (Some(a), Some(b)) = (e.entity, e.other) else {
            continue;
        };
        match e.kind.as_str() {
            "collision_started" => {
                touching.insert((a, b));
            }
            "collision_stopped" => {
                touching.remove(&(a, b));
            }
            _ => {}
        }
    }
    let places = places(world);
    for (a, b) in touching.into_iter().take(MAX) {
        if let (Some(pa), Some(pb)) = (find(&places, a), find(&places, b)) {
            let (a, b) = (v3(pa), v3(pb));
            out.line(a, b, colors::RED);
            out.sphere(scale(add(a, b), 0.5), 0.05, colors::RED);
        }
    }
}

fn joints(world: &World, out: &mut DebugList) {
    let Some(mut query) = world.try_query_filtered::<(&SceneId, &Joint, &Transform), Without<Off>>() else {
        return;
    };
    let mut rows: Vec<_> = query.iter(world).collect();
    rows.sort_by_key(|r| r.0.0);
    rows.truncate(MAX);
    let places = places(world);
    for (_, j, t) in rows {
        let s = t.scale;
        let a = add(
            v3(t),
            qrot(q(t), [j.anchor.x * s.x, j.anchor.y * s.y, j.anchor.z * s.z]),
        );
        let o = j.other_anchor;
        let b = if j.other == 0 {
            [o.x, o.y, o.z]
        } else if let Some(p) = find(&places, j.other) {
            add(
                v3(p),
                qrot(q(p), [o.x * p.scale.x, o.y * p.scale.y, o.z * p.scale.z]),
            )
        } else {
            continue;
        };
        out.sphere(a, 0.06, colors::YELLOW);
        out.line(a, b, colors::YELLOW);
    }
}

fn velocity(world: &World, out: &mut DebugList) {
    let Some(access) = world.get_resource::<engine_core::bodies::BodyAccess>() else {
        return;
    };
    let mut bodies = Vec::new();
    (access.probe)(world, &mut bodies);
    for b in bodies.into_iter().take(MAX) {
        let to = add(b.com, b.velocity);
        if b.velocity.iter().any(|v| v.abs() > 1.0e-3) {
            out.arrow(b.com, to, colors::GREEN);
        }
    }
}
