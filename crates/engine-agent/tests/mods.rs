//! Mods (decisions 0619, 0620 and 0625; roadmap packages SHP-7 and SHP-11): the sample mod
//! adds a level and replaces a texture in a proof game variant, a game without mods runs as
//! before, refused mods say why with a code, and a mod's script can neither read outside the
//! game nor stall a tick. Three sample packs load in one pinned order whatever order they are
//! listed in, patch single fields, and the conflict report names the field and the winner; a
//! bad pack is refused with its file and code while the game starts; a save made with a pack
//! names the pack when it is loaded without it. A mod shipped as one pack file does what its
//! folder does, under the same content id (decision 0629). Mods are laid process-wide, so this binary
//! holds one lock around every test.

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
    assert_eq!(
        off["installed"],
        json!(["cool-hud", "night-garden", "warm-floor"])
    );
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

/// Copies `from` into `to`, leaving out the folders named in `skip`.
fn copy_tree(from: &Path, to: &Path, skip: &[&str]) {
    std::fs::create_dir_all(to).unwrap();
    for e in std::fs::read_dir(from).unwrap() {
        let e = e.unwrap();
        let name = e.file_name().to_string_lossy().into_owned();
        if skip.contains(&name.as_str()) {
            continue;
        }
        if e.file_type().unwrap().is_dir() {
            copy_tree(&e.path(), &to.join(&name), &[]);
        } else {
            std::fs::copy(e.path(), to.join(&name)).unwrap();
        }
    }
}

/// The sample mod as one pack file (decision 0629): `mods_pack` writes it, a copy of the game
/// that has only the pack takes it with the same content id as the folder, it adds the level
/// and replaces the texture, and a damaged pack, one with native code and one with a prepared
/// result are refused with their codes.
#[test]
fn the_sample_mod_as_a_pack_file_does_what_its_folder_does() {
    let _one = lock();
    let mut agent = Agent::new(repo(), false);
    let dir = engine_host::temp_dir("mods-as-pack").unwrap();
    let game = engine_host::files::normalize(&dir.path().join("game"));
    copy_tree(&repo().join(GAME), &game, &["mods"]);
    let mods = game.join("mods");
    let made = call(
        &mut agent,
        "mods_pack",
        json!({ "game": GAME, "mod": "night-garden", "out": mods.to_string_lossy() }),
    );
    let file = mods.join("night-garden.pack");
    assert!(file.is_file(), "{made}");
    assert_eq!(made["files"], 5, "{made}");
    assert_eq!(made["bytes"], std::fs::metadata(&file).unwrap().len());
    // The same files give the same bytes.
    let first = std::fs::read(&file).unwrap();
    call(
        &mut agent,
        "mods_pack",
        json!({ "game": GAME, "mod": "night-garden", "out": mods.to_string_lossy() }),
    );
    assert_eq!(std::fs::read(&file).unwrap(), first);

    // One content id for both forms: peers may hold either.
    let enabled = ["night-garden".to_string()];
    let folder_set = engine_mods::for_game(&repo().join(GAME), &enabled, None);
    let pack_set = engine_mods::for_game(&game, &enabled, None);
    assert!(pack_set.refused.is_empty(), "{:?}", pack_set.refused);
    assert!(pack_set.active[0].is_pack());
    assert_eq!(made["hash"], folder_set.active[0].hash.as_str());
    assert_eq!(pack_set.content(), folder_set.content());
    assert!(!pack_set.content().is_empty());
    assert_eq!(
        pack_set.active[0].replaces,
        ["assets/generated/keeper.png".to_string()]
    );

    // Listed as installed, and as a pack.
    let (_s, on) = settings("mods-as-pack-on", &["night-garden"]);
    let on = on.to_string_lossy().into_owned();
    let game_arg = game.to_string_lossy().into_owned();
    let list = call(
        &mut agent,
        "mods_list",
        json!({ "game": game_arg, "settings": on }),
    );
    assert_eq!(list["installed"], json!(["night-garden"]), "{list}");
    assert_eq!(list["active"][0]["pack"], true, "{list}");
    assert_eq!(list["content"], folder_set.content().as_str());
    let checked = call(&mut agent, "mods_check", json!({ "game": game_arg }));
    assert_eq!(checked["ok"], true, "{checked}");

    // The level it adds runs, and hashes as the folder form's run does.
    let garden = |g: &Path| g.join("scenes/garden.scene.json").to_string_lossy().into_owned();
    let packed = call(
        &mut agent,
        "scene_run",
        json!({ "scene": garden(&game), "ticks": 120, "seed": 1, "settings": on }),
    );
    assert!(
        packed["problems"].as_array().is_none_or(Vec::is_empty),
        "{packed}"
    );
    let folder = call(
        &mut agent,
        "scene_run",
        json!({ "scene": format!("{GAME}/scenes/garden.scene.json"), "ticks": 120, "seed": 1, "settings": on }),
    );
    assert_eq!(packed["state_hash"], folder["state_hash"]);
    assert!(!engine_host::files::confined());

    // The texture: read from the pack while it is laid.
    let base = engine_assets::load_image("assets/generated/keeper.png", &game).unwrap();
    let laid = pack_set.lay().unwrap();
    let modded = engine_assets::load_image("assets/generated/keeper.png", &game).unwrap();
    let origin = engine_host::files::which(&game.join("assets/generated/keeper.png"));
    assert_eq!(origin.root, 1);
    assert!(origin.path.starts_with(&file), "{}", origin.path.display());
    assert_ne!(base.rgba, modded.rgba);
    drop(laid);
    let again = engine_assets::load_image("assets/generated/keeper.png", &game).unwrap();
    assert_eq!(base.rgba, again.rgba);

    // A damaged pack: one byte of the first blob flipped.
    let mut damaged = first.clone();
    damaged[60] ^= 0x40;
    std::fs::write(&file, &damaged).unwrap();
    let set = engine_mods::for_game(&game, &enabled, None);
    assert_eq!(codes(&set), ["mods.pack"], "{:?}", set.refused);
    assert!(set.active.is_empty());
    // A pack that does not open at all.
    std::fs::write(&file, b"not a pack").unwrap();
    let set = engine_mods::for_game(&game, &enabled, None);
    assert_eq!(codes(&set), ["mods.pack"]);

    // Native code and prepared results are refused as in a folder.
    let manifest = |id: &str| json!({"format": "sproutyard.mod", "version": 1, "id": id}).to_string();
    let mut w = engine_host::pack::Writer::new();
    w.file("mod.json", manifest("night-garden").into_bytes()).unwrap();
    w.file("tools/helper.bin", b"\x7fELF\x02\x01\x01".to_vec())
        .unwrap();
    w.write(&file, true).unwrap();
    let set = engine_mods::for_game(&game, &enabled, None);
    assert_eq!(codes(&set), ["mods.native_code"]);
    let mut w = engine_host::pack::Writer::new();
    w.file("mod.json", manifest("night-garden").into_bytes()).unwrap();
    w.prepared("bc7", "00", vec![1, 2, 3]).unwrap();
    w.write(&file, true).unwrap();
    let set = engine_mods::for_game(&game, &enabled, None);
    assert_eq!(codes(&set), ["mods.pack"]);
    // A pack whose manifest names another mod.
    let mut w = engine_host::pack::Writer::new();
    w.file("mod.json", manifest("other").into_bytes()).unwrap();
    w.write(&file, true).unwrap();
    let set = engine_mods::for_game(&game, &enabled, None);
    assert_eq!(codes(&set), ["mods.manifest"]);
    // A folder of the same id, in the same mods folder, wins over the pack.
    copy_tree(
        &repo().join(GAME).join("mods/night-garden"),
        &mods.join("night-garden"),
        &[],
    );
    let set = engine_mods::for_game(&game, &enabled, None);
    assert!(set.refused.is_empty(), "{:?}", set.refused);
    assert!(!set.active[0].is_pack());
    assert_eq!(set.content(), folder_set.content());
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
    let (d, game) = temp_game("mods-refused", json!({ "replace": ["art/"] }));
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
    // `mods_check` refuses them with the same codes.
    let mut agent = Agent::new(d.path().to_path_buf(), false);
    let check = call(
        &mut agent,
        "mods_check",
        json!({ "game": "game", "mods": enabled }),
    );
    assert_eq!(check["ok"], false);
    let seen: Vec<&str> = check["refused"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|r| r["code"].as_str())
        .collect();
    assert_eq!(seen, want);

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

/// The load order of the three sample packs, the same on every machine.
const PINNED: [&str; 3] = ["night-garden", "cool-hud", "warm-floor"];
const HUD: &str = "/entities/id=5/components/UiText/color";

/// Entity `id`'s component `c` in a scene's JSON.
fn component<'a>(scene: &'a Value, id: u64, c: &str) -> &'a Value {
    scene["entities"]
        .as_array()
        .and_then(|l| l.iter().find(|e| e["id"] == id))
        .map(|e| &e["components"][c])
        .unwrap()
}

#[test]
fn three_sample_packs_load_in_the_pinned_order_and_name_the_conflict() {
    let _one = lock();
    let game = repo().join(GAME);
    let mut content = None;
    for list in [
        ["warm-floor", "cool-hud", "night-garden"],
        ["night-garden", "cool-hud", "warm-floor"],
        ["cool-hud", "warm-floor", "night-garden"],
    ] {
        let ids: Vec<String> = list.iter().map(|s| s.to_string()).collect();
        let set = engine_mods::for_game(&game, &ids, None);
        assert!(set.refused.is_empty(), "{:?}", set.refused);
        assert_eq!(set.ids(), PINNED);
        let c = set.content();
        assert_eq!(*content.get_or_insert_with(|| c.clone()), c, "one content id");
    }

    // The check of every installed pack: all fit, one field is set by two packs.
    let mut agent = Agent::new(repo(), false);
    let check = call(&mut agent, "mods_check", json!({ "game": GAME }));
    assert_eq!(check["ok"], true, "{check}");
    assert_eq!(check["order"], json!(PINNED));
    assert_eq!(
        check["conflicts"],
        json!([{"file": "scenes/main.scene.json", "path": HUD,
                "packs": ["cool-hud", "warm-floor"], "winner": "warm-floor"}])
    );
    assert_eq!(check["content"].as_str(), content.as_deref());
    let order = call(
        &mut agent,
        "mods_order",
        json!({ "game": GAME, "mods": ["warm-floor", "cool-hud"] }),
    );
    assert_eq!(order["order"][0]["id"], "warm-floor");
    assert_eq!(order["order"].as_array().map(Vec::len), Some(1));
    assert_eq!(order["refused"][0]["code"], engine_mods::codes::NEEDS);

    // Laid: the winner's colour is the scene's, the floor patch applies too, and the set is
    // recorded for saves and the settings screen.
    let ids: Vec<String> = PINNED.iter().map(|s| s.to_string()).collect();
    let set = engine_mods::for_game(&game, &ids, None);
    let main = game.join("scenes/main.scene.json");
    let before: Value = serde_json::from_str(&engine_host::files::read_to_string(&main).unwrap()).unwrap();
    let laid = set.lay().unwrap();
    let after: Value = serde_json::from_str(&engine_host::files::read_to_string(&main).unwrap()).unwrap();
    assert_eq!(
        component(&after, 5, "UiText")["color"],
        json!({"r": 1.0, "g": 0.7, "b": 0.3, "a": 1.0})
    );
    assert_eq!(component(&after, 2, "Sprite")["color"]["r"], json!(0.09));
    assert_eq!(component(&after, 4, "Sprite"), component(&before, 4, "Sprite"));
    assert_eq!(
        engine_host::packs::packs(),
        vec!["night-garden@1.0", "cool-hud@1.0", "warm-floor@1.0"]
    );
    let labels: std::collections::BTreeMap<String, String> =
        engine_host::packs::labels().into_iter().collect();
    assert_eq!(
        labels["mods.conflicts"],
        format!("scenes/main.scene.json {HUD}: warm-floor wins over cool-hud")
    );
    assert_eq!(labels["mods.refused"], "none");
    let engine = engine_agent::Engine::standard();
    let mut sim = engine.load_file(&main, "scenes/main.scene.json", 1).unwrap();
    sim.run(10);
    assert_eq!(sim.tick(), 10);
    drop(laid);
    assert!(engine_host::packs::packs().is_empty());
    let again: Value = serde_json::from_str(&engine_host::files::read_to_string(&main).unwrap()).unwrap();
    assert_eq!(again, before);
}

#[test]
fn a_bad_pack_is_refused_with_its_file_and_code_and_the_game_starts() {
    let _one = lock();
    let (dir, game) = temp_game("mods-bad-scene", json!({ "replace": ["art/"] }));
    std::fs::write(game.join("main.scene.json"), script_free_scene()).unwrap();
    add_mod(
        &game,
        "broken",
        &[(
            "levels/bad.scene.json",
            br#"{"format": "marionette.scene", "entities": 5}"#,
        )],
    );
    add_mod(
        &game,
        "fine",
        &[("levels/new.scene.json", script_free_scene().as_bytes())],
    );
    // Reads as a scene, but names a component the game does not have: only the full check
    // with the game's types finds it.
    let odd = script_free_scene().replace("\"Transform\"", "\"NoSuchThing\"");
    add_mod(&game, "odd", &[("levels/odd.scene.json", odd.as_bytes())]);
    let ids: Vec<String> = ["broken", "fine", "odd"].map(String::from).to_vec();
    let set = engine_mods::for_game(&game, &ids, None);
    assert_eq!(set.ids(), vec!["fine", "odd"]);
    assert_eq!(codes(&set), vec![engine_mods::codes::BAD_FILE]);
    assert_eq!(
        set.refused[0].file.as_deref(),
        Some("broken/levels/bad.scene.json")
    );
    let laid = set.lay().unwrap();
    let engine = engine_agent::Engine::standard();
    let mut sim = engine
        .load_file(&game.join("main.scene.json"), "main.scene.json", 1)
        .unwrap();
    sim.run(2);
    assert!(
        engine
            .load_file(&game.join("levels/new.scene.json"), "levels/new.scene.json", 1)
            .is_ok()
    );
    drop(laid);

    let mut agent = Agent::new(dir.path().to_path_buf(), false);
    let check = call(&mut agent, "mods_check", json!({ "game": "game" }));
    assert_eq!(check["ok"], false);
    assert_eq!(check["refused"][0]["code"], engine_mods::codes::BAD_FILE);
    assert_eq!(check["files"][0]["pack"], "odd");
    assert_eq!(check["files"][0]["file"], "levels/odd.scene.json");
}

fn script_free_scene() -> String {
    json!({"format": "marionette.scene", "version": 1, "entities": [
        {"id": 1, "name": "box", "components": {"Transform": {
            "translation": {"x": 0.0, "y": 0.0, "z": 0.0},
            "rotation": {"x": 0.0, "y": 0.0, "z": 0.0, "w": 1.0},
            "scale": {"x": 1.0, "y": 1.0, "z": 1.0}}}}
    ]})
    .to_string()
}

fn manifest_with(game: &Path, id: &str, rules: Value) {
    let mut m = json!({"format": "sproutyard.mod", "version": 1, "id": id});
    if let (Some(m), Some(r)) = (m.as_object_mut(), rules.as_object()) {
        m.extend(r.clone());
    }
    std::fs::write(game.join("mods").join(id).join("mod.json"), m.to_string()).unwrap();
}

fn patch(file: &str, ops: Value) -> Vec<u8> {
    json!({"format": "sproutyard.patch", "version": 1, "file": file, "ops": ops})
        .to_string()
        .into_bytes()
}

#[test]
fn patches_change_rows_fit_the_tables_shape_and_follow_the_rules() {
    let _one = lock();
    let (_d, game) = temp_game("mods-patches", json!({ "tables": ["data/"] }));
    std::fs::create_dir_all(game.join("data")).unwrap();
    let items = json!({"rows": [{"id": "lamp", "cost": 3}, {"id": "rope", "cost": 1}]});
    std::fs::write(game.join("data/items.json"), items.to_string()).unwrap();
    let shape = json!({"type": "object", "properties": {"rows": {"type": "array", "items": {
        "type": "object", "required": ["id", "cost"],
        "properties": {"id": {"type": "string"}, "cost": {"type": "integer", "minimum": 0}}}}}});
    std::fs::write(game.join("data/items.schema.json"), shape.to_string()).unwrap();
    let set_lamp = patch(
        "data/items.json",
        json!([{"op": "set", "path": "/rows/id=lamp/cost", "value": 5}]),
    );
    let rope_torch = patch(
        "data/items.json",
        json!([{"op": "set", "path": "/rows/id=rope/cost", "value": 2},
               {"op": "add", "path": "/rows/-", "value": {"id": "torch", "cost": 4}}]),
    );
    let free = patch(
        "data/items.json",
        json!([{"op": "set", "path": "/rows/id=lamp/cost", "value": "free"}]),
    );
    let secret = patch("secret.txt", json!([{"op": "set", "path": "/a", "value": 1}]));
    add_mod(&game, "lamps", &[("patches/lamp.json", &set_lamp)]);
    add_mod(&game, "ropes", &[("patches/rope.json", &rope_torch)]);
    add_mod(&game, "free", &[("patches/free.json", &free)]);
    add_mod(&game, "after-free", &[]);
    manifest_with(&game, "after-free", json!({"needs": ["free"]}));
    add_mod(&game, "future", &[]);
    manifest_with(&game, "future", json!({"game_versions": ["2"]}));
    add_mod(&game, "sneaky", &[("patches/s.json", &secret)]);
    add_mod(&game, "loop-a", &[]);
    manifest_with(&game, "loop-a", json!({"after": ["loop-b"]}));
    add_mod(&game, "loop-b", &[]);
    manifest_with(&game, "loop-b", json!({"needs": ["loop-a"]}));
    let ids: Vec<String> = [
        "ropes",
        "lamps",
        "free",
        "after-free",
        "future",
        "sneaky",
        "loop-a",
        "loop-b",
    ]
    .map(String::from)
    .to_vec();
    let set = engine_mods::for_game(&game, &ids, None);
    assert_eq!(set.ids(), vec!["lamps", "ropes"]);
    let mut got = codes(&set);
    got.sort_unstable();
    let mut want = vec![
        engine_mods::codes::PATCH,
        engine_mods::codes::GAME_VERSION,
        engine_mods::codes::CYCLE,
        engine_mods::codes::CYCLE,
        engine_mods::codes::PATCH,
        engine_mods::codes::NEEDS,
    ];
    want.sort_unstable();
    assert_eq!(got, want, "{:?}", set.refused);
    assert!(set.conflicts.is_empty(), "{:?}", set.conflicts);
    let laid = set.lay().unwrap();
    let table: Value =
        serde_json::from_str(&engine_host::files::read_to_string(&game.join("data/items.json")).unwrap())
            .unwrap();
    assert_eq!(
        table,
        json!({"rows": [{"id": "lamp", "cost": 5}, {"id": "rope", "cost": 2}, {"id": "torch", "cost": 4}]})
    );
    drop(laid);
}

/// A packaged game keeps its files in a pack; its rules for mods hold there as they do for a
/// folder (decision 0776).
#[test]
fn a_packed_games_files_are_guarded_and_patched_as_loose_ones() {
    let _one = lock();
    let (_d, game) = temp_game("mods-packed", json!({ "tables": ["data/"], "replace": ["art/"] }));
    let shape = json!({"type": "object", "properties": {"cost": {"type": "integer"}}});
    let mut pack = engine_host::pack::Writer::new();
    for (name, text) in [
        ("scenes/secret.json", json!({"a": 1})),
        ("data/lamp.json", json!({"cost": 3})),
        ("data/lamp.schema.json", shape),
    ] {
        assert!(!game.join(name).exists());
        pack.file(name, text.to_string().into_bytes()).unwrap();
    }
    engine_host::files::mount_memory(&game, "mods-packed", pack.to_bytes(false)).unwrap();
    let five = patch(
        "data/lamp.json",
        json!([{"op": "set", "path": "/cost", "value": 5}]),
    );
    let free = patch(
        "data/lamp.json",
        json!([{"op": "set", "path": "/cost", "value": "free"}]),
    );
    add_mod(&game, "good", &[("patches/five.json", &five)]);
    add_mod(&game, "wrong-shape", &[("patches/free.json", &free)]);
    add_mod(&game, "replacer", &[("scenes/secret.json", b"{}")]);
    add_mod(&game, "adder", &[("scenes/new.json", b"{}")]);
    let ids = ["good", "wrong-shape", "replacer", "adder"].map(String::from);
    let set = engine_mods::for_game(&game, &ids, None);
    let mut got = codes(&set);
    got.sort_unstable();
    let mut want = vec![engine_mods::codes::PATCH, engine_mods::codes::REPLACE];
    want.sort_unstable();
    assert_eq!(got, want, "{:?}", set.refused);
    let laid = set.lay().unwrap();
    let table = engine_host::files::read_to_string(&game.join("data/lamp.json")).unwrap();
    assert_eq!(serde_json::from_str::<Value>(&table).unwrap(), json!({"cost": 5}));
    // Judged again while its own files are laid, a mod that adds a file is still adding it.
    let again = engine_mods::for_game(&game, &ids, None);
    assert_eq!(again.ids(), set.ids());
    drop(laid);
    engine_host::files::unmount(&game);
}

#[cfg(feature = "save")]
#[test]
fn a_save_made_with_a_pack_names_it_when_loaded_without_it() {
    let _one = lock();
    let game = repo().join(GAME);
    let main = game.join("scenes/main.scene.json");
    let engine = engine_agent::Engine::standard();
    let set = engine_mods::for_game(&game, &["warm-floor".into()], None);
    let laid = set.lay().unwrap();
    let mut sim = engine.load_file(&main, "scenes/main.scene.json", 1).unwrap();
    sim.run(3);
    let file = engine_save::Pending::capture(&mut sim, engine_save::SaveInfo::default())
        .into_file(sim.registry(), 0)
        .unwrap();
    assert_eq!(file.header.packs, vec!["warm-floor@1.0"]);
    engine_save::restore(&mut sim, file.clone()).unwrap();
    drop(laid);
    let err = engine_save::restore(&mut sim, file).unwrap_err();
    assert_eq!(err.0[0].code, engine_save::codes::PACKS);
    assert!(
        err.0[0].message.ends_with("warm-floor@1.0"),
        "{}",
        err.0[0].message
    );
}
