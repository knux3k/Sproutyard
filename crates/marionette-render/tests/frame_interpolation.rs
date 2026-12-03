//! Smooth motion between ticks (FRM-1, decision 0410): the window loop's pacer driven by a
//! supplied clock, snaps for teleports, spawns, switched-off entities and `MotionSnap`, and
//! the promise that none of it reaches the simulation.

use bevy_ecs::entity::Entity;
use marionette_core::builtin::Position;
use marionette_core::scene::SceneId;
use marionette_core::spatial::{FrameInterpolation, MotionSnap};
use marionette_core::{Sim, default_registry};
use marionette_render::{FrameData, MotionHistory, Pacer, extract, extract_blended};

const ON: &str = r#""FrameInterpolation": {"on": true, "snap_distance": 5.0}"#;

/// A cube moving along x at 6 units per second (60 ticks per second), and a camera.
fn scene(resources: &str) -> String {
    format!(
        r#"{{"format": "marionette.scene", "version": 1, "resources": {{{resources}}}, "entities": [
      {{"id": 1, "name": "mover", "components": {{"Model": {{"asset": "primitive:cube"}},
          "Position": {{"x": 0, "y": 0, "z": 0}}, "Velocity": {{"x": 6, "y": 0, "z": 0}}}}}},
      {{"id": 2, "name": "camera", "components": {{"Camera": {{"clear_color": {{"r": 0, "g": 0, "b": 0, "a": 1}},
          "projection": {{"Perspective": {{"far": 100.0, "fov_y_degrees": 60.0, "near": 0.1}}}}}},
          "Transform": {{"translation": {{"x": 0, "y": 2, "z": 10}}, "rotation": {{"x": 0, "y": 0, "z": 0, "w": 1}},
          "scale": {{"x": 1, "y": 1, "z": 1}}}}}}}}
    ]}}"#
    )
}

fn sim(resources: &str) -> Sim {
    Sim::from_text(&scene(resources), None, default_registry(), 1).unwrap()
}

fn entity(sim: &mut Sim, id: u64) -> Entity {
    let mut q = sim.world.query::<(Entity, &SceneId)>();
    q.iter(&sim.world).find(|(_, s)| s.0 == id).unwrap().0
}

/// One frame of the window loop with a supplied clock: owe `elapsed`, run the owed ticks,
/// draw. Returns the mover's drawn x (None when it is not drawn).
fn frame(pace: &mut Pacer, sim: &mut Sim, elapsed: f64) -> Option<f32> {
    pace.add(elapsed, &sim.world);
    while pace.due(&sim.world) {
        pace.step(sim);
    }
    let f = pace.extract(&sim.world);
    f.meshes.iter().find(|m| m.entity == 1).map(|m| m.world.w_axis.x)
}

#[test]
fn a_body_at_constant_speed_is_drawn_evenly_at_144_frames_over_60_ticks() {
    let step = 6.0 / 144.0;
    // Today's loop (no resource) draws the latest tick: frames repeat positions.
    let mut plain = sim("");
    let mut pace = Pacer::new();
    let xs: Vec<f32> = (0..144)
        .map(|_| frame(&mut pace, &mut plain, 1.0 / 144.0).unwrap())
        .collect();
    let repeats = xs.windows(2).filter(|w| w[1] == w[0]).count();
    assert!(
        repeats > 30,
        "the latest tick alone repeats positions: {repeats} repeats"
    );

    let mut smooth = sim(ON);
    let mut pace = Pacer::new();
    let xs: Vec<f32> = (0..144)
        .map(|_| frame(&mut pace, &mut smooth, 1.0 / 144.0).unwrap())
        .collect();
    // From the second tick on there is a tick before to blend from.
    let from = xs.iter().position(|x| *x > 0.0).unwrap() + 1;
    for (i, w) in xs[from..].windows(2).enumerate() {
        let d = w[1] - w[0];
        assert!(
            ((d - step) / step).abs() < 0.01,
            "frame {}: moved {d}, expected {step} within 1%",
            from + i + 1
        );
    }
    // One tick behind at most: the drawn place is never ahead of the simulation.
    let mover = entity(&mut smooth, 1);
    let latest = smooth.world.get::<Position>(mover).unwrap().x;
    let drawn = *xs.last().unwrap();
    assert!(
        drawn <= latest && latest - drawn <= 6.0 / 60.0 + 1e-4,
        "{drawn} vs {latest}"
    );
}

#[test]
fn blending_stays_even_in_slow_motion() {
    let mut s = sim(&format!(
        r#"{ON}, "TimeControl": {{"paused": false, "scale": 0.25, "paused_ticks": 0}}"#
    ));
    let mut pace = Pacer::new();
    let xs: Vec<f32> = (0..240)
        .map(|_| frame(&mut pace, &mut s, 1.0 / 60.0).unwrap())
        .collect();
    let from = xs.iter().position(|x| *x > 0.0).unwrap() + 1;
    let step = 6.0 / 60.0 * 0.25;
    for w in xs[from..].windows(2) {
        let d = w[1] - w[0];
        assert!(((d - step) / step).abs() < 0.01, "moved {d}, expected {step}");
    }
}

/// One tick whose systems include `change` (it lands inside the tick, as a script's or
/// physics' would), with the history captured before it; then the frame halfway through.
fn tick_with(sim: &mut Sim, history: &mut MotionHistory, change: impl FnOnce(&mut Sim)) -> FrameData {
    history.capture(&sim.world);
    change(sim);
    sim.step();
    extract_blended(&sim.world, 0.5, history)
}

fn x_of(f: &FrameData, id: u64) -> f32 {
    f.meshes.iter().find(|m| m.entity == id).unwrap().world.w_axis.x
}

#[test]
fn a_teleport_and_a_spawn_do_not_smear() {
    let mut s = sim(ON);
    let mut pace = Pacer::new();
    for _ in 0..30 {
        frame(&mut pace, &mut s, 1.0 / 144.0);
    }
    // A teleport inside one tick (a velocity of 100 units per tick, for one tick): the frames
    // after the tick that lands it show the new place, never a point on the way.
    let e = entity(&mut s, 1);
    let mut seen = Vec::new();
    for i in 0..12 {
        if i == 3 {
            // Owed ticks run in the next frame; the kick is undone right after it.
            s.world
                .get_mut::<marionette_core::builtin::Velocity>(e)
                .unwrap()
                .x = 6000.0;
        }
        let before = s.tick();
        seen.push(frame(&mut pace, &mut s, 1.0 / 144.0).unwrap());
        if s.tick() > before {
            s.world
                .get_mut::<marionette_core::builtin::Velocity>(e)
                .unwrap()
                .x = 6.0;
        }
    }
    assert!(
        seen.iter().all(|x| *x >= 100.0 || *x < 5.0),
        "a teleport was drawn on its way: {seen:?}"
    );
    assert!(seen.iter().any(|x| *x >= 100.0));
    // Below `snap_distance` the same code blends (the drawn place trails the latest).
    let mut h = MotionHistory::default();
    let latest = |s: &Sim| s.world.get::<Position>(e).unwrap().x;
    let f = tick_with(&mut s, &mut h, |_| {});
    assert!(latest(&s) - x_of(&f, 1) > 0.04);

    // A spawn inside a tick: drawn at its first place on the first frame it exists.
    let f = tick_with(&mut s, &mut h, |s| {
        s.world.spawn((
            SceneId(50),
            marionette_core::spatial::Model {
                asset: "primitive:cube".into(),
            },
            Position {
                x: -3.0,
                y: 1.0,
                z: 0.0,
            },
        ));
    });
    let spawned = f.meshes.iter().find(|m| m.entity == 50).unwrap();
    assert_eq!(spawned.world.w_axis.truncate(), glam::Vec3::new(-3.0, 1.0, 0.0));
}

#[test]
fn motion_snap_and_switching_on_draw_the_latest_place() {
    // `snap_distance` 0: never snaps by distance, so only the other rules snap here.
    let mut s = sim(r#""FrameInterpolation": {"on": true, "snap_distance": 0.0}"#);
    let e = entity(&mut s, 1);
    let mut h = MotionHistory::default();
    let latest = |s: &Sim| s.world.get::<Position>(e).unwrap().x;
    let jump = |s: &mut Sim| s.world.get_mut::<Position>(e).unwrap().x += 2.0;
    s.step();
    // A jump inside a tick is blended...
    let f = tick_with(&mut s, &mut h, jump);
    assert!(
        (latest(&s) - x_of(&f, 1) - 1.05).abs() < 1e-4,
        "{} vs {}",
        x_of(&f, 1),
        latest(&s)
    );
    // ...unless the tick also adds `MotionSnap` (a script's respawn or portal)...
    let f = tick_with(&mut s, &mut h, |s| {
        jump(s);
        s.world.entity_mut(e).insert(MotionSnap { count: 0 });
    });
    assert_eq!(x_of(&f, 1), latest(&s));
    // ...or adds 1 to its count.
    let f = tick_with(&mut s, &mut h, |s| {
        jump(s);
        s.world.get_mut::<MotionSnap>(e).unwrap().count += 1;
    });
    assert_eq!(x_of(&f, 1), latest(&s));
    // A count that stays the same blends again.
    let f = tick_with(&mut s, &mut h, jump);
    assert!(latest(&s) - x_of(&f, 1) > 1.0);

    // Off at the tick before (`Inactive`), on now: not blended from where it was hidden.
    s.world.entity_mut(e).insert(marionette_core::active::Inactive);
    marionette_core::active::refresh(&mut s.world);
    let f = tick_with(&mut s, &mut h, |s| {
        s.world
            .entity_mut(e)
            .remove::<marionette_core::active::Inactive>();
        marionette_core::active::refresh(&mut s.world);
        s.world.get_mut::<Position>(e).unwrap().x = 1.0;
    });
    assert_eq!(x_of(&f, 1), latest(&s));
    // A history from an older tick (ticks ran outside the pacer) draws the latest tick.
    s.step();
    let f = extract_blended(&s.world, 0.5, &h);
    assert_eq!(x_of(&f, 1), latest(&s));
}

#[test]
fn the_state_hash_and_headless_frames_do_not_change() {
    let mut on = sim(ON);
    let mut off = sim("");
    let (mut a, mut b) = (Pacer::new(), Pacer::new());
    for _ in 0..200 {
        frame(&mut a, &mut on, 1.0 / 144.0);
        frame(&mut b, &mut off, 1.0 / 144.0);
    }
    assert_eq!(on.tick(), off.tick());
    // `extract` (headless screenshots) draws the exact tick with the resource present.
    let (fa, fb) = (extract(&on.world), extract(&off.world));
    assert_eq!(fa.meshes[0].world, fb.meshes[0].world);
    assert_eq!(fa.cameras[0].world, fb.cameras[0].world);
    assert_eq!(fa.time_f64, fb.time_f64);
    // Apart from the resource itself, the two runs computed the same state.
    on.world.remove_resource::<FrameInterpolation>();
    assert_eq!(on.state_hash(), off.state_hash());
}

#[test]
fn cameras_look_at_blended_targets_and_poses_blend() {
    use marionette_core::spatial::{LookAt, Pose, Transform, Vec3};
    let mut s = sim(ON);
    let (cam, mover) = (entity(&mut s, 2), entity(&mut s, 1));
    let pose = |x: f32| Pose {
        nodes: vec![glam::Mat4::from_translation(glam::Vec3::new(x, 0.0, 0.0)).to_cols_array()],
        morph_weights: vec![vec![x]],
    };
    s.world.entity_mut(mover).insert(pose(0.0));
    s.world.entity_mut(cam).insert(LookAt {
        target: Vec3 {
            x: 0.0,
            y: 0.0,
            z: 0.0,
        },
        up: Vec3 {
            x: 0.0,
            y: 1.0,
            z: 0.0,
        },
    });
    s.step();
    let mut h = MotionHistory::default();
    let f = tick_with(&mut s, &mut h, |s| {
        s.world.get_mut::<Transform>(cam).unwrap().translation.x = 4.0;
        s.world.get_mut::<LookAt>(cam).unwrap().target.x = 2.0;
        *s.world.get_mut::<Pose>(mover).unwrap() = pose(1.0);
    });
    // Halfway: the camera at x 2 looks at x 1, so straight down -z with no sideways turn.
    let c = f.cameras[0].world;
    assert!((c.w_axis.x - 2.0).abs() < 1e-5, "{c:?}");
    let forward = -c.z_axis.truncate();
    let toward = (glam::Vec3::new(1.0, 0.0, 0.0) - c.w_axis.truncate()).normalize();
    assert!(forward.dot(toward) > 0.9999, "{forward} vs {toward}");
    let p = f.meshes[0].pose.as_ref().unwrap();
    assert!((p.nodes[0][12] - 0.5).abs() < 1e-5);
    assert!((p.morph_weights[0][0] - 0.5).abs() < 1e-5);
}
