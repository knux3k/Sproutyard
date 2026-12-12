//! Mods (decisions 0619 and 0620, roadmap package SHP-7): the sample mod adds a level and
//! replaces a texture in a proof game variant, a game without mods runs as before, refused
//! mods say why with a code, and a mod's script can neither read outside the game nor stall a
//! tick. Mods are laid process-wide, so this binary holds one lock around every test.

use engine_agent::Agent;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());

fn lock() -> std::sync::MutexGuard<'static, ()> {
    ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner())
}

fn repo() -> PathBuf {
    engine_host::files::normalize(&Path::new(env!("CARGO_MANIFEST_DIR")).join("../.."))
}

fn call(agent: &mut Agent, op: &str, input: Value) -> Value {
    agent
        .call(op, input.clone())
        .unwrap_or_else(|e| panic!("{op} {input}: {}", serde_json::to_string(&e).unwrap()))
}

fn codes(set: &engine_mods::ModSet) -> Vec<&str> {
    set.refused.iter().map(|d| d.code).collect()
}

/// A settings file enabling `mods`, in a fresh temp folder.
fn settings(tag: &str, mods: &[&str]) -> (engine_host::TempDir, PathBuf) {
    let dir = engine_host::temp_dir(tag).unwrap();
    let file = dir.path().join("settings.json");
    let body = json!({"format": "marionette.settings", "version": 1, "values": {"mods": mods}});
    std::fs::write(&file, body.to_string()).unwrap();
    (dir, file)
}

const GAME: &str = "examples/modded-lantern";

#[test]
fn the_sample_mod_adds_a_level_and_replaces_a_texture() {
    let _one = lock();
    let mut agent = Agent::new(repo(), false);
    let (_d, on) = settings("mods-on", &["night-garden"]);
    let on = on.to_string_lossy().into_owned();

    let off = call(&mut agent, "mods_list", json!({ "game": GAME }));
    assert_eq!(off["takes_mods"], true);
    assert_eq!(off["installed"], json!(["night-garden"]));
    assert_eq!(off["active"], json!([]));
    assert_eq!(off["content"], "");
    let list = call(&mut agent, "mods_list", json!({ "game": GAME, "settings": on }));
    assert_eq!(list["active"][0]["id"], "night-garden");
    assert_eq!(
        list["active"][0]["replaces"],
        json!(["assets/generated/keeper.png"])
    );
    let content = list["content"].as_str().unwrap();
    assert!(
        content.starts_with("mods1:") && content.len() == 6 + 64,
        "{content}"
    );

    // The level the mod adds runs only with the mod on.
    let garden = format!("{GAME}/scenes/garden.scene.json");
    let run = json!({ "scene": garden, "ticks": 120, "seed": 1, "settings": on });
    let out = call(&mut agent, "scene_run", run);
    assert!(out["problems"].as_array().is_none_or(Vec::is_empty), "{out}");
    let main = json!({ "scene": format!("{GAME}/scenes/main.scene.json"), "ticks": 120, "seed": 1 });
    let plain = call(&mut agent, "scene_run", main.clone());
    assert_ne!(out["content_hash"], plain["content_hash"], "another maze");
    assert!(
        agent
            .call("scene_run", json!({ "scene": garden, "ticks": 1 }))
            .is_err()
    );

    // Without mods the variant runs exactly as the proof game it copies.
    let proof = call(
        &mut agent,
        "scene_run",
        json!({ "scene": "games/lantern-keeper/scenes/main.scene.json", "ticks": 120, "seed": 1 }),
    );
    assert_eq!(plain["state_hash"], proof["state_hash"]);
    // The run's mods were taken off again: nothing is laid, reads are not confined.
    assert!(!engine_host::files::confined());

    // The texture: the same name, the mod's pixels.
    let game = repo().join(GAME);
    let base = engine_assets::load_image("assets/generated/keeper.png", &game).unwrap();
    let set = engine_mods::for_game(&game, &["night-garden".into()], None);
    assert!(set.refused.is_empty(), "{:?}", set.refused);
    let laid = set.lay().unwrap();
    let modded = engine_assets::load_image("assets/generated/keeper.png", &game).unwrap();
    assert_eq!(
        engine_host::files::which(&game.join("assets/generated/keeper.png")).root,
        1
    );
    assert_ne!(base.rgba, modded.rgba);
    drop(laid);
    let again = engine_assets::load_image("assets/generated/keeper.png", &game).unwrap();
    assert_eq!(base.rgba, again.rgba);
}

/// A game with mods on that lets mods replace `art/` only, in a temp folder.
fn temp_game(tag: &str, rules: Value) -> (engine_host::TempDir, PathBuf) {
    let dir = engine_host::temp_dir(tag).unwrap();
    let game = engine_host::files::normalize(&dir.path().join("game"));
    std::fs::create_dir_all(game.join("art")).unwrap();
    let project = json!({"format": "marionette.project", "name": "g", "version": 1, "mods": rules});
    std::fs::write(game.join("marionette.json"), project.to_string()).unwrap();
    std::fs::write(
        game.join("art/a.png"),
        engine_assets::encode_png(1, 1, &[1, 2, 3, 255]),
    )
    .unwrap();
    std::fs::write(game.join("secret.txt"), "the game's own").unwrap();
    std::fs::write(dir.path().join("outside.ts"), "export const x = 1;").unwrap();
    (dir, game)
}

fn add_mod(game: &Path, id: &str, files: &[(&str, &[u8])]) {
    let m = game.join("mods").join(id);
    std::fs::create_dir_all(&m).unwrap();
    let manifest = json!({"format": "sproutyard.mod", "version": 1, "id": id, "title": id});
    std::fs::write(m.join("mod.json"), manifest.to_string()).unwrap();
    for (name, bytes) in files {
        let p = m.join(name);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, bytes).unwrap();
    }
}

#[test]
fn mods_with_native_code_or_outside_the_rules_are_refused_with_a_code() {
    let _one = lock();
    let (_d, game) = temp_game("mods-refused", json!({ "replace": ["art/"] }));
    let elf = b"\x7fELFsomething";
    add_mod(&game, "native", &[("lib/helper.so", b"x")]);
    add_mod(&game, "hidden", &[("data/blob.dat", elf)]);
    add_mod(&game, "replacer", &[("secret.txt", b"mine")]);
    add_mod(&game, "rules", &[("marionette.json", b"{}")]);
    // A module importing a host function outside the job sandbox's list.
    let mut wasm = b"\0asm\x01\0\0\0".to_vec();
    wasm.extend_from_slice(&[
        2, 13, 1, 3, b'w', b'a', b's', 5, b'f', b'o', b'p', b'e', b'n', 0, 0,
    ]);
    add_mod(&game, "wasm", &[("jobs/j.wasm", &wasm)]);
    add_mod(&game, "good", &[("art/a.png", b"png"), ("art/new.png", b"png")]);
    #[cfg(unix)]
    {
        add_mod(&game, "linked", &[]);
        std::os::unix::fs::symlink(game.join("secret.txt"), game.join("mods/linked/s.txt")).unwrap();
    }
    let enabled: Vec<String> = ["native", "hidden", "replacer", "rules", "wasm", "good", "absent"]
        .into_iter()
        .chain(cfg!(unix).then_some("linked"))
        .map(String::from)
        .collect();
    let set = engine_mods::for_game(&game, &enabled, None);
    assert_eq!(set.ids(), vec!["good"]);
    let mut want = vec![
        engine_mods::codes::NATIVE_CODE,
        engine_mods::codes::NATIVE_CODE,
        engine_mods::codes::REPLACE,
        engine_mods::codes::RESERVED,
        engine_mods::codes::WASM_IMPORT,
        engine_mods::codes::MISSING,
    ];
    if cfg!(unix) {
        want.push(engine_mods::codes::LINK);
    }
    assert_eq!(codes(&set), want);

    // A game that says nothing about mods takes none.
    let (_d2, plain) = temp_game("mods-off", Value::Null);
    std::fs::write(
        plain.join("marionette.json"),
        r#"{"format":"marionette.project","name":"g","version":1}"#,
    )
    .unwrap();
    add_mod(&plain, "good", &[("art/new.png", b"png")]);
    let set = engine_mods::for_game(&plain, &["good".into()], None);
    assert!(set.active.is_empty());
    assert_eq!(codes(&set), vec![engine_mods::codes::OFF]);
    assert_eq!(set.content(), "");
}

fn script_scene(path: &str) -> String {
    json!({"format": "marionette.scene", "version": 1, "entities": [
        {"id": 1, "name": "m", "components": {"Script": {"path": path}}}
    ]})
    .to_string()
}

#[test]
fn a_mod_script_cannot_read_outside_the_game_or_stall_a_tick() {
    let _one = lock();
    let (_d, game) = temp_game("mods-sandbox", json!({}));
    let looping = "export function update(self: Entity): void {\n  if (engine.tick === 1) { while (true) {} }\n  self.state.t = engine.tick;\n}\n";
    let reaching = "import { x } from \"../../outside.ts\";\nexport function update(self: Entity): void { self.state.x = x; }\n";
    add_mod(
        &game,
        "naughty",
        &[
            ("loop.scene.json", script_scene("loop.ts").as_bytes()),
            ("loop.ts", looping.as_bytes()),
            ("reach.scene.json", script_scene("reach.ts").as_bytes()),
            ("reach.ts", reaching.as_bytes()),
        ],
    );
    let set = engine_mods::for_game(&game, &["naughty".into()], None);
    assert!(set.refused.is_empty(), "{:?}", set.refused);
    let laid = set.lay().unwrap();
    let engine = engine_agent::Engine::standard();

    // Stalling: the script budget stops the loop, and the ticks go on.
    let mut sim = engine
        .load_file(&game.join("loop.scene.json"), "loop.scene.json", 1)
        .unwrap();
    let t = std::time::Instant::now();
    sim.run(3);
    assert!(t.elapsed().as_secs() < 30);
    assert_eq!(sim.tick(), 3);
    let errors: Vec<String> = sim
        .events()
        .events
        .iter()
        .filter(|e| e.kind == "script_error")
        .map(|e| e.detail.to_string())
        .collect();
    assert!(errors.iter().any(|e| e.contains("script.budget")), "{errors:?}");

    // Reading outside: an import out of the game is refused, and so is a file read.
    let reach = engine.load_file(&game.join("reach.scene.json"), "reach.scene.json", 1);
    let text = match reach {
        Ok(mut s) => {
            s.run(1);
            serde_json::to_string(&s.events().events).unwrap()
        }
        Err(e) => serde_json::to_string(&e).unwrap(),
    };
    assert!(text.contains("script.import_outside"), "{text}");
    let outside = game.join("../outside.ts");
    let err = engine_host::files::read(&outside).unwrap_err();
    assert_eq!(err.kind(), std::io::ErrorKind::PermissionDenied);
    assert!(engine_host::files::read(&game.join("secret.txt")).is_ok());
    drop(laid);
    assert!(engine_host::files::read(&outside).is_ok());
}
