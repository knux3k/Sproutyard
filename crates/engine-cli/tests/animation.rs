//! Proofs for skeletal animation (decision 0025) on `examples/animation.scene.json`: four
//! copies of the self-made rigged character (`examples/assets/puppet.glb`) walking, waving,
//! blending both, and idling (with a script, `examples/scripts/greeter.ts`, that makes it wave
//! every three seconds). Simulation checks go through the operation table; GPU checks
//! skip without an adapter unless SPROUTYARD_REQUIRE_GPU=1. Set
//! SPROUTYARD_UPDATE_REFERENCES=1 to rewrite `examples/reference/animation.png`.

use engine_agent::{Agent, engine};
use engine_render::assets::{decode_png, encode_png};
use engine_render::compare::{REFERENCE_THRESHOLD, diff, within_reference_tolerance};
use engine_render::{Gpu, Offscreen, extract};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

const SCENE: &str = "examples/animation.scene.json";

/// State hash after 600 ticks, seed 1. A change here changes simulation results: say so in
/// the commit and in docs/ai/PROOFS.md.
const HASH_600: &str = "f409e570ea3b9d3c1e92a01adc3070dbbd49b39d147b0dd97caa39297dba6d13";

fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn agent() -> Agent {
    Agent::new(repo(), false)
}

fn temp_dir(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("sproutyard-anim-{tag}-{}", std::process::id()));
    std::fs::create_dir_all(dir.join("assets")).unwrap();
    std::fs::copy(
        repo().join("examples/assets/puppet.glb"),
        dir.join("assets/puppet.glb"),
    )
    .unwrap();
    std::fs::create_dir_all(dir.join("scripts")).unwrap();
    std::fs::copy(
        repo().join("examples/scripts/greeter.ts"),
        dir.join("scripts/greeter.ts"),
    )
    .unwrap();
    dir
}

fn call(agent: &mut Agent, op: &str, input: Value) -> Value {
    agent
        .call(op, input.clone())
        .unwrap_or_else(|e| panic!("{op} {input} failed: {e}"))
}

fn hash(v: &Value) -> String {
    v["state_hash"].as_str().expect("state_hash").to_string()
}

#[test]
fn animation_scene_gives_the_same_hash_twice_and_matches_the_recorded_hash() {
    let mut a = agent();
    let run = |a: &mut Agent| {
        hash(&call(
            a,
            "scene_run",
            json!({ "scene": SCENE, "seed": 1, "ticks": 600 }),
        ))
    };
    let first = run(&mut a);
    assert_eq!(first, run(&mut a), "two runs differ");
    assert_eq!(first, HASH_600, "hash changed");
}

#[test]
fn snapshot_mid_clip_then_restore_continues_exactly() {
    let mut a = agent();
    let uninterrupted = hash(&call(
        &mut a,
        "scene_run",
        json!({ "scene": SCENE, "seed": 1, "ticks": 600 }),
    ));
    let s = call(
        &mut a,
        "session_start",
        json!({ "scene": SCENE, "seed": 1, "ticks": 317 }),
    );
    let id = s["session"].as_str().unwrap().to_string();
    call(
        &mut a,
        "session_snapshot",
        json!({ "session": id, "name": "mid" }),
    );
    let bone = |a: &mut Agent| {
        call(
            a,
            "anim_pose",
            json!({ "session": id, "id": 5, "nodes": ["lower_arm.R"] }),
        )
    };
    let pose_at_317 = bone(&mut a);
    let straight = hash(&call(
        &mut a,
        "session_step",
        json!({ "session": id, "ticks": 283 }),
    ));
    assert_eq!(straight, uninterrupted, "session run differs from scene_run");
    for round in 0..2 {
        call(
            &mut a,
            "session_restore",
            json!({ "session": id, "snapshot": "mid" }),
        );
        // The pose is rebuilt on restore, before any tick runs.
        assert_eq!(bone(&mut a), pose_at_317, "restore {round}: pose differs");
        let again = hash(&call(
            &mut a,
            "session_step",
            json!({ "session": id, "ticks": 283 }),
        ));
        assert_eq!(again, uninterrupted, "restore {round} diverged");
    }
}

#[test]
fn bones_move_and_poses_repeat_exactly() {
    let mut a = agent();
    let hand = |a: &mut Agent, ticks: u64| {
        call(
            a,
            "anim_pose",
            json!({ "scene": SCENE, "seed": 1, "ticks": ticks, "id": 5, "nodes": ["lower_arm.R", "hat"] }),
        )["nodes"]
            .clone()
    };
    let t0 = hand(&mut a, 0);
    let t15 = hand(&mut a, 15);
    assert_ne!(t0[0]["position"], t15[0]["position"], "the waving hand moved");
    assert_eq!(t15, hand(&mut a, 15), "same tick, same pose");
    // The wave clip is one second long and loops: tick 75 is a full cycle after tick 15.
    let t75 = hand(&mut a, 75);
    for k in 0..3 {
        let (p, q) = (
            t15[0]["position"][k].as_f64().unwrap(),
            t75[0]["position"][k].as_f64().unwrap(),
        );
        assert!((p - q).abs() < 1e-4, "loop: {p} vs {q}");
    }
    // The hat is a rigid prop under the head bone: it sits above the hand's shoulder line.
    assert!(t15[1]["position"][1].as_f64().unwrap() > 1.6);
}

#[test]
fn play_cross_fades_and_finished_layers_disappear() {
    let mut a = agent();
    let s = call(&mut a, "session_start", json!({ "scene": SCENE, "seed": 1 }));
    let id = s["session"].as_str().unwrap().to_string();
    call(
        &mut a,
        "anim_play",
        json!({ "session": id, "id": 4, "clip": "idle", "fade": 0.5 }),
    );
    let layers = |a: &mut Agent| {
        call(a, "observe_entity", json!({ "session": id, "id": 4 }))["components"]["Animator"]["layers"]
            .clone()
    };
    let l = layers(&mut a);
    assert_eq!(
        l.as_array().unwrap().len(),
        2,
        "walk fading out, idle fading in: {l}"
    );
    call(&mut a, "session_step", json!({ "session": id, "ticks": 15 }));
    let l = layers(&mut a);
    let w: Vec<f64> = l
        .as_array()
        .unwrap()
        .iter()
        .map(|x| x["weight"].as_f64().unwrap())
        .collect();
    assert!(
        (w[0] - 0.5).abs() < 1e-3 && (w[1] - 0.5).abs() < 1e-3,
        "halfway: {w:?}"
    );
    call(&mut a, "session_step", json!({ "session": id, "ticks": 20 }));
    let l = layers(&mut a);
    assert_eq!(l.as_array().unwrap().len(), 1, "walk removed after its fade: {l}");
    assert_eq!(l[0]["clip"], "idle");

    // A one-shot clip logs when it ends.
    call(
        &mut a,
        "anim_play",
        json!({ "session": id, "id": 4, "clip": "wave", "fade": 0.0, "looping": false }),
    );
    call(&mut a, "session_step", json!({ "session": id, "ticks": 70 }));
    let events = call(
        &mut a,
        "observe_events",
        json!({ "session": id, "kind": "anim_finished" }),
    );
    let list = events["events"].as_array().unwrap();
    assert_eq!(list.len(), 1, "{events}");
    assert_eq!(list[0]["entity"], 4);
    assert_eq!(list[0]["detail"]["clip"], "wave");

    // Unknown clips are refused with the list of real ones; nothing changes.
    let before = layers(&mut a);
    let err = a
        .call("anim_play", json!({ "session": id, "id": 4, "clip": "run" }))
        .unwrap_err();
    assert_eq!(err.0[0].code, "anim.unknown_clip");
    assert!(err.0[0].fix.as_deref().unwrap().contains("idle, walk, wave"));
    assert_eq!(layers(&mut a), before);

    call(
        &mut a,
        "anim_stop",
        json!({ "session": id, "id": 4, "fade": 0.0 }),
    );
    assert_eq!(layers(&mut a), json!([]));
}

#[test]
fn scripts_play_clips_with_the_same_result_as_the_operation() {
    let mut a = agent();
    let layers = |a: &mut Agent, ticks: u64| {
        call(
            a,
            "observe_entity",
            json!({ "scene": SCENE, "seed": 1, "ticks": ticks, "id": 7 }),
        )["components"]["Animator"]["layers"]
            .clone()
    };
    // greeter.ts: playClip("wave", { fade: 0.25 }) at tick 30, playClip("idle", ...) at 90.
    let at_31 = layers(&mut a, 31);
    let s = call(
        &mut a,
        "session_start",
        json!({ "scene": SCENE, "seed": 1, "ticks": 30 }),
    );
    let id = s["session"].as_str().unwrap().to_string();
    call(
        &mut a,
        "entity_update",
        json!({ "session": id, "id": 7, "remove": ["Script"] }),
    );
    call(
        &mut a,
        "anim_play",
        json!({ "session": id, "id": 7, "clip": "wave", "fade": 0.25 }),
    );
    call(&mut a, "session_step", json!({ "session": id, "ticks": 1 }));
    let by_op =
        call(&mut a, "observe_entity", json!({ "session": id, "id": 7 }))["components"]["Animator"]["layers"]
            .clone();
    assert_eq!(at_31, by_op, "script and operation disagree");
    assert_eq!(
        layers(&mut a, 45),
        json!([{ "clip": "wave", "fade": 0.25, "looping": true, "speed": 1.0, "target_weight": 1.0, "time": 0.25, "weight": 1.0 }])
    );
    let at_100: Vec<String> = layers(&mut a, 100)
        .as_array()
        .unwrap()
        .iter()
        .map(|l| l["clip"].as_str().unwrap().to_string())
        .collect();
    assert_eq!(at_100, ["wave", "idle"]);
}

#[test]
fn clip_listing_names_clips_bones_and_morph_targets() {
    let mut a = agent();
    let r = call(&mut a, "anim_clips", json!({ "scene": SCENE, "id": 4 }));
    let names: Vec<&str> = r["clips"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| c["name"].as_str().unwrap())
        .collect();
    assert_eq!(names, ["idle", "walk", "wave"]);
    assert_eq!(r["clips"][2]["morph"], true);
    assert_eq!(r["skins"][0]["joints"].as_array().unwrap().len(), 15);
    assert_eq!(r["morph_targets"], json!([["body", 1]]));
    let same = call(
        &mut a,
        "anim_clips",
        json!({ "asset": "examples/assets/puppet.glb" }),
    );
    assert_eq!(same["clips"], r["clips"]);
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

fn render(gpu: &Gpu, scene: &Path, ticks: u64, size: (u32, u32)) -> (Vec<u8>, engine_render::RenderStats) {
    let mut sim = engine::load_file(scene, "animation", 1).unwrap();
    sim.run(ticks);
    let dir = scene.parent().unwrap().to_path_buf();
    let mut off = Offscreen::new(gpu, size.0, size.1, 4, dir);
    let stats = off.render(gpu, &extract(&sim.world), None).unwrap();
    (off.read_pixels(gpu).unwrap(), stats)
}

#[test]
fn skinned_characters_render_posed_and_match_the_reference() {
    let Some(gpu) = gpu() else { return };
    let scene = repo().join(SCENE);
    let size = (320, 180);
    let (posed, stats) = render(&gpu, &scene, 15, size);
    let (again, _) = render(&gpu, &scene, 15, size);
    assert!(posed == again, "two renders differ");
    let (rest, _) = render(&gpu, &scene, 0, size);
    let moved = diff(&posed, &rest, REFERENCE_THRESHOLD);
    assert!(
        moved.over_threshold > 0.005,
        "animation changes the image: {moved:?}"
    );
    // Ground, hat (static), body and skin (skinned): four draws for four characters.
    assert_eq!(stats.draw_calls, 4, "{stats:?}");

    let reference = repo().join("examples/reference/animation.png");
    if std::env::var("SPROUTYARD_UPDATE_REFERENCES").as_deref() == Ok("1") {
        std::fs::write(&reference, encode_png(size.0, size.1, &posed)).unwrap();
    }
    let expected = decode_png(&std::fs::read(&reference).unwrap()).unwrap();
    let d = diff(&posed, &expected.rgba, REFERENCE_THRESHOLD);
    assert!(within_reference_tolerance(&d), "animation.png: {d:?}");
}

#[test]
fn skinned_draw_calls_stay_flat_as_the_crowd_grows() {
    let Some(gpu) = gpu() else { return };
    let dir = temp_dir("crowd");
    let text = std::fs::read_to_string(repo().join(SCENE)).unwrap();
    let mut scene: Value = serde_json::from_str(&text).unwrap();
    let template = scene["entities"][3].clone(); // the walker
    let entities = scene["entities"].as_array_mut().unwrap();
    for i in 0..60u64 {
        let mut e = template.clone();
        e["id"] = json!(100 + i);
        e["name"] = json!(format!("walker{i}"));
        e["components"]["Transform"]["translation"]["x"] = json!(-6.0 + (i % 12) as f64);
        e["components"]["Transform"]["translation"]["z"] = json!(-2.0 - (i / 12) as f64);
        e["components"]["Animator"]["layers"][0]["time"] = json!((i % 7) as f64 * 0.13);
        entities.push(e);
    }
    let path = dir.join("crowd.scene.json");
    std::fs::write(&path, serde_json::to_string_pretty(&scene).unwrap()).unwrap();
    let (_, stats) = render(&gpu, &path, 10, (160, 90));
    assert_eq!(stats.draw_calls, 4, "{stats:?}");
    // Static hats outside the small view are culled (decision 0080).
    assert_eq!(stats.instances + stats.culled, 1 + 64 * 3, "{stats:?}");
}

#[test]
fn morph_targets_change_the_mesh() {
    let Some(gpu) = gpu() else { return };
    let scene = repo().join(SCENE);
    let mut sim = engine::load_file(&scene, "animation", 1).unwrap();
    sim.run(15); // the wave clip drives the `squash` blend shape to 0.6 at 0.25 s
    let frame = extract(&sim.world);
    let waver = frame.meshes.iter().position(|m| m.entity == 5).unwrap();
    let pose = frame.meshes[waver].pose.clone().expect("animated");
    let body = pose.morph_weights.iter().position(|w| !w.is_empty()).unwrap();
    assert!(
        (pose.morph_weights[body][0] - 0.6).abs() < 1e-5,
        "{:?}",
        pose.morph_weights[body]
    );
    let draw = |frame: &engine_render::FrameData| {
        let mut off = Offscreen::new(&gpu, 160, 90, 1, scene.parent().unwrap().to_path_buf());
        off.render(&gpu, frame, None).unwrap();
        off.read_pixels(&gpu).unwrap()
    };
    let squashed = draw(&frame);
    let mut flat = frame;
    let mut p = (*pose).clone();
    p.morph_weights[body][0] = 0.0;
    flat.meshes[waver].pose = Some(std::sync::Arc::new(p));
    assert!(
        squashed != draw(&flat),
        "the blend shape weight changes the image"
    );
}

// ---- A real rigged character (ANI-1) ----
//
// `examples/knight.scene.json`: three copies of the CC0 character `examples/assets/knight.glb`
// (a third-party model, 41 bones, eight clips kept; see examples/assets/LICENSE.md). The left
// one runs a blend space by speed (idle, walk, run) with an upper-body overlay; the middle
// one walks; the right one jumps. The puppet above stays the unit-test rig.

const KNIGHT: &str = "examples/knight.scene.json";

/// State hash after 600 ticks, seed 1. A change here changes simulation results.
const KNIGHT_HASH_600: &str = "a2be908140314c47a0a214ee731fa412dce2c9df5b93197ed6b6ec2b52f7cfe8";

const KNIGHT_BONES: [&str; 5] = ["hips", "head", "hand.l", "hand.r", "foot.l"];

/// Bone positions (x, y, z) of entity 4 (the blend-space runner) at ticks 0, 30 and 90, from
/// `anim_pose`. Pinned to 1e-4 so a sampling or blending change shows here.
#[rustfmt::skip]
const KNIGHT_POSES: [(u64, [[f64; 3]; 5]); 3] = [
    (0, [[-1.8, 0.423735, 0.0], [-1.691243, 1.243939, 0.109565], [-1.313866, 0.738165, -0.296855], [-2.174459, 0.772472, 0.417437], [-1.530171, 0.204246, 0.125467]]),
    (30, [[-1.8, 0.416244, 0.0], [-1.768729, 1.241328, 0.119048], [-1.308889, 0.872681, -0.287701], [-1.905743, 0.905301, 0.707537], [-1.757628, 0.313230, -0.268499]]),
    (90, [[-1.8, 0.391242, 0.0], [-1.749302, 1.216342, 0.111590], [-1.328058, 0.863671, -0.306151], [-1.873908, 0.897177, 0.717366], [-1.732315, 0.320118, -0.224656]]),
];

#[test]
fn knight_scene_gives_the_same_hash_twice_and_matches_the_recorded_hash() {
    let mut a = agent();
    let mut run = || {
        hash(&call(
            &mut a,
            "scene_run",
            json!({ "scene": KNIGHT, "seed": 1, "ticks": 600 }),
        ))
    };
    let first = run();
    assert_eq!(first, run(), "two runs differ");
    assert_eq!(first, KNIGHT_HASH_600, "hash changed");
}

#[test]
fn knight_lists_the_kept_clips_and_its_skeleton() {
    let mut a = agent();
    let r = call(&mut a, "anim_clips", json!({ "scene": KNIGHT, "id": 4 }));
    let mut names: Vec<&str> = r["clips"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| c["name"].as_str().unwrap())
        .collect();
    names.sort_unstable();
    assert_eq!(
        names,
        [
            "1H_Melee_Attack_Chop",
            "Cheer",
            "Idle",
            "Jump_Idle",
            "Jump_Land",
            "Jump_Start",
            "Running_A",
            "Walking_A"
        ]
    );
    assert_eq!(r["skins"][0]["joints"].as_array().unwrap().len(), 41);
    assert_eq!(r["morph_targets"], json!([]));
}

#[test]
fn knight_bones_are_pinned_at_three_ticks_and_stay_inside_the_body() {
    let mut a = agent();
    for (ticks, want) in KNIGHT_POSES {
        let nodes = call(
            &mut a,
            "anim_pose",
            json!({ "scene": KNIGHT, "seed": 1, "ticks": ticks, "id": 4, "nodes": KNIGHT_BONES }),
        )["nodes"]
            .clone();
        for (i, name) in KNIGHT_BONES.iter().enumerate() {
            assert_eq!(nodes[i]["name"], *name);
            for k in 0..3 {
                let got = nodes[i]["position"][k].as_f64().unwrap();
                assert!(
                    (got - want[i][k]).abs() < 1e-4,
                    "tick {ticks} {name}[{k}]: {got} vs {}",
                    want[i][k]
                );
            }
            // The character is about 2.3 high and 1.2 wide at its stand (entity 4 stands at
            // x -1.8): a bone far outside that box means an exploded rig.
            let (x, y, z) = (
                nodes[i]["position"][0].as_f64().unwrap() + 1.8,
                nodes[i]["position"][1].as_f64().unwrap(),
                nodes[i]["position"][2].as_f64().unwrap(),
            );
            assert!(
                x.abs() < 1.5 && (-0.1..2.6).contains(&y) && z.abs() < 1.5,
                "tick {ticks} {name} left the body: {x} {y} {z}"
            );
        }
        // The head stays above the hips and the foot below them.
        assert!(nodes[1]["position"][1].as_f64() > nodes[0]["position"][1].as_f64());
        assert!(nodes[4]["position"][1].as_f64() < nodes[0]["position"][1].as_f64());
    }
}

#[test]
fn knight_bind_pose_vertices_lie_in_a_human_sized_box() {
    // Vertex bounds of every skinned mesh as the file states them (accessor min and max).
    let bytes = std::fs::read(repo().join("examples/assets/knight.glb")).unwrap();
    let json_len = u32::from_le_bytes(bytes[12..16].try_into().unwrap()) as usize;
    let doc: Value = serde_json::from_slice(&bytes[20..20 + json_len]).unwrap();
    let mut skinned = 0;
    for mesh in doc["meshes"].as_array().unwrap() {
        for prim in mesh["primitives"].as_array().unwrap() {
            if prim["attributes"].get("JOINTS_0").is_none() {
                continue;
            }
            skinned += 1;
            let acc = &doc["accessors"][prim["attributes"]["POSITION"].as_u64().unwrap() as usize];
            for k in 0..3 {
                let (lo, hi) = (acc["min"][k].as_f64().unwrap(), acc["max"][k].as_f64().unwrap());
                assert!(lo.is_finite() && hi.is_finite() && lo <= hi);
                let limit = if k == 1 { (-0.1, 2.6) } else { (-1.5, 1.5) };
                assert!(
                    lo >= limit.0 && hi <= limit.1,
                    "{} axis {k}: {lo}..{hi}",
                    mesh["name"]
                );
            }
        }
    }
    assert!(skinned >= 4, "skinned meshes: {skinned}");
}

#[test]
fn knight_renders_posed_and_matches_the_reference() {
    let Some(gpu) = gpu() else { return };
    let scene = repo().join(KNIGHT);
    let size = (320, 180);
    let (posed, _) = render(&gpu, &scene, 15, size);
    let (again, _) = render(&gpu, &scene, 15, size);
    assert!(posed == again, "two renders differ");
    let (rest, _) = render(&gpu, &scene, 0, size);
    let moved = diff(&posed, &rest, REFERENCE_THRESHOLD);
    assert!(
        moved.over_threshold > 0.002,
        "animation changes the image: {moved:?}"
    );
    // A collapsed or exploded mesh would leave the frame mostly sky and ground: count pixels
    // unlike both the sky (top-left corner) and the ground (bottom-left corner).
    let px = |x: usize, y: usize| &posed[(y * 320 + x) * 4..(y * 320 + x) * 4 + 3];
    let (sky, ground) = (px(0, 0), px(0, 179));
    let far = |p: &[u8], c: &[u8]| (0..3).map(|i| (p[i] as i32 - c[i] as i32).abs()).sum::<i32>() > 40;
    let body = posed.chunks(4).filter(|p| far(p, sky) && far(p, ground)).count();
    assert!(
        body > 320 * 180 / 8 && body < 320 * 180 / 2,
        "character pixels: {body}"
    );
    let reference = repo().join("examples/reference/knight.png");
    if std::env::var("SPROUTYARD_UPDATE_REFERENCES").as_deref() == Ok("1") {
        std::fs::write(&reference, encode_png(size.0, size.1, &posed)).unwrap();
    }
    let expected = decode_png(&std::fs::read(&reference).unwrap()).unwrap();
    let d = diff(&posed, &expected.rgba, REFERENCE_THRESHOLD);
    assert!(within_reference_tolerance(&d), "knight.png: {d:?}");
}

// ---- Crowds from baked poses (ANI-8) ----
//
// `examples/knight-crowd.scene.json`: 51 knights from `examples/assets/knight.crowd`, five near
// (blending walk into run), ten mid and 36 far (image cards, ANI-10, decision 0469). Decisions 0465 and 0466. The hand-over
// to a full character is measured in `crates/engine-anim/tests/crowd.rs`.

const CROWD: &str = "examples/knight-crowd.scene.json";

/// A project with the knight and its bake in `assets/`.
fn crowd_project(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("sproutyard-crowd-{tag}-{}", std::process::id()));
    std::fs::create_dir_all(dir.join("assets")).unwrap();
    for f in ["knight.glb", "knight.crowd"] {
        std::fs::copy(repo().join("examples/assets").join(f), dir.join("assets").join(f)).unwrap();
    }
    dir
}

#[test]
fn bake_crowd_writes_the_committed_knight_bake_and_lists_its_clips() {
    let dir = crowd_project("bake");
    std::fs::remove_file(dir.join("assets/knight.crowd")).unwrap();
    let mut a = Agent::new(dir.clone(), false);
    let r = call(&mut a, "anim_bake_crowd", json!({ "asset": "assets/knight.glb" }));
    assert_eq!(r["file"], "assets/knight.crowd");
    assert_eq!(r["model"], "knight.glb");
    assert_eq!(r["joints"], 41);
    assert_eq!(r["fps"], 30.0);
    assert_eq!(r["clips"][7]["name"], "Walking_A");
    assert_eq!(r["clips"][7]["index"], 7);
    let written = std::fs::read(dir.join("assets/knight.crowd")).unwrap();
    let committed = std::fs::read(repo().join("examples/assets/knight.crowd")).unwrap();
    assert!(
        written == committed,
        "the bake is deterministic and the committed file is current"
    );
    assert_eq!(r["bytes"], committed.len());
    // The card atlas the renderer will draw from it (decisions 0469, 0763): 8 clips, 8 frames
    // each, 12 directions, a level sheet under 16 MiB and the high sheet (two elevations, the
    // same cells) twice that.
    assert_eq!(
        r["cards"],
        json!({ "cells": 768, "frames_per_clip": 8, "cell": [64, 40], "size": [4096, 480], "bytes": 47_185_920 })
    );
    // A clip the model lacks is refused with the clip list.
    let e = a
        .call(
            "anim_bake_crowd",
            json!({ "asset": "assets/knight.glb", "clips": ["Fly"], "out": "x.crowd" }),
        )
        .unwrap_err()
        .to_string();
    assert!(
        e.contains("anim.bake") && e.contains("Fly") && e.contains("Walking_A"),
        "{e}"
    );
    assert!(!dir.join("x.crowd").exists());
}

#[test]
fn knight_crowd_renders_the_same_twice_and_matches_the_reference() {
    let Some(gpu) = gpu() else { return };
    let scene = repo().join(CROWD);
    let size = (320, 180);
    let (img, stats) = render(&gpu, &scene, 15, size);
    let (again, _) = render(&gpu, &scene, 15, size);
    assert!(img == again, "two renders differ");
    let (later, _) = render(&gpu, &scene, 25, size);
    let moved = diff(&img, &later, REFERENCE_THRESHOLD);
    assert!(moved.over_threshold > 0.002, "the crowd moves: {moved:?}");
    // 15 near and mid copies of 15 parts and 36 cards, in at most one draw per part and level
    // and one for the cards, whatever the count.
    assert_eq!(stats.instances, 1 + 15 * 15 + 36, "{stats:?}");
    assert!(stats.draw_calls <= 2 + 15 * 2 + 1, "{stats:?}");
    let reference = repo().join("examples/reference/knight-crowd.png");
    if std::env::var("SPROUTYARD_UPDATE_REFERENCES").as_deref() == Ok("1") {
        std::fs::write(&reference, encode_png(size.0, size.1, &img)).unwrap();
    }
    let expected = decode_png(&std::fs::read(&reference).unwrap()).unwrap();
    let d = diff(&img, &expected.rgba, REFERENCE_THRESHOLD);
    assert!(within_reference_tolerance(&d), "knight-crowd.png: {d:?}");
}

// ---- Copies that step their own legs (ANI-16, decision 0838) ----

#[test]
fn the_walking_knights_bake_is_current() {
    let dir = crowd_project("walk-bake");
    let mut a = Agent::new(dir.clone(), false);
    let args = json!({
        "asset": "assets/knight.glb",
        "out": "assets/knight-walk.crowd",
        "clips": [
            "Idle"
        ],
        "channels": [
            {
                "name": "legs",
                "kind": "length",
                "bones": [
                    "upperleg.l",
                    "lowerleg.l",
                    "upperleg.r",
                    "lowerleg.r"
                ],
                "min": 0.5,
                "max": 2.0
            }
        ],
        "gait": {
            "legs": [
                {
                    "bones": [
                        "upperarm.l",
                        "lowerarm.l",
                        "hand.l"
                    ],
                    "pair": 0,
                    "side": -1
                },
                {
                    "bones": [
                        "upperarm.r",
                        "lowerarm.r",
                        "hand.r"
                    ],
                    "pair": 0,
                    "side": 1
                },
                {
                    "bones": [
                        "upperleg.l",
                        "lowerleg.l",
                        "foot.l"
                    ],
                    "pair": 1,
                    "side": -1
                },
                {
                    "bones": [
                        "upperleg.r",
                        "lowerleg.r",
                        "foot.r"
                    ],
                    "pair": 1,
                    "side": 1
                }
            ],
            "hips": "hips",
            "spine": "spine",
            "stance": 1.0,
            "weight": 0.4,
            "stances": [
                0.0,
                1.0
            ]
        }
    });
    let r = call(&mut a, "anim_bake_crowd", args);
    let names: Vec<&str> = r["clips"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|c| c["name"].as_str())
        .collect();
    // The steps themselves need no frames; these short cycles are for the far cards.
    assert_eq!(
        names,
        [
            "Idle",
            "gait.stand@0",
            "gait.walk@0",
            "gait.run@0",
            "gait.stand@1",
            "gait.walk@1",
            "gait.run@1"
        ]
    );
    let written = std::fs::read(dir.join("assets/knight-walk.crowd")).unwrap();
    let committed = std::fs::read(repo().join("examples/assets/knight-walk.crowd")).unwrap();
    assert!(
        written == committed,
        "bake again with these arguments and commit the file"
    );
}

#[test]
fn walking_knights_render_the_same_twice_and_match_the_reference() {
    let Some(gpu) = gpu() else { return };
    let scene = repo().join("examples/crowd-walk.scene.json");
    let size = (480, 270);
    let (img, stats) = render(&gpu, &scene, 90, size);
    let (again, _) = render(&gpu, &scene, 90, size);
    assert!(img == again, "two renders differ");
    // Every level in one draw a part, however many bodies: 15 parts near and mid, the cards,
    // the ground, and each again in every shadow pass.
    assert!(stats.draw_calls <= 160, "{stats:?}");
    let reference = repo().join("examples/reference/crowd-walk.png");
    if std::env::var("SPROUTYARD_UPDATE_REFERENCES").as_deref() == Ok("1") {
        std::fs::write(&reference, encode_png(size.0, size.1, &img)).unwrap();
    }
    let expected = decode_png(&std::fs::read(&reference).unwrap()).unwrap();
    let d = diff(&img, &expected.rgba, REFERENCE_THRESHOLD);
    assert!(within_reference_tolerance(&d), "crowd-walk.png: {d:?}");
}

/// One knight running at `distance` metres, the camera's view narrowed to keep it the same
/// size, with the crowd's level edges at `near` and `mid`; far copies as the far mesh when
/// `far_mesh`, else as image cards.
fn crowd_shot(
    gpu: &Gpu,
    dir: &Path,
    distance: f64,
    levels: (f64, f64),
    far_mesh: bool,
) -> (Vec<u8>, engine_render::RenderStats) {
    render(
        gpu,
        &crowd_shot_scene(dir, distance, levels, far_mesh),
        10,
        (160, 160),
    )
}

/// The scene file of [`crowd_shot`].
fn crowd_shot_scene(dir: &Path, distance: f64, (near, mid): (f64, f64), far_mesh: bool) -> PathBuf {
    let fov = 2.0 * (1.4f64 / distance).atan().to_degrees();
    let at = |x: f64, y: f64, z: f64| json!({ "x": x, "y": y, "z": z });
    let place = |t: Value| {
        json!({ "translation": t, "rotation": { "x": 0, "y": 0, "z": 0, "w": 1 },
        "scale": { "x": 1, "y": 1, "z": 1 } })
    };
    let mut scene = json!({ "format": "marionette.scene", "version": 1,
        "resources": { "AmbientLight": { "color": { "r": 0.6, "g": 0.7, "b": 1.0, "a": 1.0 }, "intensity": 0.35 } },
        "entities": [
            { "id": 1, "name": "camera", "components": {
                "Camera": { "clear_color": { "r": 0.55, "g": 0.68, "b": 0.85, "a": 1.0 },
                    "projection": { "Perspective": { "far": 200.0, "fov_y_degrees": fov, "near": 0.1 } } },
                "LookAt": { "target": at(0.0, 0.95, 0.0), "up": at(0.0, 1.0, 0.0) },
                "Transform": place(at(0.0, 0.95 + distance * 0.05, distance)) } },
            { "id": 2, "name": "sun", "components": { "DirectionalLight": {
                "color": { "r": 1.0, "g": 0.96, "b": 0.9, "a": 1.0 },
                "direction": at(-0.5, -1.0, -0.6), "illuminance": 1.1 } } },
            { "id": 3, "name": "crowd", "components": { "CrowdDraw": {
                "bake": "assets/knight.crowd", "near": near, "mid": mid, "far": 0.0, "shadows": false,
                "copies": [{ "position": at(0.0, 0.0, 0.0), "yaw_degrees": 25.0, "scale": 1.0, "clip": 6,
                    "phase": 0.3, "speed": 1.0, "tint": { "r": 1.0, "g": 1.0, "b": 1.0, "a": 1.0 },
                    "blend_clip": 0, "blend": 0.0 }] } } }
        ] });
    if far_mesh {
        scene["entities"][2]["components"]["CrowdFarMesh"] = json!({});
    }
    let path = dir.join(format!("shot-{distance}-{near}-{far_mesh}.scene.json"));
    std::fs::write(&path, serde_json::to_string_pretty(&scene).unwrap()).unwrap();
    path
}

#[test]
fn a_crowd_copy_draws_at_three_levels_and_each_matches_its_reference() {
    let Some(gpu) = gpu() else { return };
    let dir = crowd_project("levels");
    let mut triangles = Vec::new();
    for (name, distance) in [("near", 4.0), ("mid", 16.0), ("far", 60.0)] {
        // The far level as the far mesh; cards are compared at the size they are drawn in
        // `far_crowd_cards_look_like_the_far_meshes`.
        let (img, stats) = crowd_shot(&gpu, &dir, distance, (8.0, 25.0), true);
        triangles.push(stats.triangles);
        let reference = repo().join(format!("examples/reference/knight-crowd-{name}.png"));
        if std::env::var("SPROUTYARD_UPDATE_REFERENCES").as_deref() == Ok("1") {
            std::fs::write(&reference, encode_png(160, 160, &img)).unwrap();
        }
        let expected = decode_png(&std::fs::read(&reference).unwrap()).unwrap();
        let d = diff(&img, &expected.rgba, REFERENCE_THRESHOLD);
        assert!(within_reference_tolerance(&d), "knight-crowd-{name}.png: {d:?}");
        // Seen far larger than they will be, the reduced meshes still keep the full mesh's
        // outline and colours: under 6 % (mid) and 15 % (far) of the pixels differ.
        if name != "near" {
            let (full, _) = crowd_shot(&gpu, &dir, distance, (1000.0, 2000.0), true);
            let d = diff(&img, &full, REFERENCE_THRESHOLD);
            println!("{name} level against the full mesh at {distance} m: {d:?}");
            let limit = if name == "mid" { 0.06 } else { 0.15 };
            assert!(d.over_threshold < limit && d.mean < 8.0, "{name}: {d:?}");
        }
    }
    assert!(
        triangles[0] > triangles[1] && triangles[1] > triangles[2],
        "each level draws fewer triangles: {triangles:?}"
    );
}

/// 14 rows of 12 knights from 30 m away on, all past the mid edge (25 m); far copies as the
/// far mesh when `far_mesh`, else as image cards. Seen from 4 m up at the front.
fn far_crowd_scene(dir: &Path, far_mesh: bool) -> PathBuf {
    far_crowd_scene_from(dir, far_mesh, [0.0, 4.0, 0.0])
}

/// The same crowd seen from `eye`, looking at its middle.
fn far_crowd_scene_from(dir: &Path, far_mesh: bool, eye: [f64; 3]) -> PathBuf {
    let at = |x: f64, y: f64, z: f64| json!({ "x": x, "y": y, "z": z });
    let place = |t: Value| {
        json!({ "translation": t, "rotation": { "x": 0, "y": 0, "z": 0, "w": 1 },
        "scale": { "x": 1, "y": 1, "z": 1 } })
    };
    let mut copies = Vec::new();
    for row in 0..14 {
        for col in 0..12 {
            let i = row * 12 + col;
            let (clip, g, b) = [(6, 1.0, 1.0), (7, 0.8, 0.8), (2, 0.9, 0.7)][i % 3];
            copies.push(
                json!({ "position": at(-16.5 + 3.0 * col as f64, 0.0, -30.0 - 4.0 * row as f64),
                "yaw_degrees": (i * 47 % 360) as f64, "scale": 1.0, "clip": clip,
                "phase": (i * 13 % 100) as f64 / 100.0, "speed": 1.0,
                "tint": { "r": 1.0, "g": g, "b": b, "a": 1.0 },
                "blend_clip": 0, "blend": 0.0 }),
            );
        }
    }
    let mut crowd = json!({ "CrowdDraw": { "bake": "assets/knight.crowd", "near": 8.0, "mid": 25.0,
        "far": 0.0, "shadows": false, "copies": copies } });
    if far_mesh {
        crowd["CrowdFarMesh"] = json!({});
    }
    let scene = json!({ "format": "marionette.scene", "version": 1,
        "resources": { "AmbientLight": { "color": { "r": 0.6, "g": 0.7, "b": 1.0, "a": 1.0 }, "intensity": 0.35 } },
        "entities": [
            { "id": 1, "name": "camera", "components": {
                "Camera": { "clear_color": { "r": 0.55, "g": 0.68, "b": 0.85, "a": 1.0 },
                    "projection": { "Perspective": { "far": 300.0, "fov_y_degrees": 30.0, "near": 0.1 } } },
                "LookAt": { "target": at(0.0, 0.0, -60.0), "up": at(0.0, 1.0, 0.0) },
                "Transform": place(at(eye[0], eye[1], eye[2])) } },
            { "id": 2, "name": "sun", "components": { "DirectionalLight": {
                "color": { "r": 1.0, "g": 0.96, "b": 0.9, "a": 1.0 },
                "direction": at(-0.5, -1.0, -0.6), "illuminance": 1.1 } } },
            { "id": 3, "name": "crowd", "components": crowd }
        ] });
    let path = dir.join(format!("far-{far_mesh}-{}.scene.json", eye[1]));
    std::fs::write(&path, serde_json::to_string_pretty(&scene).unwrap()).unwrap();
    path
}

#[test]
fn far_crowd_cards_look_like_the_far_meshes() {
    let Some(gpu) = gpu() else { return };
    let dir = crowd_project("cards");
    let size = (320, 180);
    let (cards, a) = render(&gpu, &far_crowd_scene(&dir, false), 10, size);
    let (meshes, b) = render(&gpu, &far_crowd_scene(&dir, true), 10, size);
    // 168 copies: one card draw of two triangles each against 15 part draws of the far mesh.
    assert_eq!((a.instances, a.draw_calls), (168, 1), "{a:?}");
    assert_eq!(b.instances, 168 * 15, "{b:?}");
    assert!(a.triangles * 20 < b.triangles, "cards: {a:?}, meshes: {b:?}");
    let d = diff(&cards, &meshes, REFERENCE_THRESHOLD);
    // Measured 6.9 % of pixels and a mean of 2.7 on lavapipe: the cell nearest the camera's
    // direction is up to 15 degrees off, and card edges are cut at half coverage. The far
    // mesh against the full mesh is allowed 15 % and 8 (above).
    println!("cards against far meshes: {d:?}");
    assert!(d.over_threshold < 0.1 && d.mean < 4.0, "{d:?}");
    let reference = repo().join("examples/reference/knight-crowd-cards.png");
    if std::env::var("SPROUTYARD_UPDATE_REFERENCES").as_deref() == Ok("1") {
        std::fs::write(&reference, encode_png(size.0, size.1, &cards)).unwrap();
    }
    let expected = decode_png(&std::fs::read(&reference).unwrap()).unwrap();
    let d = diff(&cards, &expected.rgba, REFERENCE_THRESHOLD);
    assert!(within_reference_tolerance(&d), "knight-crowd-cards.png: {d:?}");
}

#[test]
fn far_crowd_cards_seen_from_above_look_like_the_far_meshes() {
    let Some(gpu) = gpu() else { return };
    let dir = crowd_project("cards-above");
    let size = (320, 180);
    // About 35 and 65 degrees above the crowd (decision 0763): a level card would be a thin
    // line from there; the high sheet's cells show the copies from above.
    for (name, eye) in [("hill", [0.0, 30.0, -12.0]), ("above", [0.0, 70.0, -25.0])] {
        let (cards, a) = render(&gpu, &far_crowd_scene_from(&dir, false, eye), 10, size);
        let (meshes, _) = render(&gpu, &far_crowd_scene_from(&dir, true, eye), 10, size);
        assert_eq!((a.instances, a.draw_calls), (168, 1), "{name}: {a:?}");
        let d = diff(&cards, &meshes, REFERENCE_THRESHOLD);
        println!("{name}: cards against far meshes: {d:?}");
        // Measured on lavapipe: 15.9 % of pixels, mean 6.5 (hill) and 8.4 %, 3.4 (above); with
        // level cards only (before decision 0763) 25.3 %, 11.4 and 15.7 %, 8.9. The level view
        // above is held to 10 % and 4: from a hill the copies span 20 to 60 degrees, each up
        // to 17 degrees from its row.
        let (share, mean) = if name == "hill" { (0.18, 7.5) } else { (0.1, 4.0) };
        assert!(d.over_threshold < share && d.mean < mean, "{name}: {d:?}");
        let reference = repo().join(format!("examples/reference/knight-crowd-cards-{name}.png"));
        if std::env::var("SPROUTYARD_UPDATE_REFERENCES").as_deref() == Ok("1") {
            std::fs::write(&reference, encode_png(size.0, size.1, &cards)).unwrap();
        }
        let expected = decode_png(&std::fs::read(&reference).unwrap()).unwrap();
        let d = diff(&cards, &expected.rgba, REFERENCE_THRESHOLD);
        assert!(
            within_reference_tolerance(&d),
            "knight-crowd-cards-{name}.png: {d:?}"
        );
    }
}

#[test]
fn the_mid_edge_does_not_pop_as_it_moves_past_a_copy() {
    let Some(gpu) = gpu() else { return };
    let dir = crowd_project("edge");
    // One copy at 30 m on a pinned frame; the mid edge moves from 26.6 m to 30.4 m in 0.2 m
    // steps, so the copy goes from card to mid mesh and nothing else changes. It fades over
    // 27.3 to 30 m (`CARD_FADE`), about 13 steps: no step may carry a large share of the
    // change. A swap without the fade puts all of it in one step.
    let shots: Vec<Vec<u8>> = (0..20)
        .map(|k| crowd_shot(&gpu, &dir, 30.0, (8.0, 26.6 + 0.2 * k as f64), false).0)
        .collect();
    let total = diff(&shots[0], &shots[19], REFERENCE_THRESHOLD).over_threshold;
    let steps: Vec<f64> = shots
        .windows(2)
        .map(|w| diff(&w[0], &w[1], REFERENCE_THRESHOLD).over_threshold)
        .collect();
    let worst = steps.iter().cloned().fold(0.0, f64::max);
    println!("card to mid mesh: {total:.4} of the pixels change; largest step {worst:.4}");
    assert!(total > 0.02, "the copy changes level: {steps:?}");
    assert!(worst < 0.25 * total, "steps {steps:?}, total {total}");
}

#[test]
fn a_crowd_without_copies_leaves_the_knight_image_as_it_was() {
    let Some(gpu) = gpu() else { return };
    let dir = crowd_project("empty");
    let text = std::fs::read_to_string(repo().join(KNIGHT)).unwrap();
    let mut scene: Value = serde_json::from_str(&text).unwrap();
    std::fs::write(
        dir.join("plain.scene.json"),
        serde_json::to_string_pretty(&scene).unwrap(),
    )
    .unwrap();
    scene["entities"]
        .as_array_mut()
        .unwrap()
        .push(json!({ "id": 50, "name": "crowd",
        "components": { "CrowdDraw": { "bake": "assets/knight.crowd", "near": 8.0, "mid": 25.0,
            "far": 0.0, "shadows": true, "copies": [] } } }));
    std::fs::write(
        dir.join("empty.scene.json"),
        serde_json::to_string_pretty(&scene).unwrap(),
    )
    .unwrap();
    let (plain, a) = render(&gpu, &dir.join("plain.scene.json"), 15, (320, 180));
    let (empty, b) = render(&gpu, &dir.join("empty.scene.json"), 15, (320, 180));
    assert!(plain == empty, "an empty crowd draws nothing");
    assert_eq!((a.draw_calls, a.instances), (b.draw_calls, b.instances));
}

// ---- Animation graphs (ANI-2) ----
//
// `examples/knight-graph.scene.json`: the knight driven by `examples/knight.animgraph.json`.
// Its script (`examples/scripts/knight-driver.ts`) only sets parameters (speed, grounded,
// jump, cheer) at fixed ticks; the graph picks every clip and fade.

const GRAPH_SCENE: &str = "examples/knight-graph.scene.json";
const GRAPH_TICKS: u64 = 480;

/// State hash after 480 ticks, seed 1. A change here changes simulation results.
const GRAPH_HASH_480: &str = "233dc3b2a70ada456c6d26f9701d78062ee233a64c3808af7f75b318a1d91d15";

/// (tick, base state, the state base fades from, upper state) from `anim_graph_state`.
#[rustfmt::skip]
const GRAPH_STATES: [(u64, &str, &str, &str); 12] = [
    (1, "move", "", "none"),      // idle: speed 0
    (100, "move", "", "none"),    // walk: speed 1.5 from tick 60
    (170, "move", "", "none"),    // run: speed 4 from tick 120
    (181, "jump", "move", "none"),// jump triggered at 180, 0.1 s fade
    (200, "jump", "", "none"),
    (214, "fall", "jump", "none"),// exit time 0.9 of Jump_Start
    (240, "fall", "", "none"),
    (261, "land", "fall", "none"),// grounded again at 260
    (300, "move", "land", "none"),// exit time 0.8 of Jump_Land, 0.25 s fade
    (331, "move", "", "cheer"),   // cheer triggered at 330 on the upper body
    (440, "move", "", "none"),    // Cheer ran to its end at 431
    (480, "move", "", "none"),    // idle again: speed 0 from 380
];

/// Every transition of the run: (tick, layer, from, to), from the `anim_state` events.
#[rustfmt::skip]
const GRAPH_EVENTS: [(u64, &str, &str, &str); 6] = [
    (180, "base", "move", "jump"),
    (213, "base", "jump", "fall"),
    (260, "base", "fall", "land"),
    (292, "base", "land", "move"),
    (330, "upper", "none", "cheer"),
    (431, "upper", "cheer", "none"),
];

#[test]
fn knight_graph_runs_idle_walk_run_jump_fall_land_from_parameters() {
    let mut a = agent();
    for (ticks, base, from, upper) in GRAPH_STATES {
        let s = call(
            &mut a,
            "anim_graph_state",
            json!({ "scene": GRAPH_SCENE, "seed": 1, "ticks": ticks, "id": 4 }),
        );
        let layers = &s["layers"];
        assert_eq!(layers[0]["state"], base, "tick {ticks}: {s}");
        assert_eq!(
            layers[0]["from"].as_str().unwrap_or(""),
            from,
            "tick {ticks}: {s}"
        );
        assert_eq!(layers[1]["state"], upper, "tick {ticks}: {s}");
    }
    let events = call(
        &mut a,
        "observe_events",
        json!({ "scene": GRAPH_SCENE, "seed": 1, "ticks": GRAPH_TICKS, "kind": "anim_state" }),
    );
    let got: Vec<(u64, String, String, String)> = events["events"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| {
            assert_eq!(e["entity"], 4);
            let d = &e["detail"];
            let s = |k: &str| d[k].as_str().unwrap().to_string();
            (e["tick"].as_u64().unwrap(), s("layer"), s("from"), s("to"))
        })
        .collect();
    let want: Vec<(u64, String, String, String)> = GRAPH_EVENTS
        .iter()
        .map(|(t, l, f, to)| (*t, l.to_string(), f.to_string(), to.to_string()))
        .collect();
    assert_eq!(got, want);
    // The blend space follows `speed`: walking at tick 100, running at 170, back to idle.
    let space_x = |a: &mut Agent, ticks: u64| {
        call(
            a,
            "observe_entity",
            json!({ "scene": GRAPH_SCENE, "seed": 1, "ticks": ticks, "id": 4 }),
        )["components"]["BlendSpaces"]["spaces"][0]["x"]
            .as_f64()
            .unwrap()
    };
    assert_eq!(space_x(&mut a, 100), 1.5);
    assert_eq!(space_x(&mut a, 170), 4.0);
    assert_eq!(space_x(&mut a, 480), 0.0);
    let run = |a: &mut Agent| {
        hash(&call(
            a,
            "scene_run",
            json!({ "scene": GRAPH_SCENE, "seed": 1, "ticks": GRAPH_TICKS }),
        ))
    };
    let first = run(&mut a);
    assert_eq!(first, run(&mut a), "two runs differ");
    assert_eq!(first, GRAPH_HASH_480, "hash changed");
}

/// A copy of the graph example in its own folder, so saves and broken graphs stay out of
/// the repository.
fn graph_project(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("sproutyard-animgraph-{tag}-{}", std::process::id()));
    for sub in ["assets", "scripts"] {
        std::fs::create_dir_all(dir.join(sub)).unwrap();
    }
    for f in [
        "assets/knight.glb",
        "scripts/knight-driver.ts",
        "knight.animgraph.json",
        "knight-graph.scene.json",
    ] {
        std::fs::copy(repo().join("examples").join(f), dir.join(f)).unwrap();
    }
    dir
}

#[test]
fn knight_graph_save_and_restore_mid_transition_continue_identically() {
    let mut a = agent();
    let uninterrupted = hash(&call(
        &mut a,
        "scene_run",
        json!({ "scene": GRAPH_SCENE, "seed": 1, "ticks": GRAPH_TICKS }),
    ));
    // Tick 183: half way through the 0.1 s fade from `move` into `jump`.
    let s = call(
        &mut a,
        "session_start",
        json!({ "scene": GRAPH_SCENE, "seed": 1, "ticks": 183 }),
    );
    let id = s["session"].as_str().unwrap().to_string();
    let mid = call(&mut a, "anim_graph_state", json!({ "session": id, "id": 4 }));
    assert_eq!(mid["layers"][0]["from"], "move", "{mid}");
    assert!(mid["layers"][0]["progress"].as_f64().unwrap() < 1.0, "{mid}");
    call(
        &mut a,
        "session_snapshot",
        json!({ "session": id, "name": "mid" }),
    );
    let rest = GRAPH_TICKS - 183;
    let straight = hash(&call(
        &mut a,
        "session_step",
        json!({ "session": id, "ticks": rest }),
    ));
    assert_eq!(straight, uninterrupted, "session run differs from scene_run");
    for round in 0..2 {
        call(
            &mut a,
            "session_restore",
            json!({ "session": id, "snapshot": "mid" }),
        );
        let again = call(&mut a, "anim_graph_state", json!({ "session": id, "id": 4 }));
        assert_eq!(again, mid, "restore {round}: graph state differs");
        let h = hash(&call(
            &mut a,
            "session_step",
            json!({ "session": id, "ticks": rest }),
        ));
        assert_eq!(h, uninterrupted, "restore {round} diverged");
    }
    // The same through a save slot, in a copy of the example.
    let dir = graph_project("save");
    let mut b = Agent::new(&dir, false);
    let s = call(
        &mut b,
        "session_start",
        json!({ "scene": "knight-graph.scene.json", "seed": 1, "ticks": 183 }),
    );
    let sid = s["session"].as_str().unwrap().to_string();
    call(&mut b, "save_write", json!({ "session": sid, "slot": "mid" }));
    call(&mut b, "session_step", json!({ "session": sid, "ticks": 50 }));
    call(&mut b, "save_load", json!({ "session": sid, "slot": "mid" }));
    let loaded = call(&mut b, "anim_graph_state", json!({ "session": sid, "id": 4 }));
    assert_eq!(loaded, mid, "loaded graph state differs");
    let h = hash(&call(
        &mut b,
        "session_step",
        json!({ "session": sid, "ticks": rest }),
    ));
    assert_eq!(h, uninterrupted, "run after a save load diverged");
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn a_graph_naming_a_missing_clip_is_refused_with_the_file_and_state() {
    let dir = graph_project("missing");
    let graph = dir.join("knight.animgraph.json");
    let text = std::fs::read_to_string(&graph).unwrap();
    std::fs::write(&graph, text.replace("\"Jump_Idle\"", "\"Jump_Loop\"")).unwrap();
    let mut a = Agent::new(&dir, false);
    let err = a
        .call(
            "scene_run",
            json!({ "scene": "knight-graph.scene.json", "seed": 1, "ticks": 1 }),
        )
        .unwrap_err();
    let d = err
        .0
        .iter()
        .find(|d| d.code == "anim.graph_clip")
        .unwrap_or_else(|| panic!("no anim.graph_clip in {err}"));
    assert_eq!(d.file.as_deref(), Some("knight.animgraph.json"));
    assert_eq!(d.pointer.as_deref(), Some("/layers/0/states/2/clip"));
    assert_eq!(d.entity, Some(4));
    assert!(
        d.message.contains("state `fall`") && d.message.contains("Jump_Loop"),
        "{d:?}"
    );
    // The check operation says the same before any scene loads, beside its warnings.
    let check = call(
        &mut a,
        "anim_graph_check",
        json!({ "file": "knight.animgraph.json", "asset": "assets/knight.glb" }),
    );
    assert_eq!(check["ok"], false, "{check}");
    assert_eq!(check["problems"][0]["code"], "anim.graph_clip", "{check}");
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn graph_check_lists_states_and_flags_dead_parts() {
    let mut a = agent();
    let ok = call(
        &mut a,
        "anim_graph_check",
        json!({ "scene": GRAPH_SCENE, "id": 4 }),
    );
    assert_eq!(ok["ok"], true, "{ok}");
    assert_eq!(ok["problems"], json!([]), "{ok}");
    assert_eq!(ok["params"], json!(["speed", "grounded", "jump", "cheer"]));
    assert_eq!(ok["layers"][0]["states"], json!(["move", "jump", "fall", "land"]));
    assert!(serde_json::to_string(&ok).unwrap().len() < 2048);
    // A state nothing reaches, and a transition whose conditions contradict.
    let dir = graph_project("lint");
    let graph = dir.join("knight.animgraph.json");
    let text = std::fs::read_to_string(&graph)
        .unwrap()
        .replace(
            r#"{ "from": "move", "to": "jump", "when": [ { "param": "jump" } ], "fade": 0.1 },"#,
            r#"{ "from": "move", "to": "jump", "when": [ { "param": "speed", "op": ">", "value": 5 }, { "param": "speed", "op": "<", "value": 1 } ] },"#,
        )
        .replace(
            r#"{ "name": "land", "clip": "Jump_Land", "loop": false }"#,
            r#"{ "name": "land", "clip": "Jump_Land", "loop": false }, { "name": "swim", "clip": "Idle" }"#,
        );
    std::fs::write(&graph, text).unwrap();
    let mut b = Agent::new(&dir, false);
    let lint = call(
        &mut b,
        "anim_graph_check",
        json!({ "file": "knight.animgraph.json" }),
    );
    assert_eq!(lint["ok"], true, "warnings do not stop it loading: {lint}");
    let codes: Vec<&str> = lint["problems"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| p["code"].as_str().unwrap())
        .collect();
    assert!(codes.contains(&"anim.graph_never_fires"), "{lint}");
    assert!(codes.contains(&"anim.graph_unreachable"), "{lint}");
    // project_validate reports the same file.
    let v = call(&mut b, "project_validate", json!({}));
    let report = v["files"]
        .as_array()
        .unwrap()
        .iter()
        .find(|f| f["path"] == "knight.animgraph.json")
        .unwrap_or_else(|| panic!("graph not validated: {v}"));
    assert!(!report["diagnostics"].as_array().unwrap().is_empty(), "{report}");
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn parameters_set_by_component_edits_drive_a_live_session() {
    let dir = graph_project("param");
    // Without the driver script, so only the operation sets parameters.
    let scene = dir.join("knight-graph.scene.json");
    let mut v: Value = serde_json::from_str(&std::fs::read_to_string(&scene).unwrap()).unwrap();
    for e in v["entities"].as_array_mut().unwrap() {
        e["components"].as_object_mut().unwrap().remove("Script");
    }
    std::fs::write(&scene, serde_json::to_string_pretty(&v).unwrap()).unwrap();
    let mut a = Agent::new(&dir, false);
    let s = call(
        &mut a,
        "session_start",
        json!({ "scene": "knight-graph.scene.json", "seed": 1, "ticks": 5 }),
    );
    let id = s["session"].as_str().unwrap().to_string();
    let params = |speed: f64, jump: f64, extra: Option<&str>| {
        let mut values = vec![
            json!({ "name": "speed", "value": speed }),
            json!({ "name": "grounded", "value": 1.0 }),
            json!({ "name": "jump", "value": jump }),
            json!({ "name": "cheer", "value": 0.0 }),
        ];
        if let Some(name) = extra {
            values.push(json!({ "name": name, "value": 1.0 }));
        }
        json!({ "session": id, "id": 4, "component": "AnimParams", "value": { "values": values } })
    };
    call(&mut a, "component_set", params(4.0, 1.0, None));
    call(&mut a, "session_step", json!({ "session": id, "ticks": 1 }));
    let st = call(&mut a, "anim_graph_state", json!({ "session": id, "id": 4 }));
    assert_eq!(st["layers"][0]["state"], "jump", "{st}");
    assert_eq!(st["params"]["jump"], 0.0, "a trigger lasts one tick: {st}");
    assert_eq!(st["params"]["speed"], 4.0, "{st}");
    let err = a
        .call("component_set", params(4.0, 0.0, Some("sped")))
        .unwrap_err();
    assert_eq!(err.0[0].code, "anim.unknown_param", "{err}");
    std::fs::remove_dir_all(&dir).ok();
}

// ---- Clip events and root motion (ANI-3) ----
//
// `examples/puppet-stride.scene.json` (built by `examples/puppet-stride.ops.json`): three
// puppets from `examples/assets/puppet-stride.glb`, whose `walk` carries the hips 1.2 m
// forward per one-second cycle, with `RootMotion` on the hips: entity 4 walks at speed 1,
// entity 5 at speed 2 and entity 6 backwards at speed -1, all facing +x. The model's
// `puppet-stride.animevents.json` marks `footstep_l` at 0 s and `footstep_r` at 0.5 s; each
// puppet's script (`examples/scripts/stepper.ts`) counts them from `onAnimEvent`.

const STRIDE_SCENE: &str = "examples/puppet-stride.scene.json";

/// State hash after 600 ticks, seed 1. A change here changes simulation results.
const STRIDE_HASH_600: &str = "287360e96e1ad90c198897d124848353d8ff7f3bcdcc5599355fa0b241a15aae";

fn translation_x(a: &mut Agent, scene: &str, ticks: u64, id: u64) -> f64 {
    call(
        a,
        "observe_entity",
        json!({ "scene": scene, "seed": 1, "ticks": ticks, "id": id }),
    )["components"]["Transform"]["translation"]["x"]
        .as_f64()
        .unwrap()
}

/// (entity, mark name, tick) of every `anim_event` of the first `ticks` ticks.
fn anim_events(a: &mut Agent, scene: &str, ticks: u64) -> Vec<(u64, String, u64)> {
    let v = call(
        a,
        "observe_events",
        json!({ "scene": scene, "seed": 1, "ticks": ticks, "kind": "anim_event", "limit": 200 }),
    );
    v["events"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| {
            (
                e["entity"].as_u64().unwrap(),
                e["detail"]["name"].as_str().unwrap().to_string(),
                e["tick"].as_u64().unwrap(),
            )
        })
        .collect()
}

#[test]
fn root_motion_covers_the_clips_own_distance_over_ten_loops() {
    let mut a = agent();
    // Ten loops of the one-second walk at 60 ticks a second: 12 m along +x, within 1 cm.
    // Twice as fast is twenty loops; backwards walks back.
    for (id, start, travel) in [(4, -3.0, 12.0), (5, -3.0, 24.0), (6, 2.0, -12.0)] {
        let x = translation_x(&mut a, STRIDE_SCENE, 600, id);
        assert!(
            (x - start - travel).abs() < 0.01,
            "entity {id}: moved {} m, not {travel}",
            x - start
        );
    }
    // The mesh stays on the entity: the hips are over its origin at every tick, mid-step and
    // across the wrap, at the clip's own height.
    for ticks in [15, 45, 59, 60, 61, 300] {
        let pose = call(
            &mut a,
            "anim_pose",
            json!({ "scene": STRIDE_SCENE, "seed": 1, "ticks": ticks, "id": 4, "nodes": ["hips"] }),
        );
        let p = &pose["nodes"][0]["position"];
        let x = translation_x(&mut a, STRIDE_SCENE, ticks, 4);
        let (px, py, pz) = (
            p[0].as_f64().unwrap(),
            p[1].as_f64().unwrap(),
            p[2].as_f64().unwrap(),
        );
        assert!(
            (px - x).abs() < 1e-4 && (pz + 1.5).abs() < 1e-4,
            "tick {ticks}: {pose}"
        );
        assert!((0.95..=1.01).contains(&py), "tick {ticks}: {pose}");
    }
    let run = |a: &mut Agent| {
        hash(&call(
            a,
            "scene_run",
            json!({ "scene": STRIDE_SCENE, "seed": 1, "ticks": 600 }),
        ))
    };
    let first = run(&mut a);
    assert_eq!(first, run(&mut a), "two runs differ");
    assert_eq!(first, STRIDE_HASH_600, "hash changed");
}

/// Every footstep of the first 70 ticks: speed 1 (entity 4), 2 (entity 5) and -1 (entity 6).
#[rustfmt::skip]
const STRIDE_STEPS: [(u64, &str, u64); 11] = [
    (4, "footstep_l", 0), (5, "footstep_l", 0), (6, "footstep_l", 0),
    (5, "footstep_r", 15), (4, "footstep_r", 29), (5, "footstep_l", 29),
    (6, "footstep_r", 30), (5, "footstep_r", 44), (5, "footstep_l", 59),
    (4, "footstep_l", 60), (6, "footstep_l", 60),
];

#[test]
fn footsteps_land_on_pinned_ticks_at_three_speeds_and_reach_scripts() {
    let mut a = agent();
    let got = anim_events(&mut a, STRIDE_SCENE, 70);
    let want: Vec<(u64, String, u64)> = STRIDE_STEPS
        .iter()
        .map(|(e, n, t)| (*e, n.to_string(), *t))
        .collect();
    assert_eq!(got, want);
    // Each pass fires each mark once: ten loops, ten of each, the last delivered to the
    // script on the tick after it fired.
    for (id, steps, last) in [(4, 10, 571), (5, 20, 585), (6, 10, 571)] {
        let e = call(
            &mut a,
            "observe_entity",
            json!({ "scene": STRIDE_SCENE, "seed": 1, "ticks": 600, "id": id }),
        );
        let state: Value =
            serde_json::from_str(e["components"]["ScriptState"]["data"].as_str().unwrap()).unwrap();
        assert_eq!(state["footstep_l"], steps, "entity {id}: {state}");
        assert_eq!(state["footstep_r"], steps, "entity {id}: {state}");
        assert_eq!(state["last"], last, "entity {id}: {state}");
    }
}

/// The CC0 knight (ANI-1) with an events file beside it, in its own folder: entity 5 walks
/// `Walking_A` (1.0667 s) at `speed`, entity 4 runs a synced walk-run space half way.
fn knight_events_project(tag: &str, speed: f64) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("sproutyard-animevents-{tag}-{}", std::process::id()));
    std::fs::create_dir_all(dir.join("assets")).unwrap();
    std::fs::copy(
        repo().join("examples/assets/knight.glb"),
        dir.join("assets/knight.glb"),
    )
    .unwrap();
    let marks = json!({
        "format": "sproutyard.animevents",
        "version": 1,
        "clips": {
            "Walking_A": [{ "name": "footstep_l", "time": 0.2667 }, { "name": "footstep_r", "time": 0.8 }],
            "Running_A": [{ "name": "footstep_l", "time": 0.2 }, { "name": "footstep_r", "time": 0.6 }]
        }
    });
    std::fs::write(dir.join("assets/knight.animevents.json"), marks.to_string()).unwrap();
    let mut scene: Value =
        serde_json::from_str(&std::fs::read_to_string(repo().join(KNIGHT)).unwrap()).unwrap();
    ik_entity(&mut scene, 5)["components"]["Animator"]["layers"][0]["speed"] = json!(speed);
    std::fs::write(dir.join("scene.json"), scene.to_string()).unwrap();
    dir
}

/// Ticks of entity 5's footsteps in the first 130 ticks, per speed.
#[rustfmt::skip]
const KNIGHT_STEPS: [(f64, &[(&str, u64)]); 3] = [
    (0.5, &[("footstep_l", 32), ("footstep_r", 96)]),
    (1.0, &[("footstep_l", 16), ("footstep_r", 48), ("footstep_l", 80), ("footstep_r", 112)]),
    (2.0, &[("footstep_l", 8), ("footstep_r", 23), ("footstep_l", 40), ("footstep_r", 55), ("footstep_l", 72), ("footstep_r", 87), ("footstep_l", 104), ("footstep_r", 119)]),
];

#[test]
fn knight_footsteps_land_on_pinned_ticks_at_three_speeds() {
    for (speed, want) in KNIGHT_STEPS {
        let dir = knight_events_project(&format!("speed{speed}"), speed);
        let mut a = Agent::new(&dir, false);
        let all = anim_events(&mut a, "scene.json", 130);
        let got: Vec<(String, u64)> = all
            .iter()
            .filter(|(e, _, _)| *e == 5)
            .map(|(_, n, t)| (n.clone(), *t))
            .collect();
        let want: Vec<(String, u64)> = want.iter().map(|(n, t)| (n.to_string(), *t)).collect();
        assert_eq!(got, want, "speed {speed}");
        // The synced space fires the marks of both its clips, each at its weight.
        let v = call(
            &mut a,
            "observe_events",
            json!({ "scene": "scene.json", "seed": 1, "ticks": 130, "kind": "anim_event", "limit": 200 }),
        );
        let runner: Vec<&Value> = v["events"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|e| e["entity"] == 4)
            .collect();
        assert!(runner.iter().any(|e| e["detail"]["clip"] == "Walking_A"), "{v}");
        assert!(runner.iter().any(|e| e["detail"]["clip"] == "Running_A"), "{v}");
        for e in runner {
            let w = e["detail"]["weight"].as_f64().unwrap();
            assert!(w > 0.0 && w < 1.0, "{e}");
        }
        // The clip listing shows the marks.
        let clips = call(&mut a, "anim_clips", json!({ "asset": "assets/knight.glb" }));
        let walk = clips["clips"]
            .as_array()
            .unwrap()
            .iter()
            .find(|c| c["name"] == "Walking_A")
            .unwrap();
        assert_eq!(walk["events"][1][0], "footstep_r", "{walk}");
        assert!(
            (walk["events"][1][1].as_f64().unwrap() - 0.8).abs() < 1e-6,
            "{walk}"
        );
        std::fs::remove_dir_all(&dir).ok();
    }
}

/// A copy of the stride example in its own folder, for saves and broken files.
fn stride_project(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("sproutyard-stride-{tag}-{}", std::process::id()));
    for sub in ["assets", "scripts"] {
        std::fs::create_dir_all(dir.join(sub)).unwrap();
    }
    for f in [
        "assets/puppet-stride.glb",
        "assets/puppet-stride.animevents.json",
        "scripts/stepper.ts",
        "puppet-stride.scene.json",
    ] {
        std::fs::copy(repo().join("examples").join(f), dir.join(f)).unwrap();
    }
    dir
}

#[test]
fn clip_events_and_root_motion_survive_save_and_restore() {
    let mut a = agent();
    let uninterrupted = hash(&call(
        &mut a,
        "scene_run",
        json!({ "scene": STRIDE_SCENE, "seed": 1, "ticks": 600 }),
    ));
    // After 30 ticks: entity 4's right footstep fired on tick 29 and its script has not had
    // it yet, so the saved state must carry it.
    let s = call(
        &mut a,
        "session_start",
        json!({ "scene": STRIDE_SCENE, "seed": 1, "ticks": 30 }),
    );
    let id = s["session"].as_str().unwrap().to_string();
    call(
        &mut a,
        "session_snapshot",
        json!({ "session": id, "name": "step" }),
    );
    for round in 0..2 {
        if round > 0 {
            call(
                &mut a,
                "session_restore",
                json!({ "session": id, "snapshot": "step" }),
            );
        }
        let h = hash(&call(
            &mut a,
            "session_step",
            json!({ "session": id, "ticks": 570 }),
        ));
        assert_eq!(h, uninterrupted, "round {round} diverged");
    }
    let dir = stride_project("save");
    let mut b = Agent::new(&dir, false);
    let s = call(
        &mut b,
        "session_start",
        json!({ "scene": "puppet-stride.scene.json", "seed": 1, "ticks": 30 }),
    );
    let sid = s["session"].as_str().unwrap().to_string();
    call(&mut b, "save_write", json!({ "session": sid, "slot": "step" }));
    call(&mut b, "session_step", json!({ "session": sid, "ticks": 50 }));
    call(&mut b, "save_load", json!({ "session": sid, "slot": "step" }));
    let h = hash(&call(
        &mut b,
        "session_step",
        json!({ "session": sid, "ticks": 570 }),
    ));
    assert_eq!(h, uninterrupted, "run after a save load diverged");
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn root_motion_as_a_move_intent_leaves_the_placement_to_the_controller() {
    let dir = stride_project("intent");
    let path = dir.join("puppet-stride.scene.json");
    let mut scene: Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    let e = ik_entity(&mut scene, 4);
    e["components"]["RootMotion"]["mode"] = json!("MoveIntent");
    std::fs::write(&path, scene.to_string()).unwrap();
    let mut a = Agent::new(&dir, false);
    let e = call(
        &mut a,
        "observe_entity",
        json!({ "scene": "puppet-stride.scene.json", "seed": 1, "ticks": 100, "id": 4 }),
    );
    let c = &e["components"];
    // Nothing moves the entity here; the intent carries the walk's 1.2 m/s along +x.
    assert_eq!(c["Transform"]["translation"]["x"], -3.0, "{e}");
    let v = &c["MoveIntent"]["velocity"];
    assert!((v["x"].as_f64().unwrap() - 1.2).abs() < 1e-3, "{e}");
    assert!(v["z"].as_f64().unwrap().abs() < 1e-4, "{e}");
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn a_missing_root_bone_or_a_bad_events_file_is_refused_with_its_name() {
    let dir = stride_project("refuse");
    let path = dir.join("puppet-stride.scene.json");
    let text = std::fs::read_to_string(&path).unwrap();
    let mut scene: Value = serde_json::from_str(&text).unwrap();
    ik_entity(&mut scene, 5)["components"]["RootMotion"]["bone"] = json!("pelvis");
    std::fs::write(&path, scene.to_string()).unwrap();
    let mut a = Agent::new(&dir, false);
    let err = a
        .call(
            "scene_run",
            json!({ "scene": "puppet-stride.scene.json", "seed": 1, "ticks": 1 }),
        )
        .unwrap_err();
    let d = &err.0[0];
    assert_eq!((d.code, d.entity), ("anim.root_bone", Some(5)), "{err}");
    assert!(d.message.contains("pelvis"), "{err}");
    std::fs::write(&path, &text).unwrap();
    // A mark on a clip the model lacks, and one past the clip's end.
    let marks = dir.join("assets/puppet-stride.animevents.json");
    std::fs::write(
        &marks,
        r#"{"format":"sproutyard.animevents","version":1,"clips":{"run":[{"name":"a","time":0}],"walk":[{"name":"b","time":2.5}]}}"#,
    )
    .unwrap();
    let err = a
        .call(
            "scene_run",
            json!({ "scene": "puppet-stride.scene.json", "seed": 1, "ticks": 1 }),
        )
        .unwrap_err();
    assert_eq!(err.0.len(), 2, "{err}");
    for d in &err.0 {
        assert_eq!(d.code, "anim.events", "{err}");
        assert_eq!(
            d.file.as_deref(),
            Some("assets/puppet-stride.animevents.json"),
            "{err}"
        );
    }
    assert!(err.0[0].message.contains("`run`"), "{err}");
    assert!(err.0[1].message.contains("past the end"), "{err}");
    let v = call(&mut a, "project_validate", json!({}));
    assert_eq!(v["ok"], false, "{v}");
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn puppet_stride_renders_three_walkers_and_matches_the_reference() {
    let Some(gpu) = gpu() else { return };
    let scene = repo().join(STRIDE_SCENE);
    let size = (320, 180);
    let (posed, _) = render(&gpu, &scene, 75, size);
    let (again, _) = render(&gpu, &scene, 75, size);
    assert!(posed == again, "two renders differ");
    let reference = repo().join("examples/reference/puppet-stride.png");
    if std::env::var("SPROUTYARD_UPDATE_REFERENCES").as_deref() == Ok("1") {
        std::fs::write(&reference, encode_png(size.0, size.1, &posed)).unwrap();
    }
    let expected = decode_png(&std::fs::read(&reference).unwrap()).unwrap();
    let d = diff(&posed, &expected.rgba, REFERENCE_THRESHOLD);
    assert!(within_reference_tolerance(&d), "puppet-stride.png: {d:?}");
}

// ---- Reaching and looking: inverse kinematics (ANI-4) ----
//
// `examples/knight-ik.scene.json` (built by `examples/knight-ik.ops.json`): four idling
// knights with `AnimIk`. Entity 8 stands on a 14 degree slope and entity 9 with one foot on
// a 0.18 step, both with `Foot` chains and sinking hips; entity 10 reaches for the red ball
// (entity 6) with its left hand and looks at it; entity 11 reaches for the blue ball
// (entity 7), out of reach, and looks at a point behind it, limited to 60 degrees.

const IK_SCENE: &str = "examples/knight-ik.scene.json";

/// State hash after 120 ticks, seed 1. A change here changes simulation results.
const IK_HASH_120: &str = "5f8cb2a154321bf42a27861d748fb552ef9cc5ba7b4657596fc90fab77f3c844";

fn ik_nodes(a: &mut Agent, scene: &str, ticks: u64, id: u64, nodes: &[&str]) -> Vec<[f64; 3]> {
    let r = call(
        a,
        "anim_pose",
        json!({ "scene": scene, "seed": 1, "ticks": ticks, "id": id, "nodes": nodes }),
    );
    r["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|n| {
            let p = &n["position"];
            [0, 1, 2].map(|k| p[k].as_f64().unwrap())
        })
        .collect()
}

fn ik_rotation(a: &mut Agent, scene: &str, ticks: u64, id: u64, node: &str) -> [f64; 4] {
    let r = call(
        a,
        "anim_pose",
        json!({ "scene": scene, "seed": 1, "ticks": ticks, "id": id, "nodes": [node] }),
    );
    let q = &r["nodes"][0]["rotation"];
    [0, 1, 2, 3].map(|k| q[k].as_f64().unwrap())
}

fn sub3(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

fn len3(a: [f64; 3]) -> f64 {
    (a[0] * a[0] + a[1] * a[1] + a[2] * a[2]).sqrt()
}

fn unit3(a: [f64; 3]) -> [f64; 3] {
    let l = len3(a);
    [a[0] / l, a[1] / l, a[2] / l]
}

fn dot3(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

/// The direction a node's own +Z axis points in the world.
fn forward(q: [f64; 4]) -> [f64; 3] {
    let [x, y, z, w] = q;
    [
        2.0 * (x * z + w * y),
        2.0 * (y * z - w * x),
        1.0 - 2.0 * (x * x + y * y),
    ]
}

/// The scene in a temporary project with `edit` applied to its JSON.
fn ik_variant(tag: &str, edit: impl Fn(&mut Value)) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("sproutyard-ik-{tag}-{}", std::process::id()));
    std::fs::create_dir_all(dir.join("assets")).unwrap();
    std::fs::copy(
        repo().join("examples/assets/knight.glb"),
        dir.join("assets/knight.glb"),
    )
    .unwrap();
    let mut scene: Value =
        serde_json::from_str(&std::fs::read_to_string(repo().join(IK_SCENE)).unwrap()).unwrap();
    edit(&mut scene);
    std::fs::write(dir.join("scene.json"), scene.to_string()).unwrap();
    dir
}

fn ik_entity(scene: &mut Value, id: u64) -> &mut Value {
    scene["entities"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|e| e["id"] == id)
        .unwrap()
}

#[test]
fn knight_ik_scene_gives_the_same_hash_twice_and_matches_the_recorded_hash() {
    let mut a = agent();
    let mut run = || {
        hash(&call(
            &mut a,
            "scene_run",
            json!({ "scene": IK_SCENE, "seed": 1, "ticks": 120 }),
        ))
    };
    let first = run();
    assert_eq!(first, run(), "two runs differ");
    assert_eq!(first, IK_HASH_120, "hash changed");
}

#[test]
fn knight_ik_hand_reaches_a_ball_in_reach_and_points_at_one_out_of_reach() {
    let mut a = agent();
    let arm_l = ["upperarm.l", "lowerarm.l", "hand.l"];
    let arm_r = ["upperarm.r", "lowerarm.r", "hand.r"];
    for ticks in [0, 30, 77, 150] {
        // In reach: the hand on the red ball, within 1 cm, while the clip breathes.
        let hand = ik_nodes(&mut a, IK_SCENE, ticks, 10, &arm_l)[2];
        let miss = len3(sub3(hand, [1.3, 0.95, 0.45]));
        assert!(miss < 0.01, "tick {ticks}: the hand is {miss} m from the ball");
        // Out of reach: shoulder, elbow and hand on one straight line toward the blue ball.
        let p = ik_nodes(&mut a, IK_SCENE, ticks, 11, &arm_r);
        let want = unit3(sub3([2.2, 2.1, 0.2], p[0]));
        let upper = unit3(sub3(p[1], p[0]));
        let lower = unit3(sub3(p[2], p[1]));
        assert!(
            dot3(upper, want) > 0.9999,
            "tick {ticks}: upper arm {upper:?} vs {want:?}"
        );
        assert!(
            dot3(lower, want) > 0.9999,
            "tick {ticks}: forearm {lower:?} vs {want:?}"
        );
    }
}

#[test]
fn knight_ik_look_stays_inside_its_limit() {
    let mut a = agent();
    // The same knight with its look chain at weight 0 shows where the clip points the head.
    let free = ik_variant("look", |s| {
        ik_entity(s, 11)["components"]["AnimIk"]["chains"][1]["weight"] = json!(0.0);
    });
    let mut b = Agent::new(&free, false);
    for ticks in [0, 45, 120] {
        let clip = forward(ik_rotation(&mut b, "scene.json", ticks, 11, "head"));
        let head = forward(ik_rotation(&mut a, IK_SCENE, ticks, 11, "head"));
        let angle = dot3(clip, head).clamp(-1.0, 1.0).acos().to_degrees();
        // The target is behind the knight, outside the cone: the head stops on its edge.
        assert!((angle - 60.0).abs() < 0.1, "tick {ticks}: turned {angle} degrees");
        assert!(
            head[2] < clip[2],
            "tick {ticks}: the head turned away from the target"
        );
    }
    let _ = std::fs::remove_dir_all(free);
}

#[test]
fn knight_ik_feet_rest_on_the_slope_and_on_the_step() {
    let mut a = agent();
    // Without AnimIk the clip puts each foot a height above the ground it was made on.
    let plain = ik_variant("feet", |s| {
        for id in [8, 9] {
            ik_entity(s, id)["components"]
                .as_object_mut()
                .unwrap()
                .remove("AnimIk");
        }
    });
    let mut b = Agent::new(&plain, false);
    let slope = |x: f64| 0.25 + (x + 2.7) * 14f64.to_radians().tan();
    let step = |x: f64| if x < -0.92 { 0.18 } else { 0.0 };
    for ticks in [1, 60, 150] {
        for (id, root_y, ground) in [(8u64, 0.25, &slope as &dyn Fn(f64) -> f64), (9, 0.18, &step)] {
            let feet = ik_nodes(&mut a, IK_SCENE, ticks, id, &["foot.l", "foot.r"]);
            let clip = ik_nodes(&mut b, "scene.json", ticks, id, &["foot.l", "foot.r"]);
            for k in 0..2 {
                let height = clip[k][1] - root_y;
                let want = ground(feet[k][0]) + height;
                assert!(
                    (feet[k][1] - want).abs() < 0.005,
                    "tick {ticks} entity {id} foot {k}: {} vs {want}",
                    feet[k][1]
                );
            }
        }
    }
    let _ = std::fs::remove_dir_all(plain);
}

#[test]
fn knight_ik_chain_naming_a_missing_bone_is_refused() {
    let dir = ik_variant("refuse", |s| {
        ik_entity(s, 10)["components"]["AnimIk"]["chains"][1]["bones"][1] = json!("elbow.l");
    });
    let mut a = Agent::new(&dir, false);
    let err = a
        .call(
            "scene_run",
            json!({ "scene": "scene.json", "seed": 1, "ticks": 1 }),
        )
        .unwrap_err();
    let d = &err.0[0];
    assert_eq!(d.code, "anim.ik_chain", "{err}");
    assert_eq!(d.entity, Some(10));
    assert_eq!(d.field.as_deref(), Some("chains/1/bones"));
    assert!(d.message.contains("elbow.l"), "{err}");
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn knight_ik_renders_feet_on_the_slope_and_step_and_matches_the_reference() {
    let Some(gpu) = gpu() else { return };
    let scene = repo().join(IK_SCENE);
    let size = (320, 180);
    let (posed, _) = render(&gpu, &scene, 30, size);
    let (again, _) = render(&gpu, &scene, 30, size);
    assert!(posed == again, "two renders differ");
    let reference = repo().join("examples/reference/knight-ik.png");
    if std::env::var("SPROUTYARD_UPDATE_REFERENCES").as_deref() == Ok("1") {
        std::fs::write(&reference, encode_png(size.0, size.1, &posed)).unwrap();
    }
    let expected = decode_png(&std::fs::read(&reference).unwrap()).unwrap();
    let d = diff(&posed, &expected.rgba, REFERENCE_THRESHOLD);
    assert!(within_reference_tolerance(&d), "knight-ik.png: {d:?}");
}

/// Package ANI-11 (decision 0763): the round-world scale crowd drawn, 2,000 rows 40 degrees
/// from the pole of a 1.3 km world, seen from a hill and from high above. Far rows draw as
/// image cards standing on the way out from the planet's centre; the same frame with the far
/// mesh (what a bake without cards draws) is over 4.3 million triangles.
#[test]
fn a_round_world_crowd_draws_far_rows_as_cards_from_the_ground_and_from_above() {
    let Some(gpu) = gpu() else { return };
    let dir = crowd_project("round");
    std::fs::create_dir_all(dir.join("round-world-scale")).unwrap();
    let text =
        std::fs::read_to_string(repo().join("examples/round-world-scale/crowd-cards.scene.json")).unwrap();
    let scene: Value = serde_json::from_str(&text).unwrap();
    let size = (480, 270);
    for (name, keep, drop) in [("ground", 5, 3), ("above", 3, 5)] {
        let mut views = Vec::new();
        for far_mesh in [false, true] {
            let mut s = scene.clone();
            let list = s["entities"].as_array_mut().unwrap();
            list.retain(|e| e["id"] != drop);
            if far_mesh {
                for e in list.iter_mut().filter(|e| e["id"] == 20) {
                    e["components"]["CrowdFarMesh"] = json!({});
                }
            }
            let path = dir.join(format!("round-world-scale/{name}-{far_mesh}.scene.json"));
            std::fs::write(&path, serde_json::to_string_pretty(&s).unwrap()).unwrap();
            views.push(render(&gpu, &path, 600, size));
        }
        let (cards, a) = &views[0];
        let (_, b) = &views[1];
        println!("{name} (camera {keep}): cards {a:?}, far mesh {b:?}");
        // Under a tenth of the far mesh's frame, which is over the 3.9 million triangles the
        // spike counted (measured numbers are in the round-worlds roadmap page).
        assert!(
            a.triangles * 10 < b.triangles && b.triangles > 3_900_000,
            "{name}: {a:?} {b:?}"
        );
        let reference = repo().join(format!("examples/reference/round-crowd-cards-{name}.png"));
        if std::env::var("SPROUTYARD_UPDATE_REFERENCES").as_deref() == Ok("1") {
            std::fs::write(&reference, encode_png(size.0, size.1, cards)).unwrap();
        }
        let expected = decode_png(&std::fs::read(&reference).unwrap()).unwrap();
        let d = diff(cards, &expected.rgba, REFERENCE_THRESHOLD);
        assert!(
            within_reference_tolerance(&d),
            "round-crowd-cards-{name}.png: {d:?}"
        );
    }
}

// ---- Per-copy looks (package ANI-12, decisions 0824 and 0825) ----

/// What the look tests give the knight crowd: the body and cape take the second colour, hide
/// bit 0 hides the helmet and bit 1 the shield, and two patches may go on the half of the
/// texture the model's coordinates use.
fn knight_looks() -> Value {
    json!({ "second_parts": ["Knight_Body", "Knight_Cape", "Knight_ArmLeft", "Knight_ArmRight"],
        "hide_parts": ["Knight_Helmet", "Round_Shield"],
        "patches": "assets/patches.png", "patch_count": 2,
        "places": [{ "u": 0.0, "v": 0.0, "width": 1.0, "height": 0.5 }] })
}

/// [`knight_looks`] as the component.
fn knight_looks_component() -> engine_core::spatial::CrowdLooks {
    let names = |v: &[&str]| v.iter().map(|n| n.to_string()).collect();
    engine_core::spatial::CrowdLooks {
        second_parts: names(&["Knight_Body", "Knight_Cape", "Knight_ArmLeft", "Knight_ArmRight"]),
        hide_parts: names(&["Knight_Helmet", "Round_Shield"]),
        patches: "assets/patches.png".into(),
        patch_count: 2,
        places: vec![engine_core::spatial::CrowdPatchPlace {
            u: 0.0,
            v: 0.0,
            width: 1.0,
            height: 0.5,
        }],
    }
}

/// Writes a strip of two 8x8 patches into `dir/assets`: red and white stripes, then blue with
/// a clear border.
fn write_patches(dir: &Path) {
    let (w, h) = (16u32, 8u32);
    let mut rgba = Vec::with_capacity((w * h * 4) as usize);
    for y in 0..h {
        for x in 0..w {
            let px = if x < 8 {
                if y % 2 == 0 {
                    [230, 30, 30, 255]
                } else {
                    [255, 255, 255, 255]
                }
            } else if (1..7).contains(&(x - 8)) && (1..7).contains(&y) {
                [30, 60, 230, 255]
            } else {
                [0, 0, 0, 0]
            };
            rgba.extend_from_slice(&px);
        }
    }
    std::fs::write(dir.join("assets/patches.png"), encode_png(w, h, &rgba)).unwrap();
}

/// Copy `i`'s look: one of six second colours at full strength, every seventh half faded, a
/// patch on two of three, the helmet off one in four and the shield off one in five.
fn look_of(i: usize, copy: &mut engine_core::spatial::CrowdCopy) {
    let colors = [
        (0.9, 0.2, 0.2),
        (0.2, 0.8, 0.3),
        (0.2, 0.3, 0.9),
        (0.9, 0.8, 0.2),
        (0.7, 0.2, 0.8),
        (0.2, 0.8, 0.8),
    ];
    let (r, g, b) = colors[i % colors.len()];
    copy.second = engine_core::spatial::Color { r, g, b, a: 1.0 };
    copy.faded = if i.is_multiple_of(7) { 0.5 } else { 0.0 };
    copy.patch = (i % 3) as u32;
    copy.patch_place = 0;
    copy.hide = u32::from(i.is_multiple_of(4)) | u32::from(i.is_multiple_of(5)) << 1;
}

/// Renders `scene` after `ticks` with `edit` applied to the extracted frame.
fn render_edited(
    gpu: &Gpu,
    scene: &Path,
    ticks: u64,
    size: (u32, u32),
    edit: impl FnOnce(&mut engine_render::FrameData),
) -> (Vec<u8>, engine_render::RenderStats) {
    let mut sim = engine::load_file(scene, "animation", 1).unwrap();
    sim.run(ticks);
    let mut frame = extract(&sim.world);
    edit(&mut frame);
    let dir = scene.parent().unwrap().to_path_buf();
    let mut off = Offscreen::new(gpu, size.0, size.1, 4, dir);
    let stats = off.render(gpu, &frame, None).unwrap();
    (off.read_pixels(gpu).unwrap(), stats)
}

/// 1,000 knights in 40 rows of 25 from 3 m to 120 m away, with `CrowdLooks` when `looks`.
fn looks_crowd_scene(dir: &Path, looks: bool) -> PathBuf {
    let at = |x: f64, y: f64, z: f64| json!({ "x": x, "y": y, "z": z });
    let place = |t: Value| {
        json!({ "translation": t, "rotation": { "x": 0, "y": 0, "z": 0, "w": 1 },
        "scale": { "x": 1, "y": 1, "z": 1 } })
    };
    let mut copies = Vec::new();
    for row in 0..40 {
        for col in 0..25 {
            let i = row * 25 + col;
            copies.push(
                json!({ "position": at(-18.0 + 1.5 * col as f64, 0.0, -3.0 - 3.0 * row as f64),
                "yaw_degrees": (i * 47 % 360) as f64, "scale": 1.0, "clip": ([6, 7, 2][i % 3]),
                "phase": (i * 13 % 100) as f64 / 100.0, "speed": 1.0,
                "tint": { "r": 1.0, "g": 1.0, "b": 1.0, "a": 1.0 }, "blend_clip": 0, "blend": 0.0 }),
            );
        }
    }
    let mut crowd = json!({ "CrowdDraw": { "bake": "assets/knight.crowd", "near": 8.0, "mid": 25.0,
        "far": 0.0, "shadows": false, "copies": copies } });
    if looks {
        crowd["CrowdLooks"] = knight_looks();
    }
    let scene = json!({ "format": "marionette.scene", "version": 1,
        "resources": { "AmbientLight": { "color": { "r": 0.6, "g": 0.7, "b": 1.0, "a": 1.0 }, "intensity": 0.35 } },
        "entities": [
            { "id": 1, "name": "camera", "components": {
                "Camera": { "clear_color": { "r": 0.55, "g": 0.68, "b": 0.85, "a": 1.0 },
                    "projection": { "Perspective": { "far": 300.0, "fov_y_degrees": 50.0, "near": 0.1 } } },
                "LookAt": { "target": at(0.0, 0.0, -30.0), "up": at(0.0, 1.0, 0.0) },
                "Transform": place(at(0.0, 6.0, 4.0)) } },
            { "id": 2, "name": "sun", "components": { "DirectionalLight": {
                "color": { "r": 1.0, "g": 0.96, "b": 0.9, "a": 1.0 },
                "direction": at(-0.5, -1.0, -0.6), "illuminance": 1.1 } } },
            { "id": 3, "name": "crowd", "components": crowd }
        ] });
    let path = dir.join(format!("looks-{looks}.scene.json"));
    std::fs::write(&path, serde_json::to_string_pretty(&scene).unwrap()).unwrap();
    path
}

/// Package ANI-12: 1,000 copies of one bake, each with its own second colour, fade, patch and
/// hidden parts, draw in exactly the draws and instances of the same crowd without looks.
#[test]
fn a_thousand_copies_with_their_own_looks_draw_in_the_same_draws() {
    let Some(gpu) = gpu() else { return };
    let dir = crowd_project("looks");
    write_patches(&dir);
    let size = (480, 270);
    let (plain, a) = render(&gpu, &looks_crowd_scene(&dir, false), 10, size);
    // The looks component alone, with every copy plain: the same image.
    let (unused, _) = render(&gpu, &looks_crowd_scene(&dir, true), 10, size);
    let d = diff(&plain, &unused, REFERENCE_THRESHOLD);
    assert!(d.over_threshold == 0.0, "looks with plain copies: {d:?}");
    let scene = looks_crowd_scene(&dir, true);
    let dress = |frame: &mut engine_render::FrameData| {
        for (i, copy) in frame.crowds[0].copies.iter_mut().enumerate() {
            look_of(i, copy);
        }
    };
    let (looked, b) = render_edited(&gpu, &scene, 10, size, dress);
    let (again, _) = render_edited(&gpu, &scene, 10, size, dress);
    assert!(looked == again, "two renders differ");
    println!("plain {a:?}\nwith looks {b:?}");
    assert_eq!(
        (a.instances, a.draw_calls),
        (b.instances, b.draw_calls),
        "looks add no draw or instance"
    );
    assert!(a.instances >= 1000, "{a:?}");
    let d = diff(&plain, &looked, REFERENCE_THRESHOLD);
    println!("looks against plain: {d:?}");
    assert!(d.over_threshold > 0.05, "the looks show: {d:?}");
    let reference = repo().join("examples/reference/knight-crowd-looks.png");
    if std::env::var("SPROUTYARD_UPDATE_REFERENCES").as_deref() == Ok("1") {
        std::fs::write(&reference, encode_png(size.0, size.1, &looked)).unwrap();
    }
    let expected = decode_png(&std::fs::read(&reference).unwrap()).unwrap();
    let d = diff(&looked, &expected.rgba, REFERENCE_THRESHOLD);
    assert!(within_reference_tolerance(&d), "knight-crowd-looks.png: {d:?}");
}

/// Package ANI-12: one copy with a red second colour, seen near, mid and far (as a card and as
/// the far mesh). Each level changes the same parts the same way: the card with the look is as
/// close to the far mesh with it as the plain card is to the plain far mesh.
#[test]
fn a_copy_look_agrees_at_near_mid_and_far() {
    let Some(gpu) = gpu() else { return };
    let dir = crowd_project("looks-levels");
    write_patches(&dir);
    let red = |frame: &mut engine_render::FrameData| {
        frame.crowds[0].looks = Some(knight_looks_component());
        let copy = &mut frame.crowds[0].copies[0];
        copy.second = engine_core::spatial::Color {
            r: 0.9,
            g: 0.15,
            b: 0.1,
            a: 1.0,
        };
    };
    let shot = |distance: f64, far_mesh: bool, look: bool| {
        let path = crowd_shot_scene(&dir, distance, (8.0, 25.0), far_mesh);
        if look {
            render_edited(&gpu, &path, 10, (160, 160), red).0
        } else {
            render(&gpu, &path, 10, (160, 160)).0
        }
    };
    for (name, distance) in [("near", 4.0), ("mid", 16.0), ("far", 60.0)] {
        let plain = shot(distance, false, false);
        let looked = shot(distance, false, true);
        let d = diff(&plain, &looked, REFERENCE_THRESHOLD);
        println!("{name}: look against plain {d:?}");
        assert!(d.over_threshold > 0.02, "{name}: the look shows: {d:?}");
        let reference = repo().join(format!("examples/reference/knight-crowd-looks-{name}.png"));
        if std::env::var("SPROUTYARD_UPDATE_REFERENCES").as_deref() == Ok("1") {
            std::fs::write(&reference, encode_png(160, 160, &looked)).unwrap();
        }
        let expected = decode_png(&std::fs::read(&reference).unwrap()).unwrap();
        let d = diff(&looked, &expected.rgba, REFERENCE_THRESHOLD);
        assert!(
            within_reference_tolerance(&d),
            "knight-crowd-looks-{name}.png: {d:?}"
        );
        if name == "near" {
            // A patch on the same copy: near and mid copies wear it, cards leave it out.
            let path = crowd_shot_scene(&dir, distance, (8.0, 25.0), false);
            let patched = render_edited(&gpu, &path, 10, (160, 160), |frame| {
                red(frame);
                frame.crowds[0].copies[0].patch = 1;
            })
            .0;
            let d = diff(&looked, &patched, REFERENCE_THRESHOLD);
            println!("near: patch against none {d:?}");
            assert!(d.over_threshold > 0.005, "the patch shows: {d:?}");
        }
        if name == "far" {
            let plain_mesh = shot(distance, true, false);
            let looked_mesh = shot(distance, true, true);
            let p = diff(&plain, &plain_mesh, REFERENCE_THRESHOLD);
            let l = diff(&looked, &looked_mesh, REFERENCE_THRESHOLD);
            println!("card against far mesh: plain {p:?}, with the look {l:?}");
            assert!(
                l.over_threshold < p.over_threshold + 0.03 && l.mean < p.mean + 2.0,
                "plain {p:?}, look {l:?}"
            );
        }
    }
}

// ---- Crowd copies lying down (decision 0953) ----

/// Writes `assets/{name}.glb`: the knight without its weapons and shields, and one clip more,
/// `Lying`: its idle, laid on its back with the head toward -Z, `along` metres of it past the
/// copy's position. Bakes it standing, walking and, with `along`, lying (clips 0, 1 and 2);
/// returns what the bake says of its cards.
fn lying_knight(dir: &Path, name: &str, along: Option<f32>) -> Value {
    let glb = std::fs::read(repo().join("examples/assets/knight.glb")).unwrap();
    let word = |at: usize| u32::from_le_bytes(glb[at..at + 4].try_into().unwrap()) as usize;
    let json_len = word(12);
    let mut doc: Value = serde_json::from_slice(&glb[20..20 + json_len]).unwrap();
    let mut bin = glb[28 + json_len..28 + json_len + word(20 + json_len)].to_vec();
    // One key per value: held for the whole clip.
    let (s, c) = (-std::f32::consts::FRAC_PI_4).sin_cos();
    let mut held = |values: &[f32], kind: &str| {
        let at = bin.len();
        bin.extend(values.iter().flat_map(|v| v.to_le_bytes()));
        let views = doc["bufferViews"].as_array_mut().unwrap();
        views.push(json!({ "buffer": 0, "byteOffset": at, "byteLength": 4 * values.len() }));
        let view = views.len() - 1;
        let accessors = doc["accessors"].as_array_mut().unwrap();
        let mut a = json!({ "bufferView": view, "componentType": 5126, "count": 1, "type": kind });
        if kind == "SCALAR" {
            a["min"] = json!(values);
            a["max"] = json!(values);
        }
        accessors.push(a);
        accessors.len() - 1
    };
    let time = held(&[0.0], "SCALAR");
    let turn = held(&[s, 0.0, 0.0, c], "VEC4");
    let place = held(&[0.0, 0.3, along.unwrap_or(0.0)], "VEC3");
    let nodes = doc["nodes"].as_array_mut().unwrap();
    for n in nodes.iter_mut() {
        let of = n["name"].as_str().unwrap_or_default();
        if of.contains("Sword") || of.contains("Shield") {
            n.as_object_mut().unwrap().remove("mesh");
        }
    }
    let root = nodes.iter().position(|n| n["name"] == "root").unwrap();
    let clips = doc["animations"].as_array_mut().unwrap();
    let mut lying = clips.iter().find(|a| a["name"] == "Idle").unwrap().clone();
    lying["name"] = json!("Lying");
    let samplers = lying["samplers"].as_array_mut().unwrap();
    let first = samplers.len();
    for output in [turn, place] {
        samplers.push(json!({ "input": time, "output": output }));
    }
    let channels = lying["channels"].as_array_mut().unwrap();
    channels.retain(|c| c["target"]["node"] != root);
    for (k, path) in ["rotation", "translation"].iter().enumerate() {
        channels.push(json!({ "sampler": first + k, "target": { "node": root, "path": path } }));
    }
    clips.push(lying);
    doc["buffers"][0]["byteLength"] = json!(bin.len());
    let mut text = serde_json::to_vec(&doc).unwrap();
    while !text.len().is_multiple_of(4) {
        text.push(b' ');
    }
    let mut out = Vec::new();
    let put = |v: usize| (v as u32).to_le_bytes();
    out.extend(b"glTF");
    out.extend(put(2));
    out.extend(put(28 + text.len() + bin.len()));
    out.extend(put(text.len()));
    out.extend(b"JSON");
    out.extend(&text);
    out.extend(put(bin.len()));
    out.extend(b"BIN\0");
    out.extend(&bin);
    std::fs::write(dir.join(format!("assets/{name}.glb")), out).unwrap();
    let mut clips = vec!["Idle", "Walking_A"];
    if along.is_some() {
        clips.push("Lying");
    }
    let mut a = Agent::new(dir.to_path_buf(), false);
    let r = call(
        &mut a,
        "anim_bake_crowd",
        json!({ "asset": format!("assets/{name}.glb"),
            "clips": clips }),
    );
    r["cards"].clone()
}

/// Rewrites a crowd scene to draw from the bake `middle` of [`lying_knight`], its copies
/// standing and walking, or with `lying` two of three in the lying clip (the only copy too).
fn lay_down(path: &Path, lying: bool) -> PathBuf {
    let mut scene: Value = serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
    let draw = &mut scene["entities"][2]["components"]["CrowdDraw"];
    draw["bake"] = json!("assets/middle.crowd");
    for (i, c) in draw["copies"].as_array_mut().unwrap().iter_mut().enumerate() {
        c["clip"] = json!(if lying && i % 3 != 2 { 2 } else { i % 2 });
    }
    let stem = path.file_name().unwrap().to_string_lossy().into_owned();
    let out = path.with_file_name(format!("{lying}-{stem}"));
    std::fs::write(&out, serde_json::to_string(&scene).unwrap()).unwrap();
    out
}

/// Where the pixels that differ from the sky lie: width and height of their box.
fn extent(img: &[u8], (w, h): (u32, u32)) -> (u32, u32) {
    let sky = &img[..4];
    let (mut lo, mut hi) = ([u32::MAX; 2], [0; 2]);
    for y in 0..h {
        for x in 0..w {
            let at = ((y * w + x) * 4) as usize;
            if img[at..at + 3].iter().zip(sky).any(|(a, b)| a.abs_diff(*b) > 24) {
                lo = [lo[0].min(x), lo[1].min(y)];
                hi = [hi[0].max(x + 1), hi[1].max(y + 1)];
            }
        }
    }
    (hi[0].saturating_sub(lo[0]), hi[1].saturating_sub(lo[1]))
}

/// A copy in a lying clip lies at every level, and a far crowd of which two in three lie draws
/// as cards that look like its far meshes. The clip makes every card of the bake wider: laid
/// with its middle on the copy's position, as the skill says, the cards stay sharper than laid
/// from the feet.
#[test]
fn lying_copies_draw_near_mid_and_as_far_cards() {
    let Some(gpu) = gpu() else { return };
    let dir = crowd_project("lying");
    let cards = lying_knight(&dir, "middle", Some(1.0));
    let from_feet = lying_knight(&dir, "feet", Some(0.0));
    let without = lying_knight(&dir, "upright", None);
    println!("cards {cards}\nlaid from the feet {from_feet}\nwithout the clip {without}");
    let [tall, feet_tall, before] = [&cards, &from_feet, &without].map(|c| c["cell"][1].as_u64().unwrap());
    assert!(tall == before && feet_tall < tall, "{tall} {feet_tall} {before}");
    let size = (160, 160);
    for (name, distance) in [("near", 6.0), ("mid", 16.0), ("far", 60.0)] {
        let path = crowd_shot_scene(&dir, distance, (8.0, 25.0), false);
        let (up, _) = render(&gpu, &lay_down(&path, false), 10, size);
        let (down, _) = render(&gpu, &lay_down(&path, true), 10, size);
        let (stands, lies) = (extent(&up, size), extent(&down, size));
        println!("{name}: standing {stands:?}, lying {lies:?}");
        assert!(
            stands.1 > stands.0 && lies.1 * 3 < stands.1 * 2,
            "{name}: {stands:?} {lies:?}"
        );
    }
    let size = (320, 180);
    let eye = [0.0, 30.0, -12.0];
    let (cards, stats) = render(
        &gpu,
        &lay_down(&far_crowd_scene_from(&dir, false, eye), true),
        10,
        size,
    );
    let (meshes, _) = render(
        &gpu,
        &lay_down(&far_crowd_scene_from(&dir, true, eye), true),
        10,
        size,
    );
    assert_eq!((stats.instances, stats.draw_calls), (168, 1), "{stats:?}");
    let d = diff(&cards, &meshes, REFERENCE_THRESHOLD);
    // Held as the standing crowd from the same hill is
    // (`far_crowd_cards_seen_from_above_look_like_the_far_meshes`).
    println!("cards against far meshes: {d:?}");
    assert!(d.over_threshold < 0.18 && d.mean < 7.5, "{d:?}");
    let reference = repo().join("examples/reference/knight-crowd-lying.png");
    if std::env::var("SPROUTYARD_UPDATE_REFERENCES").as_deref() == Ok("1") {
        std::fs::write(&reference, encode_png(size.0, size.1, &cards)).unwrap();
    }
    let expected = decode_png(&std::fs::read(&reference).unwrap()).unwrap();
    let d = diff(&cards, &expected.rgba, REFERENCE_THRESHOLD);
    assert!(within_reference_tolerance(&d), "knight-crowd-lying.png: {d:?}");
}

/// The knight baked with shape channels (package ANI-13, decision 0831), at `assets/body.crowd`.
fn body_bake(dir: &Path) -> Value {
    let mut a = Agent::new(dir.to_path_buf(), false);
    call(
        &mut a,
        "anim_bake_crowd",
        json!({ "asset": "assets/knight.glb", "out": "assets/body.crowd", "channels": [
            { "name": "legs", "kind": "length", "bones": ["upperleg.l", "upperleg.r", "lowerleg.l", "lowerleg.r"], "min": 0.6, "max": 1.6 },
            { "name": "arms", "kind": "length", "bones": ["upperarm.l", "upperarm.r", "lowerarm.l", "lowerarm.r"], "min": 0.6, "max": 1.6 },
            { "name": "girth", "kind": "girth", "bones": ["hips", "spine", "chest"], "min": 0.7, "max": 1.6 },
            { "name": "head", "kind": "size", "bones": ["head"], "min": 0.6, "max": 1.8 },
            { "name": "swell", "kind": "swell", "bones": ["chest"], "min": -1.0, "max": 1.0, "depth": 0.03 },
            { "name": "lean", "kind": "turn", "bones": ["spine"], "min": -30.0, "max": 30.0, "axis": [1.0, 0.0, 0.0] }
        ] }),
    )
}

/// 100 knights in rows from 3 m away, all near or mid copies of `assets/body.crowd`.
fn body_crowd_scene(dir: &Path) -> PathBuf {
    let at = |x: f64, y: f64, z: f64| json!({ "x": x, "y": y, "z": z });
    let place = |t: Value| {
        json!({ "translation": t, "rotation": { "x": 0, "y": 0, "z": 0, "w": 1 },
        "scale": { "x": 1, "y": 1, "z": 1 } })
    };
    let copies: Vec<Value> = (0..100)
        .map(|i| {
            let clip = [6, 7, 2][i % 3];
            json!({ "position": at(-6.75 + 1.5 * (i % 10) as f64, 0.0, -3.0 - 1.6 * (i / 10) as f64),
            "yaw_degrees": (i * 37 % 360) as f64, "scale": 1.0, "clip": clip,
            "phase": (i * 13 % 100) as f64 / 100.0, "speed": 1.0,
            "tint": { "r": 1.0, "g": 1.0, "b": 1.0, "a": 1.0 }, "blend_clip": 0, "blend": 0.0 })
        })
        .collect();
    let scene = json!({ "format": "marionette.scene", "version": 1,
        "resources": { "AmbientLight": { "color": { "r": 0.6, "g": 0.7, "b": 1.0, "a": 1.0 }, "intensity": 0.35 } },
        "entities": [
            { "id": 1, "name": "camera", "components": {
                "Camera": { "clear_color": { "r": 0.55, "g": 0.68, "b": 0.85, "a": 1.0 },
                    "projection": { "Perspective": { "far": 200.0, "fov_y_degrees": 50.0, "near": 0.1 } } },
                "LookAt": { "target": at(0.0, 0.8, -8.0), "up": at(0.0, 1.0, 0.0) },
                "Transform": place(at(0.0, 3.0, 4.0)) } },
            { "id": 2, "name": "sun", "components": { "DirectionalLight": {
                "color": { "r": 1.0, "g": 0.96, "b": 0.9, "a": 1.0 },
                "direction": at(-0.5, -1.0, -0.6), "illuminance": 1.1 } } },
            { "id": 3, "name": "crowd", "components": { "CrowdDraw": {
                "bake": "assets/body.crowd", "near": 8.0, "mid": 40.0, "far": 0.0, "shadows": false,
                "copies": copies } } }
        ] });
    let path = dir.join("bodies.scene.json");
    std::fs::write(&path, serde_json::to_string_pretty(&scene).unwrap()).unwrap();
    path
}

/// Renders the body crowd after 10 ticks; `shape` sets its bodies first.
fn render_bodies(
    gpu: &Gpu,
    scene: &Path,
    shape: impl Fn(&mut bevy_ecs::world::World),
) -> (Vec<u8>, engine_render::RenderStats) {
    let mut sim = engine::load_file(scene, "animation", 1).unwrap();
    sim.run(10);
    shape(&mut sim.world);
    let mut off = Offscreen::new(gpu, 320, 180, 4, scene.parent().unwrap().to_path_buf());
    let stats = off.render(gpu, &extract(&sim.world), None).unwrap();
    (off.read_pixels(gpu).unwrap(), stats)
}

/// Gives copy `i` body `i + 1` and fills the table with `body(i)`.
fn give_bodies(world: &mut bevy_ecs::world::World, body: impl Fn(usize) -> engine_core::spatial::Body) {
    let mut table = engine_core::spatial::BodyTable::default();
    let mut q = world.query::<&mut engine_core::spatial::CrowdDraw>();
    for mut draw in q.iter_mut(world) {
        for (i, c) in draw.copies.iter_mut().enumerate() {
            c.body = i as u32 + 1;
            table.set(i as u32 + 1, body(i)).unwrap();
        }
    }
    world.insert_resource(table);
}

#[test]
fn a_hundred_different_bodies_draw_in_the_draws_of_identical_copies() {
    let Some(gpu) = gpu() else { return };
    let dir = crowd_project("bodies");
    let baked = body_bake(&dir);
    assert_eq!(baked["body"]["channels"][5]["name"], "lean");
    assert_eq!(baked["body"]["channels"][5]["kind"], "turn");
    let scene = body_crowd_scene(&dir);
    let (plain, plain_stats) = render_bodies(&gpu, &scene, |_| {});
    // Every copy names a body that keeps the bake's own shape: the shaping pass draws them,
    // and the image is the plain one within float rounding.
    let (neutral, neutral_stats) = render_bodies(&gpu, &scene, |w| {
        give_bodies(w, |_| engine_core::spatial::Body::default())
    });
    let d = diff(&plain, &neutral, REFERENCE_THRESHOLD);
    println!("neutral bodies against no bodies: {d:?}");
    assert!(d.over_threshold < 0.001, "{d:?}");
    // A hundred different bodies: every channel set from the copy's number.
    let (shaped, shaped_stats) = render_bodies(&gpu, &scene, |w| {
        give_bodies(w, |i| {
            let mut b = engine_core::spatial::Body {
                set: 0b11_1111,
                ..Default::default()
            };
            for (c, byte) in b.channels.iter_mut().take(6).enumerate() {
                *byte = ((i * 53 + c * 97) % 256) as u8;
            }
            b
        })
    });
    let d = diff(&plain, &shaped, REFERENCE_THRESHOLD);
    println!("different bodies against no bodies: {d:?}");
    assert!(d.over_threshold > 0.02, "the bodies change the image: {d:?}");
    for s in [&neutral_stats, &shaped_stats] {
        assert_eq!(s.draw_calls, plain_stats.draw_calls, "{s:?} {plain_stats:?}");
        assert_eq!(s.instances, plain_stats.instances, "{s:?}");
    }
    let (again, _) = render_bodies(&gpu, &scene, |w| {
        give_bodies(w, |i| {
            let mut b = engine_core::spatial::Body {
                set: 0b11_1111,
                ..Default::default()
            };
            for (c, byte) in b.channels.iter_mut().take(6).enumerate() {
                *byte = ((i * 53 + c * 97) % 256) as u8;
            }
            b
        })
    });
    assert!(again == shaped, "two renders differ");
    let reference = repo().join("examples/reference/knight-bodies.png");
    if std::env::var("SPROUTYARD_UPDATE_REFERENCES").as_deref() == Ok("1") {
        std::fs::write(&reference, encode_png(320, 180, &shaped)).unwrap();
    }
    let expected = decode_png(&std::fs::read(&reference).unwrap()).unwrap();
    let d = diff(&shaped, &expected.rgba, REFERENCE_THRESHOLD);
    assert!(within_reference_tolerance(&d), "knight-bodies.png: {d:?}");
}
