//! Kits (roadmap AI-5, decisions 0661 and 0662): the compiled-in file lists match `kits/` on
//! disk, every `kit.json` is short, and a new project gets both shipped kits by operation,
//! passes their scenario tests, keeps an edited kit file across an update, and keeps the
//! pickups count across a save and a load.

#![cfg(feature = "script")]

use engine_agent::Agent;
use engine_agent::kits::{ALL, NEW_SUFFIX};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn gpu_required() -> bool {
    std::env::var("SPROUTYARD_REQUIRE_GPU").as_deref() == Ok("1")
}

fn temp_dir(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("sproutyard-kits-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn call(agent: &mut Agent, op: &str, input: Value) -> Value {
    agent
        .call(op, input.clone())
        .unwrap_or_else(|e| panic!("{op} {input}: {}", serde_json::to_string(&e).unwrap()))
}

fn files_under(dir: &Path, base: &Path, out: &mut Vec<String>) {
    for e in std::fs::read_dir(dir).unwrap() {
        let p = e.unwrap().path();
        if p.is_dir() {
            files_under(&p, base, out);
        } else {
            out.push(p.strip_prefix(base).unwrap().to_string_lossy().replace('\\', "/"));
        }
    }
}

#[test]
fn compiled_in_kits_match_the_kits_folder() {
    let mut on_disk: Vec<String> = std::fs::read_dir(repo().join("kits"))
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.is_dir())
        .map(|p| p.file_name().unwrap().to_string_lossy().into_owned())
        .collect();
    on_disk.sort();
    let names: Vec<&str> = ALL.iter().map(|k| k.name).collect();
    assert_eq!(
        names, on_disk,
        "every folder under kits/ is listed in kits::ALL, sorted"
    );
    for kit in ALL {
        let dir = repo().join("kits").join(kit.name);
        let mut files = Vec::new();
        files_under(&dir, &dir, &mut files);
        files.retain(|f| f != "kit.json");
        files.sort();
        let listed: Vec<&str> = kit.files.iter().map(|f| f.path).collect();
        assert_eq!(
            listed, files,
            "kit `{}`: kits::ALL lists exactly its files",
            kit.name
        );
        // Area rule (roadmap kits.md): an agent can use a kit after reading under 1.5 KB.
        assert!(
            kit.manifest.len() <= 1536,
            "{}: kit.json is {} bytes",
            kit.name,
            kit.manifest.len()
        );
        let m = kit.manifest_json();
        assert_eq!(m["format"], "marionette.kit");
        assert_eq!(m["name"], kit.name);
        assert!(kit.version() >= 1);
        for key in ["purpose", "parameters", "example", "events", "needs", "cost"] {
            assert!(!m[key].is_null(), "{}: kit.json has `{key}`", kit.name);
        }
        // Scripts and prefabs live in the kit's home, so their paths work from `scenes/`.
        for f in kit.files {
            let home = format!("scenes/kits/{}/", kit.name);
            let ok = f.path.starts_with(&home)
                || (f.path.starts_with("scenes/kit-") && f.path.ends_with(".scene.json"))
                || f.path.starts_with("tests/kit-");
            assert!(ok, "{}: `{}` is outside the kit's places", kit.name, f.path);
        }
    }
}

#[test]
fn kit_list_is_small() {
    let mut agent = Agent::new(repo(), true);
    // Paged by bytes (AI-11): every page fits in 2 KB and the pages together list every kit.
    let mut seen = 0;
    let mut offset = Some(0);
    while let Some(o) = offset {
        let list = call(&mut agent, "kit_list", json!({ "offset": o }));
        let text = serde_json::to_string(&list).unwrap();
        assert!(text.len() < 2048, "kit_list is {} bytes", text.len());
        assert_eq!(list["total"], ALL.len());
        seen += list["kits"].as_array().unwrap().len();
        offset = list["next_offset"].as_u64().map(|n| n as usize);
    }
    assert_eq!(seen, ALL.len());
    let info = call(&mut agent, "kit_info", json!({ "name": "health" }));
    assert_eq!(info["files"][0], "scenes/kits/health/kit.json");
    let err = agent.call("kit_info", json!({ "name": "nope" })).unwrap_err();
    assert_eq!(err.0[0].code, "kit.unknown");
}

/// Runs every scenario test of the project; without a GPU (and unless one is required) the
/// image checks are left out and the rest still runs.
fn run_tests(agent: &mut Agent, root: &Path) -> Vec<Value> {
    let gpu = engine_render::Gpu::headless().is_ok();
    assert!(
        gpu || !gpu_required(),
        "SPROUTYARD_REQUIRE_GPU=1 but no GPU adapter"
    );
    let mut files = Vec::new();
    files_under(&root.join("tests"), root, &mut files);
    files.retain(|f| f.ends_with(".test.json"));
    files.sort();
    let mut out = Vec::new();
    for f in files {
        let mut scenario: Value =
            serde_json::from_str(&std::fs::read_to_string(root.join(&f)).unwrap()).unwrap();
        if !gpu {
            eprintln!("{f}: no GPU, image check skipped");
            scenario.as_object_mut().unwrap().remove("image");
        }
        let r = call(agent, "test_run", json!({ "scenario": scenario }));
        let result = &r["results"][0];
        assert_eq!(result["passed"], true, "{f}: {result}");
        out.push(result.clone());
    }
    out
}

#[test]
fn a_new_project_gets_every_kit_and_their_tests_pass() {
    let root = temp_dir("new");
    let mut agent = Agent::new(&root, false);
    call(&mut agent, "project_init", json!({ "path": "game" }));
    let game = root.join("game");
    let mut agent = Agent::new(&game, false);
    for name in [
        "cameras",
        "car",
        "characters",
        "checkpoints",
        "daynight",
        "dialogue",
        "effects",
        "enemies",
        "grid",
        "health",
        "interact",
        "locomotion",
        "mechanisms",
        "menus",
        "pickups",
        "platformer",
        "quests",
        "scoreboard",
        "spawners",
        "topdown",
        "weapons",
        "workers",
    ] {
        let out = call(&mut agent, "kit_add", json!({ "name": name }));
        assert!(out["kept"].as_array().unwrap().is_empty(), "{out}");
        assert!(game.join(format!("scenes/kits/{name}/kit.json")).is_file());
    }
    let results = run_tests(&mut agent, &game);
    assert_eq!(
        results.len(),
        1 + 64 + 9,
        "the project's own test, sixty-four of the other kits and nine of the platformer kit"
    );
    let valid = call(&mut agent, "project_validate", json!({}));
    assert_eq!(valid["ok"], true, "{valid}");
    let list = call(&mut agent, "kit_list", json!({}));
    assert_eq!(list["kits"][0]["added"], 1);

    // The game edits one kit file; adding the kit again keeps the edit.
    let edited = "scenes/kits/health/health_body.ts";
    let mut text = std::fs::read_to_string(game.join(edited)).unwrap();
    text.push_str("// the game's own change\n");
    std::fs::write(game.join(edited), &text).unwrap();
    let st = call(&mut agent, "kit_status", json!({ "name": "health" }));
    assert_eq!(st["kits"][0]["name"], "health", "{st}");
    let row = st["kits"][0]["files"]
        .as_array()
        .unwrap()
        .iter()
        .find(|f| f["path"] == edited)
        .unwrap()
        .clone();
    assert_eq!(row["state"], "edited", "{st}");
    let again = call(&mut agent, "kit_add", json!({ "name": "health" }));
    assert!(again["written"].as_array().unwrap().is_empty(), "{again}");
    assert_eq!(std::fs::read_to_string(game.join(edited)).unwrap(), text);
    assert!(
        !game.join(format!("{edited}{NEW_SUFFIX}")).exists(),
        "same kit version: nothing beside"
    );
    let st = call(&mut agent, "kit_status", json!({}));
    let health = st["kits"]
        .as_array()
        .unwrap()
        .iter()
        .find(|k| k["name"] == "health")
        .unwrap();
    let states: Vec<&str> = health["files"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| f["state"].as_str().unwrap())
        .collect();
    assert_eq!(states.iter().filter(|s| **s == "edited").count(), 1, "{st}");
    // A deleted kit file comes back on the next add.
    std::fs::remove_file(game.join("scenes/kits/health/hazard.ts")).unwrap();
    let again = call(&mut agent, "kit_add", json!({ "name": "health" }));
    assert_eq!(again["written"], json!(["scenes/kits/health/hazard.ts"]));
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn adding_a_kit_needs_a_project() {
    let root = temp_dir("noproject");
    let mut agent = Agent::new(&root, false);
    let err = agent.call("kit_add", json!({ "name": "health" })).unwrap_err();
    assert_eq!(err.0[0].code, "kit.no_project");
    let _ = std::fs::remove_dir_all(&root);
}

#[cfg(feature = "save")]
#[test]
fn collected_items_count_the_same_after_save_and_load() {
    let root = temp_dir("save");
    let mut agent = Agent::new(&root, false);
    call(&mut agent, "project_init", json!({ "path": "game" }));
    let game = root.join("game");
    let mut agent = Agent::new(&game, false);
    call(&mut agent, "kit_add", json!({ "name": "pickups" }));
    let scene = "scenes/kit-pickups.scene.json";
    let saves = root.join("saves").to_string_lossy().into_owned();
    let a = call(
        &mut agent,
        "session_start",
        json!({ "scene": scene, "seed": 1, "ticks": 70 }),
    )["session"]
        .as_str()
        .unwrap()
        .to_string();
    let player = |agent: &mut Agent, s: &str| {
        let e = call(agent, "observe_entity", json!({ "session": s, "id": 20 }));
        let state: Value =
            serde_json::from_str(e["components"]["ScriptState"]["data"].as_str().unwrap()).unwrap();
        state["inventory"]["items"].clone()
    };
    let hud = |agent: &mut Agent, s: &str| {
        call(agent, "observe_entity", json!({ "session": s, "id": 14 }))["components"]["UiText"]["text"]
            .clone()
    };
    assert_eq!(
        player(&mut agent, &a),
        json!({ "coin": 2 }),
        "two coins taken, the key spent on the door"
    );
    call(
        &mut agent,
        "save_write",
        json!({ "session": a, "slot": "kit", "dir": saves }),
    );
    let b = call(&mut agent, "session_start", json!({ "scene": scene, "seed": 1 }))["session"]
        .as_str()
        .unwrap()
        .to_string();
    let l = call(
        &mut agent,
        "save_load",
        json!({ "session": b, "slot": "kit", "dir": saves }),
    );
    assert_eq!(l["exact"], true, "{l}");
    assert_eq!(player(&mut agent, &b), json!({ "coin": 2 }));
    assert_eq!(hud(&mut agent, &b), "Coins 2");
    let ha = call(&mut agent, "session_step", json!({ "session": a, "ticks": 30 }))["state_hash"].clone();
    let hb = call(&mut agent, "session_step", json!({ "session": b, "ticks": 30 }))["state_hash"].clone();
    assert_eq!(ha, hb);
    let _ = std::fs::remove_dir_all(&root);
}
/// Interact kit (KIT-16, "rebinding changes the prompt"): at the end of the kit's recorded
/// walk the player stands by the lever. With the shipped binding its prompt reads
/// `Press E to pull`; after `input_rebind` puts `interact` on F it reads `Press F to pull`,
/// as resolved text and as drawn (both images pinned in `kits/interact/tests/`). The state
/// hash is the same: a binding is presentation.
#[test]
fn rebinding_changes_the_interact_prompt() {
    use engine_core::scene::SceneId;
    use engine_core::tokens::TextLabels;
    use engine_core::ui::UiText;
    let root = temp_dir("interact");
    let mut agent = Agent::new(&root, false);
    call(&mut agent, "project_init", json!({ "path": "game" }));
    let game = root.join("game");
    let mut agent = Agent::new(&game, false);
    call(&mut agent, "kit_add", json!({ "name": "interact" }));
    let scene = "scenes/kit-interact.scene.json";
    let inputs = "tests/kit-interact.inputs.json";
    let bindings = "player/input-bindings.json";
    let at_lever = |agent: &Agent, file: Option<&str>| {
        let mut sim = agent.load_sim(scene, 1).unwrap();
        engine_agent::engine::feed_file(&mut sim, &game.join(inputs), inputs).unwrap();
        sim.run(360);
        let mut host = engine_input::host::HostBindings::new(file.map(|b| game.join(b)));
        host.attach(&mut sim.world);
        assert!(host.problems.is_empty(), "{:?}", host.problems);
        let mut q = sim.world.query::<(&SceneId, &UiText)>();
        let text = q
            .iter(&sim.world)
            .find(|(id, _)| id.0 == 13)
            .unwrap()
            .1
            .text
            .clone();
        let shown = TextLabels::of(&sim.world).resolve(&text).into_owned();
        (sim, host, text, shown)
    };
    let shown = |sim: &engine_core::Sim, text: &str| TextLabels::of(&sim.world).resolve(text).into_owned();
    let (mut shipped, mut host, text, before) = at_lever(&agent, None);
    assert_eq!(text, "Press {bind:interact} to pull");
    assert_eq!(before, "Press E to pull");
    call(
        &mut agent,
        "input_rebind",
        json!({ "scene": scene, "bindings": bindings, "action": "interact", "input": "key:KeyF" }),
    );
    let (mut rebound, _, _, after) = at_lever(&agent, Some(bindings));
    assert_eq!(after, "Press F to pull");
    assert_eq!(shipped.state_hash(), rebound.state_hash());

    match engine_render::Gpu::headless() {
        Ok(gpu) => interact_images(&gpu, &game, &shipped, &rebound),
        Err(e) if !gpu_required() => eprintln!("skipping the interact prompt images: {e}"),
        Err(e) => panic!("GPU required but unavailable: {e}"),
    }
    // A pad used last names its button (text until pad pictures land, AST-10).
    host.device(&mut shipped.world, 360, "pad:West", 1.0);
    assert_eq!(shown(&shipped, &text), "Press X to pull");
    let _ = std::fs::remove_dir_all(&root);
}

/// Draws the two runs of [`rebinding_changes_the_interact_prompt`], checks each against its
/// reference image and that the prompt's pixels differ between them.
fn interact_images(
    gpu: &engine_render::Gpu,
    game: &Path,
    shipped: &engine_core::Sim,
    rebound: &engine_core::Sim,
) {
    use engine_render::assets::{decode_png, encode_png};
    use engine_render::compare::{REFERENCE_THRESHOLD, diff, within_reference_tolerance};
    let draw = |sim: &engine_core::Sim| {
        let mut off = engine_render::Offscreen::new(gpu, 320, 180, 4, game.join("scenes"));
        off.render(gpu, &engine_render::extract(&sim.world), None)
            .unwrap();
        off.read_pixels(gpu).unwrap()
    };
    let (a, b) = (draw(shipped), draw(rebound));
    for (pixels, name) in [(&a, "kit-interact-prompt.png"), (&b, "kit-interact-rebound.png")] {
        let path = repo().join("kits/interact/tests").join(name);
        if std::env::var("SPROUTYARD_UPDATE_REFERENCES").as_deref() == Ok("1") {
            std::fs::write(&path, encode_png(320, 180, pixels)).unwrap();
        }
        let expected = decode_png(&std::fs::read(&path).unwrap()).unwrap();
        let d = diff(pixels, &expected.rgba, REFERENCE_THRESHOLD);
        assert!(within_reference_tolerance(&d), "{name}: {d:?}");
    }
    let changed = diff(&a, &b, REFERENCE_THRESHOLD);
    assert!(changed.over_threshold > 0.0002, "the prompt changed: {changed:?}");
}

/// Grid kit (KIT-18): after every move of a recorded 13-move match, taking back the moves
/// that followed gives exactly the state of a run that stopped at that move (same tick count,
/// so the whole state hash is equal, not only the content hash).
#[test]
fn grid_undo_returns_the_hash_of_each_earlier_position() {
    // The last key press of each move of `kits/grid/tests/kit-grid-match.inputs.json`.
    const MOVE_ENDS: [u64; 13] = [15, 36, 63, 93, 117, 147, 165, 183, 201, 219, 237, 255, 279];
    let dir = repo().join("kits/grid");
    let mut agent = Agent::new(&dir, true);
    let file: Value =
        serde_json::from_str(&std::fs::read_to_string(dir.join("tests/kit-grid-match.inputs.json")).unwrap())
            .unwrap();
    let all = file["events"].as_array().unwrap().clone();
    let run = |agent: &mut Agent, events: Vec<Value>| {
        let r = call(
            agent,
            "scene_run",
            json!({ "scene": "scenes/kit-grid.scene.json", "seed": 1, "ticks": 400, "events": events }),
        );
        r["state_hash"].as_str().unwrap().to_string()
    };
    let mut seen = std::collections::HashSet::new();
    for k in 0..=13usize {
        // A: the first k moves, then quiet.
        let upto = if k == 0 { 0 } else { MOVE_ENDS[k - 1] + 1 };
        let a: Vec<Value> = all
            .iter()
            .filter(|e| k > 0 && e["tick"].as_u64().unwrap() <= upto)
            .cloned()
            .collect();
        // B: the whole match, then 13 - k undo presses (key U, every third tick).
        let mut b = all.clone();
        for j in 0..(13 - k) as u64 {
            let t = 300 + 3 * j;
            b.push(json!({ "tick": t, "input": "key:KeyU", "value": 1.0 }));
            b.push(json!({ "tick": t + 1, "input": "key:KeyU", "value": 0.0 }));
        }
        let (ha, hb) = (run(&mut agent, a), run(&mut agent, b));
        assert_eq!(ha, hb, "after undoing back to move {k}");
        assert!(seen.insert(ha), "position {k} looks like an earlier one");
    }
}

/// The camera kit's test scene with its input, as `test_run` plays it.
fn camera_sim() -> engine_core::Sim {
    let root = repo().join("kits/cameras");
    let agent = Agent::new(&root, true);
    let mut sim = agent.load_sim("scenes/kit-cameras.scene.json", 1).unwrap();
    engine_agent::engine::feed_file(
        &mut sim,
        &root.join("tests/kit-cameras.inputs.json"),
        "tests/kit-cameras.inputs.json",
    )
    .unwrap();
    sim
}

/// Where each camera of the kit's scene is and looks: (scene id, eye, look point).
fn camera_places(sim: &mut engine_core::Sim) -> Vec<(u64, [f32; 3], [f32; 3])> {
    use engine_core::scene::SceneId;
    use engine_core::spatial::{Camera, LookAt, Transform};
    let mut q = sim.world.query::<(&SceneId, &Transform, &LookAt, &Camera)>();
    let mut out: Vec<_> = q
        .iter(&sim.world)
        .map(|(id, t, l, _)| {
            let e = t.translation;
            (id.0, [e.x, e.y, e.z], [l.target.x, l.target.y, l.target.z])
        })
        .collect();
    out.sort_by_key(|c| c.0);
    out
}

/// Each camera of the kit's scene every 30 ticks (KIT-6 "a pinned path"): follow 40,
/// side-scroll 41, top-down 42, orbit 43, first person 44, and 45 cut between modes with a
/// shake (its orbit part, ticks 120 to 180, at the orbit numbers since decision 0881).
/// Metres, to 1 mm (the run is deterministic; the slack is for printing).
const CAMERA_PATHS: &[(u64, u64, [f32; 3], [f32; 3])] = &[
    (30, 40, [-3.693, 4.681, 6.250], [-3.693, 1.300, -1.000]),
    (30, 41, [-3.917, 6.251, 8.945], [-3.917, 5.206, -1.000]),
    (30, 42, [-4.614, 15.427, 6.512], [-4.614, 1.300, -1.000]),
    (30, 43, [-3.760, 3.352, 4.638], [-3.760, 1.300, -1.000]),
    (30, 44, [-3.500, 1.400, -1.000], [-3.500, 1.400, -11.000]),
    (30, 45, [-3.693, 4.681, 6.250], [-3.693, 1.300, -1.000]),
    (60, 40, [-0.875, 4.681, 6.250], [-0.875, 1.300, -1.000]),
    (60, 41, [-1.291, 6.251, 8.945], [-1.291, 5.206, -1.000]),
    (60, 42, [-2.009, 15.427, 6.512], [-2.009, 1.300, -1.000]),
    (60, 43, [-4.693, 3.352, 3.473], [-1.260, 1.300, -1.000]),
    (60, 44, [-1.000, 1.400, -1.000], [5.088, 1.400, -8.934]),
    (60, 45, [-0.875, 4.681, 6.250], [-0.875, 1.300, -1.000]),
    (90, 40, [1.681, 2.116, 0.750], [1.681, 1.300, -1.000]),
    (90, 41, [1.276, 6.251, 8.945], [1.276, 5.206, -1.000]),
    (90, 42, [0.532, 15.427, 6.512], [0.532, 1.300, -1.000]),
    (90, 43, [-1.609, 5.056, 2.712], [1.240, 1.300, -1.000]),
    (90, 44, [1.500, 1.400, -1.000], [7.265, -1.814, -8.513]),
    (90, 45, [1.681, 2.116, 0.750], [1.681, 1.300, -1.000]),
    (120, 40, [4.190, 2.116, 0.750], [4.190, 1.300, -1.000]),
    (120, 41, [3.789, 6.251, 8.945], [3.789, 5.206, -1.000]),
    (120, 42, [3.040, 15.427, 6.512], [3.040, 1.300, -1.000]),
    (120, 43, [1.228, 4.295, 1.761], [3.740, 1.300, -1.000]),
    (120, 44, [4.000, 1.400, -1.000], [10.373, -1.814, -8.004]),
    (120, 45, [4.188, 2.115, 0.749], [4.190, 1.300, -1.000]),
    (150, 40, [6.375, 2.755, 2.050], [6.375, 1.300, -1.071]),
    (150, 41, [4.745, 6.251, 8.823], [4.745, 5.206, -1.123]),
    (150, 42, [5.333, 15.427, 6.512], [5.333, 1.300, -1.000]),
    (150, 43, [2.954, 4.873, 2.004], [5.951, 1.300, -1.289]),
    (150, 44, [6.000, 1.400, -1.500], [12.373, -1.814, -8.504]),
    (150, 45, [5.949, 2.133, 0.498], [5.951, 1.300, -1.289]),
    (180, 40, [6.375, 4.219, 2.334], [6.375, 1.300, -3.926]),
    (180, 41, [4.745, 6.251, 6.856], [4.745, 5.206, -3.089]),
    (180, 42, [5.410, 15.427, 4.605], [5.410, 1.300, -2.906]),
    (180, 43, [3.480, 5.295, -0.154], [6.000, 1.300, -3.740]),
    (180, 44, [6.000, 1.400, -4.000], [11.318, -2.403, -11.567]),
    (180, 45, [6.550, 3.709, 0.647], [6.000, 1.300, -3.740]),
    (210, 40, [6.375, 4.570, 0.365], [6.375, 1.300, -6.649]),
    (210, 41, [4.745, 6.251, 4.400], [4.745, 5.206, -5.545]),
    (210, 42, [5.410, 15.427, 2.005], [5.410, 1.300, -5.507]),
    (210, 43, [3.457, 5.331, -2.622], [6.000, 1.300, -6.240]),
    (210, 44, [6.000, 1.400, -6.500], [11.318, -2.403, -14.067]),
    (210, 45, [6.000, 15.427, 2.125], [6.000, 1.300, -5.386]),
    (240, 40, [5.633, 4.654, -1.173], [5.633, 1.300, -8.367]),
    (240, 41, [4.745, 6.251, 2.298], [4.745, 5.206, -7.648]),
    (240, 42, [5.410, 15.427, 0.108], [5.410, 1.300, -7.403]),
    (240, 43, [2.703, 5.339, -4.365], [5.251, 1.300, -7.991]),
    (240, 44, [5.000, 1.400, -8.000], [10.318, -2.403, -15.567]),
    (240, 45, [5.885, 15.427, 0.152], [5.885, 1.300, -7.359]),
];

#[test]
fn camera_paths_are_pinned() {
    let mut sim = camera_sim();
    let mut row = 0;
    let print = std::env::var("SPROUTYARD_PRINT_PATHS").is_ok();
    for tick in 1..=240 {
        sim.step();
        if tick % 30 != 0 {
            continue;
        }
        for (id, e, l) in camera_places(&mut sim) {
            if print {
                eprintln!(
                    "    ({tick}, {id}, [{:.3}, {:.3}, {:.3}], [{:.3}, {:.3}, {:.3}]),",
                    e[0], e[1], e[2], l[0], l[1], l[2]
                );
                continue;
            }
            let (t, i, pe, pl) = CAMERA_PATHS[row];
            assert_eq!((t, i), (tick, id), "row {row}");
            let near = |a: [f32; 3], b: [f32; 3]| a.iter().zip(b).all(|(x, y)| (x - y).abs() < 1.5e-3);
            assert!(
                near(e, pe) && near(l, pl),
                "camera {id} at tick {tick}: eye {e:?} looks at {l:?}, pinned {pe:?} {pl:?}"
            );
            row += 1;
        }
    }
    assert!(print || row == CAMERA_PATHS.len());
}

/// The window loop at 144 frames a second over 60 ticks (FRM-1's test): while the runner
/// goes straight at 5 m/s, the side-scroll and top-down cameras (the follow camera's code with
/// other numbers; it meets the wall then) are drawn at evenly spaced places and the runner
/// stays still in their view; the latest tick alone repeats places.
#[test]
fn cameras_do_not_judder_at_144_frames_over_60_ticks() {
    use engine_core::spatial::FrameInterpolation;
    let run = |smooth: bool| {
        let mut sim = camera_sim();
        sim.world.resource_mut::<FrameInterpolation>().on = smooth;
        let mut pace = engine_render::Pacer::new();
        let mut frames = Vec::new();
        while sim.tick() < 122 {
            pace.add(1.0 / 144.0, &sim.world);
            while pace.due(&sim.world) {
                pace.step(&mut sim);
            }
            let f = pace.extract(&sim.world);
            if sim.tick() < 80 {
                continue;
            }
            let runner = f.meshes.iter().find(|m| m.entity == 30).unwrap().world;
            let at = runner.w_axis.truncate();
            let row: Vec<(f32, [f32; 3])> = [41u64, 42]
                .iter()
                .map(|id| {
                    let c = f.cameras.iter().find(|c| c.entity == *id).unwrap().world;
                    (c.w_axis.x, c.inverse().transform_point3(at).to_array())
                })
                .collect();
            frames.push(row);
        }
        frames
    };
    let latest = run(false);
    let repeats = latest.windows(2).filter(|w| w[1][0].0 == w[0][0].0).count();
    assert!(repeats > 30, "the latest tick alone repeats: {repeats}");

    let frames = run(true);
    assert!(frames.len() > 90, "{} frames", frames.len());
    for cam in 0..2 {
        let steps: Vec<f32> = frames.windows(2).map(|w| w[1][cam].0 - w[0][cam].0).collect();
        let step = 5.0 / 144.0;
        for (i, d) in steps.iter().enumerate() {
            assert!(
                ((d - step) / step).abs() < 0.02,
                "camera {cam}, frame {i}: moved {d}, expected {step} within 2%"
            );
        }
        for (i, w) in frames.windows(2).enumerate() {
            let (a, b) = (w[0][cam].1, w[1][cam].1);
            let moved = ((b[0] - a[0]).powi(2) + (b[1] - a[1]).powi(2) + (b[2] - a[2]).powi(2)).sqrt();
            assert!(
                moved < 1e-3,
                "camera {cam}, frame {i}: the runner moved {moved} m in view"
            );
        }
    }
}

/// A hard cut (`camera.cut` with 0 seconds, tick 180 in the kit's scene) bumps `MotionSnap`,
/// so the window draws the camera at its new place at once instead of sliding there, even
/// where the distance alone would not snap it.
#[test]
fn a_hard_cut_is_drawn_at_once() {
    use engine_core::scene::SceneId;
    use engine_core::spatial::{FrameInterpolation, Transform};
    let mut sim = camera_sim();
    sim.world.resource_mut::<FrameInterpolation>().snap_distance = 0.0;
    let mut pace = engine_render::Pacer::new();
    while sim.tick() < 183 {
        pace.add(1.0 / 144.0, &sim.world);
        while pace.due(&sim.world) {
            pace.step(&mut sim);
        }
        let f = pace.extract(&sim.world);
        if sim.tick() < 181 {
            continue;
        }
        let drawn = f.cameras.iter().find(|c| c.entity == 45).unwrap().world.w_axis;
        let mut q = sim.world.query::<(&SceneId, &Transform)>();
        let at = q.iter(&sim.world).find(|(i, _)| i.0 == 45).unwrap().1.translation;
        if sim.tick() == 181 {
            // The tick of the cut's first placement: 15 m up at once, not part way.
            assert!(drawn.y > 15.0, "drawn at {drawn:?}, placed at {at:?}");
        }
    }
}

/// Characters kit (KIT-9) with the kits it names: in a game with the locomotion and cameras
/// kits, the third-person character of the kit's course gets the knight and its animation
/// graph (a player script calls the locomotion kit's `drive` after the kit's `step`) and
/// takes its look from an orbit camera of the cameras kit (`look_from`). The orbit camera
/// turns by the same input and numbers as the kit's own look, so the knight ends the course
/// where the capsule of `kit-characters.test.json` does, and its graph jumps and lands.
#[test]
fn a_third_person_knight_runs_the_course_with_an_orbit_camera() {
    let root = temp_dir("characters");
    let mut agent = Agent::new(&root, false);
    call(&mut agent, "project_init", json!({ "path": "game" }));
    let game = root.join("game");
    let mut agent = Agent::new(&game, false);
    for name in ["cameras", "characters", "locomotion"] {
        call(&mut agent, "kit_add", json!({ "name": name }));
    }
    std::fs::create_dir_all(game.join("scenes/scripts")).unwrap();
    std::fs::write(
        game.join("scenes/scripts/knight.ts"),
        "import * as character from \"../kits/characters/character\";\n\
         import { drive } from \"../kits/locomotion/locomotion\";\n\
         export function start(self: Entity): void { character.init(self); }\n\
         export function update(self: Entity): void { character.step(self, character.pad()); drive(self); }\n",
    )
    .unwrap();
    let path = game.join("scenes/kit-characters.scene.json");
    let mut scene: Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    let entities = scene["entities"].as_array_mut().unwrap();
    entities.retain(|e| e["id"] != 32);
    for e in entities.iter_mut() {
        let id = e["id"].as_u64().unwrap();
        let c = e["components"].as_object_mut().unwrap();
        if id == 30 {
            c.insert("Script".into(), json!({ "path": "scripts/knight.ts" }));
            let init = "{\"character\":{\"view\":\"third\",\"look_from\":\"orbit\"}}";
            c.insert("ScriptInit".into(), json!({ "data": init }));
        }
        if id == 31 {
            c.remove("Material");
            c.insert("Model".into(), json!({ "asset": "kits/locomotion/knight.glb" }));
            let graph = "kits/locomotion/locomotion.animgraph.json";
            c.insert("AnimGraph".into(), json!({ "file": graph }));
            c["ChildOf"]["translation"]["y"] = json!(-0.9);
            c["ChildOf"]["rotation"] = json!({ "x": 0.0, "y": 1.0, "z": 0.0, "w": 0.0 });
        }
    }
    let camera = json!({
        "Camera": { "clear_color": { "r": 0.3, "g": 0.4, "b": 0.6, "a": 1.0 },
                    "projection": { "Perspective": { "fov_y_degrees": 55.0, "near": 0.1, "far": 200.0 } } },
        "LookAt": { "target": { "x": 1.5, "y": 1.0, "z": 0.0 }, "up": { "x": 0.0, "y": 1.0, "z": 0.0 } },
        "Script": { "path": "kits/cameras/camera.ts" },
        "ScriptInit": { "data": "{\"camera\":{\"mode\":\"orbit\",\"target\":\"third\"}}" },
        "Transform": { "translation": { "x": 1.5, "y": 3.0, "z": 6.0 },
                       "rotation": { "x": 0.0, "y": 0.0, "z": 0.0, "w": 1.0 },
                       "scale": { "x": 1.0, "y": 1.0, "z": 1.0 } }
    });
    // A lower id than the character's, so the camera turns first in each tick.
    entities.push(json!({ "id": 25, "name": "orbit", "components": camera }));
    std::fs::write(&path, serde_json::to_string_pretty(&scene).unwrap()).unwrap();
    let near = |p: &str, v: f64| {
        [("gt", v - 0.002), ("lt", v + 0.002)]
            .map(|(op, v)| json!({ "field": { "entity": 30, "path": p, "op": op, "value": v } }))
    };
    let mut assertions: Vec<Value> = Vec::new();
    assertions.extend(near("Transform.translation.x", 2.4608));
    assertions.extend(near("Transform.translation.z", -19.0318));
    // Turned 90 degrees to the right: a quarter turn about +Y.
    assertions.extend(near("Transform.rotation.y", -std::f64::consts::FRAC_1_SQRT_2));
    for (kind, tick, entity) in [
        ("character.jump", 104, 30),
        ("character.land", 151, 30),
        ("character.interact", 422, 30),
        ("anim_state", 104, 31),
        ("anim_state", 151, 31),
    ] {
        assertions.push(json!({ "event": { "kind": kind, "tick": tick, "entity": entity } }));
    }
    assertions.push(json!({ "event": { "kind": "script_error", "at_most": 0 } }));
    let scenario = json!({ "scene": "scenes/kit-characters.scene.json", "seed": 1, "ticks": 460,
                           "input": "tests/kit-characters.inputs.json", "assertions": assertions });
    let r = call(&mut agent, "test_run", json!({ "scenario": scenario }));
    assert_eq!(r["results"][0]["passed"], true, "{}", r["results"][0]);
    let _ = std::fs::remove_dir_all(&root);
}

/// Quests kit (KIT-13): saved in the middle of the three-step quest (two of three herbs in),
/// a loaded copy has the same quest state and tracker text, then finishes it on the same tick
/// with the same hash as the run that never stopped.
#[test]
fn a_quest_saved_in_the_middle_finishes_the_same_after_a_load() {
    let root = temp_dir("quests");
    let mut agent = Agent::new(&root, false);
    call(&mut agent, "project_init", json!({ "path": "game" }));
    let game = root.join("game");
    let mut agent = Agent::new(&game, false);
    call(&mut agent, "kit_add", json!({ "name": "quests" }));
    let scene = "scenes/kit-quests.scene.json";
    let saves = root.join("saves").to_string_lossy().into_owned();
    let start = |agent: &mut Agent, ticks: Option<u64>| {
        let mut input = json!({ "scene": scene, "seed": 1 });
        if let Some(t) = ticks {
            input["ticks"] = json!(t);
        }
        call(agent, "session_start", input)["session"]
            .as_str()
            .unwrap()
            .to_string()
    };
    let quests = |agent: &mut Agent, s: &str| {
        let e = call(agent, "observe_entity", json!({ "session": s, "id": 10 }));
        let state: Value =
            serde_json::from_str(e["components"]["ScriptState"]["data"].as_str().unwrap()).unwrap();
        state["quests"]["run"].clone()
    };
    let tracker = |agent: &mut Agent, s: &str| {
        call(agent, "observe_entity", json!({ "session": s, "id": 11 }))["components"]["UiText"]["text"]
            .clone()
    };
    let a = start(&mut agent, Some(65));
    let mid = quests(&mut agent, &a);
    assert_eq!(mid["herbs"], json!({ "done": false, "n": [1, 2, 0] }), "{mid}");
    assert_eq!(mid["tidy"], json!({ "done": false, "n": [0, 1] }), "{mid}");
    call(
        &mut agent,
        "save_write",
        json!({ "session": a, "slot": "kit", "dir": saves }),
    );
    let b = start(&mut agent, None);
    let l = call(
        &mut agent,
        "save_load",
        json!({ "session": b, "slot": "kit", "dir": saves }),
    );
    assert_eq!(l["exact"], true, "{l}");
    assert_eq!(quests(&mut agent, &b), mid);
    assert_eq!(tracker(&mut agent, &b), tracker(&mut agent, &a));
    let ha = call(&mut agent, "session_step", json!({ "session": a, "ticks": 80 }))["state_hash"].clone();
    let hb = call(&mut agent, "session_step", json!({ "session": b, "ticks": 80 }))["state_hash"].clone();
    assert_eq!(ha, hb);
    let end = quests(&mut agent, &b);
    assert_eq!(end["herbs"]["done"], true, "{end}");
    assert_eq!(end["tidy"]["done"], true, "{end}");
    let _ = std::fs::remove_dir_all(&root);
}

/// Day and night kit (KIT-17): saved at 05:00 of the first day (clock, phase and lamp state
/// all come back), a loaded copy passes dawn, noon, dusk and midnight like the run that never
/// stopped, with the same hash and the same day count.
#[cfg(feature = "save")]
#[test]
fn the_clock_saved_in_the_night_runs_the_same_day_after_a_load() {
    let root = temp_dir("daynight");
    let mut agent = Agent::new(&root, false);
    call(&mut agent, "project_init", json!({ "path": "game" }));
    let game = root.join("game");
    let mut agent = Agent::new(&game, false);
    call(&mut agent, "kit_add", json!({ "name": "daynight" }));
    let scene = "scenes/kit-daynight.scene.json";
    let saves = root.join("saves").to_string_lossy().into_owned();
    let start = |agent: &mut Agent, ticks: Option<u64>| {
        let mut input = json!({ "scene": scene, "seed": 1 });
        if let Some(t) = ticks {
            input["ticks"] = json!(t);
        }
        call(agent, "session_start", input)["session"]
            .as_str()
            .unwrap()
            .to_string()
    };
    let clock = |agent: &mut Agent, s: &str| {
        let e = call(agent, "observe_entity", json!({ "session": s, "id": 10 }));
        let state: Value =
            serde_json::from_str(e["components"]["ScriptState"]["data"].as_str().unwrap()).unwrap();
        state["daynight"].clone()
    };
    // The hash of each state type, so `TimeOfDay` itself must have come back as it was.
    let types = |agent: &mut Agent, s: &str| call(agent, "state_hashes", json!({ "session": s }));
    let a = start(&mut agent, Some(300));
    let mid = clock(&mut agent, &a);
    assert_eq!(mid["phase"], "night", "{mid}");
    assert_eq!(mid["day"], 0, "{mid}");
    call(
        &mut agent,
        "save_write",
        json!({ "session": a, "slot": "kit", "dir": saves }),
    );
    let b = start(&mut agent, None);
    let l = call(
        &mut agent,
        "save_load",
        json!({ "session": b, "slot": "kit", "dir": saves }),
    );
    assert_eq!(l["exact"], true, "{l}");
    assert_eq!(clock(&mut agent, &b), mid);
    assert_eq!(
        types(&mut agent, &b),
        types(&mut agent, &a),
        "the clock itself is saved"
    );
    let ha = call(&mut agent, "session_step", json!({ "session": a, "ticks": 1300 }))["state_hash"].clone();
    let hb = call(&mut agent, "session_step", json!({ "session": b, "ticks": 1300 }))["state_hash"].clone();
    assert_eq!(ha, hb);
    let end = clock(&mut agent, &b);
    assert_eq!(end["day"], 1, "{end}");
    assert_eq!(end["phase"], "night", "{end}");
    let _ = std::fs::remove_dir_all(&root);
}

fn dialogue_game(tag: &str) -> (PathBuf, PathBuf, Agent) {
    let root = temp_dir(tag);
    let mut agent = Agent::new(&root, false);
    call(&mut agent, "project_init", json!({ "path": "game" }));
    let game = root.join("game");
    let mut agent = Agent::new(&game, false);
    call(&mut agent, "kit_add", json!({ "name": "dialogue" }));
    (root, game, agent)
}

#[test]
fn a_dialogue_file_with_a_broken_link_is_refused_with_its_file_and_line() {
    let (root, game, mut agent) = dialogue_game("dialogue-link");
    let file = "scenes/kits/dialogue/guard.dialogue.ts";
    let scene = json!({ "scene": "scenes/kit-dialogue.scene.json", "seed": 1 });
    let good = std::fs::read_to_string(game.join(file)).unwrap();
    let refusal = |agent: &mut Agent, text: &str| {
        std::fs::write(game.join(file), text).unwrap();
        let err = agent.call("session_start", scene.clone()).unwrap_err();
        assert_eq!(err.0[0].code, "script.load", "{:?}", err.0);
        err.0[0].message.clone()
    };

    // One choice of the example now points at a node the file does not have.
    let choice = "* Tell a joke instead. -> joke";
    let line = good.lines().position(|l| l == choice).unwrap() + 1;
    let broken = good.replace(choice, "* Tell a joke instead. -> jokes");
    let message = refusal(&mut agent, &broken);
    let want = format!("dialogue.bad_link: {file}:{line}: \"jokes\" is not a node of this file");
    assert!(message.starts_with(&want), "{message}");
    // The scenario tests refuse it the same way, before any tick runs.
    let run = call(
        &mut agent,
        "test_run",
        json!({ "path": "tests/kit-dialogue.test.json" }),
    );
    assert_eq!(run["failed"], 1, "{run}");
    let error = run["results"][0]["errors"][0]["message"].as_str().unwrap();
    assert!(error.starts_with(&want), "{run}");

    // Every problem of a file is listed, in line order, each with its own line.
    let header = good.lines().take(2).collect::<Vec<_>>().join("\n");
    let text = [
        header.as_str(),           // lines 1 and 2: the import and the call
        "== start",                // 3
        "Guard: Halt.",            // 4
        "~ take coins",            // 5: not an effect
        "-> gate",                 // 6: no such node
        "== start",                // 7: a second `start`
        "[coins >] * Pay. -> END", // 8: half a condition
        "* Leave. -> END",         // 9
        "Guard: Too late.",        // 10: after the choices
        "`);",
        "",
    ]
    .join("\n");
    let message = refusal(&mut agent, &text);
    let codes: Vec<String> = message
        .lines()
        .filter(|l| l.starts_with("dialogue."))
        .map(|l| l.split(": ").take(2).collect::<Vec<_>>().join(": "))
        .collect();
    assert_eq!(
        codes,
        [
            format!("dialogue.syntax: {file}:5"),
            format!("dialogue.bad_link: {file}:6"),
            format!("dialogue.duplicate_node: {file}:7"),
            format!("dialogue.syntax: {file}:8"),
            format!("dialogue.syntax: {file}:10"),
        ],
        "{message}"
    );

    // The file as shipped loads.
    std::fs::write(game.join(file), &good).unwrap();
    call(&mut agent, "session_start", scene);
    let _ = std::fs::remove_dir_all(&root);
}

#[cfg(feature = "save")]
#[test]
fn a_conversation_saved_at_its_choices_goes_on_the_same_after_a_load() {
    let (root, _game, mut agent) = dialogue_game("dialogue-save");
    let saves = root.join("saves").to_string_lossy().into_owned();
    let start = |agent: &mut Agent| {
        let input = json!({ "scene": "scenes/kit-dialogue.scene.json", "seed": 1 });
        call(agent, "session_start", input)["session"]
            .as_str()
            .unwrap()
            .to_string()
    };
    let press = |events: &mut Vec<Value>, tick: u64, input: &str| {
        events.push(json!({ "tick": tick, "input": input, "value": 1.0 }));
        events.push(json!({ "tick": tick + 1, "input": input, "value": 0.0 }));
    };
    let part = |agent: &mut Agent, s: &str, id: u64, component: &str| {
        call(agent, "observe_entity", json!({ "session": s, "id": id }))["components"][component].clone()
    };
    let state = |agent: &mut Agent, s: &str| -> Value {
        serde_json::from_str(part(agent, s, 2, "ScriptState")["data"].as_str().unwrap()).unwrap()
    };

    // Two presses show the first two lines whole and one goes on between them: the choices are up.
    let a = start(&mut agent);
    let mut events = Vec::new();
    for tick in [5, 10, 15] {
        press(&mut events, tick, "key:Space");
    }
    call(
        &mut agent,
        "session_step",
        json!({ "session": a, "ticks": 20, "events": events }),
    );
    let mid = state(&mut agent, &a);
    assert_eq!(mid["dialogue"]["mode"], "choices", "{mid}");
    assert_eq!(mid["dialogue"]["listed"], json!([0, 2]), "{mid}");
    call(
        &mut agent,
        "save_write",
        json!({ "session": a, "slot": "kit", "dir": saves }),
    );
    let b = start(&mut agent);
    let l = call(
        &mut agent,
        "save_load",
        json!({ "session": b, "slot": "kit", "dir": saves }),
    );
    assert_eq!(l["exact"], true, "{l}");
    assert_eq!(state(&mut agent, &b), mid);
    for (id, component) in [(3, "UiContent"), (4, "UiContent"), (4, "UiPanel"), (4, "UiNode")] {
        assert_eq!(
            part(&mut agent, &b, id, component),
            part(&mut agent, &a, id, component)
        );
    }

    // Down and accept take the second choice in both; the last line is shown and closed.
    let mut events = Vec::new();
    press(&mut events, 22, "key:ArrowDown");
    press(&mut events, 27, "key:Enter");
    press(&mut events, 32, "key:Space");
    press(&mut events, 37, "key:Space");
    let step = |agent: &mut Agent, s: &str| {
        call(
            agent,
            "session_step",
            json!({ "session": s, "ticks": 30, "events": events }),
        )["state_hash"]
            .clone()
    };
    let ha = step(&mut agent, &a);
    let hb = step(&mut agent, &b);
    assert_eq!(ha, hb);
    let end = state(&mut agent, &b);
    assert_eq!(end["dialogue"]["mode"], "off", "{end}");
    assert_eq!(end["dialogue"]["ended"], "left", "{end}");
    let _ = std::fs::remove_dir_all(&root);
}

const TRANSLATED_GUARD: &str = "import { dialogue } from \"./dialogue\";
export default dialogue(\"scenes/kits/dialogue/guard.dialogue.ts\", `
== start
{t:who.guard}: Halt. The bridge is closed after dark. {t:guard.halt}
Guard: Five coins and I never saw you. {t:guard.coins}
* Pay five coins. {t:guard.pay} -> pay
* Never mind. -> left

== pay
Guard: Go on. {t:guard.go}

== left
: You walk back up the road.
`);
";

fn strings_table(lang: &str, rows: &[(&str, &str)]) -> String {
    let strings: serde_json::Map<String, Value> = rows.iter().map(|(k, v)| ((*k).into(), json!(v))).collect();
    let table = json!({ "format": "marionette.strings", "version": 1, "language": lang, "strings": strings });
    serde_json::to_string_pretty(&table).unwrap()
}

/// The dialogue kit's scene run `ticks` ticks under a player who picked `language` (None: no
/// host at all), with the recorded presses of `events`.
fn dialogue_in(game: &Path, language: Option<&str>, events: &[(u64, &str)], ticks: u64) -> engine_core::Sim {
    let scene = "scenes/kit-dialogue.scene.json";
    let mut sim = engine_agent::engine::load_file(&game.join(scene), scene, 1).unwrap();
    if let Some(l) = language {
        let mut host = engine_settings::HostSettings::for_project(None, game);
        assert!(host.problems.is_empty(), "{:?}", host.problems);
        host.settings.set("language", &json!(l)).unwrap();
        host.attach(&mut sim.world);
    }
    let mut input = Vec::new();
    for (tick, key) in events {
        for (t, value) in [(*tick, 1.0), (*tick + 1, 0.0)] {
            input.push(engine_input::InputEvent {
                tick: t,
                input: Some((*key).into()),
                value,
                ..engine_input::InputEvent::default()
            });
        }
    }
    engine_input::feed(&mut sim.world, &input).unwrap();
    sim.run(ticks);
    sim
}

/// What panel `id` (a scene id) draws for item `item`: label or button words, tokens resolved.
fn drawn_words(sim: &mut engine_core::Sim, id: u64, item: usize) -> String {
    use engine_ui3d::{UiContent, UiRuntime, UiWidget};
    let content = sim
        .world
        .query::<(&engine_core::scene::SceneId, &UiContent)>()
        .iter(&sim.world)
        .find(|(s, _)| s.0 == id)
        .map(|(_, c)| c.clone())
        .unwrap();
    let rt = sim.world.resource::<UiRuntime>();
    rt.sync_labels(&sim.world);
    match &rt.drawn_content(id, &content).items[item].widget {
        UiWidget::Label { text, .. } | UiWidget::Button { text, .. } => text.clone(),
        other => panic!("not words: {other:?}"),
    }
}

#[test]
fn translated_lines_type_to_one_fraction_in_every_language_and_hash_the_same() {
    let (root, game, mut agent) = dialogue_game("dialogue-lang");
    std::fs::write(
        game.join("scenes/kits/dialogue/guard.dialogue.ts"),
        TRANSLATED_GUARD,
    )
    .unwrap();
    std::fs::create_dir_all(game.join("strings")).unwrap();
    let en: &[(&str, &str)] = &[
        ("who.guard", "Guard"),
        ("guard.halt", "Halt. The bridge is closed after dark."),
        ("guard.coins", "Five coins and I never saw you."),
        ("guard.pay", "Pay five coins."),
        ("guard.go", "Go on."),
    ];
    let fr: &[(&str, &str)] = &[
        ("who.guard", "Garde"),
        ("guard.halt", "Halte. Le pont est fermé la nuit."),
        ("guard.coins", "Cinq pièces et je ne vous ai pas vu."),
        ("guard.pay", "Payer cinq pièces."),
        ("guard.go", "Allez."),
    ];
    std::fs::write(game.join("strings/en.strings.json"), strings_table("en", en)).unwrap();
    std::fs::write(game.join("strings/fr.strings.json"), strings_table("fr", fr)).unwrap();
    // The file passes the language check: every key has a text in both languages.
    let check = call(&mut agent, "l10n_check", json!({}));
    assert_eq!(check["error_count"], 0, "{check}");

    let presses = [(5, "key:Space"), (10, "key:Space"), (15, "key:Space")];
    // Tick 15 of the first line: 10 of its 38 characters are typed, so 263 thousandths.
    let mut hashes = Vec::new();
    for lang in [None, Some("en"), Some("fr")] {
        let mut sim = dialogue_in(&game, lang, &[], 15);
        let words = drawn_words(&mut sim, 3, 2);
        let who = drawn_words(&mut sim, 3, 0);
        match lang {
            None => {
                // No tables: the key is drawn as written, whole, never cut.
                assert_eq!(words, "{t:guard.halt}");
                assert_eq!(who, "{t:who.guard}");
            }
            Some("en") => {
                assert_eq!(words, "Halt. The ", "ten characters of the English text");
                assert_eq!(who, "Guard");
            }
            _ => {
                // Ceil(34 * 263 / 1000) = 9 characters of the French text.
                assert_eq!(words, "Halte. Le", "the same fraction of the French text");
                assert_eq!(who, "Garde");
            }
        }
        hashes.push(sim.state_hash());
    }
    assert!(
        hashes.iter().all(|h| *h == hashes[0]),
        "language moved the hash: {hashes:?}"
    );

    // The whole line, then the choices, in each language.
    for (lang, line, button) in [
        ("en", "Halt. The bridge is closed after dark.", "Pay five coins."),
        ("fr", "Halte. Le pont est fermé la nuit.", "Payer cinq pièces."),
    ] {
        let mut sim = dialogue_in(&game, Some(lang), &presses[..1], 8);
        assert_eq!(drawn_words(&mut sim, 3, 2), line);
        let mut sim = dialogue_in(&game, Some(lang), &presses, 18);
        assert_eq!(drawn_words(&mut sim, 4, 0), button, "the first choice's button");
        assert_eq!(
            drawn_words(&mut sim, 4, 1),
            "Never mind.",
            "a choice without a key"
        );
    }
    let _ = std::fs::remove_dir_all(&root);
}

/// A spawner driven only by messages (`every_seconds` 0) whose things the game destroys keeps
/// spawning (decision 0881). Before, destroyed things stayed in its list, so the cap was
/// reached once and every later `spawn` was refused for good.
#[test]
fn a_message_only_spawner_spawns_again_after_the_game_destroys_its_things() {
    let root = temp_dir("spawn-messages");
    let scenes = root.join("scenes");
    std::fs::create_dir_all(scenes.join("kits/spawners")).unwrap();
    for f in ["spawner.ts", "spawner_body.ts", "shot.prefab.json"] {
        std::fs::copy(
            repo().join("kits/spawners/scenes/kits/spawners").join(f),
            scenes.join("kits/spawners").join(f),
        )
        .unwrap();
    }
    // Every 5 ticks: destroy whatever was spawned, then ask for one more.
    std::fs::write(
        scenes.join("driver.ts"),
        "export function update(self: Entity): void {\n\
         \x20 if (engine.tick % 5 !== 0) return;\n\
         \x20 for (const e of engine.tagged(\"spawned\")) e.destroy();\n\
         \x20 const s = engine.entity(10);\n\
         \x20 if (s !== null) engine.send(s, \"spawn\", { n: 1 });\n\
         }\n",
    )
    .unwrap();
    let init = json!({ "spawner": { "prefab": "kits/spawners/shot.prefab.json", "every_seconds": 0,
        "cap": 2, "life_seconds": 0, "pool": false, "at": { "x": 0, "y": 1, "z": 0 },
        "velocity": { "x": 0, "y": 0, "z": 0 } } });
    let scene = json!({ "format": "marionette.scene", "version": 1,
        "resources": { "PrefabSet": { "files": ["kits/spawners/shot.prefab.json"] } },
        "entities": [
        { "id": 10, "components": { "Script": { "path": "kits/spawners/spawner_body.ts" },
            "ScriptInit": { "data": init.to_string() } } },
        { "id": 20, "components": { "Script": { "path": "driver.ts" } } } ] });
    std::fs::write(scenes.join("messages.scene.json"), scene.to_string()).unwrap();
    let mut agent = Agent::new(&root, false);
    let e = call(
        &mut agent,
        "observe_entity",
        json!({ "scene": "scenes/messages.scene.json", "seed": 1, "ticks": 101, "id": 10 }),
    );
    let data: Value = serde_json::from_str(e["components"]["ScriptState"]["data"].as_str().unwrap()).unwrap();
    let total = data["spawner"]["total"].clone();
    assert_eq!(total, json!(20), "one spawn per message, twenty messages");
}

/// A cut from a default (`follow`) camera to `top` takes the top view's own numbers (decision
/// 0881). Before, every `follow` default counted as set by the scene and won: distance 8 and
/// pitch 25, not a view from above.
#[test]
fn a_cut_from_follow_takes_the_new_modes_numbers() {
    let root = temp_dir("camera-cut");
    let kit = root.join("scenes/kits/cameras");
    std::fs::create_dir_all(&kit).unwrap();
    for f in ["camera.ts", "runner.ts"] {
        std::fs::copy(
            repo().join("kits/cameras/scenes/kits/cameras").join(f),
            kit.join(f),
        )
        .unwrap();
    }
    let at = json!({ "translation": { "x": 0, "y": 6, "z": 10 }, "rotation": { "x": 0, "y": 0, "z": 0, "w": 1 },
        "scale": { "x": 1, "y": 1, "z": 1 } });
    let runner = json!({ "runner": { "cues": [ { "tick": 2, "to": "cam", "kind": "camera.cut",
        "detail": { "mode": "top", "seconds": 0 } } ] } });
    let scene = json!({ "format": "marionette.scene", "version": 1, "entities": [
        { "id": 1, "name": "cam", "components": {
            "Camera": { "clear_color": { "r": 0, "g": 0, "b": 0, "a": 1 },
                "projection": { "Perspective": { "fov_y_degrees": 55.0, "near": 0.1, "far": 200.0 } } },
            "LookAt": { "target": { "x": 0, "y": 0, "z": 0 }, "up": { "x": 0, "y": 1, "z": 0 } },
            "Script": { "path": "kits/cameras/camera.ts" }, "Transform": at } },
        { "id": 2, "name": "player", "components": { "Tags": { "tags": ["player"] },
            "Script": { "path": "kits/cameras/runner.ts" }, "ScriptInit": { "data": runner.to_string() },
            "Transform": at } } ] });
    std::fs::write(root.join("scenes/cut.scene.json"), scene.to_string()).unwrap();
    let mut agent = Agent::new(&root, false);
    let e = call(
        &mut agent,
        "observe_entity",
        json!({ "scene": "scenes/cut.scene.json", "seed": 1, "ticks": 10, "id": 1 }),
    );
    let data: Value = serde_json::from_str(e["components"]["ScriptState"]["data"].as_str().unwrap()).unwrap();
    assert_eq!(data["camera"]["mode"], "top", "{data}");
    assert_eq!(data["camera"]["pitch"], json!(62), "{data}");
    assert_eq!(data["camera"]["distance"], json!(16), "{data}");
}
