//! Packaged games (decision 0140): a binary started with no arguments that finds
//! `game.package.json` beside itself opens a window on the package's entry scene. Kept here,
//! without the packaging crate, so lean game binaries carry only these few lines.

use engine_agent::Engine;
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

/// File name and format tag, equal to `engine_package::{MANIFEST, FORMAT}` (tested).
pub(crate) const MANIFEST: &str = "game.package.json";
pub(crate) const FORMAT: &str = "marionette.package";

pub(crate) struct Packaged {
    dir: PathBuf,
    /// Folder name for the player's data (saves, logs, crash folders).
    name: String,
    game_version: Option<u64>,
    /// The manifest's text: its hash names the content in crash folders (it lists every
    /// file's own hash).
    manifest: String,
    title: String,
    entry: String,
    window: String,
    /// Icon and splash PNGs named in the manifest, relative to the package folder (SHP-3).
    icon: Option<String>,
    splash: Option<String>,
    /// The game has an `XrRig`: try the headset first (decision 0190).
    vr: bool,
    /// Escape is the game's own (`package.keep_escape`, decision 0915): it does not close the
    /// window.
    keep_escape: bool,
    /// The engine's start card shows first (decision 0940): on unless the game turned it off
    /// (`package.title_card: false`).
    title_card: bool,
    /// A dedicated server package (decision 0572): started with no arguments it serves
    /// `server.json`, with no window.
    #[cfg(feature = "netplay")]
    pub(crate) server: bool,
}

/// Mounts the pack the manifest beside the running executable names (decision 0560) on the
/// package folder. Nothing to do without a manifest or a pack; an error for a pack that is
/// missing or damaged.
pub(crate) fn mount_beside_exe() -> Result<(), String> {
    let Some(dir) = std::env::current_exe()
        .ok()
        .and_then(|e| e.parent().map(Path::to_path_buf))
    else {
        return Ok(());
    };
    mount(&dir)
}

/// [`mount_beside_exe`] for the package folder `dir`.
pub(crate) fn mount(dir: &Path) -> Result<(), String> {
    let Ok(text) = std::fs::read_to_string(dir.join(MANIFEST)) else {
        return Ok(());
    };
    let v: Value = serde_json::from_str(&text).unwrap_or(Value::Null);
    let Some(pack) = v["pack"].as_str().filter(|_| v["format"] == FORMAT) else {
        return Ok(());
    };
    engine_host::files::mount_pack(dir, &dir.join(pack))
        .map_err(|e| format!("{e} (the game's files are damaged: install the game again)"))
}

/// The manifest beside the running executable, if any.
pub(crate) fn find() -> Option<Packaged> {
    let exe = std::env::current_exe().ok()?;
    read(exe.parent()?)
}

pub(crate) fn read(dir: &Path) -> Option<Packaged> {
    let text = std::fs::read_to_string(dir.join(MANIFEST)).ok()?;
    let v: Value = serde_json::from_str(&text).ok()?;
    if v["format"] != FORMAT {
        return None;
    }
    Some(Packaged {
        dir: dir.to_path_buf(),
        name: v["game"].as_str().unwrap_or("sproutyard-game").to_string(),
        game_version: v["game_version"].as_u64(),
        title: v["title"].as_str().unwrap_or("Sproutyard").to_string(),
        entry: v["entry"].as_str()?.to_string(),
        window: v["window"].as_str().unwrap_or("1280x720").to_string(),
        icon: v["icon"].as_str().map(str::to_string),
        splash: v["splash"].as_str().map(str::to_string),
        vr: v["vr"] == true,
        keep_escape: v["keep_escape"] == true,
        title_card: v["title_card"] != false,
        #[cfg(feature = "netplay")]
        server: v["server"] == true,
        manifest: text,
    })
}

/// The arguments that make a server package serve its own `server.json`.
#[cfg(feature = "netplay")]
pub(crate) fn server_args(game: &Packaged) -> Vec<std::ffi::OsString> {
    vec![
        "sproutyard".into(),
        // JSON: the status lines are JSON, so the final report is too.
        "--json".into(),
        "--project".into(),
        game.dir.clone().into_os_string(),
        "serve".into(),
        game.dir.join("server.json").into_os_string(),
    ]
}

/// Plays the packaged game in a window until it is closed.
pub(crate) fn play(engine: &Engine, game: &Packaged) -> ExitCode {
    detach_console();
    engine_host::init();
    let _ = engine_host::run_dir();
    // Scene paths are relative to the package folder.
    let _ = std::env::set_current_dir(&game.dir);
    let code = play_at(
        engine,
        game,
        Place {
            data: data_dir(&game.name),
            event_loop: None,
            ticks: None,
        },
    )
    .0;
    engine_host::shutdown();
    code
}

/// Where and how long [`play_at`] plays.
pub(crate) struct Place {
    /// The player's data folder (saves, settings, bindings, mods, crash folders).
    pub data: Option<PathBuf>,
    /// The loop to open the window on (an Android activity's, decision 0592); `None` makes one.
    pub event_loop: Option<engine_render::window::EventLoop<()>>,
    /// Stop after this many ticks (a device check); `None` plays until the window closes.
    pub ticks: Option<u64>,
}

/// [`play`] without the host set-up around it (the caller has started the host, changed to
/// the package folder and will shut down): the exit code, and the run's numbers, or the
/// error that ended it.
pub(crate) fn play_at(engine: &Engine, game: &Packaged, place: Place) -> (ExitCode, Result<Value, String>) {
    let scene = game.dir.join(&game.entry).display().to_string();
    let Place {
        data,
        event_loop,
        ticks,
    } = place;
    let saves = data.as_ref().map(|d| d.join("saves").display().to_string());
    let bindings = data
        .as_ref()
        .map(|d| d.join(engine_input::bindings::FILE_NAME).display().to_string());
    let settings = data
        .as_ref()
        .map(|d| d.join(engine_settings::FILE_NAME).display().to_string());
    // The player's mods (decision 0619), laid before anything loads and kept until exit.
    let mod_notes = lay_mods(game, data.as_deref(), settings.as_deref());
    let crash = data.as_deref().and_then(|d| keeper(engine, game, d));
    let mut crash = crash.map(|mut c| {
        // Reports carry the player's settings and the pack set (decision 0578).
        let files: Vec<PathBuf> = [&settings, &bindings]
            .into_iter()
            .flatten()
            .map(PathBuf::from)
            .collect();
        c.set_settings_files(&files);
        c.set_packs(&game.dir);
        c
    });
    let reporter = crash.as_ref().map(Crash::reporter);
    for note in &mod_notes {
        eprintln!("{}: {note}", game.title);
        if let Some(r) = &reporter {
            r.log(note);
        }
    }
    catch_panics();
    // A panic in the game unwinds out of the window run to here (decision 0612): the panic
    // hook has noted it, the folder is written on this thread after the unwind.
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        // A bounded run is a device check, which looks at the window.
        if game.vr && ticks.is_none() {
            let files = PlayerFiles {
                saves: saves.as_deref(),
                bindings: bindings.as_deref(),
                settings: settings.as_deref(),
                crash: &mut crash,
            };
            if let Some(done) = play_vr(engine, &scene, game.title_card, files) {
                return done;
            }
        }
        crate::render::windowed(crate::render::WindowedRun {
            trace: None,
            dev_overlay: false,
            event_loop,
            engine,
            path: &scene,
            ticks,
            seed: 0,
            camera: None,
            size: &game.window,
            input: None,
            record: None,
            mute: false,
            title: Some(&game.title),
            saves: saves.as_deref(),
            bindings: bindings.as_deref(),
            settings: settings.as_deref(),
            ask: None,
            crash,
            window: crate::render::WindowFlags {
                present: "vsync".into(),
                frame_latency: 2,
                face: Some(Box::new(engine_render::face::Face {
                    icon: game.icon.as_ref().map(|f| game.dir.join(f)),
                    splash: game.splash.as_ref().map(|f| game.dir.join(f)),
                })),
                keep_escape: game.keep_escape,
                // A bounded run is a device check: it looks at the game, not the card.
                title_card: game.title_card && ticks.is_none(),
                ..Default::default()
            },
        })
    }));
    let done;
    let code = match result {
        Ok(Ok(v)) => {
            if let Some(r) = &reporter {
                r.log("end: the window closed");
            }
            done = Ok(v);
            ExitCode::SUCCESS
        }
        Ok(Err(e)) => {
            let message = e.to_string();
            let folder = reporter
                .as_ref()
                .and_then(|r| r.write("error", &message, None).ok());
            report(&game.title, &with_folder(&message, folder.as_deref()));
            done = Err(message);
            ExitCode::FAILURE
        }
        Err(payload) => {
            let (message, place) = panic_note(&*payload);
            let folder = reporter
                .as_ref()
                .and_then(|r| r.write("panic", &message, place.as_deref()).ok());
            let text = format!("the game stopped on an error: {message}");
            report(&game.title, &with_folder(&text, folder.as_deref()));
            done = Err(text);
            ExitCode::FAILURE
        }
    };
    (code, done)
}

/// Lays the mods the player's settings enable over the package folder, from the player's
/// `mods` folder and the game's own; returns a line per refused mod.
fn lay_mods(game: &Packaged, data: Option<&Path>, settings: Option<&str>) -> Vec<String> {
    let Some(file) = settings else {
        return Vec::new();
    };
    let host = engine_settings::HostSettings::for_project(Some(PathBuf::from(file)), &game.dir);
    let enabled = engine_mods::enabled(host.settings.get(engine_mods::SETTINGS_KEY).as_ref());
    let set = engine_mods::for_game(&game.dir, &enabled, data);
    let mut notes: Vec<String> = set
        .refused
        .iter()
        .map(|d| format!("mods: {}: {}", d.code, d.message))
        .collect();
    match set.lay() {
        Ok(laid) => laid.keep(),
        Err(e) => notes.push(format!("mods: cannot lay the mods: {e}")),
    }
    notes
}

/// Plays a replay file (decision 0573) with the packaged game's own binary: in a window by
/// default, or with `headless` only checks it, printing one JSON line and exiting 1 when the
/// final state hash is not the recorded one. A replay names its scene relative to the game
/// folder; its content id is that scene file's hash or the manifest's.
pub(crate) fn replay(engine: &Engine, game: &Packaged, file: &str, headless: bool) -> ExitCode {
    engine_host::init();
    let _ = engine_host::run_dir();
    let code = replay_run(engine, game, file, headless);
    engine_host::shutdown();
    code
}

fn replay_run(engine: &Engine, game: &Packaged, file: &str, headless: bool) -> ExitCode {
    use engine_agent::replay::{ReplayFile, verify_file};
    // The file is named from the folder the player is in, so it is made absolute before
    // the move into the package folder, which scene paths are relative to.
    let path = std::path::absolute(file).unwrap_or_else(|_| PathBuf::from(file));
    let _ = std::env::set_current_dir(&game.dir);
    let fail = |message: String| {
        println!("{}", serde_json::json!({ "ok": false, "error": message }));
        ExitCode::FAILURE
    };
    let replay = match ReplayFile::read(&path, file) {
        Ok(r) => r,
        Err(e) => return fail(e.to_string()),
    };
    let scene = game.dir.join(&replay.scene);
    let scene_text = engine_host::files::read(&scene).unwrap_or_default();
    // The recorded content id says which bytes it hashed.
    let (kind, bytes) = match replay.content.split_once(':') {
        Some(("package", _)) => ("package", game.manifest.as_bytes()),
        _ => ("scene", scene_text.as_slice()),
    };
    if headless {
        return match verify_file(engine, &path, &scene, kind, bytes) {
            Ok((_, v)) => {
                println!(
                    "{}",
                    serde_json::json!({
                        "ok": v.verified,
                        "verified": v.verified,
                        "tick": v.tick,
                        "state_hash": v.state_hash,
                        "expected_hash": v.expected_hash,
                        "inputs": v.inputs,
                        "notes": v.notes,
                    })
                );
                if v.verified {
                    ExitCode::SUCCESS
                } else {
                    ExitCode::FAILURE
                }
            }
            Err(e) => fail(e.to_string()),
        };
    }
    // In a window the inputs go in as an input file, for exactly the recorded ticks.
    let Ok(tmp) = engine_host::temp_dir("replay") else {
        return fail("cannot make a temporary folder for the replay".into());
    };
    let inputs = tmp.path().join("replay.inputs.json");
    let text = engine_input::EventsFile::new(replay.inputs.clone()).to_text();
    if std::fs::write(&inputs, text).is_err() {
        return fail("cannot write the replay's input file".into());
    }
    let inputs_path = inputs.display().to_string();
    let scene_path = scene.display().to_string();
    let result = crate::render::windowed(crate::render::WindowedRun {
        trace: None,
        dev_overlay: false,
        event_loop: None,
        engine,
        path: &scene_path,
        ticks: Some(replay.ticks),
        seed: replay.seed,
        camera: None,
        size: &game.window,
        input: Some(&inputs_path),
        record: None,
        mute: false,
        title: Some(&game.title),
        saves: None,
        bindings: None,
        settings: None,
        ask: None,
        crash: None,
        window: crate::render::WindowFlags {
            present: "vsync".into(),
            frame_latency: 2,
            // A replay closes on Escape as the game did, so its recording stays the same.
            keep_escape: game.keep_escape,
            ..Default::default()
        },
    });
    match result {
        Ok(_) => ExitCode::SUCCESS,
        Err(e) => fail(e.to_string()),
    }
}

/// The message for the player, naming the crash folder when one was written.
fn with_folder(message: &str, folder: Option<&Path>) -> String {
    match folder {
        Some(f) => format!(
            "{message}\n\nA crash report was saved in {}. It holds no personal data; you may send it to the game's makers.",
            f.display()
        ),
        None => message.to_string(),
    }
}

/// Where a packaged game keeps the player's files: `%APPDATA%\<game>` on Windows,
/// `$XDG_DATA_HOME/<game>` (default `~/.local/share`) elsewhere. Saves go in `saves` below it
/// (decision 0076), the player's bindings in `input-bindings.json` (decision 0510), the
/// player's settings in `settings.json` (decision 0611). The game
/// folder may be read-only (a Steam install), so neither goes there.
pub(crate) fn data_dir(name: &str) -> Option<PathBuf> {
    let var = |k: &str| std::env::var_os(k).filter(|v| !v.is_empty()).map(PathBuf::from);
    let base = if cfg!(windows) {
        var("APPDATA")?
    } else {
        var("XDG_DATA_HOME").or_else(|| var("HOME").map(|h| h.join(".local/share")))?
    };
    Some(base.join(name))
}

// Crash folders need the save format (decision 0612); a build without saves keeps none.

#[cfg(feature = "save")]
pub(crate) use engine_agent::crash::CrashKeeper as Crash;

#[cfg(feature = "save")]
fn keeper(engine: &Engine, game: &Packaged, data: &Path) -> Option<Crash> {
    let info = engine_agent::crash::CrashInfo::new(
        &game.name,
        game.game_version,
        game.manifest.as_bytes(),
        &game.entry,
        0,
    );
    // A keeper that cannot start (a full disk) must not stop the game from playing.
    Crash::new(engine, &data.join("crashes"), &data.join("logs"), info).ok()
}

#[cfg(feature = "save")]
fn catch_panics() {
    engine_agent::crash::catch_panics();
}

/// The panic's message and source place (the hook noted the place; the payload is the
/// fallback for the message).
#[cfg(feature = "save")]
fn panic_note(payload: &(dyn std::any::Any + Send)) -> (String, Option<String>) {
    match engine_agent::crash::take_panic() {
        Some(n) => (n.message, n.location),
        None => (engine_agent::crash::payload_text(payload), None),
    }
}

/// Without the `save` feature there is no keeper: this type has no values.
#[cfg(not(feature = "save"))]
pub(crate) enum Crash {}

#[cfg(not(feature = "save"))]
pub(crate) struct NoReporter;

#[cfg(not(feature = "save"))]
impl NoReporter {
    fn log(&self, _: &str) {}
    fn write(&self, _: &str, _: &str, _: Option<&str>) -> std::io::Result<PathBuf> {
        Err(std::io::Error::other("built without the `save` feature"))
    }
}

#[cfg(not(feature = "save"))]
impl Crash {
    fn reporter(&self) -> NoReporter {
        match *self {}
    }
    pub(crate) fn input(&mut self, _: u64, _: &str, _: bool, _: f32) {
        match *self {}
    }
    pub(crate) fn event(&mut self, _: engine_input::InputEvent) {
        match *self {}
    }
    pub(crate) fn set_gpu(&mut self, _: &str) {
        match *self {}
    }
    pub(crate) fn after_ticks(&mut self, _: &mut engine_core::Sim, _: &[String]) {
        match *self {}
    }
    pub(crate) fn report(&mut self, _: &mut engine_core::Sim, _: &str) -> std::io::Result<PathBuf> {
        match *self {}
    }
    fn set_settings_files(&mut self, _: &[PathBuf]) {
        match *self {}
    }
    fn set_packs(&mut self, _: &Path) {
        match *self {}
    }
}

#[cfg(not(feature = "save"))]
fn keeper(_: &Engine, game: &Packaged, _: &Path) -> Option<Crash> {
    // Read only by the crash keeper.
    let _ = (game.game_version, &game.manifest);
    None
}

#[cfg(not(feature = "save"))]
fn catch_panics() {}

#[cfg(not(feature = "save"))]
fn panic_note(payload: &(dyn std::any::Any + Send)) -> (String, Option<String>) {
    let text = payload
        .downcast_ref::<&str>()
        .map(|s| s.to_string())
        .or_else(|| payload.downcast_ref::<String>().cloned())
        .unwrap_or_else(|| "non-text panic payload".into());
    (text, None)
}

/// The player's files a run reads and writes, and the crash keeper it lends out.
struct PlayerFiles<'a> {
    saves: Option<&'a str>,
    bindings: Option<&'a str>,
    settings: Option<&'a str>,
    crash: &'a mut Option<Crash>,
}

/// A VR game plays in the headset when an OpenXR runtime and headset are there; `None` means
/// no headset, so the caller opens a window instead (with the crash keeper given back).
#[cfg(feature = "xr")]
fn play_vr(
    engine: &Engine,
    scene: &str,
    title_card: bool,
    files: PlayerFiles,
) -> Option<Result<Value, engine_core::Errors>> {
    let result = crate::xr::run(crate::xr::XrRun {
        engine,
        path: scene,
        seed: 0,
        camera: None,
        msaa: 4,
        frames: None,
        ticks: None,
        scale: 1.0,
        input: None,
        record: None,
        mute: false,
        frame_list: false,
        create: None,
        saves: files.saves,
        bindings: files.bindings,
        settings: files.settings,
        crash: Some(files.crash),
        title_card,
        gaze: None,
    });
    match result {
        Err(e) if e.0.iter().any(|d| d.code.starts_with("xr.no_")) => None,
        done => Some(done),
    }
}

/// Built without OpenXR: a VR game opens in a window, and says why (a game's own binary
/// built without the engine's `xr` feature, decision 0911).
#[cfg(not(feature = "xr"))]
fn play_vr(_: &Engine, _: &str, _: bool, files: PlayerFiles) -> Option<Result<Value, engine_core::Errors>> {
    let note = "this build has no headset support (engine-sdk's `xr` feature is off): playing in a window";
    eprintln!("{note}");
    if let Some(c) = files.crash.as_ref() {
        c.reporter().log(note);
    }
    let _ = (files.saves, files.bindings, files.settings);
    None
}

/// On Windows, a game started by double-click gets a console window of its own (the binary
/// is a console program so the CLI works); let it go. A console the player started the game
/// from stays.
#[cfg(windows)]
fn detach_console() {
    use windows_sys::Win32::System::Console::{FreeConsole, GetConsoleProcessList};
    let mut ids = [0u32; 2];
    // SAFETY: the buffer is valid for two process ids.
    let attached = unsafe { GetConsoleProcessList(ids.as_mut_ptr(), ids.len() as u32) };
    if attached == 1 {
        // SAFETY: plain Win32 call with no arguments.
        unsafe { FreeConsole() };
    }
}

#[cfg(not(windows))]
fn detach_console() {}

/// Tells the player why the game did not start.
fn report(title: &str, message: &str) {
    eprintln!("{title}: {message}");
    #[cfg(windows)]
    {
        use windows_sys::Win32::UI::WindowsAndMessaging::{MB_ICONERROR, MB_OK, MessageBoxW};
        let wide = |s: &str| s.encode_utf16().chain(std::iter::once(0)).collect::<Vec<u16>>();
        let (t, m) = (wide(title), wide(message));
        // SAFETY: both strings are NUL-terminated UTF-16 that live across the call.
        unsafe { MessageBoxW(std::ptr::null_mut(), m.as_ptr(), t.as_ptr(), MB_OK | MB_ICONERROR) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_manifest_is_read_and_other_files_are_ignored() {
        let tmp = engine_host::temp_dir("packaged-test").unwrap();
        assert!(read(tmp.path()).is_none());
        std::fs::write(tmp.path().join(MANIFEST), r#"{"format":"other","entry":"a"}"#).unwrap();
        assert!(read(tmp.path()).is_none());
        std::fs::write(
            tmp.path().join(MANIFEST),
            r#"{"format":"marionette.package","title":"Cloudstep","entry":"scenes/main.scene.json","window":"1280x800"}"#,
        )
        .unwrap();
        let p = read(tmp.path()).unwrap();
        assert_eq!(
            (p.title.as_str(), p.entry.as_str(), p.window.as_str()),
            ("Cloudstep", "scenes/main.scene.json", "1280x800")
        );
        assert!(
            !p.keep_escape,
            "Escape closes the window unless the game keeps it"
        );
        std::fs::write(
            tmp.path().join(MANIFEST),
            r#"{"format":"marionette.package","entry":"scenes/main.scene.json","keep_escape":true}"#,
        )
        .unwrap();
        assert!(read(tmp.path()).unwrap().keep_escape);
        assert!(p.title_card, "the start card shows unless the game turns it off");
        std::fs::write(
            tmp.path().join(MANIFEST),
            r#"{"format":"marionette.package","entry":"scenes/main.scene.json","title_card":false}"#,
        )
        .unwrap();
        assert!(!read(tmp.path()).unwrap().title_card);
    }

    #[cfg(feature = "package")]
    #[test]
    fn names_match_the_packaging_crate() {
        assert_eq!(MANIFEST, engine_package::MANIFEST);
        assert_eq!(FORMAT, engine_package::FORMAT);
    }
}
