//! Proofs for automatic playtests (decision 0639, package TLS-7), through the operation table
//! (the code the CLI and the MCP server run).
//!
//! 1. Planted faults: a walled-in pickup and a one-way pit are named with their positions,
//!    by the explorer and by the random player, and the heat map is written.
//! 2. The same goal gives the same report twice.
//! 3. A bot written as a script reaches the exit, and so does the explorer.
//! 4. Bad goals are refused as data.
//! 5. (release, `--ignored`) The starter's maze and platformer: the playtest written into the
//!    made game wins them without the hand-written autopilot, and replaying the autopilot's
//!    key wins at the tick `game_make` measured.

use engine_agent::Agent;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

fn fixture() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/playtest")
}

/// A copy of the fixture project, so the heat map never lands in the repository.
fn project(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("sproutyard-playtest-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    copy(&fixture(), &d);
    d
}

fn copy(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for e in std::fs::read_dir(from).unwrap() {
        let p = e.unwrap().path();
        let target = to.join(p.file_name().unwrap());
        if p.is_dir() {
            copy(&p, &target);
        } else {
            std::fs::copy(&p, &target).unwrap();
        }
    }
}

fn player<'a>(report: &'a Value, name: &str) -> &'a Value {
    report["players"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["player"] == name)
        .unwrap_or_else(|| panic!("no player {name} in {report}"))
}

fn has_place(list: &Value, x: f64, ys: &[f64]) -> bool {
    list.as_array().is_some_and(|l| {
        l.iter()
            .any(|d| d["at"][0] == x && ys.iter().any(|y| d["at"][1] == *y))
    })
}

#[test]
fn planted_faults_are_named_with_positions() {
    let root = project("faults");
    let mut agent = Agent::new(&root, false);
    let r = agent
        .call(
            "playtest_run",
            json!({"path": "faults.playtest.json", "heatmap": "out/heat.png"}),
        )
        .unwrap();
    // The walled-in pickup (id 4 at tile 6,1) is the only one no player reached.
    assert_eq!(r["never_reached_count"], 1, "{r}");
    assert_eq!(r["never_reached"][0]["id"], 4, "{r}");
    assert_eq!(r["never_reached"][0]["at"], json!([6.0, -1.0, 0.0]), "{r}");
    // The pit under the one-way drop (tiles 3,2 and 3,3) is a dead end for both players.
    let explorer = player(&r, "explorer");
    assert!(
        has_place(&explorer["dead_ends"], 3.0, &[-2.0, -3.0]),
        "explorer: {explorer}"
    );
    let random = player(&r, "random");
    assert!(
        has_place(&random["dead_ends"], 3.0, &[-2.0, -3.0]),
        "random: {random}"
    );
    assert_eq!(random["trapped"], 2, "{random}");
    // `won` needs the walled-in pickup, so nobody wins.
    assert_eq!(explorer["wins"], 0);
    assert_eq!(r["cut_short"], false);
    // One heat map, 4 pixels a cell over the 10 x 7 tiles the players could see.
    let png = std::fs::read(root.join("out/heat.png")).unwrap();
    assert_eq!(&png[1..4], b"PNG");
    assert_eq!(r["heatmap"]["axes"], "xy");
    // The answer stays inside the 2 KB rule.
    assert!(r.to_string().len() < 2048, "{} bytes", r.to_string().len());
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn the_same_goal_gives_the_same_report() {
    let root = project("same");
    let mut agent = Agent::new(&root, false);
    let a = agent
        .call("playtest_run", json!({"path": "faults.playtest.json"}))
        .unwrap();
    let b = agent
        .call("playtest_run", json!({"path": "faults.playtest.json"}))
        .unwrap();
    assert_eq!(a, b);
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn a_bot_script_and_the_explorer_reach_the_exit() {
    let root = project("bot");
    let mut agent = Agent::new(&root, false);
    let r = agent
        .call("playtest_run", json!({"path": "exit.playtest.json"}))
        .unwrap();
    let bot = player(&r, "script scripts/bot.ts");
    assert_eq!(bot["wins"], 1, "{r}");
    // 14 steps of 4 ticks on the shortest way, from the first period the bot chose.
    assert!(bot["ticks_to_win"]["min"].as_u64().unwrap() <= 64, "{bot}");
    let explorer = player(&r, "explorer");
    assert_eq!(explorer["wins"], 1, "{r}");
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn bad_goals_are_refused_as_data() {
    let root = project("bad");
    let mut agent = Agent::new(&root, false);
    let goal = |extra: Value| {
        let mut g = json!({
            "scene": "grid.scene.json", "ticks": 60, "win": {"event": "won"}, "track": "player",
            "actions": [{"action": "move_x", "values": [-1, 0, 1]}],
        });
        for (k, v) in extra.as_object().unwrap() {
            g[k] = v.clone();
        }
        json!({"goal": g})
    };
    // A random player needs choices.
    let e = agent
        .call("playtest_run", goal(json!({"actions": []})))
        .unwrap_err();
    assert!(e.to_string().contains("at least two choices"), "{e}");
    // Too many combinations.
    let many: Vec<Value> = (0..4)
        .map(|i| json!({"action": format!("a{i}"), "values": [-1, 0, 1]}))
        .collect();
    let e = agent
        .call("playtest_run", goal(json!({"actions": many})))
        .unwrap_err();
    assert!(e.to_string().contains("more than 64 choices"), "{e}");
    // A heat map must be a PNG; the goal file must exist.
    let e = agent
        .call(
            "playtest_run",
            json!({"path": "faults.playtest.json", "heatmap": "heat.txt", "seconds": 0}),
        )
        .unwrap_err();
    assert!(e.to_string().contains(".png"), "{e}");
    assert!(
        agent
            .call("playtest_run", json!({"path": "missing.playtest.json"}))
            .is_err()
    );
    let _ = std::fs::remove_dir_all(&root);
}

/// The made games' own goal files. Release only: the explorer simulates up to eight times
/// the level's proof budget per seed (CI's budget job runs it with `--ignored`).
#[test]
#[ignore = "release only: cargo test --release -p engine-cli --test playtest -- --ignored"]
fn starter_games_are_won_without_their_autopilot() {
    let root = std::env::temp_dir().join(format!("sproutyard-playtest-starter-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).unwrap();
    std::fs::write(
        root.join("marionette.json"),
        r#"{"format":"marionette.project","name":"t","version":1}"#,
    )
    .unwrap();
    let mut agent = Agent::new(&root, false);
    for (name, prompt) in [
        (
            "maze",
            "a cozy game where you play as a moth who collects paper lanterns and avoids bats",
        ),
        (
            "platformer",
            "a space platformer, jump over alien slime and collect star crystals",
        ),
    ] {
        let made = agent
            .call(
                "game_make",
                json!({"path": name, "prompt": prompt, "skip_interview": true}),
            )
            .unwrap();
        let mut game = Agent::new(root.join(name), false);
        let r = game
            .call(
                "playtest_run",
                json!({"heatmap": "tests/heat.png", "seconds": 900}),
            )
            .unwrap();
        println!("{name}: {r}");
        assert_eq!(r["cut_short"], false, "{name}");
        // The autopilot's key, replayed as input, wins every seed, seed 1 at the time
        // game_make measured (it reports tenths of a second: 6 ticks).
        let auto = player(&r, "input tests/autoplay.inputs.json");
        assert_eq!(auto["wins"], auto["runs"], "{name}: {auto}");
        let measured = (made["autoplay"]["seconds"].as_f64().unwrap() * 60.0).round() as u64;
        let min = auto["ticks_to_win"]["min"].as_u64().unwrap();
        let max = auto["ticks_to_win"]["max"].as_u64().unwrap();
        assert!(
            min <= measured + 6 && measured <= max + 6,
            "{name}: {measured} vs {auto}"
        );
        // The explorer wins without the autopilot.
        let explorer = player(&r, "explorer");
        assert!(explorer["wins"].as_u64().unwrap() >= 1, "{name}: {explorer}");
    }
    let _ = std::fs::remove_dir_all(&root);
}

/// Decision 0885: a lose event ends the run where it happens, so a game that keeps ticking
/// and emits the win later is counted as lost, not won.
#[test]
fn a_lose_event_ends_the_run_before_a_later_win() {
    let root = project("lose");
    std::fs::write(
        root.join("scripts/referee.ts"),
        "export function update(self: Entity): void {\n  if (engine.tick == 20) engine.emit(\"game_over\", {});\n  if (engine.tick == 40) engine.emit(\"finish\", {});\n}\n",
    )
    .unwrap();
    let scene_path = root.join("grid.scene.json");
    let mut scene: Value = serde_json::from_str(&std::fs::read_to_string(&scene_path).unwrap()).unwrap();
    scene["entities"].as_array_mut().unwrap().push(
        json!({ "id": 9, "name": "referee", "components": { "Script": { "path": "scripts/referee.ts" } } }),
    );
    std::fs::write(&scene_path, scene.to_string()).unwrap();
    let mut agent = Agent::new(&root, false);
    let goal = json!({
        "scene": "grid.scene.json", "seeds": [1], "ticks": 200, "every": 4,
        "win": { "event": "finish" }, "lose": { "event": "game_over" },
        "actions": [ { "action": "move_x", "values": [-1, 0, 1] } ],
        "track": "player", "players": [ { "kind": "random" } ]
    });
    let r = agent.call("playtest_run", json!({ "goal": goal })).unwrap();
    let random = player(&r, "random");
    assert_eq!(random["wins"], 0, "{r}");
    assert_eq!(random["losses"], 1, "{r}");
    let _ = std::fs::remove_dir_all(&root);
}
