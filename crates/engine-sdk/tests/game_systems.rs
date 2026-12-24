//! A game's own systems build on `engine_sdk` names alone (decision 0850): places, time,
//! ids, input and the pointer ray, save parts and migrations, and (with their features)
//! hands and hand poses. Compiling this file is most of the proof; the test runs the
//! feature-free part on a bare world.

use bevy_ecs::prelude::*;
use engine_sdk::{
    ActionState, GroundAccess, GroundEdit, GroundEditMode, GroundStrip, MigrationAction, MigrationFile,
    MigrationStep, PartFns, SimClock, SpawnIds, TimeOfDay, Transform, max_scene_id, pointer, take_ids,
};

/// What a system reads each tick, as plain values.
#[derive(Debug, PartialEq)]
struct Read {
    tick: u64,
    hours: Option<f32>,
    pressed: bool,
    has_ray: bool,
}

fn read(world: &World) -> Read {
    let actions = world.get_resource::<ActionState>();
    let p = pointer::read(actions);
    let ray =
        pointer::camera_frame(world, None, p.x, p.y, p.aspect).map(|c| pointer::screen_ray(&c, p.x, p.y));
    Read {
        tick: world.get_resource::<SimClock>().map_or(0, |c| c.tick),
        hours: world.get_resource::<TimeOfDay>().map(|t| t.hours),
        pressed: actions.is_some_and(|a| a.pressed("dig")),
        has_ray: ray.is_some(),
    }
}

#[test]
fn a_system_reads_time_input_and_ids_through_the_sdk() {
    let mut world = World::new();
    world.insert_resource(SimClock::default());
    let mut actions = ActionState::default();
    actions.values.insert("dig".into(), 1.0);
    world.insert_resource(actions);
    // No camera: no pointer ray, and no panic.
    assert_eq!(
        read(&world),
        Read {
            tick: 0,
            hours: None,
            pressed: true,
            has_ray: false
        }
    );
    assert_eq!(max_scene_id(&mut world), 0, "an empty world");
    let first = take_ids(&mut world, 10, 41);
    assert!(first >= 42, "ids start past the largest live one: {first}");
    assert_eq!(world.get_resource::<SpawnIds>().map(|s| s.next), Some(first + 10));
    assert!(
        take_ids(&mut world, 1, 41) >= first + 10,
        "a block is never handed out twice"
    );
    let _ = world.spawn(Transform::default()).id();
}

#[test]
fn migration_and_part_types_can_be_named() {
    let step = MigrationStep {
        action: MigrationAction::RenameKey {
            file: MigrationFile::Scene,
            from: "old",
            to: "new",
        },
        since: "0.10.0",
        removed_in: "",
    };
    assert_eq!(step.since, "0.10.0");
    let _: Option<PartFns> = None;
}

/// Digs under a point and says how high the ground there is now.
fn dig(world: &mut World, p: [f64; 3]) -> Option<f64> {
    let (x, z) = GroundStrip::of(world).map_or((p[0], p[2]), |s| s.xz(p));
    let stroke = GroundEdit {
        mode: GroundEditMode::Lower,
        x,
        z,
        radius: 1.0,
        amount: 10,
        layer: 0,
        height: 0,
    };
    GroundAccess::edit(world, &stroke)?.ok()?;
    Some(GroundAccess::height_at_point(world, p)?.height)
}

#[test]
fn a_world_without_ground_answers_none() {
    let mut world = World::new();
    assert_eq!(GroundAccess::height_at(&world, 0.0, 0.0), None);
    assert_eq!(dig(&mut world, [0.0, 5.0, 0.0]), None);
}

#[cfg(feature = "terrain")]
#[allow(dead_code)]
fn tiled(world: &World, e: Entity) -> Option<&engine_sdk::TerrainTiles> {
    world.get::<engine_sdk::TerrainTiles>(e)
}

#[cfg(feature = "cells")]
#[allow(dead_code)]
fn anchor(world: &World, e: Entity) -> Option<&engine_sdk::StreamAnchor> {
    world.get::<engine_sdk::StreamAnchor>(e)
}

#[cfg(feature = "hands")]
#[allow(dead_code)]
fn grab(world: &mut World, hand: Entity, what: u64) {
    world.entity_mut(hand).insert(engine_sdk::HandCommand {
        grab: what,
        release: false,
    });
}

#[cfg(feature = "anim")]
#[allow(dead_code)]
fn grip(world: &World, e: Entity) -> Option<&engine_sdk::HandPoseState> {
    world.get::<engine_sdk::HandPoseState>(e)
}

#[cfg(feature = "save")]
#[allow(dead_code)]
fn saves() -> engine_sdk::SaveModule {
    engine_sdk::SaveModule::with(engine_sdk::Migrations::new())
}
