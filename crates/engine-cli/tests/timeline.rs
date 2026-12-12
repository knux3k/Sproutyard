//! Timelines (decisions 0463 and 0464, roadmap ANI-7) on `examples/timeline-intro.scene.json`
//! (built by `examples/timeline-intro.ops.json`) playing `examples/timeline-intro.timeline.json`:
//! 20 seconds in which the knight idles, walks the road (a path track) and cheers, the camera
//! cuts and blends between three shots (one riding a rail path), the gate's door rises (a
//! tween track), the boss comes on (an active track), three sounds and three events fire and
//! three captions show. The contact sheet check skips without an adapter unless
//! SPROUTYARD_REQUIRE_GPU=1; SPROUTYARD_UPDATE_REFERENCES=1 rewrites
//! `examples/reference/timeline-intro.png`.

use engine_agent::{Agent, engine};
use engine_core::Sim;
use engine_core::builtin::SimClock;
use engine_core::scene::SceneId;
use engine_render::assets::decode_png;
use engine_render::compare::{REFERENCE_THRESHOLD, diff, within_reference_tolerance};
use engine_timeline::Timeline;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

const SCENE: &str = "examples/timeline-intro.scene.json";
/// Scene id of the timeline entity. Events carry the tick counter of the step that logged
/// them: the step that runs tick N (counted from 0) logs at N.
const INTRO: u64 = 15;
/// Ticks the 20 s timeline takes at 60 ticks a second (one more than 1,200: the time is summed
/// in `f32` steps and lands a little short of 20 s after 1,200 of them).
const END_TICK: u64 = 1201;

/// State hashes at ticks 300, 600, 900 and 1,230, seed 1. A change here changes results.
const HASHES: [&str; 4] = [
    "df5baa745dee9cc3afc1283ecdc9034241280f899d316e442086d0316765fcdc",
    "95a84d5d5ed03345449607c8ab2ca33ca329cfc7d7544a9b09f542c064d26780",
    "ca4173c963998fdd0567b097d28b89ce13f78a1f022af63fc20013710202dc2f",
    "d56f6c3dc0e449dc0a758932cc43dabe62239b1baec7f66bb29ec0055fe3e677",
];
/// Content hash (no tick counter) 30 ticks after the end, by playing through or by skipping.
const END_CONTENT: &str = "665cee7e3e36664e0866f3c70657eea8a1e1aa4d346de606b0e3910713e2b9bb";

fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn load() -> Sim {
    engine::load_file(&repo().join(SCENE), "timeline-intro", 1).unwrap()
}

fn timeline(sim: &mut Sim) -> Timeline {
    let mut q = sim.world.query::<(&SceneId, &Timeline)>();
    q.iter(&sim.world)
        .find(|(id, _)| id.0 == INTRO)
        .map(|(_, t)| t.clone())
        .unwrap()
}

fn set_skip(sim: &mut Sim) {
    let mut q = sim.world.query::<(&SceneId, &mut Timeline)>();
    for (id, mut t) in q.iter_mut(&mut sim.world) {
        if id.0 == INTRO {
            t.skip = true;
        }
    }
}

/// Runs to the tick `to` (absolute), returning the state hash there.
fn run_to(sim: &mut Sim, to: u64) -> String {
    sim.run(to - sim.tick());
    sim.state_hash()
}

/// `(tick, kind, detail)` of the timeline's events and sound requests so far.
fn logged(sim: &Sim) -> Vec<(u64, String, Value)> {
    sim.events()
        .since(0)
        .filter(|e| e.kind.starts_with("timeline_") || e.kind == "sound_request")
        .map(|e| (e.tick, e.kind.clone(), e.detail.clone()))
        .collect()
}

#[test]
fn the_intro_plays_the_same_twice_and_matches_the_recorded_hashes() {
    let ticks = [300, 600, 900, END_TICK + 29];
    let mut runs = Vec::new();
    for _ in 0..2 {
        let mut sim = load();
        runs.push(ticks.iter().map(|t| run_to(&mut sim, *t)).collect::<Vec<_>>());
        assert_eq!(sim.world.resource::<SimClock>().tick, END_TICK + 29);
        let t = timeline(&mut sim);
        assert!(!t.playing && t.time == 20.0, "{t:?}");
    }
    assert_eq!(runs[0], runs[1], "two runs differ");
    assert_eq!(runs[0], HASHES, "hashes moved");
}

#[test]
fn a_save_in_the_middle_plays_on_the_same() {
    let mut straight = load();
    let want_900 = run_to(&mut straight, 900);
    let want_end = run_to(&mut straight, END_TICK + 29);
    let mut first = load();
    run_to(&mut first, 600);
    let snap = first.save_state();
    // A different world restored from the save: the timeline goes on from its component.
    let mut second = load();
    second.run(37);
    second.restore(&snap).unwrap();
    assert_eq!(timeline(&mut second).time, timeline(&mut first).time);
    assert_eq!(run_to(&mut second, 900), want_900);
    assert_eq!(run_to(&mut second, END_TICK + 29), want_end);
}

#[test]
fn every_key_fires_once_in_order() {
    let mut sim = load();
    run_to(&mut sim, END_TICK + 5);
    let got = logged(&sim);
    let names: Vec<String> = got
        .iter()
        .filter(|(_, k, _)| k == "timeline_event")
        .map(|(_, _, d)| d["name"].as_str().unwrap().to_string())
        .collect();
    assert_eq!(names, ["gate_open", "boss_appears", "intro_done"]);
    let sounds: Vec<(u64, &str)> = got
        .iter()
        .filter(|(_, k, _)| k == "sound_request")
        .map(|(t, _, d)| (*t, d["sound"].as_str().unwrap()))
        .collect();
    // Keys at 3, 9 and 14 s fire on the tick whose step passes them.
    assert_eq!(sounds.len(), 3, "{sounds:?}");
    assert_eq!(sounds[1].1, "builtin:thud");
    for ((tick, _), at) in sounds.iter().zip([3.0, 9.0, 14.0]) {
        let step_end = *tick as f64 / 60.0;
        assert!(
            (step_end - at).abs() <= 1.0 / 60.0 + 1e-4,
            "{tick} for a key at {at}"
        );
    }
    let ends: Vec<&Value> = got
        .iter()
        .filter(|(_, k, _)| k == "timeline_end")
        .map(|(_, _, d)| d)
        .collect();
    assert_eq!(ends, [&json!({ "skipped": false })]);
    assert_eq!(
        got.iter()
            .filter(|(_, k, _)| k == "timeline_end")
            .map(|e| e.0)
            .next(),
        Some(END_TICK - 1)
    );
}

#[test]
fn skipping_lands_on_the_end_state_of_playing_through() {
    let mut played = load();
    run_to(&mut played, END_TICK + 30);
    let played_hash = played.content_hash();

    let mut skipped = load();
    run_to(&mut skipped, 300);
    set_skip(&mut skipped);
    run_to(&mut skipped, 331);
    let t = timeline(&mut skipped);
    assert!(!t.playing && !t.skip && t.time == 20.0, "{t:?}");
    let got = logged(&skipped);
    let at_skip: Vec<(&str, &Value)> = got
        .iter()
        .filter(|(tick, _, _)| *tick == 300)
        .map(|(_, k, d)| (k.as_str(), d))
        .collect();
    // Events not yet fired fire at the skip; sounds do not.
    assert_eq!(
        at_skip,
        [
            ("timeline_event", &json!({ "name": "gate_open", "data": null })),
            (
                "timeline_event",
                &json!({ "name": "boss_appears", "data": { "boss": "boss" } })
            ),
            ("timeline_event", &json!({ "name": "intro_done", "data": null })),
            ("timeline_end", &json!({ "skipped": true })),
        ]
    );
    // On a difference, show the fields that differ.
    if skipped.content_hash() != played_hash {
        let d = engine_core::state_diff::diff(&played.save_state(), &skipped.save_state(), 20).unwrap();
        panic!("{}", serde_json::to_string_pretty(&d).unwrap());
    }
    assert_eq!(played_hash, END_CONTENT);
}

#[test]
fn a_timeline_that_is_not_skippable_refuses_the_skip() {
    let mut sim = load();
    {
        let mut q = sim.world.query::<&mut Timeline>();
        for mut t in q.iter_mut(&mut sim.world) {
            t.skippable = false;
            t.skip = true;
        }
    }
    sim.run(2);
    let t = timeline(&mut sim);
    assert!(t.playing && !t.skip && t.time > 0.0 && t.time < 0.1, "{t:?}");
    assert!(logged(&sim).iter().any(|(_, k, _)| k == "timeline_skip_refused"));
}

/// A copy of the example in a temporary project with the timeline file changed by `edit`.
fn variant(tag: &str, edit: impl Fn(&mut Value)) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("sproutyard-timeline-{tag}-{}", std::process::id()));
    std::fs::create_dir_all(dir.join("assets")).unwrap();
    std::fs::copy(
        repo().join("examples/assets/knight.glb"),
        dir.join("assets/knight.glb"),
    )
    .unwrap();
    std::fs::copy(repo().join(SCENE), dir.join("timeline-intro.scene.json")).unwrap();
    let mut tl: Value = serde_json::from_str(
        &std::fs::read_to_string(repo().join("examples/timeline-intro.timeline.json")).unwrap(),
    )
    .unwrap();
    edit(&mut tl);
    std::fs::write(
        dir.join("timeline-intro.timeline.json"),
        serde_json::to_string_pretty(&tl).unwrap(),
    )
    .unwrap();
    dir
}

#[test]
fn bad_names_clips_and_fields_are_refused_with_pointers() {
    let dir = variant("bad", |tl| {
        tl["tracks"][0]["keys"][1]["clip"] = json!("Moonwalk");
        tl["tracks"][3]["field"] = json!("Transform.translation.w");
        tl["tracks"][5]["keys"][2]["shot"] = json!("shot_nowhere");
    });
    let mut a = Agent::new(&dir, false);
    let err = a
        .call(
            "scene_run",
            json!({ "scene": "timeline-intro.scene.json", "ticks": 1 }),
        )
        .unwrap_err();
    let found: Vec<(&str, Option<&str>)> = err.0.iter().map(|d| (d.code, d.pointer.as_deref())).collect();
    assert_eq!(
        found,
        [
            ("timeline.clip", Some("/tracks/0/keys/1/clip")),
            ("timeline.target", Some("/tracks/3/field")),
            ("timeline.target", Some("/tracks/5/keys/2/shot")),
        ],
        "{err}"
    );
    assert!(err.0.iter().all(|d| d.entity == Some(INTRO)));
    assert!(err.0[0].fix.as_deref().unwrap_or("").contains("Walking_A"));
    // The check operation reports the same without failing.
    let r = a
        .call("timeline_check", json!({ "scene": "timeline-intro.scene.json" }))
        .unwrap();
    assert_eq!(r["ok"], false);
    assert_eq!(r["problems"].as_array().unwrap().len(), 3);
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn the_check_lists_tracks_and_warns_of_overrides() {
    let mut a = Agent::new(repo(), false);
    let r = a.call("timeline_check", json!({ "scene": SCENE })).unwrap();
    assert_eq!(r["ok"], true, "{r}");
    assert_eq!(r["length"], 20.0);
    let kinds: Vec<&str> = r["tracks"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["kind"].as_str().unwrap())
        .collect();
    assert_eq!(
        kinds,
        [
            "clip", "path", "path", "tween", "active", "camera", "sound", "event", "caption"
        ]
    );
    assert!(r["problems"].as_array().unwrap().is_empty(), "{r}");
    // A file alone, no scene: shape only.
    let r = a
        .call(
            "timeline_check",
            json!({ "file": "examples/timeline-intro.timeline.json" }),
        )
        .unwrap();
    assert_eq!(
        (r["ok"].clone(), r["tracks"].as_array().unwrap().len()),
        (json!(true), 9)
    );
    // A camera with LookAt is overridden: a warning, not an error.
    let dir = variant("look", |_| {});
    let scene = dir.join("timeline-intro.scene.json");
    let mut s: Value = serde_json::from_str(&std::fs::read_to_string(&scene).unwrap()).unwrap();
    let cam = s["entities"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|e| e["id"] == 1)
        .unwrap();
    cam["components"]["LookAt"] =
        json!({ "target": { "x": 0.0, "y": 0.0, "z": 0.0 }, "up": { "x": 0.0, "y": 1.0, "z": 0.0 } });
    std::fs::write(&scene, serde_json::to_string_pretty(&s).unwrap()).unwrap();
    let mut b = Agent::new(&dir, false);
    let r = b
        .call("timeline_check", json!({ "scene": "timeline-intro.scene.json" }))
        .unwrap();
    assert_eq!(r["ok"], true);
    assert_eq!(r["problems"][0]["code"], "timeline.override", "{r}");
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn timeline_shots_draws_the_same_sheet_twice() {
    if engine_render::Gpu::headless().is_err() {
        assert_ne!(
            std::env::var("SPROUTYARD_REQUIRE_GPU").as_deref(),
            Ok("1"),
            "GPU required but unavailable"
        );
        eprintln!("skipping GPU test: no adapter");
        return;
    }
    let dir = variant("shots", |_| {});
    let mut a = Agent::new(&dir, false);
    let input = json!({ "scene": "timeline-intro.scene.json", "count": 6, "columns": 3, "size": "160x90", "msaa": 1 });
    let one = a.call("timeline_shots", input.clone()).unwrap();
    let two = a.call("timeline_shots", input).unwrap();
    assert_eq!(one["sha256"], two["sha256"], "two sheets differ");
    assert_eq!(
        (one["width"].clone(), one["height"].clone()),
        (json!(480), json!(180))
    );
    assert_eq!(one["camera"], 1);
    let shots = one["shots"].as_array().unwrap();
    assert_eq!(shots.len(), 6);
    assert_eq!(shots[0]["tick"], 1);
    assert_eq!(shots[5]["time"], 20.0);
    let captions: Vec<&str> = shots.iter().filter_map(|s| s["caption"].as_str()).collect();
    assert_eq!(captions, ["The gate is shut.", "Something stirs."]);
    // The sheet against its reference, within the usual tolerance across GPUs.
    let sheet = std::fs::read(dir.join(".sproutyard/timeline/timeline-intro-shots.png")).unwrap();
    let reference = repo().join("examples/reference/timeline-intro.png");
    if std::env::var("SPROUTYARD_UPDATE_REFERENCES").as_deref() == Ok("1") {
        std::fs::write(&reference, &sheet).unwrap();
    }
    let got = decode_png(&sheet).unwrap();
    let want = decode_png(&std::fs::read(&reference).unwrap()).unwrap();
    let d = diff(&got.rgba, &want.rgba, REFERENCE_THRESHOLD);
    assert!(within_reference_tolerance(&d), "timeline-intro.png: {d:?}");
    std::fs::remove_dir_all(&dir).ok();
}
