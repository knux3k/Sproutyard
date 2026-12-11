//! Hand poses and reacting bodies (decision 0467, roadmap ANI-9) on
//! `examples/hand-poses.scene.json` (built by `examples/hand-poses.ops.json`): two tracked
//! hands of the hands module, each holding a thing it took by code (`HandCommand`), shown by
//! the self-made hand model (`examples/assets/hand.glb`) with a `HandPose`. Entity 6 holds the
//! ball (entity 4, radius 0.04, `HandGrip` "grip_ball"), entity 10 the handle (entity 8, a bar of
//! radius 0.017 along x, "grip_handle"). Entity 11 is the puppet with `AnimReact`: leaning
//! into 3 m/s² along +x, flinching from a point in front of it at tick 1 (0.5 s decay),
//! looking at a point and breathing. Simulation checks go through the operation table; the
//! picture check skips without an adapter unless SPROUTYARD_REQUIRE_GPU=1. Set
//! SPROUTYARD_UPDATE_REFERENCES=1 to rewrite `examples/reference/hand-poses.png`.

use engine_agent::{Agent, engine};
use engine_render::assets::{decode_png, encode_png};
use engine_render::compare::{REFERENCE_THRESHOLD, diff, within_reference_tolerance};
use engine_render::{Gpu, Offscreen, extract};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

const SCENE: &str = "examples/hand-poses.scene.json";

/// State hash after 120 ticks, seed 1. A change here changes simulation results.
const HASH_120: &str = "1cb7b0b570028f69ae5ed4eff57615e336c600e744be17ced60b0d7d49a427c0";

const FINGERS: [&str; 5] = ["thumb", "index", "middle", "ring", "little"];

fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn agent() -> Agent {
    Agent::new(repo(), false)
}

fn call(agent: &mut Agent, op: &str, input: Value) -> Value {
    agent
        .call(op, input.clone())
        .unwrap_or_else(|e| panic!("{op} {input} failed: {e}"))
}

fn hash(v: &Value) -> String {
    v["state_hash"].as_str().expect("state_hash").to_string()
}

/// A copy of the example in a temporary project, changed by `edit`.
fn variant(tag: &str, edit: impl Fn(&mut Value)) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("sproutyard-hand-poses-{tag}-{}", std::process::id()));
    std::fs::create_dir_all(dir.join("assets")).unwrap();
    for f in ["assets/hand.glb", "assets/puppet.glb"] {
        std::fs::copy(repo().join("examples").join(f), dir.join(f)).unwrap();
    }
    let mut scene: Value =
        serde_json::from_str(&std::fs::read_to_string(repo().join(SCENE)).unwrap()).unwrap();
    edit(&mut scene);
    std::fs::write(
        dir.join("hand-poses.scene.json"),
        serde_json::to_string_pretty(&scene).unwrap(),
    )
    .unwrap();
    dir
}

fn entity(scene: &mut Value, id: u64) -> &mut Value {
    scene["entities"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|e| e["id"] == id)
        .unwrap()
}

/// World positions of `nodes` of entity `id` after `ticks`.
fn nodes(a: &mut Agent, scene: &str, ticks: u64, id: u64, nodes: &[String]) -> Vec<[f64; 3]> {
    let p = call(
        a,
        "anim_pose",
        json!({ "scene": scene, "seed": 1, "ticks": ticks, "id": id, "nodes": nodes }),
    );
    p["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|n| {
            let v = &n["position"];
            [
                v[0].as_f64().unwrap(),
                v[1].as_f64().unwrap(),
                v[2].as_f64().unwrap(),
            ]
        })
        .collect()
}

fn rotation(a: &mut Agent, scene: &str, ticks: u64, id: u64, node: &str) -> [f64; 4] {
    let p = call(
        a,
        "anim_pose",
        json!({ "scene": scene, "seed": 1, "ticks": ticks, "id": id, "nodes": [node] }),
    );
    let r = &p["nodes"][0]["rotation"];
    [0, 1, 2, 3].map(|i| r[i].as_f64().unwrap())
}

fn component(a: &mut Agent, scene: &str, ticks: u64, id: u64, name: &str) -> Value {
    let e = call(
        a,
        "observe_entity",
        json!({ "scene": scene, "seed": 1, "ticks": ticks, "id": id }),
    );
    e["components"][name].clone()
}

/// Every finger's bones, knuckle to tip.
fn finger_nodes() -> Vec<String> {
    FINGERS
        .iter()
        .flat_map(|f| ["1", "2", "3", "tip"].map(|k| format!("{f}_{k}")))
        .collect()
}

/// The least distance from the surface (`gap` of a point) of eleven points along every finger
/// bone, and the gap of each of the four fingers' tips (thumb left out).
fn gaps(points: &[[f64; 3]], gap: impl Fn([f64; 3]) -> f64) -> (f64, Vec<f64>) {
    let mut least = f64::MAX;
    for f in 0..5 {
        for b in 0..3 {
            let (p, q) = (points[f * 4 + b], points[f * 4 + b + 1]);
            for t in 0..=10 {
                let s = t as f64 / 10.0;
                least = least.min(gap([0, 1, 2].map(|i| p[i] + (q[i] - p[i]) * s)));
            }
        }
    }
    let tips = (1..5).map(|f| gap(points[f * 4 + 3])).collect();
    (least, tips)
}

fn position(a: &mut Agent, scene: &str, ticks: u64, id: u64) -> [f64; 3] {
    let t = component(a, scene, ticks, id, "Transform");
    let v = &t["translation"];
    ["x", "y", "z"].map(|k| v[k].as_f64().unwrap())
}

#[test]
fn hand_poses_scene_gives_the_same_hash_twice_and_matches_the_recorded_hash() {
    let mut a = agent();
    let run = |a: &mut Agent| {
        hash(&call(
            a,
            "scene_run",
            json!({ "scene": SCENE, "seed": 1, "ticks": 120 }),
        ))
    };
    let first = run(&mut a);
    assert_eq!(first, run(&mut a), "two runs differ");
    assert_eq!(first, HASH_120, "hash changed");
}

#[test]
fn fingers_close_round_a_ball_and_a_handle_without_passing_through() {
    let mut a = agent();
    let names = finger_nodes();
    for ticks in [30, 120] {
        // The ball: distance from its centre less its radius.
        let ball = position(&mut a, SCENE, ticks, 4);
        let points = nodes(&mut a, SCENE, ticks, 6, &names);
        let dist = |p: [f64; 3]| ((0..3).map(|i| (p[i] - ball[i]).powi(2)).sum::<f64>()).sqrt();
        let (least, tips) = gaps(&points, |p| dist(p) - 0.04);
        assert!(
            least > 0.0,
            "tick {ticks}: a finger bone is {least} m inside the ball"
        );
        for (f, g) in tips.iter().enumerate() {
            assert!(
                *g < 0.012,
                "tick {ticks}: {} tip is {g} m off the ball",
                FINGERS[f + 1]
            );
        }
        // The handle: distance from its axis (along x) less its radius.
        let bar = position(&mut a, SCENE, ticks, 8);
        let points = nodes(&mut a, SCENE, ticks, 10, &names);
        let (least, tips) = gaps(&points, |p| (p[1] - bar[1]).hypot(p[2] - bar[2]) - 0.017);
        assert!(
            least > 0.0,
            "tick {ticks}: a finger bone is {least} m inside the handle"
        );
        for (f, g) in tips.iter().enumerate() {
            assert!(
                *g < 0.012,
                "tick {ticks}: {} tip is {g} m off the handle",
                FINGERS[f + 1]
            );
        }
    }
    // Each holds with its own grip shape, and the fingers stopped short of it.
    let ball_state = component(&mut a, SCENE, 30, 6, "HandPoseState");
    assert_eq!(ball_state["shape"], "grip_ball", "{ball_state}");
    assert_eq!(ball_state["grip"], 1.0, "{ball_state}");
    let handle_state = component(&mut a, SCENE, 30, 10, "HandPoseState");
    assert_eq!(handle_state["shape"], "grip_handle", "{handle_state}");
    for s in [&ball_state, &handle_state] {
        let curls = s["curl"].as_array().unwrap();
        assert!(curls[1..].iter().all(|c| c.as_f64().unwrap() < 1.0), "{s}");
    }
}

#[test]
fn without_the_collider_the_fingers_close_all_the_way() {
    // The same ball with no collider (and so no body: it follows the hand exactly): nothing
    // stops the fingers, and they close as far as the grip clip has them.
    let dir = variant("ghost", |s| {
        let c = entity(s, 4)["components"].as_object_mut().unwrap();
        c.remove("Collider");
        c.remove("RigidBody");
    });
    let mut a = Agent::new(&dir, false);
    let state = component(&mut a, "hand-poses.scene.json", 30, 6, "HandPoseState");
    assert!(
        state["curl"].as_array().unwrap().iter().all(|c| c == 1.0),
        "{state}"
    );
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn grip_and_trigger_parameters_shape_a_hand_with_no_hand_entity() {
    // Hand model 6 driven by its own parameters: grip without trigger points the index.
    let dir = variant("params", |s| {
        let c = &mut entity(s, 6)["components"];
        c["HandPose"]["hand"] = Value::Null;
        c["AnimParams"] =
            json!({ "values": [ { "name": "grip", "value": 1.0 }, { "name": "trigger", "value": 0.0 } ] });
    });
    let mut a = Agent::new(&dir, false);
    let scene = "hand-poses.scene.json";
    let state = component(&mut a, scene, 10, 6, "HandPoseState");
    assert_eq!(state["point"], 1.0, "{state}");
    // The index stays straight (its tip right above its knuckle), the middle finger curls.
    let p = nodes(
        &mut a,
        scene,
        10,
        6,
        &["index_1", "index_tip", "middle_1", "middle_tip"].map(String::from),
    );
    assert!(p[1][1] - p[0][1] > 0.08, "index {:?} {:?}", p[0], p[1]);
    assert!(p[3][1] - p[2][1] < 0.04, "middle {:?} {:?}", p[2], p[3]);
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn a_flinch_decays_in_its_time_on_pinned_ticks() {
    let calm = variant("calm", |s| {
        let values = entity(s, 11)["components"]["AnimParams"]["values"]
            .as_array_mut()
            .unwrap();
        for v in values.iter_mut().filter(|v| v["name"] == "hit") {
            v["value"] = json!(0.0);
        }
    });
    let mut a = agent();
    let mut b = Agent::new(&calm, false);
    let calm_scene = "hand-poses.scene.json";
    let angle = |p: [f64; 4], q: [f64; 4]| {
        let d = (p[0] * q[0] + p[1] * q[1] + p[2] * q[2] + p[3] * q[3])
            .abs()
            .min(1.0);
        2.0 * d.acos().to_degrees()
    };
    // Flinch of 25 degrees on spine and chest (shared), easing as (1 - t / 0.5 s)²: the chest
    // is turned away from the calm pose by the spine's and its own share.
    let mut seen = Vec::new();
    for ticks in [1u64, 8, 15, 22, 29, 31, 60] {
        let hit = rotation(&mut a, SCENE, ticks, 11, "chest");
        let still = rotation(&mut b, calm_scene, ticks, 11, "chest");
        seen.push((ticks, angle(hit, still)));
    }
    let at = |t: u64| seen.iter().find(|s| s.0 == t).unwrap().1;
    // The flinch starts on tick 1 (t = 0): the full 25 degrees.
    assert!((at(1) - 25.0).abs() < 1.0, "{seen:?}");
    // Tick 16 is half way (t = 0.25 s): a quarter. Tick 15 is a little before it.
    let expect = |t: u64| 25.0 * (1.0 - (t - 1) as f64 / 30.0).powi(2);
    for t in [8, 15, 22, 29] {
        assert!((at(t) - expect(t)).abs() < 1.0, "tick {t}: {seen:?}");
    }
    assert!(at(1) > at(8) && at(8) > at(15) && at(15) > at(22) && at(22) > at(29));
    // At 0.5 s it is gone: the pose is the calm one, bit for bit.
    assert_eq!(at(31), 0.0, "{seen:?}");
    assert_eq!(at(60), 0.0, "{seen:?}");
    // The parameter that started it went back to 0, and the ended flinch left the state.
    let params = component(&mut a, SCENE, 2, 11, "AnimParams");
    let hit = params["values"]
        .as_array()
        .unwrap()
        .iter()
        .find(|v| v["name"] == "hit")
        .unwrap()
        .clone();
    assert_eq!(hit["value"], 0.0, "{params}");
    let state = component(&mut a, SCENE, 40, 11, "AnimReactState");
    assert_eq!(state["flinches"], json!([]), "{state}");
    std::fs::remove_dir_all(&calm).ok();
}

#[test]
fn lean_and_look_turn_the_puppet() {
    let still = variant("still", |s| {
        let values = entity(s, 11)["components"]["AnimParams"]["values"]
            .as_array_mut()
            .unwrap();
        for v in values.iter_mut() {
            v["value"] = json!(0.0);
        }
    });
    let mut a = agent();
    let mut b = Agent::new(&still, false);
    let names = ["chest", "head"].map(String::from);
    let leaning = nodes(&mut a, SCENE, 60, 11, &names);
    let upright = nodes(&mut b, "hand-poses.scene.json", 60, 11, &names);
    // 3 m/s² along +x at 2 degrees per m/s²: the head moves toward +x.
    assert!(leaning[1][0] - upright[1][0] > 0.02, "{leaning:?} {upright:?}");
    std::fs::remove_dir_all(&still).ok();
}

#[test]
fn hashes_hold_across_a_save() {
    let mut a = agent();
    let uninterrupted = hash(&call(
        &mut a,
        "scene_run",
        json!({ "scene": SCENE, "seed": 1, "ticks": 90 }),
    ));
    // Tick 12: the flinch is half way down and the hands hold.
    let dir = variant("save", |_| {});
    let mut b = Agent::new(&dir, false);
    let s = call(
        &mut b,
        "session_start",
        json!({ "scene": "hand-poses.scene.json", "seed": 1, "ticks": 12 }),
    );
    let sid = s["session"].as_str().unwrap().to_string();
    call(&mut b, "save_write", json!({ "session": sid, "slot": "mid" }));
    call(&mut b, "session_step", json!({ "session": sid, "ticks": 40 }));
    call(&mut b, "save_load", json!({ "session": sid, "slot": "mid" }));
    let h = hash(&call(
        &mut b,
        "session_step",
        json!({ "session": sid, "ticks": 78 }),
    ));
    assert_eq!(h, uninterrupted, "run after a save load diverged");
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn a_missing_clip_or_bone_is_refused_with_its_name() {
    let dir = variant("bad", |s| {
        entity(s, 6)["components"]["HandPose"]["fist"] = json!("clench");
        entity(s, 11)["components"]["AnimReact"]["layers"][2]["bones"] = json!(["neck", "skull"]);
    });
    let mut a = Agent::new(&dir, false);
    let err = a
        .call(
            "scene_run",
            json!({ "scene": "hand-poses.scene.json", "seed": 1, "ticks": 1 }),
        )
        .unwrap_err();
    let hand = err.0.iter().find(|d| d.code == "anim.hand_pose");
    let hand = hand.unwrap_or_else(|| panic!("no anim.hand_pose in {err}"));
    assert_eq!(hand.entity, Some(6));
    assert!(hand.message.contains("clench"), "{hand:?}");
    let react = err.0.iter().find(|d| d.code == "anim.react");
    let react = react.unwrap_or_else(|| panic!("no anim.react in {err}"));
    assert_eq!(react.entity, Some(11));
    assert!(react.message.contains("skull"), "{react:?}");
    std::fs::remove_dir_all(&dir).ok();
}

fn gpu() -> Option<Gpu> {
    match Gpu::headless() {
        Ok(g) => Some(g),
        Err(e) if std::env::var("SPROUTYARD_REQUIRE_GPU").as_deref() != Ok("1") => {
            eprintln!("skipping GPU test: {e}");
            None
        }
        Err(e) => panic!("GPU required but unavailable: {e}"),
    }
}

#[test]
fn hand_poses_render_and_match_the_reference() {
    let Some(gpu) = gpu() else { return };
    let scene = repo().join(SCENE);
    let size = (320, 180);
    let draw = || {
        let mut sim = engine::load_file(&scene, "hand-poses", 1).unwrap();
        sim.run(30);
        let mut off = Offscreen::new(&gpu, size.0, size.1, 4, scene.parent().unwrap().to_path_buf());
        off.render(&gpu, &extract(&sim.world), None).unwrap();
        off.read_pixels(&gpu).unwrap()
    };
    let posed = draw();
    assert!(posed == draw(), "two renders differ");
    let reference = repo().join("examples/reference/hand-poses.png");
    if std::env::var("SPROUTYARD_UPDATE_REFERENCES").as_deref() == Ok("1") {
        std::fs::write(&reference, encode_png(size.0, size.1, &posed)).unwrap();
    }
    let expected = decode_png(&std::fs::read(&reference).unwrap()).unwrap();
    let d = diff(&posed, &expected.rgba, REFERENCE_THRESHOLD);
    assert!(within_reference_tolerance(&d), "hand-poses.png: {d:?}");
}
