//! Many agents, one project (roadmap AI-4, decisions 0659 and 0660): three scripted agents in
//! three clones, each on its own branch, claim work and edit one scene; the branches are then
//! merged with git through the scene merge driver. Ids both branches took are renumbered with
//! their references, the merged scene validates and runs, a field changed two ways stops the
//! merge with both values, and `handoff_status` shows claims of other branches after a fetch.
//!
//! Needs `git` on the path (every CI runner has it).

use engine_agent::Agent;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::process::Command;

const SCENE: &str = "game/scenes/main.scene.json";

fn temp_dir(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("sproutyard-agents-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

/// Runs git in `dir` with a fixed identity; returns (success, stdout + stderr).
fn git_try(dir: &Path, args: &[&str]) -> (bool, String) {
    let out = Command::new("git")
        .current_dir(dir)
        .args(args)
        .env("GIT_AUTHOR_NAME", "agent")
        .env("GIT_AUTHOR_EMAIL", "agent@example.invalid")
        .env("GIT_COMMITTER_NAME", "agent")
        .env("GIT_COMMITTER_EMAIL", "agent@example.invalid")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .output()
        .unwrap();
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    (out.status.success(), text)
}

fn git(dir: &Path, args: &[&str]) -> String {
    let (ok, text) = git_try(dir, args);
    assert!(ok, "git {args:?} in {}: {text}", dir.display());
    text
}

fn call(agent: &mut Agent, op: &str, input: Value) -> Value {
    agent
        .call(op, input.clone())
        .unwrap_or_else(|e| panic!("{op} {input}: {}", serde_json::to_string(&e).unwrap()))
}

/// Switches the scene merge driver on the way `project_init` prints it (the program named by
/// its full path, as the test builds it).
fn driver_on(dir: &Path) {
    let exe = env!("CARGO_BIN_EXE_sproutyard").replace('\\', "/");
    git(
        dir,
        &[
            "config",
            "merge.sproutyard-scene.driver",
            &format!("\"{exe}\" scene merge %O %A %B"),
        ],
    );
}

/// A clone of `origin` on a new branch, with the scene merge driver on.
fn clone(root: &Path, origin: &Path, name: &str, branch: &str) -> PathBuf {
    git(root, &["clone", "-q", &origin.to_string_lossy(), name]);
    let dir = root.join(name);
    driver_on(&dir);
    git(&dir, &["checkout", "-q", "-b", branch]);
    dir
}

fn scene(dir: &Path) -> Value {
    serde_json::from_str(&std::fs::read_to_string(dir.join(SCENE)).unwrap()).unwrap()
}

fn entity<'a>(scene: &'a Value, name: &str) -> &'a Value {
    scene["entities"]
        .as_array()
        .unwrap()
        .iter()
        .find(|e| e["name"] == name)
        .unwrap_or_else(|| panic!("no entity `{name}` in {scene}"))
}

fn create(agent: &mut Agent, name: &str, components: Value) -> u64 {
    let out = call(
        agent,
        "entity_create",
        json!({ "scene": "scenes/main.scene.json", "name": name, "components": components }),
    );
    out["id"].as_u64().unwrap()
}

fn child_of(parent: u64) -> Value {
    json!({ "parent": parent, "translation": { "x": 0.0, "y": 1.0, "z": 0.0 },
            "rotation": { "x": 0.0, "y": 0.0, "z": 0.0, "w": 1.0 },
            "scale": { "x": 1.0, "y": 1.0, "z": 1.0 } })
}

fn claim(agent: &mut Agent, topic: &str, area: &str, branch: &str) -> Result<Value, String> {
    agent
        .call(
            "handoff_claim",
            json!({ "topic": topic, "date": "2026-12-13", "summary": format!("add the {topic}"),
                    "areas": [area], "branch": branch }),
        )
        .map_err(|e| serde_json::to_string(&e).unwrap())
}

fn commit_push(dir: &Path, branch: &str, message: &str) {
    git(dir, &["add", "-A"]);
    git(dir, &["commit", "-q", "-m", message]);
    git(dir, &["push", "-q", "origin", branch]);
}

#[test]
fn three_agents_on_three_branches_merge_one_scene() {
    let root = temp_dir("three");
    let origin = root.join("origin.git");
    git(
        &root,
        &["init", "-q", "--bare", "-b", "main", &origin.to_string_lossy()],
    );

    // The project, made by `project_init`, on main.
    git(&root, &["clone", "-q", &origin.to_string_lossy(), "setup"]);
    let setup = root.join("setup");
    git(&setup, &["symbolic-ref", "HEAD", "refs/heads/main"]);
    driver_on(&setup);
    let init = call(
        &mut Agent::new(&setup, false),
        "project_init",
        json!({ "path": "game" }),
    );
    assert_eq!(
        std::fs::read_to_string(setup.join("game/.gitattributes")).unwrap(),
        "*.scene.json merge=sproutyard-scene\n"
    );
    assert_eq!(
        init["merge_driver"],
        "git config merge.sproutyard-scene.driver \"sproutyard scene merge %O %A %B\""
    );
    commit_push(&setup, "main", "new game");
    let base = scene(&setup);
    let ball = entity(&base, "ball")["id"].as_u64().unwrap();

    // Agent A: a lamp (takes the next id) and the ball moved.
    let a = clone(&root, &origin, "a", "agent-a");
    let mut agent_a = Agent::new(a.join("game"), false);
    claim(&mut agent_a, "lamp", "assets/lamp", "agent-a").unwrap();
    let lamp = create(
        &mut agent_a,
        "lamp",
        json!({ "Position": { "x": 2.0, "y": 3.0, "z": 0.0 } }),
    );
    call(
        &mut agent_a,
        "component_set",
        json!({ "scene": "scenes/main.scene.json", "id": ball, "component": "Position",
                "value": { "x": -4.0, "y": 0.5, "z": 0.0 } }),
    );
    commit_push(&a, "agent-a", "lamp");

    // Agent B sees A's claim after a fetch, is refused A's area, and adds a crate with a lid
    // on it: the same new id as A's lamp.
    let b = clone(&root, &origin, "b", "agent-b");
    let mut agent_b = Agent::new(b.join("game"), false);
    let status = call(&mut agent_b, "handoff_status", json!({}));
    assert_eq!(status["remote_claims"].as_array().unwrap().len(), 1, "{status}");
    assert_eq!(status["remote_claims"][0]["topic"], "lamp");
    assert_eq!(status["remote_claims"][0]["found_on"], json!(["origin/agent-a"]));
    let refused = claim(&mut agent_b, "lights", "assets/lamp/bulb.png", "agent-b").unwrap_err();
    assert!(
        refused.contains("handoff.overlap") && refused.contains("agent-a"),
        "{refused}"
    );
    claim(&mut agent_b, "crate", "assets/crate", "agent-b").unwrap();
    let crate_id = create(
        &mut agent_b,
        "crate",
        json!({ "Position": { "x": 0.0, "y": 0.0, "z": 3.0 } }),
    );
    assert_eq!(crate_id, lamp, "both branches take the same next id");
    let lid = create(&mut agent_b, "lid", json!({ "ChildOf": child_of(crate_id) }));
    commit_push(&b, "agent-b", "crate");

    // Agent C: a door (the same id again), and the ball's other component.
    let c = clone(&root, &origin, "c", "agent-c");
    let mut agent_c = Agent::new(c.join("game"), false);
    let status = call(&mut agent_c, "handoff_status", json!({}));
    assert_eq!(status["remote_claims"].as_array().unwrap().len(), 2, "{status}");
    claim(&mut agent_c, "door", "assets/door", "agent-c").unwrap();
    let door = create(
        &mut agent_c,
        "door",
        json!({ "Position": { "x": 5.0, "y": 0.0, "z": 0.0 } }),
    );
    assert_eq!(door, lamp);
    call(
        &mut agent_c,
        "component_set",
        json!({ "scene": "scenes/main.scene.json", "id": ball, "component": "Velocity",
                "value": { "x": 0.0, "y": 0.0, "z": 2.0 } }),
    );
    commit_push(&c, "agent-c", "door");

    // Merging all three into main: the driver joins the scene; the claim files are separate.
    git(&setup, &["fetch", "-q"]);
    for branch in ["origin/agent-a", "origin/agent-b", "origin/agent-c"] {
        git(&setup, &["merge", "-q", "--no-edit", branch]);
    }
    let merged = scene(&setup);
    let ids: Vec<u64> = ["lamp", "crate", "lid", "door"]
        .iter()
        .map(|n| entity(&merged, n)["id"].as_u64().unwrap())
        .collect();
    assert_eq!(ids[0], lamp, "the first merged branch keeps its ids");
    let mut unique = ids.clone();
    unique.sort_unstable();
    unique.dedup();
    assert_eq!(unique.len(), 4, "every entity has its own id: {ids:?}");
    assert_eq!(
        entity(&merged, "lid")["components"]["ChildOf"]["parent"],
        json!(ids[1]),
        "the lid still hangs from the crate after the crate moved id"
    );
    assert_eq!(ids[2], lid, "the lid's id collided with nothing, so it keeps it");
    let ball_now = entity(&merged, "ball");
    assert_eq!(ball_now["components"]["Position"]["x"], json!(-4.0));
    assert_eq!(ball_now["components"]["Velocity"]["z"], json!(2.0));
    for t in ["lamp", "crate", "door"] {
        assert!(setup.join(format!("game/docs/ai/claims/{t}.claim.json")).exists());
    }

    // The merged project validates, is canonical, and runs the same twice.
    let mut game = Agent::new(setup.join("game"), false);
    let v = call(&mut game, "project_validate", json!({}));
    assert_eq!(v["ok"], true, "{v}");
    let one = call(
        &mut game,
        "scene_validate",
        json!({ "scene": "scenes/main.scene.json" }),
    );
    assert_eq!(one["canonical"], true, "{one}");
    let run = |game: &mut Agent| {
        call(
            game,
            "scene_run",
            json!({ "scene": "scenes/main.scene.json", "seed": 1, "ticks": 30 }),
        )["state_hash"]
            .clone()
    };
    assert_eq!(run(&mut game), run(&mut game));

    // A field both sides changed stops the merge with both values; the file stays a scene.
    git(&setup, &["checkout", "-q", "-b", "left"]);
    let set_x = |dir: &Path, x: f32| {
        call(
            &mut Agent::new(dir.join("game"), false),
            "component_set",
            json!({ "scene": "scenes/main.scene.json", "id": ball, "component": "Position",
                    "value": { "x": x, "y": 0.5, "z": 0.0 } }),
        );
    };
    set_x(&setup, 1.0);
    git(&setup, &["commit", "-q", "-am", "left"]);
    git(&setup, &["checkout", "-q", "-b", "right", "main"]);
    set_x(&setup, 7.0);
    git(&setup, &["commit", "-q", "-am", "right"]);
    let (ok, text) = git_try(&setup, &["merge", "--no-edit", "left"]);
    assert!(!ok, "a conflict must stop the merge: {text}");
    assert!(text.contains("scene.merge_conflict"), "{text}");
    assert!(
        text.contains(&format!("/entities/{ball}/components/Position/x")),
        "{text}"
    );
    assert!(text.contains("ours 7") && text.contains("theirs 1"), "{text}");
    let kept = scene(&setup);
    assert_eq!(entity(&kept, "ball")["components"]["Position"]["x"], json!(7.0));
    git(&setup, &["merge", "--abort"]);

    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn handoff_status_without_git_lists_no_remote_claims() {
    let root = temp_dir("nogit");
    let mut agent = Agent::new(&root, false);
    call(&mut agent, "handoff_init", json!({}));
    let status = call(&mut agent, "handoff_status", json!({}));
    assert_eq!(status["remote_claims"], json!([]));
    let _ = std::fs::remove_dir_all(&root);
}
