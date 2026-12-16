//! Models inside a running game (decision 0665, roadmap AI-7), end to end on the
//! talking-character example `examples/talking-keeper.scene.json`:
//! - with the mock provider every ask is answered by the "model", and the run's recording
//!   replays to the same state hash with no provider and no host at all;
//! - without a provider every ask gets a scripted fallback, by `when` and then in turn;
//! - the budget (requests per minute, tokens) and an unreachable provider turn asks into
//!   fallbacks; a scene that opted in with no budget does not start;
//! - player text reaches the provider only while a `UiText` shows the game's notice;
//! - an answer that does not fit the declared fields is refused inside the simulation too.

use engine_agent::Agent;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

const SCENE: &str = "talking-keeper.scene.json";
const ASK_FILE: &str = "ferry-keeper.ask.json";

fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// A folder with the example's three files, so recordings and edits stay out of the
/// repository.
fn game(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("sproutyard-ask-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(d.join("scripts")).unwrap();
    let ex = repo().join("examples");
    for f in [SCENE, ASK_FILE, "scripts/ferry-keeper.ts"] {
        std::fs::copy(ex.join(f), d.join(f)).unwrap();
    }
    d
}

fn edit_json(path: &Path, f: impl FnOnce(&mut Value)) {
    let mut v: Value = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
    f(&mut v);
    std::fs::write(path, serde_json::to_string_pretty(&v).unwrap()).unwrap();
}

fn run(dir: &Path, input: Value) -> Value {
    let mut a = Agent::new(dir.to_path_buf(), false);
    let mut args = json!({ "scene": SCENE, "seed": 1, "ticks": 1000 });
    for (k, v) in input.as_object().unwrap() {
        args[k] = v.clone();
    }
    a.call("scene_run", args).unwrap()
}

/// The answers of a recording, as parsed JSON.
fn answers(dir: &Path, file: &str) -> Vec<Value> {
    let v: Value = serde_json::from_str(&std::fs::read_to_string(dir.join(file)).unwrap()).unwrap();
    v["events"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|e| e["answer"].as_str())
        .map(|a| serde_json::from_str(a).unwrap())
        .collect()
}

#[test]
fn mock_answers_and_the_recording_replays_without_the_provider() {
    let dir = game("mock");
    let live = run(&dir, json!({ "ask": "provider", "record": "keeper.inputs.json" }));
    assert_eq!(live["ask"]["asks"], 4, "{live}");
    assert_eq!(live["ask"]["model"], 4, "{live}");
    let got = answers(&dir, "keeper.inputs.json");
    assert_eq!(got.len(), 4);
    assert!(got.iter().all(|a| a["from"] == "model" && a["entity"] == 2));
    // The ask at tick 60 is read before tick 61 and answered `wait_ticks` (20) later.
    let first: Value =
        serde_json::from_str(&std::fs::read_to_string(dir.join("keeper.inputs.json")).unwrap()).unwrap();
    assert_eq!(first["events"][0]["tick"], 81);

    let replay = run(&dir, json!({ "input": "keeper.inputs.json" }));
    assert_eq!(
        replay["state_hash"], live["state_hash"],
        "the replay needs no provider"
    );
    let unanswered = run(&dir, json!({}));
    assert_ne!(
        unanswered["state_hash"], live["state_hash"],
        "the answers change the game"
    );
}

#[test]
fn fallbacks_match_when_then_take_turns() {
    let dir = game("fallback");
    let out = run(&dir, json!({ "ask": "fallback", "record": "f.inputs.json" }));
    assert_eq!(out["ask"]["fallback"]["no_provider"], 4, "{out}");
    let says: Vec<String> = answers(&dir, "f.inputs.json")
        .iter()
        .map(|a| {
            assert_eq!(a["why"], "no_provider");
            a["data"]["say"].as_str().unwrap().to_string()
        })
        .collect();
    assert_eq!(
        says,
        [
            "Evening. Step aboard when you are ready.",
            "One coin a head. Carts are two.",
            "Safe as the river lets it be. Keep your hands in.",
            "Hm. We leave when the lamp is lit.",
        ]
    );
}

#[test]
fn budgets_and_an_unreachable_provider_fall_back() {
    // Two requests a minute: the third and fourth asks (within one minute) fall back.
    let dir = game("per-minute");
    edit_json(&dir.join(ASK_FILE), |v| v["budget"]["per_minute"] = json!(2));
    let out = run(&dir, json!({ "ask": "provider" }));
    assert_eq!(out["ask"]["model"], 2, "{out}");
    assert_eq!(out["ask"]["fallback"]["budget"], 2, "{out}");

    // Tokens for one answer only.
    let dir = game("tokens");
    edit_json(&dir.join(ASK_FILE), |v| v["budget"]["tokens"] = json!(200));
    let out = run(&dir, json!({ "ask": "provider" }));
    assert_eq!(out["ask"]["model"], 1, "{out}");
    assert_eq!(out["ask"]["fallback"]["budget"], 3, "{out}");
    assert!(out["ask"]["tokens"].as_u64().unwrap() <= 200);

    // A network provider in a build or session without the network (or its key).
    let dir = game("offline");
    std::fs::write(
        dir.join("providers.json"),
        r#"{ "format": "marionette.providers/1", "language": { "provider": "claude" } }"#,
    )
    .unwrap();
    let out = run(&dir, json!({ "ask": "provider" }));
    assert_eq!(out["ask"]["fallback"]["offline"], 4, "{out}");
    assert_eq!(out["ask"]["usd"], 0.0);
}

#[test]
fn opting_in_without_a_budget_does_not_start() {
    let dir = game("no-budget");
    edit_json(&dir.join(ASK_FILE), |v| {
        v.as_object_mut().unwrap().remove("budget");
    });
    let mut a = Agent::new(dir.clone(), false);
    let e = a
        .call("scene_run", json!({ "scene": SCENE, "ticks": 10 }))
        .unwrap_err();
    assert_eq!(e.0[0].code, engine_ask::codes::NO_BUDGET, "{e}");
    // A bad mode is refused before anything runs.
    let e = a
        .call("scene_run", json!({ "scene": SCENE, "ticks": 10, "ask": "live" }))
        .unwrap_err();
    assert_eq!(e.0[0].code, "agent.bad_input", "{e}");
}

#[test]
fn player_text_needs_the_notice_on_screen() {
    let dir = game("player");
    let script = std::fs::read_to_string(dir.join("scripts/ferry-keeper.ts"))
        .unwrap()
        .replace("{ id: n, text: line }", "{ id: n, text: line, player: true }");
    std::fs::write(dir.join("scripts/ferry-keeper.ts"), script).unwrap();
    let notice = "Your words go to an AI model.";
    edit_json(&dir.join(ASK_FILE), |v| v["notice"] = json!(notice));
    let out = run(&dir, json!({ "ask": "provider" }));
    assert_eq!(out["ask"]["fallback"]["player_text"], 4, "not shown yet: {out}");

    edit_json(&dir.join(SCENE), |v| {
        let title = v["entities"]
            .as_array_mut()
            .unwrap()
            .iter_mut()
            .find(|e| e["name"] == "title")
            .unwrap();
        title["components"]["UiText"]["text"] = json!(format!("The ferry keeper. {notice}"));
    });
    let out = run(&dir, json!({ "ask": "provider" }));
    assert_eq!(out["ask"]["model"], 4, "shown: {out}");
}

#[test]
fn an_answer_that_does_not_fit_is_refused_in_the_simulation() {
    let dir = game("refused");
    let bad = json!({ "id": 0, "entity": 2, "from": "model",
                      "data": { "say": "Aye.", "mood": "furious", "trust": 9 } });
    let good = json!({ "id": 1, "entity": 2, "from": "model",
                       "data": { "say": "Aye.", "mood": "glad", "trust": 1 } });
    let events = vec![
        engine_input::InputEvent::answer(81, bad.to_string()),
        engine_input::InputEvent::answer(90, good.to_string()),
    ];
    let a = Agent::new(dir.clone(), false);
    let mut sim = a.load_sim(SCENE, 1).unwrap();
    engine_input::feed(&mut sim.world, &events).unwrap();
    sim.run(100);
    let kinds: Vec<(String, Value)> = sim
        .events()
        .since(0)
        .filter(|e| e.kind.starts_with("ask"))
        .map(|e| (e.kind.clone(), e.detail.clone()))
        .collect();
    let refused = kinds.iter().find(|(k, _)| k == "ask_refused").unwrap();
    assert_eq!(refused.1["code"], engine_ask::codes::BAD_ANSWER);
    assert_eq!(refused.1["id"], 0);
    let answered = kinds.iter().find(|(k, _)| k == "ask_answer").unwrap();
    assert_eq!(answered.1["data"]["mood"], "glad");
    assert_eq!(answered.1["from"], "model");
    // A recording of this run carries both answers as they came.
    let rec = engine_input::recording(&sim.world);
    assert_eq!(rec.events.iter().filter(|e| e.answer.is_some()).count(), 2);
}
