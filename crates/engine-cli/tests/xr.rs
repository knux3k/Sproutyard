//! XR gameplay with scripted tracked poses (no headset): grab and throw, snap turn, teleport,
//! smooth movement with the comfort vignette, and replay determinism (decision 0190). The
//! last test runs the example on a real OpenXR runtime when `SPROUTYARD_XR_RUNTIME=1`
//! (CI runs it on Monado's simulated headset).

use engine_agent::engine;
use engine_core::Sim;
use engine_core::scene::SceneId;
use engine_core::spatial::{Quat, Transform, Vec3};
use engine_input::InputEvent;
use engine_xr::gaze::{GazeFn, GazeScript, GazeStatus, GazeWatch};
use engine_xr::pose::{self, Pose, XrSource};
use engine_xr::{XrComfort, XrModule};
use std::path::Path;

const SCENE: &str = "../../examples/xr.scene.json";

fn load() -> Sim {
    let _ = XrModule; // the standard engine includes it
    engine::load_file(Path::new(SCENE), "xr.scene.json", 1).expect("example loads")
}

fn pose_at(tick: u64, src: XrSource, p: [f32; 3], q: Quat) -> Vec<InputEvent> {
    pose::events(
        tick,
        src,
        &Pose {
            position: Vec3::new(p[0], p[1], p[2]),
            rotation: q,
            tracked: true,
        },
    )
    .to_vec()
}

fn input(tick: u64, name: &str, value: f32) -> InputEvent {
    InputEvent {
        tick,
        input: Some(name.into()),
        action: None,
        value,
        ..InputEvent::default()
    }
}

fn feed(sim: &mut Sim, events: Vec<InputEvent>) {
    engine_input::feed(&mut sim.world, &events).expect("events queue");
}

fn transform(sim: &mut Sim, id: u64) -> Transform {
    let mut q = sim.world.query::<(&SceneId, &Transform)>();
    *q.iter(&sim.world).find(|(s, _)| s.0 == id).expect("entity").1
}

fn run_to(sim: &mut Sim, tick: u64) {
    while sim.tick() < tick {
        sim.step();
    }
}

/// Head at standing height looking ahead; the right hand starts on block 3 (id 12), grabs
/// it, swings forward and up at about 6 m/s for a quarter second, and lets go.
fn throw_inputs() -> Vec<InputEvent> {
    throw_with(&[(5, "xr:right/squeeze", 1.0), (25, "xr:right/squeeze", 0.0)])
}

/// The same throw done with a tracked hand and no controller: the palm is the grip and the
/// pinch ramps in and out the way a real thumb and finger do (see `hand_from_joints`).
fn pinch_throw_inputs() -> Vec<InputEvent> {
    throw_with(&[
        (3, "xr:right/pinch", 0.2),
        (4, "xr:right/pinch", 0.45),
        (5, "xr:right/pinch", 0.8),
        (6, "xr:right/pinch", 1.0),
        (24, "xr:right/pinch", 0.6),
        (25, "xr:right/pinch", 0.3),
        (26, "xr:right/pinch", 0.0),
    ])
}

fn throw_with(grab: &[(u64, &str, f32)]) -> Vec<InputEvent> {
    let mut ev = pose_at(0, XrSource::Head, [0.0, 1.6, 0.0], Quat::default());
    let start = [0.3, 0.86, -0.5];
    ev.extend(pose_at(0, XrSource::RightGrip, start, Quat::default()));
    for (tick, name, v) in grab {
        ev.push(input(*tick, name, *v));
    }
    for k in 1..=15u64 {
        let p = [start[0], start[1] + 0.03 * k as f32, start[2] - 0.1 * k as f32];
        ev.extend(pose_at(10 + k, XrSource::RightGrip, p, Quat::default()));
    }
    ev
}

#[test]
fn grab_and_throw_a_block() {
    let mut sim = load();
    feed(&mut sim, throw_inputs());
    run_to(&mut sim, 20);
    let held = transform(&mut sim, 12);
    assert!(
        held.translation.z < -0.9,
        "block follows the hand while held: {held:?}"
    );
    run_to(&mut sim, 240);
    let thrown = transform(&mut sim, 12);
    let untouched = transform(&mut sim, 10);
    assert!(thrown.translation.z < -2.5, "block flew forward: {thrown:?}");
    assert!(thrown.translation.y < 0.3, "and landed on the floor: {thrown:?}");
    assert!(
        (untouched.translation.z + 0.5).abs() < 0.05,
        "other blocks stay: {untouched:?}"
    );
}

/// Decision 0342: an off block cannot be grabbed; once on, it is back where it was.
#[test]
fn an_off_block_is_not_grabbed() {
    let mut sim = load();
    let block = sim
        .world
        .iter_entities()
        .find(|e| e.get::<SceneId>().is_some_and(|s| s.0 == 12))
        .expect("block")
        .id();
    sim.world.entity_mut(block).insert(engine_core::active::Inactive);
    let start = transform(&mut sim, 12);
    feed(&mut sim, throw_inputs());
    run_to(&mut sim, 20);
    assert_eq!(transform(&mut sim, 12), start, "the hand closes on nothing");
    sim.world
        .entity_mut(block)
        .remove::<engine_core::active::Inactive>();
    run_to(&mut sim, 240);
    let after = transform(&mut sim, 12);
    assert!(
        (after.translation.z - start.translation.z).abs() < 0.05,
        "it stayed put: {after:?}"
    );
}

#[test]
fn a_pinching_hand_grabs_and_throws_without_a_controller() {
    let mut sim = load();
    feed(&mut sim, pinch_throw_inputs());
    run_to(&mut sim, 4);
    let before = transform(&mut sim, 12);
    assert!(
        (before.translation.z + 0.5).abs() < 0.05,
        "a light pinch (below half) does not grab: {before:?}"
    );
    run_to(&mut sim, 20);
    let held = transform(&mut sim, 12);
    assert!(held.translation.z < -0.9, "block follows the hand: {held:?}");
    run_to(&mut sim, 240);
    let thrown = transform(&mut sim, 12);
    assert!(thrown.translation.z < -2.5, "block flew forward: {thrown:?}");
    assert!(thrown.translation.y < 0.3, "and landed: {thrown:?}");
}

/// The right hand squeezes `above` meters over block 3 (id 12), then rises half a meter.
/// Returns how far the block rose with it.
fn lift_from(above: f32) -> f32 {
    let mut sim = load();
    let start = [0.3, 0.86 + above, -0.5];
    let mut ev = pose_at(0, XrSource::Head, [0.0, 1.6, 0.0], Quat::default());
    ev.extend(pose_at(0, XrSource::RightGrip, start, Quat::default()));
    ev.push(input(5, "xr:right/squeeze", 1.0));
    for k in 1..=10u64 {
        let p = [start[0], start[1] + 0.05 * k as f32, start[2]];
        ev.extend(pose_at(10 + k, XrSource::RightGrip, p, Quat::default()));
    }
    feed(&mut sim, ev);
    run_to(&mut sim, 4);
    let rest = transform(&mut sim, 12).translation.y;
    run_to(&mut sim, 30);
    transform(&mut sim, 12).translation.y - rest
}

#[test]
fn a_hand_grabs_only_within_its_grab_radius() {
    // The example's hands reach 0.15 m.
    let inside = lift_from(0.12);
    assert!(
        (inside - 0.5).abs() < 0.02,
        "a block 0.12 m away is lifted with the hand: {inside}"
    );
    let edge = lift_from(0.145);
    assert!(
        (edge - 0.5).abs() < 0.02,
        "so is one just inside the radius: {edge}"
    );
    for above in [0.16, 0.2, 0.29] {
        let outside = lift_from(above);
        assert!(
            outside.abs() < 0.02,
            "a block {above} m away stays on the table: {outside}"
        );
    }
}

#[test]
fn throws_replay_bit_for_bit() {
    let hash = || {
        let mut sim = load();
        feed(&mut sim, throw_inputs());
        run_to(&mut sim, 120);
        sim.state_hash()
    };
    assert_eq!(hash(), hash());
}

#[test]
fn snap_turn_turns_once_around_the_head() {
    let mut sim = load();
    let mut ev = pose_at(0, XrSource::Head, [0.3, 1.6, 0.2], Quat::default());
    ev.push(input(2, "xr:right/thumbstick_x", 1.0));
    ev.push(input(20, "xr:right/thumbstick_x", 0.0));
    feed(&mut sim, ev);
    run_to(&mut sim, 1);
    let head_before = transform(&mut sim, 2).translation;
    run_to(&mut sim, 30);
    let rig = transform(&mut sim, 1);
    // One 30 degree turn to the right: rotation -30 degrees about +Y.
    let want = -(15f32.to_radians().sin());
    assert!((rig.rotation.y - want).abs() < 1e-4, "{:?}", rig.rotation);
    let head_after = transform(&mut sim, 2).translation;
    let moved = ((head_after.x - head_before.x).powi(2) + (head_after.z - head_before.z).powi(2)).sqrt();
    assert!(
        moved < 1e-4,
        "the head stays where it was: {head_before:?} -> {head_after:?}"
    );
}

#[test]
fn teleport_lands_where_the_hand_points() {
    let mut sim = load();
    let mut ev = pose_at(0, XrSource::Head, [0.0, 1.6, 0.0], Quat::default());
    // Right hand off to the side (clear of the table), pointing 45 degrees down.
    let down = Quat {
        x: -(22.5f32.to_radians().sin()),
        y: 0.0,
        z: 0.0,
        w: 22.5f32.to_radians().cos(),
    };
    ev.extend(pose_at(0, XrSource::RightAim, [2.0, 1.2, -0.2], down));
    ev.push(input(5, "xr:right/primary", 1.0));
    ev.push(input(10, "xr:right/primary", 0.0));
    feed(&mut sim, ev);
    run_to(&mut sim, 15);
    let rig = transform(&mut sim, 1).translation;
    assert!(
        (rig.x - 2.0).abs() < 0.02 && (rig.z + 1.4).abs() < 0.02 && rig.y.abs() < 0.02,
        "{rig:?}"
    );
}

#[test]
fn stick_movement_moves_the_rig_and_asks_for_a_vignette() {
    let mut sim = load();
    let mut ev = pose_at(0, XrSource::Head, [0.0, 1.6, 0.0], Quat::default());
    ev.push(input(1, "xr:left/thumbstick_y", 1.0));
    ev.push(input(61, "xr:left/thumbstick_y", 0.0));
    feed(&mut sim, ev);
    run_to(&mut sim, 30);
    assert!(sim.world.resource::<XrComfort>().vignette > 0.5);
    run_to(&mut sim, 70);
    let rig = transform(&mut sim, 1).translation;
    // 60 ticks at 2 m/s toward -Z.
    assert!((rig.z + 2.0).abs() < 0.05, "{rig:?}");
    assert_eq!(sim.world.resource::<XrComfort>().vignette, 0.0);
}

/// The example with the rig riding a capsule body (decision 0191). `planet`: the floor and
/// table give way to a round world of radius 20 centred 20 m below the origin.
fn riding(planet: bool) -> Sim {
    let text = std::fs::read_to_string(SCENE).expect("example reads");
    let mut scene: serde_json::Value = serde_json::from_str(&text).expect("example parses");
    let ents = scene["entities"].as_array_mut().expect("entities");
    if planet {
        ents.retain(|e| e["name"] != "floor" && e["name"] != "table");
    }
    for e in ents.iter_mut() {
        if e["name"] == "rig" {
            e["components"]["XrCharacter"] = serde_json::json!({"body": 50, "follow_head": true});
            e["components"]["XrLocomotion"]["speed"] = serde_json::json!(4.0);
        }
    }
    let transform = |x: f32, y: f32, z: f32| {
        serde_json::json!({"translation": {"x": x, "y": y, "z": z},
            "rotation": {"x": 0.0, "y": 0.0, "z": 0.0, "w": 1.0},
            "scale": {"x": 1.0, "y": 1.0, "z": 1.0}})
    };
    let mut body = serde_json::json!({"id": 50, "name": "body", "components": {
        "Transform": transform(0.0, 0.95, 0.8),
        "RigidBody": {"kind": "Kinematic", "linear_damping": 0.0, "angular_damping": 0.0,
            "gravity_scale": 1.0, "lock_rotations": true},
        "Collider": {"shape": {"Capsule": {"half_height": 0.6, "radius": 0.3}},
            "friction": 0.7, "restitution": 0.0, "density": 1.0, "sensor": false},
        "CharacterController": {"speed": 5.0, "jump_speed": 4.0, "gravity": 9.81, "mass": 70.0,
            "move_x": "", "move_forward": "", "jump": ""}}});
    if planet {
        body["components"]["PlanetCharacter"] = serde_json::json!({"align_speed": 0.0,
            "thrust": 0.0, "climb_speed": 0.0, "thrust_action": "", "face_movement": false});
        ents.push(serde_json::json!({"id": 51, "name": "planet", "components": {
            "Transform": transform(0.0, -20.0, 0.0),
            "Collider": {"shape": {"Ball": {"radius": 20.0}}, "friction": 0.7,
                "restitution": 0.0, "density": 1.0, "sensor": false},
            "GravityWell": {"surface_gravity": 9.81, "radius": 20.0, "range": 0.0}}}));
    }
    ents.push(body);
    let text = serde_json::to_string(&scene).expect("scene writes");
    engine::Engine::standard()
        .load_text(&text, Some("riding"), 1, Path::new("../../examples"))
        .expect("riding scene loads")
}

fn flat_gap(a: Vec3, b: Vec3) -> f32 {
    ((a.x - b.x).powi(2) + (a.z - b.z).powi(2)).sqrt()
}

#[test]
fn a_rig_riding_a_body_walks_by_physics_and_is_stopped_by_the_table() {
    let mut sim = riding(false);
    let mut ev = pose_at(0, XrSource::Head, [0.2, 1.6, 0.1], Quat::default());
    ev.push(input(5, "xr:left/thumbstick_y", 1.0));
    ev.push(input(95, "xr:left/thumbstick_y", 0.0));
    feed(&mut sim, ev);
    run_to(&mut sim, 3);
    let body = transform(&mut sim, 50).translation;
    let head = transform(&mut sim, 2).translation;
    assert!(
        flat_gap(body, head) < 0.02,
        "the head starts over the body: {body:?} {head:?}"
    );
    run_to(&mut sim, 110);
    let body = transform(&mut sim, 50).translation;
    let head = transform(&mut sim, 2).translation;
    // 1.5 s at 4 m/s would reach z = -5.2; the table's front is at z = -0.3 and the capsule
    // is 0.3 wide, so the body stops at about z = 0.
    assert!(body.z > -0.1 && body.z < 0.2, "stopped by the table: {body:?}");
    assert!(
        flat_gap(body, head) < 0.05,
        "the head stays over the body: {body:?} {head:?}"
    );
    assert!((head.y - 1.6).abs() < 0.05, "standing height: {head:?}");
}

#[test]
fn walking_in_the_room_moves_the_body_under_the_head() {
    let mut sim = riding(false);
    let mut ev = Vec::new();
    for k in 0..=30u64 {
        ev.extend(pose_at(
            k,
            XrSource::Head,
            [0.6 * k as f32 / 30.0, 1.6, 0.0],
            Quat::default(),
        ));
    }
    feed(&mut sim, ev);
    run_to(&mut sim, 2);
    let rig_before = transform(&mut sim, 1).translation;
    run_to(&mut sim, 45);
    let rig = transform(&mut sim, 1).translation;
    let body = transform(&mut sim, 50).translation;
    let head = transform(&mut sim, 2).translation;
    assert!(
        flat_gap(rig, rig_before) < 1e-3,
        "the play space stays: {rig_before:?} -> {rig:?}"
    );
    assert!(
        flat_gap(body, head) < 0.03,
        "the body followed the head: {body:?} {head:?}"
    );
    assert!((body.x - 0.6).abs() < 0.03, "{body:?}");
}

#[test]
fn a_rig_riding_a_body_stands_upright_around_a_round_world() {
    let mut sim = riding(true);
    let mut ev = pose_at(0, XrSource::Head, [0.0, 1.6, 0.0], Quat::default());
    ev.push(input(30, "xr:left/thumbstick_y", 1.0));
    ev.push(input(330, "xr:left/thumbstick_y", 0.0));
    feed(&mut sim, ev);
    run_to(&mut sim, 360);
    let centre = Vec3::new(0.0, -20.0, 0.0);
    let body = transform(&mut sim, 50).translation;
    let rig = transform(&mut sim, 1);
    let head = transform(&mut sim, 2).translation;
    let up = engine_xr::math::normalize(engine_xr::math::sub(body, centre));
    // 5 s at 4 m/s along a radius-20 world is about a radian of arc.
    assert!(up.y < 0.75 && up.z < -0.6, "walked a long way round: {up:?}");
    let rig_up = engine_xr::math::rotate(rig.rotation, Vec3::new(0.0, 1.0, 0.0));
    assert!(
        engine_xr::math::dot(rig_up, up) > 0.999,
        "upright: {rig_up:?} vs {up:?}"
    );
    let floor = engine_xr::math::length(engine_xr::math::sub(rig.translation, centre));
    assert!(
        (floor - 20.0).abs() < 0.05,
        "the play space floor is on the ground: {floor}"
    );
    let eye = engine_xr::math::length(engine_xr::math::sub(head, centre));
    assert!(
        (eye - 21.6).abs() < 0.05,
        "standing height above the ground: {eye}"
    );
}

#[test]
fn riding_replays_bit_for_bit() {
    let run = || {
        let mut sim = riding(true);
        let mut ev = pose_at(0, XrSource::Head, [0.1, 1.6, 0.0], Quat::default());
        ev.push(input(10, "xr:left/thumbstick_y", 1.0));
        ev.push(input(15, "xr:right/thumbstick_x", 1.0));
        ev.push(input(30, "xr:right/thumbstick_x", 0.0));
        ev.push(input(120, "xr:left/thumbstick_y", 0.0));
        feed(&mut sim, ev);
        run_to(&mut sim, 150);
        sim.state_hash()
    };
    assert_eq!(run(), run());
}

#[test]
fn example_runs_on_an_openxr_runtime() {
    if std::env::var("SPROUTYARD_XR_RUNTIME").as_deref() != Ok("1") {
        eprintln!("skipped: set SPROUTYARD_XR_RUNTIME=1 with an OpenXR runtime running");
        return;
    }
    let out = std::process::Command::new(env!("CARGO_BIN_EXE_sproutyard"))
        .args(["--json", "xr", SCENE, "--frames", "90", "--mute"])
        .output()
        .expect("sproutyard runs");
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(
        out.status.success(),
        "{text}\n{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let v: serde_json::Value = serde_json::from_str(text.trim()).expect("one JSON object");
    let h = &v["headset"];
    let states: Vec<&str> = h["session_states"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|s| s.as_str())
        .collect();
    assert!(states.contains(&"focused"), "{h}");
    assert_eq!(states.last(), Some(&"exiting"), "{h}");
    assert!(h["frames_rendered"].as_u64().unwrap() >= 60, "{h}");
    assert!(
        h["tracked_sources_max"].as_u64().unwrap() >= 1,
        "the head is tracked: {h}"
    );
}

/// A headset run does the player's side of a run as a window does (decision 0770): autosave, and
/// a requested setting answered and written to the player's file.
#[test]
fn a_headset_run_saves_and_keeps_settings_on_an_openxr_runtime() {
    if std::env::var("SPROUTYARD_XR_RUNTIME").as_deref() != Ok("1") {
        eprintln!("skipped: set SPROUTYARD_XR_RUNTIME=1 with an OpenXR runtime running");
        return;
    }
    let dir = engine_host::temp_dir("xr-player").expect("temp folder");
    let at = |f: &str| dir.path().join(f);
    std::fs::copy("../../examples/xr.actions.json", at("xr.actions.json")).expect("copy");
    let text = std::fs::read_to_string(SCENE).expect("scene");
    let mut scene: serde_json::Value = serde_json::from_str(&text).expect("scene JSON");
    scene["resources"]["SaveFormat"] = serde_json::json!({"game": "xr-test", "version": 1,
        "autosave_every": 20, "autosave_slots": 3, "migrations": ""});
    scene["entities"]
        .as_array_mut()
        .expect("entities")
        .push(serde_json::json!({"id": 9001, "components": {
            "UiButton": {"action": "quieter"},
            "SettingButton": {"key": "volume.music", "value": "0.5"}}}));
    std::fs::write(at("xr.scene.json"), scene.to_string()).expect("write");
    let press = serde_json::json!({"format": "marionette.input-events", "version": 1, "events": [
        {"tick": 5, "action": "quieter", "value": 1.0}, {"tick": 6, "action": "quieter", "value": 0.0}]});
    std::fs::write(at("press.inputs.json"), press.to_string()).expect("write");
    let out = std::process::Command::new(env!("CARGO_BIN_EXE_sproutyard"))
        .current_dir(dir.path())
        .args(["--json", "xr", "xr.scene.json", "--ticks", "60", "--mute"])
        .args(["--saves", "saves", "--settings", "player/settings.json"])
        .args(["--input", "press.inputs.json"])
        .output()
        .expect("sproutyard runs");
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(
        out.status.success(),
        "{text}\n{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let v: serde_json::Value = serde_json::from_str(text.trim()).expect("one JSON object");
    assert_eq!(v["last_setting"]["answer"], 1.0, "{v}");
    assert!(v["saves"]["written"].as_u64().unwrap_or(0) >= 1, "{v}");
    assert!(at("saves/auto-0.msave").is_file());
    let kept = std::fs::read_to_string(at("player/settings.json")).expect("settings file");
    assert!(kept.contains("volume.music"), "{kept}");
}

/// Decision 0915: a game's `WindowControl.close` ends a headset session as it closes a window,
/// with no frame or tick limit. The cap of 3000 ticks only keeps a broken build from hanging.
#[test]
fn window_control_close_ends_the_headset_session_on_an_openxr_runtime() {
    if std::env::var("SPROUTYARD_XR_RUNTIME").as_deref() != Ok("1") {
        eprintln!("skipped: set SPROUTYARD_XR_RUNTIME=1 with an OpenXR runtime running");
        return;
    }
    let dir = engine_host::temp_dir("xr-quit").expect("temp folder");
    let at = |f: &str| dir.path().join(f);
    std::fs::copy("../../examples/xr.actions.json", at("xr.actions.json")).expect("copy");
    let text = std::fs::read_to_string(SCENE).expect("scene");
    let mut scene: serde_json::Value = serde_json::from_str(&text).expect("scene JSON");
    scene["resources"]["WindowControl"] = serde_json::json!({"lock_cursor": false, "close": true});
    std::fs::write(at("xr.scene.json"), scene.to_string()).expect("write");
    let out = std::process::Command::new(env!("CARGO_BIN_EXE_sproutyard"))
        .current_dir(dir.path())
        .args(["--json", "xr", "xr.scene.json", "--ticks", "3000", "--mute"])
        .output()
        .expect("sproutyard runs");
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(
        out.status.success(),
        "{text}\n{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let v: serde_json::Value = serde_json::from_str(text.trim()).expect("one JSON object");
    let h = &v["headset"];
    let states: Vec<&str> = h["session_states"]
        .as_array()
        .expect("states")
        .iter()
        .filter_map(|s| s.as_str())
        .collect();
    assert_eq!(states.last(), Some(&"exiting"), "{h}");
    let ticks = h["ticks"]
        .as_u64()
        .or(v["ticks"].as_u64())
        .expect("ticks in the report");
    assert!(ticks < 300, "it stopped on the close request, not the cap: {v}");
}

/// Decision 0940: with the start card the first frames hold only the card's layer (no eyes
/// drawn) and no tick runs; then the card lifts by itself and the game plays.
#[test]
fn the_start_card_shows_before_the_first_tick_on_an_openxr_runtime() {
    if std::env::var("SPROUTYARD_XR_RUNTIME").as_deref() != Ok("1") {
        eprintln!("skipped: set SPROUTYARD_XR_RUNTIME=1 with an OpenXR runtime running");
        return;
    }
    let out = std::process::Command::new(env!("CARGO_BIN_EXE_sproutyard"))
        .args(["--json", "xr", SCENE, "--frames", "600", "--mute", "--title-card"])
        .output()
        .expect("sproutyard runs");
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(
        out.status.success(),
        "{text}\n{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let v: serde_json::Value = serde_json::from_str(text.trim()).expect("one JSON object");
    let h = &v["headset"];
    let n = |k: &str| h[k].as_u64().unwrap_or_else(|| panic!("{k} in {h}"));
    // 2.2 s of card on a clock that moves at most 50 ms a frame: 44 frames or more, never the
    // whole run.
    assert!(n("title_card_frames") >= 40, "{h}");
    assert!(n("title_card_frames") < n("frames"), "{h}");
    assert!(n("frames_rendered") > 0, "the eyes are drawn after the card: {h}");
    assert!(
        n("frames_rendered") + n("title_card_frames") <= n("frames"),
        "{h}"
    );
    assert!(n("ticks") > 0, "the game ticks after the card: {h}");
    assert_eq!(h["problems"], serde_json::json!([]), "{h}");
}

/// Decision 0730: `--create` on a real runtime. A stand-in agent (this program's own
/// `entity_create`, through the same agent hook Sproutyard Studio uses) adds a crate when the
/// first prompt is picked; the running world takes it in place and the report says so.
#[test]
fn create_mode_follows_the_agent_on_an_openxr_runtime() {
    if std::env::var("SPROUTYARD_XR_RUNTIME").as_deref() != Ok("1") {
        eprintln!("skipped: set SPROUTYARD_XR_RUNTIME=1 with an OpenXR runtime running");
        return;
    }
    let dir = engine_host::temp_dir("xr-create").expect("temp folder");
    for f in ["xr.scene.json", "xr.actions.json"] {
        std::fs::copy(Path::new("../../examples").join(f), dir.path().join(f)).expect("copy");
    }
    let exe = env!("CARGO_BIN_EXE_sproutyard");
    let made = r#"{"scene":"xr.scene.json","name":"made","components":{"Model":{"asset":"primitive:cube"}}}"#;
    let out = std::process::Command::new(exe)
        .current_dir(dir.path())
        .env("SPROUTYARD_STUDIO_AI", format!("{exe} op entity_create {made}"))
        .args(["--json", "xr", "xr.scene.json", "--frames", "300", "--mute"])
        .args(["--create", "--create-pick", "0"])
        .output()
        .expect("sproutyard runs");
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(
        out.status.success(),
        "{text}\n{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let v: serde_json::Value = serde_json::from_str(text.trim()).expect("one JSON object");
    let c = &v["create"];
    assert_eq!(c["turns"], 1, "{c}");
    assert!(c["followed_in_place"].as_u64().unwrap() >= 1, "{c}");
    assert_eq!(c["reloads"], 0, "{c}");
    assert!(c["status"].as_str().unwrap().starts_with("Done"), "{c}");
    assert_eq!(c["problems"], serde_json::json!([]), "{c}");
    let scene = std::fs::read_to_string(dir.path().join("xr.scene.json")).expect("scene");
    assert!(scene.contains("\"made\""), "the agent's edit is in the file");
}

/// Fast forward to 64 in a headset (decision 0357): ticks stop at the headset's 4 ms share of
/// a frame, so the loop keeps the display's rate. Compared with the same example at speed 1
/// on the same runtime.
#[test]
fn fast_forward_keeps_the_headset_rate() {
    if std::env::var("SPROUTYARD_XR_RUNTIME").as_deref() != Ok("1") {
        eprintln!("skipped: set SPROUTYARD_XR_RUNTIME=1 with an OpenXR runtime running");
        return;
    }
    let dir = engine_host::temp_dir("xr-fast").expect("temp folder");
    // The scene names its action map relative to itself.
    std::fs::copy(
        "../../examples/xr.actions.json",
        dir.path().join("xr.actions.json"),
    )
    .expect("copy");
    let mut scene: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(SCENE).unwrap()).unwrap();
    scene["resources"]["TimeControl"] =
        serde_json::json!({ "paused": false, "scale": 64.0, "paused_ticks": 0 });
    scene["resources"]["TimeLimits"] = serde_json::json!({ "max_scale": 64.0 });
    let fast = dir.path().join("xr-fast.scene.json");
    std::fs::write(&fast, scene.to_string()).unwrap();
    let run = |path: &Path| -> serde_json::Value {
        let out = std::process::Command::new(env!("CARGO_BIN_EXE_sproutyard"))
            .args(["--json", "xr"])
            .arg(path)
            .args(["--frames", "180", "--mute"])
            .output()
            .expect("sproutyard runs");
        let text = String::from_utf8_lossy(&out.stdout);
        assert!(
            out.status.success(),
            "{text}\n{}",
            String::from_utf8_lossy(&out.stderr)
        );
        let v: serde_json::Value = serde_json::from_str(text.trim()).expect("one JSON object");
        v["headset"].clone()
    };
    let base = run(Path::new(SCENE));
    let ff = run(&fast);
    let n = |h: &serde_json::Value, k: &str| h[k].as_u64().unwrap_or(0);
    // Fast forward ran: the simulation advanced at least a tick per frame. How many ticks fit
    // the 4 ms share depends on the runner (a loaded one runs fewer per frame than speed 1 owes,
    // which is the share doing its job), so no count is compared with speed 1 (0740). The share
    // itself is covered by `limits_raise_the_cap_and_the_share_stops_only_fast_forward`.
    assert!(n(&ff, "ticks") > n(&ff, "frames"), "{ff}");
    // And the display kept its rate: no more than one frame in four missed beyond speed 1's. A
    // loaded runner misses most periods even at speed 1 (141 of 180 seen) and two runs of the
    // same build differ by 20 or more (160 against a limit of 159 failed once with a tenth), so
    // a tenth was tighter than the noise. A fast forward that really ruins the rate on an idle
    // machine, where speed 1 misses next to none, still misses far more than a quarter.
    assert!(
        n(&ff, "display_periods_missed") <= n(&base, "display_periods_missed") + n(&ff, "frames") / 4,
        "fast {ff}\nnormal {base}"
    );
}

/// Numbers no other part of a run has, to look for in what a run writes.
const GAZE: &str = r#"{"format": "sproutyard.gaze", "version": 1, "gaze": [
    {"tick": 0, "status": "lost"},
    {"tick": 10, "status": "tracked", "origin": [0.4321, 1.6789, 0.0], "direction": [0.0, 0.0, -1.0]},
    {"tick": 20, "status": "off"}]}"#;

/// A game's gaze function that only shows where the player looks.
fn shows_gaze() -> GazeFn {
    Box::new(|_, gaze, out| {
        let [x, y, z] = gaze.world_origin;
        out.show(0, [x, y, z, 1.0]);
    })
}

/// A game's gaze function that chooses target 12 once the eyes have rested for five frames.
fn chooses_by_gaze() -> GazeFn {
    let mut rested = 0;
    Box::new(move |_, gaze, out| {
        rested = if gaze.status == GazeStatus::Tracked {
            rested + 1
        } else {
            0
        };
        if rested == 5 {
            out.choose("look_target", 12);
        }
    })
}

/// 60 ticks of the example with a thrown block, with a frame of scripted eyes before each.
fn run_with_eyes(eyes: Option<fn() -> GazeFn>) -> Sim {
    let mut sim = load();
    engine_input::keep_recording(&mut sim.world, true);
    feed(&mut sim, throw_inputs());
    let script = GazeScript::parse(GAZE, "eyes.gaze.json").expect("script");
    let mut watch = eyes.map(GazeWatch::new);
    while sim.tick() < 60 {
        if let Some(w) = watch.as_mut() {
            let tick = sim.tick();
            let (choices, refused) = w.frame(&mut sim.world, &script.at(tick), tick);
            assert!(refused.is_none());
            feed(&mut sim, choices);
        }
        sim.step();
    }
    sim
}

/// Decision 0990: a game that only shows the gaze runs to the same state as with no gaze, and
/// its recording and its saved state hold no trace of it.
#[test]
fn gaze_leaves_no_trace_in_state_recording_or_save() {
    let mut plain = run_with_eyes(None);
    let mut seen = run_with_eyes(Some(shows_gaze));
    let shown = seen
        .world
        .get_resource::<engine_core::shader::GameShaderFrame>()
        .expect("the game showed the gaze");
    assert!((shown.values[0][3] - 1.0).abs() < f32::EPSILON);
    assert_eq!(seen.state_hash(), plain.state_hash());
    let recorded = engine_input::recording(&seen.world).to_text();
    assert_eq!(recorded, engine_input::recording(&plain.world).to_text());
    let (a, b) = (seen.save_state(), plain.save_state());
    assert!(a.scene == b.scene && a.modules == b.modules, "the same save");
}

/// Only the choice is recorded, and the recording replays to the same state with no eyes.
#[test]
fn a_gaze_choice_replays_without_the_gaze() {
    let mut chosen = run_with_eyes(Some(chooses_by_gaze));
    let recording = engine_input::recording(&chosen.world);
    let looks: Vec<_> = recording
        .events
        .iter()
        .filter(|e| e.action.as_deref() == Some("look_target"))
        .map(|e| (e.tick, e.value))
        .collect();
    assert_eq!(looks, [(14, 12.0), (15, 0.0)], "pressed for one tick");
    let text = recording.to_text();
    assert!(!text.contains("0.4321") && !text.contains("1.6789"), "{text}");
    let mut replay = load();
    feed(&mut replay, recording.events);
    run_to(&mut replay, 60);
    assert_eq!(replay.state_hash(), chosen.state_hash());
    assert_ne!(chosen.state_hash(), run_with_eyes(None).state_hash());
}

/// Not a test of its own: the game the next test starts as a child process, a program with a
/// gaze function, as a game's own binary has.
#[cfg(feature = "xr")]
#[test]
fn the_gaze_game() {
    let Some(args) = std::env::var_os("SPROUTYARD_TEST_GAZE_GAME") else {
        return;
    };
    let args = args.to_string_lossy().into_owned();
    let engine = engine::Engine::builder().eye_gaze(chooses_by_gaze).build();
    let code = engine_cli::main_with_args(
        engine.expect("engine"),
        std::iter::once("game")
            .chain(args.split('|'))
            .map(Into::into)
            .collect(),
    );
    assert_eq!(code, std::process::ExitCode::SUCCESS);
}

/// The same on a runtime: with the player's setting on, scripted eyes make the choice, which
/// replays headless to the same state; with it off the game gets none; and a runtime without
/// the extension says so. The report never holds the ray.
#[cfg(feature = "xr")]
#[test]
fn gaze_follows_the_players_setting_on_an_openxr_runtime() {
    if std::env::var("SPROUTYARD_XR_RUNTIME").as_deref() != Ok("1") {
        eprintln!("skipped: set SPROUTYARD_XR_RUNTIME=1 with an OpenXR runtime running");
        return;
    }
    let dir = engine_host::temp_dir("xr-gaze").expect("temp folder");
    let at = |f: &str| dir.path().join(f);
    for f in ["xr.scene.json", "xr.actions.json"] {
        std::fs::copy(Path::new("../../examples").join(f), at(f)).expect("copy");
    }
    // The eyes rest for the whole run: a slow machine draws few frames in a few ticks.
    let steady = GAZE.replace("\"tick\": 20", "\"tick\": 100000");
    std::fs::write(at("eyes.gaze.json"), steady).expect("write");
    let settings = |on: bool| {
        let mut s = engine_settings::Settings::new(Vec::new());
        s.set("xr.eye_gaze", &on.into()).expect("the key");
        s.to_text()
    };
    std::fs::write(at("on.json"), settings(true)).expect("write");
    std::fs::write(at("off.json"), settings(false)).expect("write");
    let game = |args: &str| -> serde_json::Value {
        let out = std::process::Command::new(std::env::current_exe().expect("this program"))
            .current_dir(dir.path())
            .env("SPROUTYARD_TEST_GAZE_GAME", args)
            .args(["--exact", "the_gaze_game", "--nocapture"])
            .output()
            .expect("the game runs");
        let text = String::from_utf8_lossy(&out.stdout);
        let errors = String::from_utf8_lossy(&out.stderr);
        assert!(out.status.success(), "{text}\n{errors}");
        for written in [&text, &errors] {
            assert!(
                !written.contains("0.4321") && !written.contains("1.6789"),
                "{written}"
            );
        }
        let start = text.find('{').expect("JSON");
        let mut json = serde_json::Deserializer::from_str(&text[start..]).into_iter();
        json.next().expect("one object").expect("JSON")
    };
    let xr = "--json|xr|xr.scene.json|--ticks|180|--mute";
    let on = game(&format!(
        "{xr}|--settings|on.json|--gaze|eyes.gaze.json|--record|look.json"
    ));
    assert_eq!(on["headset"]["eye_gaze"], "on", "{on}");
    let recorded = std::fs::read_to_string(at("look.json")).expect("recording");
    assert_eq!(recorded.matches("look_target").count(), 2, "pressed and released");
    assert!(!recorded.contains("0.4321"), "{recorded}");
    let ticks = on["headset"]["ticks"].as_u64().expect("ticks");
    let again = game(&format!(
        "--json|run|xr.scene.json|--headless|--ticks|{ticks}|--input|look.json"
    ));
    assert_eq!(again["state_hash"], on["state_hash"], "{again}");
    let off = game(&format!(
        "{xr}|--settings|off.json|--gaze|eyes.gaze.json|--record|off.inputs.json"
    ));
    assert_eq!(off["headset"]["eye_gaze"], "off", "{off}");
    let recorded = std::fs::read_to_string(at("off.inputs.json")).expect("recording");
    assert!(!recorded.contains("look_target"), "{recorded}");
    // Monado's simulated headset has no eye tracker and does not list the extension.
    let none = game(&format!("{xr}|--settings|on.json"));
    assert_eq!(none["headset"]["eye_gaze"], "not_offered", "{none}");
}

/// The tool itself has no gaze function, and says so instead of ignoring the script.
#[cfg(feature = "xr")]
#[test]
fn a_gaze_script_needs_a_game_that_looks() {
    let out = std::process::Command::new(env!("CARGO_BIN_EXE_sproutyard"))
        .args(["--json", "xr", SCENE, "--gaze", "eyes.gaze.json"])
        .output()
        .expect("sproutyard runs");
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(
        !out.status.success() && text.contains("xr.no_gaze_hook"),
        "{text}"
    );
}

/// Decision 0918: a scene change in a headset builds the next world off the frame. While it is
/// built (and its models stream in) the loop keeps giving the runtime frames that hold the
/// scene's loading card, runs no tick, then plays the new scene. The start scene asks at tick
/// 30 for the round world (a world whose build takes a few hundred milliseconds in a debug
/// build).
#[test]
fn frames_go_on_while_a_scene_change_builds_on_an_openxr_runtime() {
    if std::env::var("SPROUTYARD_XR_RUNTIME").as_deref() != Ok("1") {
        eprintln!("skipped: set SPROUTYARD_XR_RUNTIME=1 with an OpenXR runtime running");
        return;
    }
    let dir = engine_host::temp_dir("xr-loading").expect("temp folder");
    let at = |f: &str| dir.path().join(f);
    std::fs::copy(
        "../../examples/round-world/whole.scene.json",
        at("whole.scene.json"),
    )
    .expect("copy");
    std::fs::create_dir_all(at("scripts")).expect("folder");
    std::fs::write(
        at("scripts/go.ts"),
        "export function update(self: Entity): void {\n  if (engine.tick === 30) engine.setResource(\"SceneChange\", { path: \"whole.scene.json\" });\n}\n",
    )
    .expect("write");
    let start = serde_json::json!({"format": "marionette.scene", "version": 1,
        "resources": {"LoadingCard": {"image": "", "tips": ["Loading"],
            "background": {"r": 0.05, "g": 0.05, "b": 0.08, "a": 1.0},
            "bar": {"r": 1.0, "g": 1.0, "b": 1.0, "a": 1.0}}},
        "entities": [
            {"id": 1, "name": "camera", "components": {"Camera": {
                "clear_color": {"r": 0.1, "g": 0.1, "b": 0.1, "a": 1.0},
                "projection": {"Perspective": {"fov_y_degrees": 60.0, "near": 0.1, "far": 100.0}}}}},
            {"id": 2, "name": "go", "components": {"Script": {"path": "scripts/go.ts"}}}]});
    std::fs::write(at("start.scene.json"), start.to_string()).expect("write");
    let out = std::process::Command::new(env!("CARGO_BIN_EXE_sproutyard"))
        .current_dir(dir.path())
        .args(["--json", "xr", "start.scene.json", "--ticks", "120", "--mute"])
        .args(["--scale", "0.25", "--msaa", "1", "--frame-list"])
        .output()
        .expect("sproutyard runs");
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(
        out.status.success(),
        "{text}\n{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let v: serde_json::Value = serde_json::from_str(text.trim()).expect("one JSON object");
    let h = &v["headset"];
    let n = |k: &str| h[k].as_u64().unwrap_or_else(|| panic!("{k} in {h}"));
    assert!(n("loading_frames") >= 3, "frames went on during the build: {h}");
    assert!(n("frames_rendered") + n("loading_frames") <= n("frames"), "{h}");
    assert_eq!(n("ticks"), 120, "the new scene played after the loading: {h}");
    assert_eq!(h["problems"], serde_json::json!([]), "{h}");
    // Loading frames are listed with no eye drawing time.
    let list = h["frame_list"].as_array().expect("frame list");
    let loading = list.iter().filter(|f| f[1].is_null()).count();
    assert!(loading as u64 >= n("loading_frames").min(3), "{h}");
}
