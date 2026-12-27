//! Proofs for the game starter (decision 0150): a prompt or a brief becomes a playable,
//! tested project through the operation table (the code the CLI and the MCP server run).
//!
//! 1. Every template and view: `game_make` from a prompt writes a project whose autopilot test
//!    wins and whose idle test does not, and `test_run` passes in the new project.
//! 2. The same brief makes byte-identical files (levels, scripts, tests, hashes).
//! 3. `refresh` keeps edits outside the script's CONFIG block and re-pins the tests.
//! 4. Bad briefs are refused with every problem listed.
//! 5. The interview (decision 0151): a bare prompt is refused until the person was asked;
//!    answers change the brief and are kept in interview.json.
//! 9. The physics toy (decision 0672): its example game draws its reference image.
//! 10. The arena shooter (decision 0679): its example game draws its reference image.
//! 11. The tower defence (decision 0691): its example game draws its reference image.
//! 12. The endless runner (decision 0690): its example game draws its reference image.
//! 13. The grid puzzle (decision 0739): its example game draws its reference image.
//! 14. The card game (decision 0741): its example game draws its reference image.
//! 15. The first-person rooms (decision 0742): its example game draws its reference image.
//! 16. The third-person adventure (decision 0744): its example game draws its reference image.
//! 17. The tile-map village (decision 0748): its example game draws its reference image, and
//!     its conversation and quest run by hand and by the autopilot.
//! 18. The story game (decision 0747): its example game draws its reference image.
//! 19. The story game: each autopilot key plays to its own ending, the first to the true one.
//! 20. The racing game (decision 0753): its example game draws its reference image.

use engine_agent::Agent;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

fn temp_root(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("sproutyard-starter-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    std::fs::write(
        d.join("marionette.json"),
        r#"{"format":"marionette.project","name":"t","version":1}"#,
    )
    .unwrap();
    d
}

fn files(dir: &Path, base: &Path, out: &mut Vec<(String, Vec<u8>)>) {
    let mut entries: Vec<_> = std::fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().path())
        .collect();
    entries.sort();
    for p in entries {
        if p.is_dir() {
            files(&p, base, out);
        } else {
            out.push((
                p.strip_prefix(base).unwrap().to_string_lossy().replace('\\', "/"),
                std::fs::read(&p).unwrap(),
            ));
        }
    }
}

const PROMPTS: [(&str, &str, &str); 14] = [
    (
        "maze2d",
        "a cozy game where you play as a moth who collects paper lanterns and avoids bats",
        "2d",
    ),
    (
        "maze3d",
        "a 3d neon city maze: a courier robot collects data chips and dodges drones",
        "3d",
    ),
    (
        "platformer",
        "a space platformer, jump over alien slime and collect star crystals",
        "2d",
    ),
    (
        "physics",
        "a marble rolling down ramps and seesaws, bouncing off springs to collect gems",
        "2d",
    ),
    (
        "arena",
        "a twin-stick arena shooter: a robot blasts waves of slime and grabs repair kits",
        "3d",
    ),
    (
        "tower",
        "a tower defence game: stone watchtowers guard a crystal from waves of slime, earning gold coins",
        "3d",
    ),
    (
        "runner",
        "an endless runner: a fox jumps over gaps and thorns, ducks under crows and grabs acorns",
        "2d",
    ),
    (
        "puzzle",
        "a warehouse puzzle: a little robot pushes wooden crates onto glowing marks",
        "3d",
    ),
    (
        "cards",
        "a card duel: a card player outplays a card shark on a board, turning their cards",
        "3d",
    ),
    (
        "rooms",
        "a first-person haunted mansion: walk through locked rooms, read notes and find keys to open the doors",
        "3d",
    ),
    (
        "adventure",
        "a third-person adventure: a little knight collects gems and finds keys that open locked doors",
        "3d",
    ),
    (
        "village",
        "a role-playing village: talk to the elder, fetch herbs from the field and bring them back",
        "2d",
    ),
    (
        "story",
        "a lighthouse story: talk to the old keeper, choose how to act and find every ending",
        "2d",
    ),
    (
        "racing",
        "a desert car race: three laps round a dusty track against rival drivers",
        "3d",
    ),
];

#[test]
fn every_template_makes_a_game_the_autopilot_wins() {
    let root = temp_root("make");
    let mut agent = Agent::new(&root, false);
    for (name, prompt, view) in PROMPTS {
        let out = agent
            .call(
                "game_make",
                json!({"path": name, "prompt": prompt, "skip_interview": true}),
            )
            .unwrap_or_else(|e| panic!("{name}: {e}"));
        assert_eq!(out["view"], view, "{name}");
        assert_eq!(out["autoplay"]["won"], true, "{name}");
        // The autopilot and idle tests, and the title and pause tests of the menus kit.
        assert_eq!(out["tests_passed"], 4, "{name}: {out}");
        // The game starts on the title screen; the kit's files are in the game.
        let project: Value =
            serde_json::from_str(&std::fs::read_to_string(root.join(name).join("marionette.json")).unwrap())
                .unwrap();
        assert_eq!(project["package"]["entry"], "scenes/title.scene.json", "{name}");
        assert_eq!(
            project["package"]["keep_escape"], true,
            "{name}: Escape pauses (0992)"
        );
        assert!(project["kits"]["menus"].is_object(), "{name}: kit not recorded");
        for f in [
            "scenes/title.scene.json",
            "scenes/kits/menus/menus.ts",
            "scenes/kits/menus/pause.prefab.json",
        ] {
            assert!(root.join(name).join(f).is_file(), "{name}: {f}");
        }
        assert_eq!(out["tests_failed"], 0, "{name}: {out}");
        // Sounds for the main events: files, a licence record and the script's event map.
        let script = std::fs::read_to_string(root.join(name).join("scenes/scripts/game.ts")).unwrap();
        assert!(script.contains("\"sfx\": {"), "{name}: no sfx map in CONFIG");
        // (Every template has a coin and a win; the puzzle has no loss, so no `lose` or `hurt`.)
        for f in ["coin", "win"] {
            let wav = root.join(name).join(format!("assets/sfx/{f}.wav"));
            assert!(wav.metadata().unwrap().len() > 1000, "{name}: no {f}.wav");
        }
        let record: Value = serde_json::from_str(
            &std::fs::read_to_string(root.join(name).join("assets/sfx/asset.json")).unwrap(),
        )
        .unwrap();
        assert_eq!(record["format"], "marionette.pool_asset/1", "{name}");
        assert!(record["files"].as_array().unwrap().len() >= 3, "{name}: {record}");
        // Nothing is generated here, so every slot waits for art with a recipe.
        let pending = out["pending"].as_array().unwrap();
        assert!(!pending.is_empty());
        for slot in pending {
            assert!(
                root.join(name)
                    .join(format!("assets/generated/{}.recipe.json", slot.as_str().unwrap()))
                    .is_file(),
                "{name}: no recipe for {slot}"
            );
        }
        // The project stands on its own: its tests pass from its own root.
        let mut game = Agent::new(root.join(name), false);
        let t = game.call("test_run", json!({})).unwrap();
        assert_eq!(t["failed"], 0, "{name}: {t}");
        assert_eq!(t["passed"], 4, "{name}: {t}");
    }
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn the_same_brief_makes_the_same_files() {
    let root = temp_root("same");
    let mut agent = Agent::new(&root, false);
    let brief = agent.call("game_brief", json!({"prompt": PROMPTS[2].1})).unwrap()["brief"].clone();
    for dir in ["a", "b"] {
        agent
            .call("game_make", json!({"path": dir, "brief": brief}))
            .unwrap();
    }
    let (mut a, mut b) = (Vec::new(), Vec::new());
    files(&root.join("a"), &root.join("a"), &mut a);
    files(&root.join("b"), &root.join("b"), &mut b);
    assert_eq!(a.len(), b.len());
    for ((pa, ba), (pb, bb)) in a.iter().zip(&b) {
        assert_eq!(pa, pb);
        // The project name in marionette.json is the folder name.
        if pa != "marionette.json" {
            assert!(ba == bb, "{pa} differs between two makes of the same brief");
        }
    }
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn refresh_keeps_edits_outside_the_config_block() {
    let root = temp_root("refresh");
    let mut agent = Agent::new(&root, false);
    let out = agent
        .call(
            "game_make",
            json!({"path": "g", "prompt": PROMPTS[0].1,
                   "answers": {"style": "soft watercolor", "extra": "a lantern counter that glows"}}),
        )
        .unwrap();
    assert_eq!(out["wishes"], "a lantern counter that glows");
    let iv: Value =
        serde_json::from_str(&std::fs::read_to_string(root.join("g/interview.json")).unwrap()).unwrap();
    assert_eq!(iv["answers"]["style"], "soft watercolor");
    let brief0: Value =
        serde_json::from_str(&std::fs::read_to_string(root.join("g/brief.json")).unwrap()).unwrap();
    assert_eq!(brief0["style"], "soft watercolor");
    let title = out["title"].as_str().unwrap().to_string();
    let script = root.join("g/scenes/scripts/game.ts");
    let edited = std::fs::read_to_string(&script).unwrap().replace(
        "// Everything that changes",
        "// MY NOTE\n// Everything that changes",
    );
    std::fs::write(&script, &edited).unwrap();
    // A new word for the pickups goes through brief.json.
    let brief_path = root.join("g/brief.json");
    let mut brief: Value = serde_json::from_str(&std::fs::read_to_string(&brief_path).unwrap()).unwrap();
    brief["words"]["pickups"] = json!("fireflies");
    std::fs::write(&brief_path, serde_json::to_string_pretty(&brief).unwrap()).unwrap();

    let again = agent
        .call("game_make", json!({"path": "g", "refresh": true}))
        .unwrap();
    assert_eq!(again["title"], title.as_str());
    assert_eq!(again["tests_failed"], 0, "{again}");
    let text = std::fs::read_to_string(&script).unwrap();
    assert!(
        text.contains("// MY NOTE"),
        "an edit outside the CONFIG block was lost"
    );
    assert!(
        text.contains("\"FIREFLIES\""),
        "the CONFIG block was not rewritten"
    );

    // Without the markers, refresh refuses instead of overwriting the script.
    std::fs::write(&script, text.replace("// BEGIN GAME CONFIG", "")).unwrap();
    let e = agent
        .call("game_make", json!({"path": "g", "refresh": true}))
        .unwrap_err();
    assert_eq!(e.0[0].code, "starter.no_config_block");
    // A new make never writes over an existing folder.
    let e = agent
        .call("game_make", json!({"path": "g", "prompt": "anything"}))
        .unwrap_err();
    assert_eq!(e.0[0].code, "agent.exists");
    let _ = std::fs::remove_dir_all(&root);
}

/// A refresh whose scene rebuild fails keeps the scenes it had: a bad step in
/// custom.ops.json is refused and the last good scene is still there.
#[test]
fn a_failed_refresh_keeps_the_old_scenes() {
    let tmp = engine_host::temp_dir("starter-refresh-fails").unwrap();
    let root = tmp.path();
    std::fs::write(
        root.join("marionette.json"),
        r#"{"format":"marionette.project","name":"t","version":1}"#,
    )
    .unwrap();
    let mut agent = Agent::new(root, false);
    agent
        .call(
            "game_make",
            json!({"path": "g", "prompt": PROMPTS[0].1, "answers": {"style": "soft watercolor"}}),
        )
        .unwrap();
    // An edit made with the ordinary operations, which the rebuild would not make.
    agent
        .call(
            "entity_create",
            json!({"scene": "g/scenes/main.scene.json", "name": "my-own-lamp", "components": {}}),
        )
        .unwrap();
    let scene = root.join("g/scenes/main.scene.json");
    let before = std::fs::read(&scene).unwrap();
    std::fs::write(
        root.join("g/custom.ops.json"),
        r#"{"format":"marionette.ops","version":1,"ops":[{"op":"no_such_operation","input":{}}]}"#,
    )
    .unwrap();
    let e = agent
        .call("game_make", json!({"path": "g", "refresh": true}))
        .unwrap_err();
    assert_eq!(e.0[0].code, "agent.unknown_operation", "{e:?}");
    assert!(std::fs::read(&scene).unwrap() == before, "the old scene was lost");
}

#[test]
fn bad_briefs_list_every_problem() {
    let mut agent = Agent::new(temp_root("bad"), false);
    let e = agent
        .call(
            "game_brief",
            json!({"brief": {"title": "", "template": "platformer", "view": "3d",
                "colors": {"background": "blue"}, "assets": {"dragon": {"describe": "x"}}}}),
        )
        .unwrap_err();
    let msgs: Vec<&str> = e.0.iter().map(|d| d.message.as_str()).collect();
    assert_eq!(e.0.len(), 4, "{msgs:?}");
    assert!(e.0.iter().all(|d| d.code == "starter.bad_brief"));
}

#[test]
fn a_bare_prompt_needs_the_interview() {
    let root = temp_root("interview");
    let mut agent = Agent::new(&root, false);
    let e = agent
        .call("game_make", json!({"path": "g", "prompt": PROMPTS[0].1}))
        .unwrap_err();
    assert_eq!(e.0[0].code, "starter.interview_needed");
    assert!(
        !root.join("g").exists(),
        "nothing is written before the interview"
    );

    let iv = agent
        .call("game_interview", json!({"prompt": PROMPTS[0].1}))
        .unwrap();
    let ids: Vec<&str> = iv["questions"]
        .as_array()
        .unwrap()
        .iter()
        .map(|q| q["id"].as_str().unwrap())
        .collect();
    assert_eq!(ids[0], "genre");
    assert!(ids.contains(&"extra"));
    // Answered questions drop out; a platformer has no view question.
    let iv = agent
        .call(
            "game_interview",
            json!({"prompt": PROMPTS[0].1, "answers": {"genre": "platformer", "title": "Moth Run"}}),
        )
        .unwrap();
    assert_eq!(iv["answered"], 2);
    assert!(
        iv["questions"]
            .as_array()
            .unwrap()
            .iter()
            .all(|q| q["id"] != "genre" && q["id"] != "view")
    );
    let b = agent
        .call(
            "game_brief",
            json!({"prompt": PROMPTS[0].1, "answers": {"genre": "platformer", "title": "Moth Run"}}),
        )
        .unwrap();
    assert_eq!(b["brief"]["template"], "platformer");
    assert_eq!(b["brief"]["title"], "Moth Run");
    let e = agent
        .call(
            "game_interview",
            json!({"prompt": "x", "answers": {"genre": "sailing"}}),
        )
        .unwrap_err();
    assert_eq!(e.0[0].code, "starter.bad_answer");
    let _ = std::fs::remove_dir_all(&root);
}

/// 6. Counts (decision 0152): a number in the prompt or an answer sets the maze's pickups and
///    enemies exactly; the README and STATE.md state the real counts; a refresh refuses to
///    erase a hand-edited CONFIG block unless told to, and keeps a backup when it does.
#[test]
fn counts_are_exact_and_refresh_protects_hand_edits() {
    let root = temp_root("counts");
    let mut agent = Agent::new(&root, false);
    let out = agent
        .call(
            "game_make",
            json!({"path": "g", "prompt": "a garden maze: collect 3 gems then reach the exit",
                   "template": "maze",
                   "answers": {"pickups": "gems", "enemy_count": "1", "length": "small"}}),
        )
        .unwrap();
    assert_eq!(out["tests_failed"], 0, "{out}");
    let script = root.join("g/scenes/scripts/game.ts");
    let text = std::fs::read_to_string(&script).unwrap();
    // The map rows are quoted in the CONFIG block: count the marks there.
    let marks = |m: char| {
        text.lines()
            .filter(|l| l.trim_start().starts_with('"') && l.contains('#'))
            .flat_map(|l| l.chars())
            .filter(|c| *c == m)
            .count()
    };
    assert_eq!(marks('*'), 3, "pickup count");
    assert_eq!(marks('G'), 1, "enemy count");
    let readme = std::fs::read_to_string(root.join("g/README.md")).unwrap();
    assert!(readme.contains("This level has 3 gems, 1 enemy"), "{readme}");
    let state = std::fs::read_to_string(root.join("g/docs/ai/STATE.md")).unwrap();
    assert!(state.contains("3 gems, 1 enemy"), "{state}");
    assert!(state.contains("autoplay.test.json") && !state.contains("main.test.json"));

    // Out-of-range counts are refused.
    let brief_path = root.join("g/brief.json");
    let mut brief: Value = serde_json::from_str(&std::fs::read_to_string(&brief_path).unwrap()).unwrap();
    brief["pickup_count"] = json!(40);
    std::fs::write(&brief_path, serde_json::to_string_pretty(&brief).unwrap()).unwrap();
    let e = agent
        .call("game_make", json!({"path": "g", "refresh": true}))
        .unwrap_err();
    assert_eq!(e.0[0].code, "starter.bad_brief");
    brief["pickup_count"] = json!(4);
    std::fs::write(&brief_path, serde_json::to_string_pretty(&brief).unwrap()).unwrap();

    // A hand edit inside the CONFIG block stops the refresh.
    std::fs::write(&script, text.replace("\"lives\"", "\"lives\": 9, \"oldlives\"")).unwrap();
    let e = agent
        .call("game_make", json!({"path": "g", "refresh": true}))
        .unwrap_err();
    assert_eq!(e.0[0].code, "starter.config_edited");
    assert!(std::fs::read_to_string(&script).unwrap().contains("\"lives\": 9"));
    // Told to overwrite, it does, and keeps the old block.
    let again = agent
        .call(
            "game_make",
            json!({"path": "g", "refresh": true, "overwrite_config": true}),
        )
        .unwrap();
    assert_eq!(again["tests_failed"], 0, "{again}");
    assert!(
        std::fs::read_to_string(root.join("g/.config.backup"))
            .unwrap()
            .contains("\"lives\": 9")
    );
    // A plain refresh works again, and the handoff and README state the new count.
    agent
        .call("game_make", json!({"path": "g", "refresh": true}))
        .unwrap();
    let state = std::fs::read_to_string(root.join("g/docs/ai/STATE.md")).unwrap();
    assert!(state.contains("4 gems, 1 enemy"), "{state}");
    let readme = std::fs::read_to_string(root.join("g/README.md")).unwrap();
    assert!(readme.contains("This level has 4 gems, 1 enemy"), "{readme}");
    assert!(!readme.contains("collect 3 gems"), "{readme}");
    let _ = std::fs::remove_dir_all(&root);
}

/// FNV-1a over bytes, folded into `h`: a digest with no extra dependency.
fn fnv(mut h: u64, bytes: &[u8]) -> u64 {
    for b in bytes {
        h ^= u64::from(*b);
        h = h.wrapping_mul(0x0100_0000_01b3);
    }
    h
}

/// 7. Templates as data (decision 0663): the maze and the platformer make the same games
///    they made before templates moved to their own folders. One digest covers what the
///    starter writes (the files `game_make` lists, the level, script, scene, tests and their
///    hashes) and what it answers (`game_brief` slots, `game_interview` questions) for every
///    view, difficulty and size. The handoff files and skills are left out: they belong to
///    other features and change with them. A template change that moves this digest is a
///    change to games already made, and says so in its decision.
#[test]
fn templates_make_the_same_games_as_before() {
    let root = temp_root("golden");
    let mut agent = Agent::new(&root, false);
    let cases: [(&str, Value); 6] = [
        ("m2", json!({"prompt": PROMPTS[0].1, "skip_interview": true})),
        ("m3", json!({"prompt": PROMPTS[1].1, "skip_interview": true})),
        ("p1", json!({"prompt": PROMPTS[2].1, "skip_interview": true})),
        (
            "m2s",
            json!({"prompt": "a garden maze: collect 3 gems", "template": "maze",
                   "answers": {"enemy_count": "1", "length": "small", "difficulty": "easy"}}),
        ),
        (
            "m3h",
            json!({"prompt": "a huge hard 3d dungeon maze", "answers": {"view": "3d", "style": "glowing neon"}}),
        ),
        (
            "p2",
            json!({"prompt": "a short easy candy platformer", "answers": {"genre": "platformer", "pickups": "gumdrops"}}),
        ),
    ];
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for (name, mut input) in cases {
        let iv = agent
            .call("game_interview", json!({"prompt": input["prompt"]}))
            .unwrap();
        h = fnv(h, iv.to_string().as_bytes());
        let mut ask = json!({"prompt": input["prompt"]});
        for k in ["template", "answers"] {
            if !input[k].is_null() {
                ask[k] = input[k].clone();
            }
        }
        let b = agent.call("game_brief", ask).unwrap();
        h = fnv(h, b.to_string().as_bytes());
        input["path"] = json!(name);
        let out = agent
            .call("game_make", input)
            .unwrap_or_else(|e| panic!("{name}: {e}"));
        assert_eq!(out["tests_failed"], 0, "{name}: {out}");
        for f in out["files"].as_array().unwrap() {
            let f = f.as_str().unwrap();
            if f == "marionette.json" {
                continue;
            }
            h = fnv(h, f.as_bytes());
            // The kit's own files change with the kit, not with the starter: names only.
            // The controls page is the starter's rewrite of one of them, so it counts.
            if f.starts_with("scenes/kits/") && !f.ends_with("controls.prefab.json") {
                continue;
            }
            // Sound files hold samples made with the platform's `sin`: names only.
            if f.ends_with(".wav") {
                continue;
            }
            h = fnv(h, &std::fs::read(root.join(name).join(f)).unwrap());
        }
        h = fnv(h, out["autoplay"].to_string().as_bytes());
    }
    let _ = std::fs::remove_dir_all(&root);
    // Decision 0672 moved it from `fe7dcf35b18df95c`: the interview lists a third genre. With
    // the physics template unregistered the old digest comes back, so no made game changed.
    // Decision 0675 moved it again: the platformer's script calls the platformer kit (its
    // autopilot paths are the same, compared every 30 ticks on 18 levels).
    // Decision 0679 moved it from `48ccf444cb92621a`: the interview lists a fourth genre. With
    // the arena template unregistered the old digest comes back, so no made game changed.
    // Decision 0691 moved it from `6edc69dad2428ad2`: the interview lists a fifth genre. With
    // the tower template unregistered the old digest comes back, so no made game changed.
    // Decision 0690 moved it from `201d8123c59bc80e`: the interview lists a sixth genre. With
    // the runner template unregistered the old digest comes back, so no made game changed.
    // Decision 0739 moved it from its previous value: the interview lists a seventh genre, and
    // the one-line meanings of genres were shortened to fit (decision 0670's 800 bytes). Nothing
    // else about the older templates' games changed (levels, scripts and tests are not touched);
    // the digest was not re-run with the template removed.
    // Decision 0741 moved it from `259b294821a99ad2`: the interview lists an eighth genre and the
    // maze's and the platformer's meaning lines were shortened. Levels, scripts and tests of the
    // older templates are not touched.
    // Decision 0742 moved it from `494dd40b1bf03bbc`: the interview lists a ninth genre and the
    // tower's, the arena's and the physics toy's meaning lines were shortened. Levels, scripts
    // and tests of the older templates are not touched.
    // Decision 0748 moved it from `bd7535907e7bca20`: the interview lists an eleventh genre and
    // the maze's, the platformer's, the physics toy's, the arena's, the tower's and the rooms'
    // meaning lines were shortened. With the village template unregistered and those lines as
    // they were, the old digest comes back, so no made game changed.
    // Decision 0744 moved it from `515d57197fe9c544`: the interview lists a tenth genre and the
    // maze's, the platformer's and the physics toy's meaning lines were shortened. With the
    // adventure template unregistered and those lines as they were, the old digest comes back,
    // so no made game changed.
    // Decision 0720 moved it from its value before: the text a made game carries (its README,
    // AGENTS.md and handoff files) names the engine by its new name; nothing else changed.
    // Decision 0640 moved it from `48040b89df8f783c`: made games carry
    // `tests/main.playtest.json` and the README names it; levels, scripts and hashes stay.
    // Decision 0625 moved it from `3fc1fe41ae25f064`: the menus kit has a `mods` page, one more
    // kit file name. With that file taken out the old digest comes back.
    // Decision 0747 moved it from `fa9538d96ac1f674`: the interview lists a twelfth genre and the
    // maze's, the platformer's, the physics toy's, the card game's and the runner's meaning lines
    // were shortened. With the story template unregistered and those lines as they were, the
    // old digest comes back, so no made game changed.
    // Decision 0753 moved it from `dc7d3dcc4e0799ec`: the interview lists a thirteenth genre and the
    // maze's, tower's, arena's, puzzle's, physics toy's, rooms' and village's meaning lines were
    // shortened. With the racing template unregistered and those lines as they were, the old
    // digest comes back (checked), so no made game changed.
    // Decision 0761 moved it from `80490c406e2afe8e`: the rooms script ignores a second "used"
    // message for a thing that is already gone. Only that script's text changed.
    assert_eq!(format!("{h:016x}"), "cbe0db3ba13a56fe", "starter output moved");
}

/// 8. The make flow's cost (decision 0664): what an agent reads and writes to make a game
///    from an idea, per template. Three calls: `game_interview` (questions to ask the
///    person), `game_brief` (the brief to read and improve) and `game_make`. The bytes are
///    the JSON of each request and answer; the ceilings are the measured sizes plus about a
///    fifth, so a template that makes the flow dearer says so here.
#[test]
fn the_make_flow_costs_three_calls_and_few_bytes() {
    let root = temp_root("cost");
    let mut agent = Agent::new(&root, false);
    for (name, prompt, answers) in [
        ("maze", PROMPTS[0].1, json!({"genre": "maze", "length": "small"})),
        (
            "platformer",
            PROMPTS[2].1,
            json!({"genre": "platformer", "length": "small"}),
        ),
        (
            "physics",
            PROMPTS[3].1,
            json!({"genre": "physics", "length": "small"}),
        ),
        (
            "arena",
            PROMPTS[4].1,
            json!({"genre": "arena", "length": "small"}),
        ),
        (
            "tower",
            PROMPTS[5].1,
            json!({"genre": "tower", "length": "small"}),
        ),
        (
            "runner",
            PROMPTS[6].1,
            json!({"genre": "runner", "length": "small"}),
        ),
        (
            "puzzle",
            PROMPTS[7].1,
            json!({"genre": "puzzle", "length": "small"}),
        ),
        (
            "cards",
            PROMPTS[8].1,
            json!({"genre": "cards", "length": "small"}),
        ),
        (
            "rooms",
            PROMPTS[9].1,
            json!({"genre": "rooms", "length": "small"}),
        ),
        (
            "adventure",
            PROMPTS[10].1,
            json!({"genre": "adventure", "length": "small"}),
        ),
        (
            "village",
            PROMPTS[11].1,
            json!({"genre": "village", "length": "small"}),
        ),
        (
            "story",
            PROMPTS[12].1,
            json!({"genre": "story", "length": "small"}),
        ),
        (
            "racing",
            PROMPTS[13].1,
            json!({"genre": "racing", "length": "small"}),
        ),
    ] {
        let mut sent = 0;
        let mut read = 0;
        let mut each = Vec::new();
        let mut call = |op: &str, input: Value| {
            sent += input.to_string().len();
            let out = agent
                .call(op, input)
                .unwrap_or_else(|e| panic!("{name} {op}: {e}"));
            read += out.to_string().len();
            each.push(format!("{op} {}", out.to_string().len()));
            out
        };
        let iv = call("game_interview", json!({"prompt": prompt}));
        let questions = iv["questions"].as_array().unwrap().len();
        call("game_brief", json!({"prompt": prompt, "answers": answers}));
        let out = call(
            "game_make",
            json!({"path": name, "prompt": prompt, "answers": answers}),
        );
        assert_eq!(out["tests_failed"], 0, "{name}: {out}");
        println!(
            "cost {name}: 3 calls, {questions} questions, {sent} bytes sent, {read} bytes read ({})",
            each.join(", ")
        );
        // Measured 2026-12-06 with the menus kit (decision 0717): maze 381 sent, 6566 read;
        // platformer 360 sent, 6305 read (the made files list grew by the kit's). With the
        // physics toy (decision 0672): maze 6870, platformer 6626 (a third genre choice),
        // physics 381 sent, 6268 read. With the arena shooter (decision 0679): maze 7055,
        // platformer 7010 (a fourth genre choice), physics 6315 (that choice, less the enemy
        // question it no longer gets), arena 381 sent, 6840 read. With the tower defence
        // (decision 0691, a fifth genre choice): maze 7160, platformer 7115, physics 6420, arena
        // 6945, tower 429 sent, 5948 read (no enemy count or goal questions; its brief names the
        // tower). With the runner (decision 0690, a sixth genre choice): maze 7240, platformer
        // 7195, physics 6500, arena 7025, tower 6028, runner 408 sent, 7023 read. With the
        // adventure (decision 0744, a tenth genre choice): adventure 435 sent, 7540 read (its
        // made files list carries six kits). With the racing template (decision 0753, a
        // thirteenth genre choice and the car kit's files): adventure 7,600 (a longer list of
        // genres in each answer), racing the same as the maze's.
        assert!(sent < 460, "{name}: {sent} bytes sent");
        assert!(read < 7_700, "{name}: {read} bytes read");
    }
    let _ = std::fs::remove_dir_all(&root);
}

/// 9. The physics toy (decision 0672): `examples/starter-physics`, made by `game_make`, drawn
///    after 15 seconds of its autopilot (the ball on the course, seesaws, a flap and a pad in
///    view) matches `examples/reference/starter-physics.png`. Skipped without a GPU unless
///    SPROUTYARD_REQUIRE_GPU=1; SPROUTYARD_UPDATE_REFERENCES=1 rewrites the image.
#[test]
fn the_physics_example_matches_its_reference_image() {
    use engine_render::assets::{decode_png, encode_png};
    use engine_render::compare::{REFERENCE_THRESHOLD, diff, within_reference_tolerance};
    if let Err(e) = engine_render::Gpu::headless() {
        assert!(
            std::env::var("SPROUTYARD_REQUIRE_GPU").as_deref() != Ok("1"),
            "GPU required but unavailable: {e}"
        );
        eprintln!("skipping GPU test: {e}");
        return;
    }
    let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let out = temp_root("physics-shot").join("shot.png");
    std::fs::create_dir_all(out.parent().unwrap()).unwrap();
    let mut agent = Agent::new(repo.join("examples/starter-physics"), false);
    agent
        .call(
            "observe_screenshot",
            json!({"scene": "scenes/main.scene.json", "seed": 1, "ticks": 900,
                   "input": "tests/autoplay.inputs.json", "size": "640x360",
                   "out": out.to_string_lossy()}),
        )
        .unwrap();
    let pixels = decode_png(&std::fs::read(&out).unwrap()).unwrap();
    let reference = repo.join("examples/reference/starter-physics.png");
    if std::env::var("SPROUTYARD_UPDATE_REFERENCES").as_deref() == Ok("1") {
        std::fs::write(&reference, encode_png(pixels.width, pixels.height, &pixels.rgba)).unwrap();
    }
    let expected = decode_png(&std::fs::read(&reference).unwrap()).unwrap();
    assert_eq!((pixels.width, pixels.height), (expected.width, expected.height));
    let d = diff(&pixels.rgba, &expected.rgba, REFERENCE_THRESHOLD);
    assert!(within_reference_tolerance(&d), "starter-physics.png: {d:?}");
    let _ = std::fs::remove_dir_all(out.parent().unwrap());
}

/// 10. The arena shooter (decision 0679): `examples/starter-arena`, made by `game_make`, drawn
///     after 12 seconds of its autopilot (the third wave coming out of a gate, shots in the
///     air, cover and health packs in view) matches `examples/reference/starter-arena.png`.
///     Skipped without a GPU unless SPROUTYARD_REQUIRE_GPU=1; SPROUTYARD_UPDATE_REFERENCES=1
///     rewrites the image.
#[test]
fn the_arena_example_matches_its_reference_image() {
    use engine_render::assets::{decode_png, encode_png};
    use engine_render::compare::{REFERENCE_THRESHOLD, diff, within_reference_tolerance};
    if let Err(e) = engine_render::Gpu::headless() {
        assert!(
            std::env::var("SPROUTYARD_REQUIRE_GPU").as_deref() != Ok("1"),
            "GPU required but unavailable: {e}"
        );
        eprintln!("skipping GPU test: {e}");
        return;
    }
    let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let out = temp_root("arena-shot").join("shot.png");
    std::fs::create_dir_all(out.parent().unwrap()).unwrap();
    let mut agent = Agent::new(repo.join("examples/starter-arena"), false);
    agent
        .call(
            "observe_screenshot",
            json!({"scene": "scenes/main.scene.json", "seed": 1, "ticks": 720,
                   "input": "tests/autoplay.inputs.json", "size": "640x360",
                   "out": out.to_string_lossy()}),
        )
        .unwrap();
    let pixels = decode_png(&std::fs::read(&out).unwrap()).unwrap();
    let reference = repo.join("examples/reference/starter-arena.png");
    if std::env::var("SPROUTYARD_UPDATE_REFERENCES").as_deref() == Ok("1") {
        std::fs::write(&reference, encode_png(pixels.width, pixels.height, &pixels.rgba)).unwrap();
    }
    let expected = decode_png(&std::fs::read(&reference).unwrap()).unwrap();
    assert_eq!((pixels.width, pixels.height), (expected.width, expected.height));
    let d = diff(&pixels.rgba, &expected.rgba, REFERENCE_THRESHOLD);
    assert!(within_reference_tolerance(&d), "starter-arena.png: {d:?}");
    let _ = std::fs::remove_dir_all(out.parent().unwrap());
}

/// 11. The tower defence (decision 0691): `examples/starter-tower`, made by `game_make`, drawn
///     after 12 seconds of its autopilot (the third wave coming out of a gate, shots in the
///     air, cover and health packs in view) matches `examples/reference/starter-tower.png`.
///     Skipped without a GPU unless SPROUTYARD_REQUIRE_GPU=1; SPROUTYARD_UPDATE_REFERENCES=1
///     rewrites the image.
#[test]
fn the_tower_example_matches_its_reference_image() {
    use engine_render::assets::{decode_png, encode_png};
    use engine_render::compare::{REFERENCE_THRESHOLD, diff, within_reference_tolerance};
    if let Err(e) = engine_render::Gpu::headless() {
        assert!(
            std::env::var("SPROUTYARD_REQUIRE_GPU").as_deref() != Ok("1"),
            "GPU required but unavailable: {e}"
        );
        eprintln!("skipping GPU test: {e}");
        return;
    }
    let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let out = temp_root("tower-shot").join("shot.png");
    std::fs::create_dir_all(out.parent().unwrap()).unwrap();
    let mut agent = Agent::new(repo.join("examples/starter-tower"), false);
    agent
        .call(
            "observe_screenshot",
            json!({"scene": "scenes/main.scene.json", "seed": 1, "ticks": 2400,
                   "input": "tests/autoplay.inputs.json", "size": "640x360",
                   "out": out.to_string_lossy()}),
        )
        .unwrap();
    let pixels = decode_png(&std::fs::read(&out).unwrap()).unwrap();
    let reference = repo.join("examples/reference/starter-tower.png");
    if std::env::var("SPROUTYARD_UPDATE_REFERENCES").as_deref() == Ok("1") {
        std::fs::write(&reference, encode_png(pixels.width, pixels.height, &pixels.rgba)).unwrap();
    }
    let expected = decode_png(&std::fs::read(&reference).unwrap()).unwrap();
    assert_eq!((pixels.width, pixels.height), (expected.width, expected.height));
    let d = diff(&pixels.rgba, &expected.rgba, REFERENCE_THRESHOLD);
    assert!(within_reference_tolerance(&d), "starter-tower.png: {d:?}");
    let _ = std::fs::remove_dir_all(out.parent().unwrap());
}

/// 12. The endless runner (decision 0690): `examples/starter-runner`, made by `game_make`,
///     drawn after 1,000 ticks of its autopilot (the hero in the air over a gap, a flier
///     ahead above its landing, pickups on the ground) matches
///     `examples/reference/starter-runner.png`.
///     Skipped without a GPU unless SPROUTYARD_REQUIRE_GPU=1; SPROUTYARD_UPDATE_REFERENCES=1
///     rewrites the image.
#[test]
fn the_runner_example_matches_its_reference_image() {
    use engine_render::assets::{decode_png, encode_png};
    use engine_render::compare::{REFERENCE_THRESHOLD, diff, within_reference_tolerance};
    if let Err(e) = engine_render::Gpu::headless() {
        assert!(
            std::env::var("SPROUTYARD_REQUIRE_GPU").as_deref() != Ok("1"),
            "GPU required but unavailable: {e}"
        );
        eprintln!("skipping GPU test: {e}");
        return;
    }
    let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let out = temp_root("runner-shot").join("shot.png");
    std::fs::create_dir_all(out.parent().unwrap()).unwrap();
    let mut agent = Agent::new(repo.join("examples/starter-runner"), false);
    agent
        .call(
            "observe_screenshot",
            json!({"scene": "scenes/main.scene.json", "seed": 1, "ticks": 1000,
                   "input": "tests/autoplay.inputs.json", "size": "640x360",
                   "out": out.to_string_lossy()}),
        )
        .unwrap();
    let pixels = decode_png(&std::fs::read(&out).unwrap()).unwrap();
    let reference = repo.join("examples/reference/starter-runner.png");
    if std::env::var("SPROUTYARD_UPDATE_REFERENCES").as_deref() == Ok("1") {
        std::fs::write(&reference, encode_png(pixels.width, pixels.height, &pixels.rgba)).unwrap();
    }
    let expected = decode_png(&std::fs::read(&reference).unwrap()).unwrap();
    assert_eq!((pixels.width, pixels.height), (expected.width, expected.height));
    let d = diff(&pixels.rgba, &expected.rgba, REFERENCE_THRESHOLD);
    assert!(within_reference_tolerance(&d), "starter-runner.png: {d:?}");
    let _ = std::fs::remove_dir_all(out.parent().unwrap());
}

/// 13. The grid puzzle (decision 0739): `examples/starter-puzzle`, made by `game_make`, drawn
///     after 2 seconds of its autopilot (a crate or two pushed toward their marks) matches
///     `examples/reference/starter-puzzle.png`. Skipped without a GPU unless
///     SPROUTYARD_REQUIRE_GPU=1; SPROUTYARD_UPDATE_REFERENCES=1 rewrites the image.
#[test]
fn the_puzzle_example_matches_its_reference_image() {
    use engine_render::assets::{decode_png, encode_png};
    use engine_render::compare::{REFERENCE_THRESHOLD, diff, within_reference_tolerance};
    if let Err(e) = engine_render::Gpu::headless() {
        assert!(
            std::env::var("SPROUTYARD_REQUIRE_GPU").as_deref() != Ok("1"),
            "GPU required but unavailable: {e}"
        );
        eprintln!("skipping GPU test: {e}");
        return;
    }
    let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let out = temp_root("puzzle-shot").join("shot.png");
    std::fs::create_dir_all(out.parent().unwrap()).unwrap();
    let mut agent = Agent::new(repo.join("examples/starter-puzzle"), false);
    agent
        .call(
            "observe_screenshot",
            json!({"scene": "scenes/main.scene.json", "seed": 1, "ticks": 120,
                   "input": "tests/autoplay.inputs.json", "size": "640x360",
                   "out": out.to_string_lossy()}),
        )
        .unwrap();
    let pixels = decode_png(&std::fs::read(&out).unwrap()).unwrap();
    let reference = repo.join("examples/reference/starter-puzzle.png");
    if std::env::var("SPROUTYARD_UPDATE_REFERENCES").as_deref() == Ok("1") {
        std::fs::write(&reference, encode_png(pixels.width, pixels.height, &pixels.rgba)).unwrap();
    }
    let expected = decode_png(&std::fs::read(&reference).unwrap()).unwrap();
    assert_eq!((pixels.width, pixels.height), (expected.width, expected.height));
    let d = diff(&pixels.rgba, &expected.rgba, REFERENCE_THRESHOLD);
    assert!(within_reference_tolerance(&d), "starter-puzzle.png: {d:?}");
    let _ = std::fs::remove_dir_all(out.parent().unwrap());
}

/// 14. The card game (decision 0741): `examples/starter-cards`, made by `game_make`, drawn
///     after 2 seconds of its autopilot (your first cards placed) matches
///     `examples/reference/starter-cards.png`. Skipped without a GPU unless
///     SPROUTYARD_REQUIRE_GPU=1; SPROUTYARD_UPDATE_REFERENCES=1 rewrites the image.
#[test]
fn the_cards_example_matches_its_reference_image() {
    use engine_render::assets::{decode_png, encode_png};
    use engine_render::compare::{REFERENCE_THRESHOLD, diff, within_reference_tolerance};
    if let Err(e) = engine_render::Gpu::headless() {
        assert!(
            std::env::var("SPROUTYARD_REQUIRE_GPU").as_deref() != Ok("1"),
            "GPU required but unavailable: {e}"
        );
        eprintln!("skipping GPU test: {e}");
        return;
    }
    let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let out = temp_root("cards-shot").join("shot.png");
    std::fs::create_dir_all(out.parent().unwrap()).unwrap();
    let mut agent = Agent::new(repo.join("examples/starter-cards"), false);
    agent
        .call(
            "observe_screenshot",
            json!({"scene": "scenes/main.scene.json", "seed": 1, "ticks": 120,
                   "input": "tests/autoplay.inputs.json", "size": "640x360",
                   "out": out.to_string_lossy()}),
        )
        .unwrap();
    let pixels = decode_png(&std::fs::read(&out).unwrap()).unwrap();
    let reference = repo.join("examples/reference/starter-cards.png");
    if std::env::var("SPROUTYARD_UPDATE_REFERENCES").as_deref() == Ok("1") {
        std::fs::write(&reference, encode_png(pixels.width, pixels.height, &pixels.rgba)).unwrap();
    }
    let expected = decode_png(&std::fs::read(&reference).unwrap()).unwrap();
    assert_eq!((pixels.width, pixels.height), (expected.width, expected.height));
    let d = diff(&pixels.rgba, &expected.rgba, REFERENCE_THRESHOLD);
    assert!(within_reference_tolerance(&d), "starter-cards.png: {d:?}");
    let _ = std::fs::remove_dir_all(out.parent().unwrap());
}

/// 15. The first-person rooms (decision 0742): `examples/starter-rooms`, made by `game_make`,
///     drawn after 20 ticks (the player at the start, the first room in view) matches
///     `examples/reference/starter-rooms.png`. Skipped without a GPU unless
///     SPROUTYARD_REQUIRE_GPU=1; SPROUTYARD_UPDATE_REFERENCES=1 rewrites the image.
#[test]
fn the_rooms_example_matches_its_reference_image() {
    use engine_render::assets::{decode_png, encode_png};
    use engine_render::compare::{REFERENCE_THRESHOLD, diff, within_reference_tolerance};
    if let Err(e) = engine_render::Gpu::headless() {
        assert!(
            std::env::var("SPROUTYARD_REQUIRE_GPU").as_deref() != Ok("1"),
            "GPU required but unavailable: {e}"
        );
        eprintln!("skipping GPU test: {e}");
        return;
    }
    let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let out = temp_root("rooms-shot").join("shot.png");
    std::fs::create_dir_all(out.parent().unwrap()).unwrap();
    let mut agent = Agent::new(repo.join("examples/starter-rooms"), false);
    agent
        .call(
            "observe_screenshot",
            json!({"scene": "scenes/main.scene.json", "seed": 1, "ticks": 20,
                   "size": "640x360", "out": out.to_string_lossy()}),
        )
        .unwrap();
    let pixels = decode_png(&std::fs::read(&out).unwrap()).unwrap();
    let reference = repo.join("examples/reference/starter-rooms.png");
    if std::env::var("SPROUTYARD_UPDATE_REFERENCES").as_deref() == Ok("1") {
        std::fs::write(&reference, encode_png(pixels.width, pixels.height, &pixels.rgba)).unwrap();
    }
    let expected = decode_png(&std::fs::read(&reference).unwrap()).unwrap();
    assert_eq!((pixels.width, pixels.height), (expected.width, expected.height));
    let d = diff(&pixels.rgba, &expected.rgba, REFERENCE_THRESHOLD);
    assert!(within_reference_tolerance(&d), "starter-rooms.png: {d:?}");
    let _ = std::fs::remove_dir_all(out.parent().unwrap());
}

/// 16. The third-person adventure (decision 0744): `examples/starter-adventure`, made by
///     `game_make`, drawn after 10 seconds of its autopilot (the knight in a room with a plate,
///     seen by the orbit camera) matches `examples/reference/starter-adventure.png`. Skipped without a GPU
///     unless SPROUTYARD_REQUIRE_GPU=1; SPROUTYARD_UPDATE_REFERENCES=1 rewrites the image.
#[test]
fn the_adventure_example_matches_its_reference_image() {
    use engine_render::assets::{decode_png, encode_png};
    use engine_render::compare::{REFERENCE_THRESHOLD, diff, within_reference_tolerance};
    if let Err(e) = engine_render::Gpu::headless() {
        assert!(
            std::env::var("SPROUTYARD_REQUIRE_GPU").as_deref() != Ok("1"),
            "GPU required but unavailable: {e}"
        );
        eprintln!("skipping GPU test: {e}");
        return;
    }
    let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let out = temp_root("adventure-shot").join("shot.png");
    std::fs::create_dir_all(out.parent().unwrap()).unwrap();
    let mut agent = Agent::new(repo.join("examples/starter-adventure"), false);
    agent
        .call(
            "observe_screenshot",
            json!({"scene": "scenes/main.scene.json", "seed": 1, "ticks": 600,
                   "input": "tests/autoplay.inputs.json", "size": "640x360",
                   "out": out.to_string_lossy()}),
        )
        .unwrap();
    let pixels = decode_png(&std::fs::read(&out).unwrap()).unwrap();
    let reference = repo.join("examples/reference/starter-adventure.png");
    if std::env::var("SPROUTYARD_UPDATE_REFERENCES").as_deref() == Ok("1") {
        std::fs::write(&reference, encode_png(pixels.width, pixels.height, &pixels.rgba)).unwrap();
    }
    let expected = decode_png(&std::fs::read(&reference).unwrap()).unwrap();
    assert_eq!((pixels.width, pixels.height), (expected.width, expected.height));
    let d = diff(&pixels.rgba, &expected.rgba, REFERENCE_THRESHOLD);
    assert!(within_reference_tolerance(&d), "starter-adventure.png: {d:?}");
    let _ = std::fs::remove_dir_all(out.parent().unwrap());
}

/// 17. The tile-map village (decision 0748): `examples/starter-village`, made by
///     `game_make`, drawn after 5 seconds of its autopilot (the traveller gathering herbs over two tile maps) matches `examples/reference/starter-village.png`. Skipped without a GPU
///     unless SPROUTYARD_REQUIRE_GPU=1; SPROUTYARD_UPDATE_REFERENCES=1 rewrites the image.
#[test]
fn the_village_example_matches_its_reference_image() {
    use engine_render::assets::{decode_png, encode_png};
    use engine_render::compare::{REFERENCE_THRESHOLD, diff, within_reference_tolerance};
    if let Err(e) = engine_render::Gpu::headless() {
        assert!(
            std::env::var("SPROUTYARD_REQUIRE_GPU").as_deref() != Ok("1"),
            "GPU required but unavailable: {e}"
        );
        eprintln!("skipping GPU test: {e}");
        return;
    }
    let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let out = temp_root("village-shot").join("shot.png");
    std::fs::create_dir_all(out.parent().unwrap()).unwrap();
    let mut agent = Agent::new(repo.join("examples/starter-village"), false);
    agent
        .call(
            "observe_screenshot",
            json!({"scene": "scenes/main.scene.json", "seed": 1, "ticks": 300,
                   "input": "tests/autoplay.inputs.json", "size": "640x360",
                   "out": out.to_string_lossy()}),
        )
        .unwrap();
    let pixels = decode_png(&std::fs::read(&out).unwrap()).unwrap();
    let reference = repo.join("examples/reference/starter-village.png");
    if std::env::var("SPROUTYARD_UPDATE_REFERENCES").as_deref() == Ok("1") {
        std::fs::write(&reference, encode_png(pixels.width, pixels.height, &pixels.rgba)).unwrap();
    }
    let expected = decode_png(&std::fs::read(&reference).unwrap()).unwrap();
    assert_eq!((pixels.width, pixels.height), (expected.width, expected.height));
    let d = diff(&pixels.rgba, &expected.rgba, REFERENCE_THRESHOLD);
    assert!(within_reference_tolerance(&d), "starter-village.png: {d:?}");
    let _ = std::fs::remove_dir_all(out.parent().unwrap());
}

/// 17b. The village's conversation and quest (decision 0748): the example's own tests play it
///      by hand (keys walk to the villager, Space goes on, Enter picks the answer) and by the
///      autopilot (two conversations, three quest steps, a win). Their events and state hashes
///      are pinned in `examples/starter-village/tests/`.
#[test]
fn the_village_conversation_and_quest_run_by_hand_and_by_the_autopilot() {
    let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut agent = Agent::new(repo.join("examples/starter-village"), false);
    for test in ["autoplay", "idle", "by-hand", "autoplay-talks"] {
        let out = agent
            .call("test_run", json!({"path": format!("tests/{test}.test.json")}))
            .unwrap();
        assert_eq!(out["failed"], 0, "{test}: {out}");
        assert_eq!(out["passed"], 1, "{test}: {out}");
    }
}

/// 18. The story game (decision 0747): `examples/starter-story`, made by `game_make`, drawn
///     after 200 ticks of its autopilot (the first scene's three choices over the two portraits)
///     matches `examples/reference/starter-story.png`. Skipped without a GPU unless
///     SPROUTYARD_REQUIRE_GPU=1; SPROUTYARD_UPDATE_REFERENCES=1 rewrites the image.
#[test]
fn the_story_example_matches_its_reference_image() {
    use engine_render::assets::{decode_png, encode_png};
    use engine_render::compare::{REFERENCE_THRESHOLD, diff, within_reference_tolerance};
    if let Err(e) = engine_render::Gpu::headless() {
        assert!(
            std::env::var("SPROUTYARD_REQUIRE_GPU").as_deref() != Ok("1"),
            "GPU required but unavailable: {e}"
        );
        eprintln!("skipping GPU test: {e}");
        return;
    }
    let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let out = temp_root("story-shot").join("shot.png");
    std::fs::create_dir_all(out.parent().unwrap()).unwrap();
    let mut agent = Agent::new(repo.join("examples/starter-story"), false);
    agent
        .call(
            "observe_screenshot",
            json!({"scene": "scenes/main.scene.json", "seed": 1, "ticks": 200,
                   "input": "tests/autoplay.inputs.json", "size": "640x360",
                   "out": out.to_string_lossy()}),
        )
        .unwrap();
    let pixels = decode_png(&std::fs::read(&out).unwrap()).unwrap();
    let reference = repo.join("examples/reference/starter-story.png");
    if std::env::var("SPROUTYARD_UPDATE_REFERENCES").as_deref() == Ok("1") {
        std::fs::write(&reference, encode_png(pixels.width, pixels.height, &pixels.rgba)).unwrap();
    }
    let expected = decode_png(&std::fs::read(&reference).unwrap()).unwrap();
    assert_eq!((pixels.width, pixels.height), (expected.width, expected.height));
    let d = diff(&pixels.rgba, &expected.rgba, REFERENCE_THRESHOLD);
    assert!(within_reference_tolerance(&d), "starter-story.png: {d:?}");
    let _ = std::fs::remove_dir_all(out.parent().unwrap());
}

/// 19. The story game's proof of every ending (decision 0747): in a made story, F1 plays the
///     route to the true ending (the game records `won`) and F2 to F4 the routes to the other
///     three (`ended`); each reaches the ending its route names in CONFIG, and the four differ.
///     Made at every difficulty, so a story that hides its hint is proven the same way.
#[test]
fn every_autopilot_key_plays_to_its_own_ending() {
    for (difficulty, size) in [("easy", "small"), ("normal", "medium"), ("hard", "large")] {
        let root = temp_root(&format!("story-routes-{difficulty}"));
        let mut agent = Agent::new(&root, false);
        let answers = json!({"genre": "story", "difficulty": difficulty, "length": size});
        let out = agent
            .call(
                "game_make",
                json!({"path": "g", "prompt": PROMPTS[12].1, "answers": answers}),
            )
            .unwrap();
        assert_eq!(out["tests_failed"], 0, "{difficulty}: {out}");
        let script = std::fs::read_to_string(root.join("g/scenes/scripts/game.ts")).unwrap();
        let from = script.find("const CONFIG: any = ").unwrap() + "const CONFIG: any = ".len();
        let to = script.find(";\n// END GAME CONFIG").unwrap();
        let config: Value = serde_json::from_str(&script[from..to]).unwrap();
        let routes = config["routes"].as_array().unwrap();
        assert_eq!(routes.len(), 4, "{difficulty}");
        let mut game = Agent::new(root.join("g"), false);
        let mut seen = Vec::new();
        for (k, route) in routes.iter().enumerate() {
            let key = format!("key:F{}", k + 1);
            std::fs::write(
                root.join("g/tests/route.inputs.json"),
                json!({"format": "marionette.input-events", "version": 1, "events": [
                    {"tick": 0, "input": key, "value": 1}, {"tick": 2, "input": key, "value": 0}]})
                .to_string(),
            )
            .unwrap();
            let ending = route["ending"].as_str().unwrap();
            let result = if k == 0 { "won" } else { "ended" };
            let t = game
                .call(
                    "test_run",
                    json!({"scenario": {
                        "scene": "scenes/main.scene.json", "seed": 1, "ticks": 4000, "input": "tests/route.inputs.json",
                        "assertions": [
                            {"field": {"entity": 3, "path": "ScriptState.data.result", "op": "eq", "value": result}},
                            {"field": {"entity": 3, "path": "ScriptState.data.ending", "op": "eq", "value": ending}},
                        ]}}),
                )
                .unwrap();
            assert_eq!(t["failed"], 0, "{difficulty} F{}: {t}", k + 1);
            seen.push(ending.to_string());
        }
        assert_eq!(config["trueEnding"], seen[0], "{difficulty}");
        seen.sort();
        seen.dedup();
        assert_eq!(seen.len(), 4, "{difficulty}: {seen:?}");
        let _ = std::fs::remove_dir_all(&root);
    }
}

/// 20. The racing game (decision 0753): `examples/starter-racing`, made by `game_make`, drawn
///     after 400 ticks of its autopilot (the lights are out, the grid pulling away behind the
///     chase camera) matches `examples/reference/starter-racing.png`. Skipped without a GPU
///     unless SPROUTYARD_REQUIRE_GPU=1; SPROUTYARD_UPDATE_REFERENCES=1 rewrites the image.
#[test]
fn the_racing_example_matches_its_reference_image() {
    use engine_render::assets::{decode_png, encode_png};
    use engine_render::compare::{REFERENCE_THRESHOLD, diff, within_reference_tolerance};
    if let Err(e) = engine_render::Gpu::headless() {
        assert!(
            std::env::var("SPROUTYARD_REQUIRE_GPU").as_deref() != Ok("1"),
            "GPU required but unavailable: {e}"
        );
        eprintln!("skipping GPU test: {e}");
        return;
    }
    let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let out = temp_root("racing-shot").join("shot.png");
    std::fs::create_dir_all(out.parent().unwrap()).unwrap();
    let mut agent = Agent::new(repo.join("examples/starter-racing"), false);
    agent
        .call(
            "observe_screenshot",
            json!({"scene": "scenes/main.scene.json", "seed": 1, "ticks": 400,
                   "input": "tests/autoplay.inputs.json", "size": "640x360",
                   "out": out.to_string_lossy()}),
        )
        .unwrap();
    let pixels = decode_png(&std::fs::read(&out).unwrap()).unwrap();
    let reference = repo.join("examples/reference/starter-racing.png");
    if std::env::var("SPROUTYARD_UPDATE_REFERENCES").as_deref() == Ok("1") {
        std::fs::write(&reference, encode_png(pixels.width, pixels.height, &pixels.rgba)).unwrap();
    }
    let expected = decode_png(&std::fs::read(&reference).unwrap()).unwrap();
    assert_eq!((pixels.width, pixels.height), (expected.width, expected.height));
    let d = diff(&pixels.rgba, &expected.rgba, REFERENCE_THRESHOLD);
    assert!(within_reference_tolerance(&d), "starter-racing.png: {d:?}");
    let _ = std::fs::remove_dir_all(out.parent().unwrap());
}
