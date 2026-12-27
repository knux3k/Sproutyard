//! Game packaging (decision 0140): one call turns a game folder into a folder a player can run,
//! plus a zip of it, for each target:
//!
//! | Target | Rust target | Notes |
//! | --- | --- | --- |
//! | `windows-x64` | `x86_64-pc-windows-msvc` | built on a Windows machine |
//! | `linux-x64` | `x86_64-unknown-linux-gnu` | needs glibc 2.31 or newer |
//! | `steamdeck` | `x86_64-unknown-linux-gnu` | same binary as `linux-x64`; Steam Linux Runtime 3.0 (sniper) |
//! | `steam-frame` | `aarch64-unknown-linux-gnu` | Linux ARM64; Steam Linux Runtime 3.0 ARM64 (sniper) |
//! | `web` | `wasm32-unknown-unknown` | a folder for a static web host; WebGPU browsers ([`web`]) |
//!
//! A package holds the game binary (named after the game), the game's runtime files (scenes,
//! scripts, assets), `game.package.json` (entry scene, window, per-file SHA-256), the engine
//! licenses and the licenses of every Rust crate linked in, and `CREDITS.txt` with
//! `credits.json` naming every asset by its license record ([`credits`]; a package with an
//! asset that has none is refused). Started with no arguments, the
//! binary finds `game.package.json` beside itself and plays the entry scene
//! (`engine_cli::main_with`, which reads the manifest without this crate).
//!
//! The binary is built with cargo, run through `engine_host::spawn`. Linux targets are
//! held to glibc 2.31 (the Steam Linux Runtime 3.0 floor): when the build machine's glibc is
//! newer, or the target is another architecture, the build goes through `cargo zigbuild`.
//! Every Linux binary is checked afterwards: the newest `GLIBC_` symbol version it asks for
//! must not pass the floor.
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
#![deny(clippy::clone_on_ref_ptr)]

use engine_core::{Diagnostic, Errors};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

pub mod android;
pub mod credits;
pub mod face;
mod files;
pub mod licenses;
pub mod pack;
pub mod play;
pub mod web;
pub mod zip;

pub use files::{DEFAULT_EXCLUDES, PackageFile, glob_match};

/// Stable error codes of this crate.
pub mod codes {
    pub const UNKNOWN_TARGET: &str = "package.unknown_target";
    pub const GAME: &str = "package.game";
    pub const TOOLCHAIN: &str = "package.toolchain";
    pub const BUILD: &str = "package.build";
    pub const GLIBC: &str = "package.glibc";
    pub const SMOKE: &str = "package.smoke";
    pub const IO: &str = "package.io";
    /// An asset in the package has no license record (decision 0621).
    pub const NO_LICENSE_RECORD: &str = "package.no_license_record";
    /// A file cannot go into the pack, or a prepared result cannot be made (decision 0560).
    pub const PACK: &str = "package.pack";
}

/// The file beside a packaged binary that says what to play.
pub const MANIFEST: &str = "game.package.json";
/// `format` field of [`MANIFEST`].
pub const FORMAT: &str = "marionette.package";
/// Oldest glibc a Linux package may need: Steam Linux Runtime 3.0 (sniper) ships 2.31.
pub const GLIBC_FLOOR: (u32, u32) = (2, 31);
/// Engine features a dedicated server may get (decision 0572): what a scene needs to load and
/// step: every one whose scene components a game may use (`audio`, `xr` register `AudioSource`,
/// `XrRig`; a scene naming them fails to load without them, found by CI), but not `gamepad`.
/// The server opens no sound device, headset or window. `netplay` is always on.
pub const SERVER_FEATURES: &[&str] = &[
    "save", "physics", "audio", "anim", "ui3d", "script", "jobs-ts", "xr",
];
/// File beside a server binary that says what to serve (see `sproutyard serve`).
pub const SERVER_CONFIG: &str = "server.json";

/// Engine features a packaged game may get when it has no binary of its own: gamepads,
/// saving, physics, audio, animation and widget panels (`ui3d`) always (decision 0290; a `UiPanel` scene component fails `package.smoke` with `scene.unknown_component` in a binary built without it), scripts, job TypeScript and OpenXR only when the game uses them ([`detect_features`]). Import, pool,
/// generation, porting, packaging and the STEP reader (a pack holds converted STEP models,
/// decision 0793) are editor tools and stay out.
pub const RUNTIME_FEATURES: &[&str] = &[
    "gamepad", "save", "physics", "audio", "anim", "ui3d", "script", "jobs-ts", "xr",
];

/// The runtime features a game's files use: `gamepad` always (Deck and Frame players hold one,
/// decision 0172), `save` always (autosave, F5 and F9; decision 0076), `physics`, `audio`, `anim` and
/// `ui3d` always (scene components any scene or script may use; decision 0290), `script` when it has TypeScript files,
/// `jobs-ts` when any text names `JobData`, `JobSchedule` or `engine.jobs` (job TypeScript
/// brings wasmtime, about 12 MB of binary), `xr` when a scene has an `XrRig` (decision 0190).
pub fn detect_features(dir: &Path, files: &[String]) -> Vec<String> {
    let mut out: Vec<String> = ["gamepad", "save", "physics", "audio", "anim", "ui3d"]
        .map(String::from)
        .to_vec();
    if files.iter().any(|f| f.ends_with(".ts")) {
        out.push("script".to_string());
    }
    let uses_jobs = files.iter().filter(|f| files::is_text(f)).any(|f| {
        std::fs::read_to_string(dir.join(f))
            .is_ok_and(|t| t.contains("JobData") || t.contains("JobSchedule") || t.contains("engine.jobs"))
    });
    if uses_jobs {
        out.push("jobs-ts".to_string());
    }
    if scenes_use_xr(dir, files) {
        out.push("xr".to_string());
    }
    out
}

/// Whether a scene of the game has a headset rig (`XrRig`).
fn scenes_use_xr(dir: &Path, files: &[String]) -> bool {
    files
        .iter()
        .filter(|f| f.ends_with(".scene.json"))
        .any(|f| std::fs::read_to_string(dir.join(f)).is_ok_and(|t| t.contains("\"XrRig\"")))
}

/// One package target.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, JsonSchema)]
pub struct Target {
    /// Name used on the command line.
    pub name: &'static str,
    /// Rust target triple.
    pub triple: &'static str,
    /// Linux (glibc) or Windows.
    pub linux: bool,
    /// Default window size when the game does not set one.
    pub window: &'static str,
    /// One line on what it is for.
    pub summary: &'static str,
    /// A dedicated server (decision 0572): no window, no gamepad, no device opened; started with no
    /// arguments it serves the session in `server.json` beside it. `all` leaves it out.
    pub server: bool,
}

/// Every target, in the order `all` builds them.
pub const TARGETS: &[Target] = &[
    Target {
        name: "windows-x64",
        triple: "x86_64-pc-windows-msvc",
        linux: false,
        window: "1280x720",
        summary: "Windows 10 or 11 on x86-64; build on a Windows machine",
        server: false,
    },
    Target {
        name: "linux-x64",
        triple: "x86_64-unknown-linux-gnu",
        linux: true,
        window: "1280x720",
        summary: "Linux on x86-64 with glibc 2.31 or newer and a Vulkan driver",
        server: false,
    },
    Target {
        name: "steamdeck",
        triple: "x86_64-unknown-linux-gnu",
        linux: true,
        window: "1280x800",
        summary: "Steam Deck (SteamOS, x86-64); runs in Steam Linux Runtime 3.0 (sniper)",
        server: false,
    },
    Target {
        name: "steam-frame",
        triple: "aarch64-unknown-linux-gnu",
        linux: true,
        window: "1920x1080",
        summary: "Steam Frame (SteamOS ARM64, sniper runtime); VR via OpenXR with an XrRig",
        server: false,
    },
    Target {
        name: "server-linux-x64",
        triple: "x86_64-unknown-linux-gnu",
        linux: true,
        window: "none",
        summary: "Dedicated server, Linux x86-64, glibc 2.31 or newer; no window or device; serves server.json",
        server: true,
    },
    Target {
        name: "web",
        triple: web::TRIPLE,
        linux: false,
        window: "page",
        summary: "Folder for a web host (WebGPU)",
        server: false,
    },
    Target {
        name: "android",
        triple: android::TRIPLE,
        linux: false,
        window: "screen",
        summary: "Android 8+ phones and headsets (APK)",
        server: false,
    },
    Target {
        name: "google-play",
        triple: android::TRIPLE,
        linux: false,
        window: "screen",
        summary: "Google Play upload (AAB)",
        server: false,
    },
];

impl Target {
    /// The `web` target: a page, not a binary (decision 0590).
    pub fn is_web(&self) -> bool {
        self.triple == web::TRIPLE
    }

    /// An Android app, not a binary (decision 0592): the `android` target's APK or the
    /// `google-play` target's bundle.
    pub fn is_android(&self) -> bool {
        self.triple == android::TRIPLE
    }

    /// The `google-play` target: the app as a bundle for the store (decision 0991).
    pub fn is_play(&self) -> bool {
        self.name == "google-play"
    }

    /// The GPU block formats prepared textures are stored in for this target (decision 0593):
    /// ASTC and ETC2 for phones, BC7 for every other target. Prepared blocks of other formats
    /// stay out of its pack.
    pub fn blocks(&self) -> &'static [&'static str] {
        if self.is_android() {
            &["astc", "etc2"]
        } else {
            &["bc7"]
        }
    }
}

/// The names of prepared GPU blocks in a pack, one per format (see [`Target::blocks`]).
pub const BLOCK_FORMATS: &[&str] = &["bc7", "astc", "etc2"];

/// Looks a target up by name; `all` is handled by [`targets`].
pub fn target(name: &str) -> Result<Target, Errors> {
    TARGETS.iter().copied().find(|t| t.name == name).ok_or_else(|| {
        Diagnostic::error(codes::UNKNOWN_TARGET, format!("unknown package target `{name}`"))
            .fix(format!(
                "targets: {}, or all",
                TARGETS.iter().map(|t| t.name).collect::<Vec<_>>().join(", ")
            ))
            .into()
    })
}

/// Resolves target names (`all` = every desktop target this machine can build, see
/// [`can_build`]; the server, `web` and `android` are asked for by name).
pub fn targets(names: &[String]) -> Result<Vec<Target>, Errors> {
    let mut out = Vec::new();
    for name in names {
        if name == "all" {
            out.extend(
                TARGETS
                    .iter()
                    .copied()
                    .filter(|t| !t.server && !t.is_web() && !t.is_android() && can_build(t).is_ok()),
            );
        } else {
            out.push(target(name)?);
        }
    }
    out.dedup_by_key(|t| t.name);
    Ok(out)
}

/// The Rust target triple of the machine this code runs on (the build machine).
pub fn host_triple() -> &'static str {
    if cfg!(all(target_os = "windows", target_arch = "x86_64")) {
        "x86_64-pc-windows-msvc"
    } else if cfg!(all(target_os = "linux", target_arch = "x86_64")) {
        "x86_64-unknown-linux-gnu"
    } else if cfg!(all(target_os = "linux", target_arch = "aarch64")) {
        "aarch64-unknown-linux-gnu"
    } else {
        "unsupported"
    }
}

/// How a target's binary is built on this machine.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Builder {
    /// `cargo build --target <triple>`.
    Cargo,
    /// `cargo zigbuild --target <triple>.2.31` (glibc floor, cross-architecture).
    Zigbuild,
    /// `web`: cargo, then wasm-bindgen.
    WasmBindgen,
    /// `android`: cargo with the NDK's compilers per ABI, then aapt2, zipalign, apksigner.
    Android,
}

/// Picks the builder for `target` on this machine, or says why it cannot be built here.
pub fn can_build(target: &Target) -> Result<Builder, Errors> {
    if target.is_web() {
        return web::can_build().map(|()| Builder::WasmBindgen);
    }
    if target.is_play() {
        return play::can_build().map(|()| Builder::Android);
    }
    if target.is_android() {
        return android::can_build().map(|()| Builder::Android);
    }
    let host = host_triple();
    if !target.linux {
        return if host == target.triple {
            Ok(Builder::Cargo)
        } else {
            Err(Diagnostic::error(
                codes::TOOLCHAIN,
                format!("`{}` builds on Windows only (this is {host})", target.name),
            )
            .fix("run it on Windows, or take the zip from CI job `package`")
            .into())
        };
    }
    let native_ok = host == target.triple && host_glibc().is_some_and(|v| v <= GLIBC_FLOOR);
    if native_ok {
        return Ok(Builder::Cargo);
    }
    if has_zigbuild() {
        return Ok(Builder::Zigbuild);
    }
    let why = if host == target.triple {
        format!(
            "glibc {} here is newer than the {}.{} floor (older systems, Steam runtime)",
            host_glibc()
                .map(|(a, b)| format!("{a}.{b}"))
                .unwrap_or_else(|| "unknown".into()),
            GLIBC_FLOOR.0,
            GLIBC_FLOOR.1
        )
    } else {
        format!("`{}` is not this machine's ({host})", target.triple)
    };
    Err(Diagnostic::error(codes::TOOLCHAIN, format!("cannot build `{}` here: {why}", target.name))
        .fix(format!(
            "`pip install ziglang`, `cargo install cargo-zigbuild --locked`, `rustup target add {}` (PACKAGING.md)",
            target.triple
        ))
        .into())
}

fn has_zigbuild() -> bool {
    let mut cmd = Command::new("cargo");
    cmd.args(["zigbuild", "--help"]);
    engine_host::output(cmd).is_ok_and(|o| o.status.success())
}

/// glibc version of this machine (`ldd --version`), Linux only.
pub fn host_glibc() -> Option<(u32, u32)> {
    if !cfg!(target_os = "linux") {
        return None;
    }
    let mut cmd = Command::new("ldd");
    cmd.arg("--version");
    let out = engine_host::output(cmd).ok()?;
    let text = String::from_utf8_lossy(&out.stdout);
    let first = text.lines().next()?;
    parse_version(first.split_whitespace().last()?)
}

fn parse_version(s: &str) -> Option<(u32, u32)> {
    let mut it = s.split('.');
    let major = it.next()?.trim().parse().ok()?;
    let minor = it.next()?.trim().parse().ok()?;
    Some((major, minor))
}

/// The newest `GLIBC_x.y` symbol version an ELF binary asks for (from its version-needed
/// strings), or `None` if it names none.
pub fn glibc_required(binary: &[u8]) -> Option<(u32, u32)> {
    const TAG: &[u8] = b"GLIBC_";
    let mut best = None;
    let mut i = 0;
    while i + TAG.len() < binary.len() {
        if &binary[i..i + TAG.len()] == TAG {
            let rest = &binary[i + TAG.len()..];
            let end = rest
                .iter()
                .position(|b| !(b.is_ascii_digit() || *b == b'.'))
                .unwrap_or(rest.len());
            if let Some(v) = std::str::from_utf8(&rest[..end]).ok().and_then(parse_version) {
                best = best.max(Some(v));
            }
            i += TAG.len() + end;
        } else {
            i += 1;
        }
    }
    best
}

/// Package settings a game may give in its `marionette.json` under `"package"`.
#[derive(Debug, Clone, Default, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct GameSettings {
    /// Scene to play, relative to the game folder (default `scenes/main.scene.json`).
    #[serde(default)]
    pub entry: Option<String>,
    /// Window title (default: the game name).
    #[serde(default)]
    pub title: Option<String>,
    /// Window size, e.g. `1280x800` (default: per target).
    #[serde(default)]
    pub window: Option<String>,
    /// More paths to leave out, as globs relative to the game folder (`*`, `**`).
    #[serde(default)]
    pub exclude: Vec<String>,
    /// Engine features for the default binary (default: what the game's files use); with the
    /// game's own `Cargo.toml` only `xr` is read.
    // The default comes from `detect_features` (a plain comment: the listing has a size).
    #[serde(default)]
    pub features: Option<Vec<String>>,
    /// Keep files under `assets/` that no scene, script or text file names (default: left
    /// out, listed in `left_out`).
    #[serde(default)]
    pub keep_unreferenced: bool,
    // Icon PNG, square, 64 to 256 px (SHP-3). Plain comments: the budget of the tool listing
    // counts doc comments, and PACKAGING.md describes these three keys.
    #[serde(default)]
    pub icon: Option<String>,
    // Splash PNG.
    #[serde(default)]
    pub splash: Option<String>,
    // Version text such as `1.2.0`; the default is the game's `version` as `N.0.0`.
    #[serde(default)]
    pub version_name: Option<String>,
    // Android app id such as `org.example.game` (default `org.sproutyard.<name>`). Left out
    // of listings when unset: their output has a byte budget.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub android_id: Option<String>,
    // Address of the game's privacy policy, for the `google-play` target (decision 0991).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub privacy_url: Option<String>,
    // The game handles Escape itself (decision 0915): the window stays open on Escape and the
    // game sees `key:Escape`, as with `run --keep-escape`; it quits with `WindowControl.close`.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub keep_escape: bool,
    // The engine's start card shows first (decision 0940) unless this is false.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title_card: Option<bool>,
    // Named variants (SHP-6, decision 0618): entry, exclude and constant each. Plain comments:
    // the tool listing counts doc comments (PACKAGING.md describes these keys).
    #[serde(default)]
    pub variants: BTreeMap<String, Variant>,
}

// One build variant under `package.variants`: its own entry scene, more excludes (globs) and
// a number the game reads from `BuildVariant`.
#[derive(Debug, Clone, Default, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Variant {
    #[serde(default)]
    pub entry: Option<String>,
    #[serde(default)]
    pub exclude: Vec<String>,
    #[serde(default)]
    pub constant: Option<f64>,
}

/// What to package.
#[derive(Debug, Clone)]
pub struct Options {
    /// Directory cargo runs in: the engine workspace (or any workspace that has
    /// `engine-cli`).
    pub workspace: PathBuf,
    /// The game folder (holds `marionette.json`).
    pub game: PathBuf,
    /// Output folder; each package becomes `<out>/<game>-<target>/` and `<out>/<game>-<target>.zip`.
    pub out: PathBuf,
    pub targets: Vec<Target>,
    /// Release (default) or debug build.
    pub release: bool,
    /// Write the zip next to the folder.
    pub archive: bool,
    /// Start the packaged binary headless for a few ticks when this machine can run it.
    pub smoke: bool,
    /// The variant to build (a key of `package.variants`); `None` builds the game as is. The
    /// package folder then gets the variant's name (`<game>-<target>-<variant>`).
    pub variant: Option<String>,
    /// Link-time sysroots per architecture (`x86_64`, `aarch64`) holding the glibc 2.31
    /// release's `libasound.so` and `alsa.pc`, used by zigbuild builds (default:
    /// `SPROUTYARD_SYSROOT_X86_64`, `SPROUTYARD_SYSROOT_AARCH64`; made by
    /// `scripts/package-sysroots.sh`).
    pub sysroots: BTreeMap<String, PathBuf>,
    /// Keep today's layout: every runtime file loose, no pack (decision 0560).
    pub loose: bool,
    /// Results prepared from the game's files, stored in the pack (decision 0559); the
    /// packaging operation makes them, since it links the loaders that use them.
    pub prepared: Vec<pack::Prepared>,
}

/// A game folder read for packaging.
#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct Game {
    pub name: String,
    pub version: Option<u64>,
    pub settings: GameSettings,
    /// The game's own Rust package (from its `Cargo.toml`), or `None` for the engine binary.
    pub rust_package: Option<String>,
    /// Runtime files, relative to the game folder, sorted.
    pub files: Vec<String>,
    /// Files under `assets/` left out because nothing names them.
    pub left_out: Vec<String>,
    pub entry: String,
    /// Engine features of the default binary (empty for a game with its own binary).
    pub features: Vec<String>,
    // Whether it plays in a headset (decision 0911): `xr` in its features, or, with its own
    // binary, in `package.features` or an `XrRig` in a scene. A plain comment: the tool
    // listing has a pinned size.
    pub vr: bool,
    /// The variant these files are for: its name and settings.
    pub variant: Option<(String, Variant)>,
}

/// Reads a game folder: name, settings, runtime files.
pub fn read_game(dir: &Path) -> Result<Game, Errors> {
    read_game_as(dir, None)
}

/// [`read_game`] for a build variant: its exclude list and entry scene apply (decision 0618).
pub fn read_game_as(dir: &Path, variant: Option<&str>) -> Result<Game, Errors> {
    let project = dir.join("marionette.json");
    let text = std::fs::read_to_string(&project).map_err(|e| {
        Errors::from(
            Diagnostic::error(codes::GAME, format!("no game here: {e}"))
                .file(project.display().to_string())
                .fix("point at a game folder: one that holds marionette.json (e.g. games/cloudstep)"),
        )
    })?;
    let mut v: Value = serde_json::from_str(&text).map_err(|e| {
        Errors::from(
            Diagnostic::error(codes::GAME, format!("marionette.json: {e}"))
                .file(project.display().to_string()),
        )
    })?;
    // The engine's migration steps for the project file (decision 0696); none exist yet.
    engine_core::migrate::apply(
        engine_core::migrate::FileKind::Package,
        &mut v,
        engine_core::migrate::ENGINE,
        false,
    );
    let fallback = dir
        .canonicalize()
        .ok()
        .and_then(|p| p.file_name().map(|n| n.to_string_lossy().into_owned()))
        .unwrap_or_else(|| "game".into());
    let name = v["name"].as_str().map(str::to_string).unwrap_or(fallback);
    if name.is_empty()
        || !name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
    {
        return Err(
            Diagnostic::error(codes::GAME, format!("game name `{name}` cannot name a binary"))
                .file(project.display().to_string())
                .fix("use letters, digits, `-` or `_` in marionette.json `name`")
                .into(),
        );
    }
    let settings: GameSettings = match v.get("package") {
        Some(p) => serde_json::from_value(p.clone()).map_err(|e| {
            Errors::from(
                Diagnostic::error(codes::GAME, format!("marionette.json `package`: {e}"))
                    .file(project.display().to_string()),
            )
        })?,
        None => GameSettings::default(),
    };
    let variant = match variant {
        None => None,
        Some(name) => match settings.variants.get(name) {
            Some(v) => Some((name.to_string(), v.clone())),
            None => {
                let known: Vec<&str> = settings.variants.keys().map(String::as_str).collect();
                return Err(
                    Diagnostic::error(codes::GAME, format!("unknown variant `{name}`"))
                        .file(project.display().to_string())
                        .fix(if known.is_empty() {
                            "add it under `package.variants` in marionette.json".to_string()
                        } else {
                            format!("variants of this game: {}", known.join(", "))
                        })
                        .into(),
                );
            }
        },
    };
    let rust_package = if dir.join("Cargo.toml").is_file() {
        Some(cargo_package_name(dir)?)
    } else {
        None
    };
    // The variant's own excludes come after the game's (a copy: the settings keep theirs).
    let mut exclude = settings.exclude.clone();
    if let Some((_, v)) = &variant {
        exclude.extend(v.exclude.iter().cloned());
    }
    let mut files = files::runtime_files(dir, &exclude, rust_package.is_some())?;
    let left_out = if settings.keep_unreferenced {
        Vec::new()
    } else {
        files::drop_unreferenced(dir, &mut files)
    };
    let features = match (&rust_package, &settings.features) {
        (Some(_), _) => Vec::new(),
        (None, Some(f)) => f.clone(),
        (None, None) => detect_features(dir, &files),
    };
    // A game with its own binary picks its engine features in its Cargo.toml, so they are not
    // listed here; whether it plays in a headset still comes from its settings or scenes.
    let vr = match (&rust_package, &settings.features) {
        (None, _) => features.iter().any(|f| f == "xr"),
        (Some(_), Some(f)) => f.iter().any(|f| f == "xr"),
        (Some(_), None) => scenes_use_xr(dir, &files),
    };
    let entry = variant
        .as_ref()
        .and_then(|(_, v)| v.entry.clone())
        .or_else(|| settings.entry.clone())
        .unwrap_or_else(|| "scenes/main.scene.json".into());
    if !files.contains(&entry) {
        return Err(Diagnostic::error(
            codes::GAME,
            format!("entry scene `{entry}` is not among the game's files"),
        )
        .file(project.display().to_string())
        .fix("set marionette.json `package.entry` to the scene to play, relative to the game folder")
        .into());
    }
    let game = Game {
        name,
        version: v["version"].as_u64(),
        settings,
        rust_package,
        files,
        left_out,
        entry,
        features,
        vr,
        variant,
    };
    face::check(dir, &game)?;
    Ok(game)
}

fn cargo_package_name(dir: &Path) -> Result<String, Errors> {
    let mut cmd = Command::new("cargo");
    cmd.args([
        "metadata",
        "--no-deps",
        "--format-version",
        "1",
        "--manifest-path",
    ])
    .arg(dir.join("Cargo.toml"));
    let out = engine_host::output(cmd).map_err(|e| toolchain(format!("cannot run cargo: {e}")))?;
    if !out.status.success() {
        return Err(build_error("cargo metadata", &out.stderr));
    }
    let v: Value = serde_json::from_slice(&out.stdout).unwrap_or(Value::Null);
    let wanted = dir.join("Cargo.toml").canonicalize().ok();
    v["packages"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|p| {
            p["manifest_path"]
                .as_str()
                .map(|m| Path::new(m).canonicalize().ok())
                == Some(wanted.clone())
        })
        .and_then(|p| p["name"].as_str())
        .map(str::to_string)
        .ok_or_else(|| toolchain("cargo metadata did not list the game's package".into()))
}

pub(crate) fn toolchain(msg: String) -> Errors {
    Diagnostic::error(codes::TOOLCHAIN, msg)
        .fix("install Rust with rustup (docs/ai/ENVIRONMENT.md)")
        .into()
}

pub(crate) fn build_error(what: &str, stderr: &[u8]) -> Errors {
    let text = String::from_utf8_lossy(stderr);
    // The last lines carry the error; keep the result small (focus 2).
    let tail: Vec<&str> = text.lines().rev().take(12).collect();
    let tail: Vec<&str> = tail.into_iter().rev().collect();
    Diagnostic::error(codes::BUILD, format!("{what} failed:\n{}", tail.join("\n")))
        .fix("fix the build error above; rerun with the same input")
        .into()
}

/// The result for one target.
#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct Built {
    pub target: String,
    /// Package folder.
    pub dir: String,
    /// Zip next to it, if written.
    pub zip: Option<String>,
    pub binary: String,
    pub builder: Builder,
    pub files: usize,
    pub bytes: u64,
    /// Newest glibc version the binary needs (Linux).
    pub glibc_required: Option<String>,
    /// `passed`, or why the smoke run was skipped.
    pub smoke: String,
    /// Third-party crates whose licenses were bundled.
    pub crates: usize,
    /// Assets named in `CREDITS.txt`, each with its license record (decision 0621).
    pub credited: usize,
    /// Things the package may miss (for example the OpenXR loader on Windows).
    pub warnings: Vec<String>,
    /// The pack, unless the package is loose (decision 0560).
    pub pack: Option<pack::PackStats>,
}

/// A compiled binary, kept so two targets with the same triple build once.
#[derive(Debug, Clone)]
struct Binary {
    path: PathBuf,
    builder: Builder,
}

/// Builds every requested target.
pub fn package(opts: &Options) -> Result<Vec<Built>, Errors> {
    package_with(opts, |_, _, _| Ok(()))
}

/// [`package`], calling `before(index, count, target name)` before each target is built, so
/// a host can report progress and stop between targets (an error from it ends the run).
pub fn package_with(
    opts: &Options,
    mut before: impl FnMut(usize, usize, &str) -> Result<(), Errors>,
) -> Result<Vec<Built>, Errors> {
    let game = read_game_as(&opts.game, opts.variant.as_deref())?;
    // Before any build: an asset without a license record refuses the package (decision 0621).
    let credits = credits::collect(&opts.game, &game.files);
    credits.check()?;
    let mut binaries: BTreeMap<(&'static str, bool), Binary> = BTreeMap::new();
    let mut out = Vec::new();
    for (i, target) in opts.targets.iter().enumerate() {
        before(i, opts.targets.len(), target.name)?;
        if target.server && game.rust_package.is_some() {
            return Err(Diagnostic::error(
                codes::GAME,
                format!("`{}` has its own Rust binary; the server target builds the engine's", game.name),
            )
            .fix("serve with the game's own binary (`<binary> serve server.json`) or package a game without a Cargo.toml")
            .into());
        }
        if target.is_web() {
            web::check_game(&game, opts.loose)?;
        }
        if target.is_android() {
            android::check_game(&game, opts.loose)?;
        }
        let builder = can_build(target)?;
        let binary = match binaries.get(&(target.triple, target.server)) {
            Some(b) => b.clone(),
            None => {
                let b = Binary {
                    path: build_binary(opts, &game, target, &builder)?,
                    builder,
                };
                binaries.insert((target.triple, target.server), b.clone());
                b
            }
        };
        out.push(assemble(opts, &game, &credits, target, &binary)?);
    }
    Ok(out)
}

/// Cargo arguments that select the game's binary (shared by build and license listing).
fn select_args(opts: &Options, game: &Game, target: &Target) -> Vec<String> {
    match &game.rust_package {
        Some(pkg) => vec![
            "--manifest-path".into(),
            opts.game.join("Cargo.toml").display().to_string(),
            "-p".into(),
            pkg.clone(),
        ],
        None => vec![
            "-p".into(),
            "engine-cli".into(),
            "--no-default-features".into(),
            "--features".into(),
            if target.server {
                server_features(game).join(",")
            } else {
                game.features.join(",")
            },
        ],
    }
}

fn build_binary(opts: &Options, game: &Game, target: &Target, builder: &Builder) -> Result<PathBuf, Errors> {
    let mut cmd = Command::new("cargo");
    cmd.current_dir(&opts.workspace);
    let triple = match builder {
        Builder::Cargo => {
            cmd.arg("build");
            target.triple.to_string()
        }
        Builder::Zigbuild => {
            cmd.arg("zigbuild");
            format!("{}.{}.{}", target.triple, GLIBC_FLOOR.0, GLIBC_FLOOR.1)
        }
        // The page's module and its glue, not an executable (decision 0590).
        Builder::WasmBindgen => return web::build(opts),
        // One library per ABI, gathered in a folder (decision 0592).
        Builder::Android => return android::build(opts, game),
    };
    cmd.args([
        "--locked",
        "--message-format=json-render-diagnostics",
        "--target",
        &triple,
    ]);
    if opts.release {
        // Shipped games use the workspace's `dist` profile (fat LTO, decision 0101) when it
        // has one, else release.
        if has_dist_profile(&opts.workspace) {
            cmd.args(["--profile", "dist"]);
        } else {
            cmd.arg("--release");
        }
    }
    cmd.args(select_args(opts, game, target));
    if *builder == Builder::Zigbuild {
        // The build machine's own libasound may need a newer glibc (or be another
        // architecture): link against the target's copy from the floor release.
        let arch = target.triple.split('-').next().unwrap_or_default();
        let sysroot = sysroot(opts, arch)?;
        let pc = sysroot.join(format!("usr/lib/{arch}-linux-gnu/pkgconfig"));
        cmd.env("PKG_CONFIG_ALLOW_CROSS", "1")
            .env("PKG_CONFIG_SYSROOT_DIR", &sysroot)
            .env("PKG_CONFIG_LIBDIR", &pc);
    }
    cmd.stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let child = engine_host::spawn(cmd).map_err(|e| toolchain(format!("cannot run cargo: {e}")))?;
    let out = child
        .wait_with_output()
        .map_err(|e| toolchain(format!("cargo did not finish: {e}")))?;
    if !out.status.success() {
        return Err(build_error(
            &format!("cargo build for {}", target.name),
            &out.stderr,
        ));
    }
    let want_bin = if game.rust_package.is_some() {
        None
    } else {
        Some("sproutyard")
    };
    let mut exe = None;
    for line in String::from_utf8_lossy(&out.stdout).lines() {
        let Ok(msg) = serde_json::from_str::<Value>(line) else {
            continue;
        };
        if msg["reason"] != "compiler-artifact" {
            continue;
        }
        let Some(path) = msg["executable"].as_str() else {
            continue;
        };
        let is_bin = msg["target"]["kind"]
            .as_array()
            .is_some_and(|k| k.iter().any(|k| k == "bin"));
        // `-p` builds only the selected package's binaries; dependencies add no `bin`.
        let name_ok = want_bin.is_none_or(|w| msg["target"]["name"] == w);
        if is_bin && name_ok {
            if exe.is_some() {
                return Err(
                    Diagnostic::error(codes::BUILD, "the game's package has more than one binary")
                        .fix("give the game's Cargo.toml exactly one [[bin]] (see examples/rust-module)")
                        .into(),
                );
            }
            exe = Some(PathBuf::from(path));
        }
    }
    exe.ok_or_else(|| {
        Diagnostic::error(codes::BUILD, "cargo built no binary for the game")
            .fix("give the game's Cargo.toml exactly one [[bin]] (see examples/rust-module)")
            .into()
    })
}

/// The features of a server binary: `netplay`, and of the game's own features those a server
/// can use ([`SERVER_FEATURES`]).
pub fn server_features(game: &Game) -> Vec<String> {
    let mut out = vec!["netplay".to_string()];
    out.extend(
        game.features
            .iter()
            .filter(|f| SERVER_FEATURES.contains(&f.as_str()))
            .cloned(),
    );
    out
}

/// Whether the workspace manifest defines `[profile.dist]`.
pub fn has_dist_profile(workspace: &Path) -> bool {
    std::fs::read_to_string(workspace.join("Cargo.toml"))
        .is_ok_and(|t| t.lines().any(|l| l.trim() == "[profile.dist]"))
}

/// Link-time sysroot for `arch` (`x86_64` or `aarch64`): the option, else
/// `SPROUTYARD_SYSROOT_X86_64` / `SPROUTYARD_SYSROOT_AARCH64`.
fn sysroot(opts: &Options, arch: &str) -> Result<PathBuf, Errors> {
    let var = format!("SPROUTYARD_SYSROOT_{}", arch.to_ascii_uppercase());
    let dir = opts
        .sysroots
        .get(arch)
        .cloned()
        .or_else(|| std::env::var_os(&var).map(PathBuf::from));
    let pc = |d: &PathBuf, lib: &str| d.join(format!("usr/lib/{arch}-linux-gnu/pkgconfig/{lib}.pc"));
    match dir {
        Some(d) if pc(&d, "alsa").is_file() && pc(&d, "libudev").is_file() => Ok(d),
        found => Err(Diagnostic::error(
            codes::TOOLCHAIN,
            match found {
                Some(d) => format!(
                    "sysroot `{}` lacks usr/lib/{arch}-linux-gnu/pkgconfig/alsa.pc or libudev.pc",
                    d.display()
                ),
                None => format!(
                    "a {arch} Linux package needs a sysroot with the ALSA and udev libraries of glibc 2.31 to link against"
                ),
            },
        )
        .fix(format!("run scripts/package-sysroots.sh and set {var} to the folder it prints (docs/ai/PACKAGING.md)"))
        .into()),
    }
}

fn io(path: &Path, e: std::io::Error) -> Errors {
    Diagnostic::error(codes::IO, format!("{}: {e}", path.display())).into()
}

fn assemble(
    opts: &Options,
    game: &Game,
    credits: &credits::Credits,
    target: &Target,
    binary: &Binary,
) -> Result<Built, Errors> {
    let name = match &game.variant {
        Some((v, _)) => format!("{}-{}-{v}", game.name, target.name),
        None => format!("{}-{}", game.name, target.name),
    };
    std::fs::create_dir_all(&opts.out).map_err(|e| io(&opts.out, e))?;
    files::sweep_partials(&opts.out);
    // Assemble beside the final folder and rename at the end, so a crash never leaves a
    // half-written package under the final name (decision 0032).
    let staging = opts.out.join(format!(".{name}.partial-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&staging);
    std::fs::create_dir_all(&staging).map_err(|e| io(&staging, e))?;
    let result = fill(opts, game, credits, target, binary, &staging);
    let (manifest, crates, packed) = match result {
        Ok(v) => v,
        Err(e) => {
            let _ = std::fs::remove_dir_all(&staging);
            return Err(e);
        }
    };
    let dir = opts.out.join(&name);
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::rename(&staging, &dir).map_err(|e| io(&dir, e))?;
    let bin_name = manifest["binary"].as_str().unwrap_or_default().to_string();
    let smoke = if opts.smoke {
        smoke(&dir, &bin_name, game, target)?
    } else {
        "skipped: not asked".into()
    };
    let zip = if opts.archive {
        let path = opts.out.join(format!("{name}.zip"));
        zip::write_dir(&dir, &name, &path).map_err(|e| io(&path, e))?;
        Some(path.display().to_string())
    } else {
        None
    };
    let listed = manifest["files"].as_array().map(Vec::len).unwrap_or(0);
    let bytes = manifest["files"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|f| f["bytes"].as_u64())
        .sum();
    Ok(Built {
        target: target.name.into(),
        dir: dir.display().to_string(),
        zip,
        binary: bin_name,
        builder: binary.builder.clone(),
        files: listed + 1,
        bytes,
        glibc_required: manifest["glibc_required"].as_str().map(str::to_string),
        smoke,
        crates,
        credited: credits.assets.len(),
        warnings: warnings(game, target)
            .into_iter()
            .chain(play_warnings(&manifest))
            .collect(),
        pack: packed,
    })
}

/// Whether the game plays in VR (its default binary has the `xr` feature).
pub fn is_vr(game: &Game) -> bool {
    game.vr
}

/// What Google Play would refuse, as `play_problems` of a `google-play` package's manifest says.
fn play_warnings(manifest: &Value) -> Vec<String> {
    manifest["play_problems"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|p| {
            Some(format!(
                "google play: {}; {}",
                p["what"].as_str()?,
                p["fix"].as_str()?
            ))
        })
        .collect()
}

fn warnings(game: &Game, target: &Target) -> Vec<String> {
    let mut out = Vec::new();
    if is_vr(game) && game.rust_package.is_some() && !target.server {
        out.push(
            "VR game with its own binary: turn on engine-sdk's `xr` feature in its Cargo.toml, or it opens in a window (it says so when it starts)".into(),
        );
    }
    if is_vr(game)
        && !target.linux
        && !game
            .files
            .iter()
            .any(|f| f.eq_ignore_ascii_case("openxr_loader.dll"))
    {
        out.push(
            "VR game without openxr_loader.dll: put the OpenXR loader in the game folder (beside marionette.json) so it ships next to the executable; until then the game starts flat".into(),
        );
    }
    out
}

fn fill(
    opts: &Options,
    game: &Game,
    credits: &credits::Credits,
    target: &Target,
    binary: &Binary,
    dir: &Path,
) -> Result<(Value, usize, Option<pack::PackStats>), Errors> {
    if target.is_web() {
        return fill_web(opts, game, credits, target, &binary.path, dir);
    }
    if target.is_android() {
        return fill_android(opts, game, credits, target, &binary.path, dir);
    }
    let bin_name = if target.server {
        format!("{}-server", game.name)
    } else if target.linux {
        game.name.clone()
    } else {
        format!("{}.exe", game.name)
    };
    let bytes = std::fs::read(&binary.path).map_err(|e| io(&binary.path, e))?;
    let s = &game.settings;
    let dressed = s.icon.is_some() || s.version_name.is_some();
    let bytes = if dressed && !target.linux {
        let icon = match &s.icon {
            Some(f) => Some(std::fs::read(opts.game.join(f)).map_err(|e| io(&opts.game.join(f), e))?),
            None => None,
        };
        face::windows(bytes, game, icon.as_deref())?
    } else {
        bytes
    };
    let glibc = if target.linux {
        let need = glibc_required(&bytes);
        if let Some(v) = need.filter(|v| *v > GLIBC_FLOOR) {
            return Err(Diagnostic::error(
                codes::GLIBC,
                format!(
                    "the {} binary needs glibc {}.{}, newer than the {}.{} floor of the Steam runtime",
                    target.name, v.0, v.1, GLIBC_FLOOR.0, GLIBC_FLOOR.1
                ),
            )
            .fix("build through cargo zigbuild (install zig and cargo-zigbuild), which pins the floor")
            .into());
        }
        need.map(|(a, b)| format!("{a}.{b}"))
    } else {
        None
    };
    files::write_executable(&dir.join(&bin_name), &bytes).map_err(|e| io(&dir.join(&bin_name), e))?;
    // Packed (the default): the files and what was prepared from them go into one pack, and
    // only the few opened by path stay loose (decision 0560).
    let packed = if opts.loose {
        None
    } else {
        Some(pack::write(
            &opts.game,
            game,
            &opts.prepared,
            target.blocks(),
            dir,
        )?)
    };
    for f in game
        .files
        .iter()
        .filter(|f| opts.loose || pack::stays_loose(game, f))
    {
        let to = dir.join(f);
        if let Some(parent) = to.parent() {
            std::fs::create_dir_all(parent).map_err(|e| io(parent, e))?;
        }
        std::fs::copy(opts.game.join(f), &to).map_err(|e| io(&to, e))?;
    }
    if target.server && !game.files.iter().any(|f| f == SERVER_CONFIG) {
        // A game without its own server.json gets the default: its entry scene on the usual
        // port, waiting for one player.
        let config = json!({ "scene": game.entry, "bind": "0.0.0.0:27015", "players": 1 });
        let text = serde_json::to_string_pretty(&config).unwrap_or_default() + "\n";
        std::fs::write(dir.join(SERVER_CONFIG), text).map_err(|e| io(&dir.join(SERVER_CONFIG), e))?;
    }
    let crates = licenses::write(opts, game, target, &dir.join("licenses"))?;
    let title = game.settings.title.as_deref().unwrap_or(&game.name);
    credits::write(credits, title, crates, dir)?;
    let readme = files::readme(game, target, &bin_name);
    std::fs::write(dir.join("README.txt"), readme).map_err(|e| io(&dir.join("README.txt"), e))?;
    if is_vr(game) && target.name == "windows-x64" {
        let path = dir.join(format!("{}.vrmanifest", game.name));
        std::fs::write(&path, files::vr_manifest(game, &bin_name)).map_err(|e| io(&path, e))?;
    }
    if dressed && target.linux && !target.server {
        // A desktop entry and the icon beside it (README.txt says where to copy them).
        let entry = dir.join(format!("{}.desktop", game.name));
        std::fs::write(&entry, face::desktop_entry(game, &bin_name)).map_err(|e| io(&entry, e))?;
        if let Some(icon) = &s.icon {
            let to = dir.join(format!("{}.png", game.name));
            std::fs::copy(opts.game.join(icon), &to).map_err(|e| io(&to, e))?;
        }
    }
    let listed = files::list(dir)?;
    let mut manifest = json!({
        "format": FORMAT,
        "version": 1,
        "game": game.name,
        "game_version": game.version,
        "title": game.settings.title.clone().unwrap_or_else(|| game.name.clone()),
        "target": target.name,
        "triple": target.triple,
        "binary": bin_name,
        "entry": game.entry,
        "window": game.settings.window.clone().unwrap_or_else(|| target.window.to_string()),
        "vr": is_vr(game) && !target.server,
        "server": target.server,
        "engine_version": env!("CARGO_PKG_VERSION"),
        "features": if game.rust_package.is_some() {
            Value::Null
        } else if target.server {
            json!(server_features(game))
        } else {
            json!(game.features)
        },
        "glibc_required": glibc,
        "files": listed,
    });
    // Only the keys a game set, so a game without them gets the same manifest as before.
    if let Some(map) = manifest.as_object_mut() {
        if packed.is_some() {
            // The binary mounts it before anything loads (decision 0560).
            map.insert("pack".into(), json!(pack::PACK_FILE));
        }
        if let Some((name, v)) = &game.variant {
            // Read by the packaged host (`BuildVariant`) and part of what peers compare.
            map.insert(
                "variant".into(),
                json!({"name": name, "constant": v.constant.unwrap_or(0.0)}),
            );
        }
        for (key, value) in [
            ("icon", &s.icon),
            ("splash", &s.splash),
            ("version_name", &s.version_name),
        ] {
            if let Some(v) = value {
                map.insert(key.into(), json!(v));
            }
        }
        if s.keep_escape {
            map.insert("keep_escape".into(), json!(true));
        }
        // Written only when off, so manifests of games with the card do not change.
        if s.title_card == Some(false) {
            map.insert("title_card".into(), json!(false));
        }
    }
    let text = serde_json::to_string_pretty(&manifest).unwrap_or_default() + "\n";
    std::fs::write(dir.join(MANIFEST), text).map_err(|e| io(&dir.join(MANIFEST), e))?;
    Ok((manifest, crates, packed))
}

/// [`fill`] for the `web` target (decision 0590): the page, glue, module and pack from
/// [`web::fill`], then the same licenses, credits and manifest as a desktop package.
fn fill_web(
    opts: &Options,
    game: &Game,
    credits: &credits::Credits,
    target: &Target,
    built: &Path,
    dir: &Path,
) -> Result<(Value, usize, Option<pack::PackStats>), Errors> {
    let packed = web::fill(opts, game, built, dir)?;
    let crates = licenses::write(opts, game, target, &dir.join("licenses"))?;
    let title = game.settings.title.as_deref().unwrap_or(&game.name);
    credits::write(credits, title, crates, dir)?;
    std::fs::write(dir.join("README.txt"), web::readme(title, target))
        .map_err(|e| io(&dir.join("README.txt"), e))?;
    let listed = files::list(dir)?;
    let mut manifest = json!({
        "format": FORMAT,
        "version": 1,
        "game": game.name,
        "game_version": game.version,
        "title": title,
        "target": target.name,
        "triple": target.triple,
        "binary": web::PAGE,
        "entry": game.entry,
        "window": target.window,
        "vr": false,
        "server": false,
        "engine_version": env!("CARGO_PKG_VERSION"),
        "features": Value::Null,
        "glibc_required": Value::Null,
        "files": listed,
        "pack": pack::PACK_FILE,
    });
    if let (Some(map), Value::Object(extra)) = (manifest.as_object_mut(), web::manifest_extra(dir)?) {
        map.extend(extra);
        for (key, value) in [
            ("icon", &game.settings.icon),
            ("version_name", &game.settings.version_name),
        ] {
            if let Some(v) = value {
                map.insert(key.into(), json!(v));
            }
        }
    }
    let text = serde_json::to_string_pretty(&manifest).unwrap_or_default() + "\n";
    std::fs::write(dir.join(MANIFEST), text).map_err(|e| io(&dir.join(MANIFEST), e))?;
    Ok((manifest, crates, Some(packed)))
}

/// The size the app's player asks for when the game names none (Android ignores it).
const ANDROID_WINDOW: &str = "1280x720";

/// [`fill`] for the `android` target (decision 0592): the signed APK from [`android::fill`],
/// then the same licenses, credits and manifest as a desktop package. The manifest the app
/// reads inside the APK is the desktop one for the files in its `assets/`.
fn fill_android(
    opts: &Options,
    game: &Game,
    credits: &credits::Credits,
    target: &Target,
    built: &Path,
    dir: &Path,
) -> Result<(Value, usize, Option<pack::PackStats>), Errors> {
    let title = game.settings.title.as_deref().unwrap_or(&game.name);
    let app = android::app_name(game, target);
    let base = |files: Value| {
        json!({
            "format": FORMAT,
            "version": 1,
            "game": game.name,
            "game_version": game.version,
            "title": title,
            "target": target.name,
            "triple": target.triple,
            "entry": game.entry,
            "window": game.settings.window.as_deref().unwrap_or(target.window),
            "vr": false,
            "server": false,
            "engine_version": env!("CARGO_PKG_VERSION"),
            "features": android::features(game),
            "glibc_required": Value::Null,
            "files": files,
            "pack": pack::PACK_FILE,
        })
    };
    let inner = |files: &[PackageFile]| {
        let mut v = base(json!(files));
        if let Some(map) = v.as_object_mut() {
            map.insert("binary".into(), json!("libengine_android.so"));
            // The player reads a size; Android gives the window the whole screen whatever it
            // asks, so the target's `screen` becomes a plain default here.
            let window = game.settings.window.as_deref().unwrap_or(ANDROID_WINDOW);
            map.insert("window".into(), json!(window));
            for (key, value) in [("icon", &game.settings.icon), ("splash", &game.settings.splash)] {
                if let Some(f) = value {
                    map.insert(key.into(), json!(f));
                }
            }
            // As in a desktop package: Back is Escape to the player (decision 0992).
            if game.settings.keep_escape {
                map.insert("keep_escape".into(), json!(true));
            }
            if game.settings.title_card == Some(false) {
                map.insert("title_card".into(), json!(false));
            }
        }
        serde_json::to_string_pretty(&v).unwrap_or_default() + "\n"
    };
    // First, because the app carries them too.
    let crates = licenses::write(opts, game, target, &dir.join("licenses"))?;
    credits::write(credits, title, crates, dir)?;
    let made = android::fill(opts, game, target, built, dir, inner)?;
    let readme = if target.is_play() {
        play::readme(title, &app)
    } else {
        android::readme(title, target, &app, made.debug_signed)
    };
    std::fs::write(dir.join("README.txt"), readme).map_err(|e| io(&dir.join("README.txt"), e))?;
    let mut manifest = base(json!(files::list(dir)?));
    if let Some(map) = manifest.as_object_mut() {
        map.insert("binary".into(), json!(app));
        map.insert("android_id".into(), json!(made.app_id));
        map.insert("abis".into(), json!(made.abis));
        map.insert("min_sdk".into(), json!(android::MIN_SDK));
        map.insert("target_sdk".into(), json!(made.target_sdk));
        map.insert("debug_signed".into(), json!(made.debug_signed));
        if target.is_play() {
            map.insert("play_problems".into(), json!(made.problems));
        }
        if let Some(v) = &game.settings.version_name {
            map.insert("version_name".into(), json!(v));
        }
    }
    let text = serde_json::to_string_pretty(&manifest).unwrap_or_default() + "\n";
    std::fs::write(dir.join(MANIFEST), text).map_err(|e| io(&dir.join(MANIFEST), e))?;
    Ok((manifest, crates, Some(made.pack)))
}

/// Ticks the smoke run simulates.
pub const SMOKE_TICKS: u64 = 60;

fn smoke(dir: &Path, bin: &str, game: &Game, target: &Target) -> Result<String, Errors> {
    if target.is_web() {
        return Ok(
            "skipped: a web package plays in a browser (the engine-web browser test loads one)".into(),
        );
    }
    if target.is_android() {
        return Ok("skipped: an APK plays on a device or emulator (the android CI job runs one)".into());
    }
    if target.triple != host_triple() {
        return Ok(format!("skipped: {} cannot run on this machine", target.triple));
    }
    let dir = &dir.canonicalize().map_err(|e| io(dir, e))?;
    let mut cmd = Command::new(dir.join(bin));
    cmd.current_dir(dir).args([
        "--json",
        "run",
        &game.entry,
        "--headless",
        "--ticks",
        &SMOKE_TICKS.to_string(),
    ]);
    let out = engine_host::output(cmd).map_err(|e| {
        Errors::from(Diagnostic::error(
            codes::SMOKE,
            format!("cannot start the packaged binary: {e}"),
        ))
    })?;
    let v: Value = serde_json::from_slice(&out.stdout).unwrap_or(Value::Null);
    if out.status.success() && v["ok"] == true {
        if target.server {
            // A server has no window, bindings or settings to check; the entry scene ran.
            return smoke_server(dir, bin);
        }
        smoke_bindings(dir, bin, &game.entry)?;
        smoke_settings(dir, bin)
    } else {
        Err(Diagnostic::error(
            codes::SMOKE,
            format!(
                "the packaged {} game did not run its entry scene: {}{}",
                target.name,
                String::from_utf8_lossy(&out.stdout)
                    .chars()
                    .take(800)
                    .collect::<String>(),
                String::from_utf8_lossy(&out.stderr)
                    .chars()
                    .take(800)
                    .collect::<String>()
            ),
        )
        .fix("run the same command in the package folder to see the full error")
        .into())
    }
}

/// A server's smoke run: `serve` on the packaged config for 30 ticks, and it leaves by itself.
fn smoke_server(dir: &Path, bin: &str) -> Result<String, Errors> {
    let tmp = engine_host::temp_dir("package-smoke-server").map_err(|e| {
        Errors::from(Diagnostic::error(
            codes::SMOKE,
            format!("cannot make a temp folder: {e}"),
        ))
    })?;
    // The packaged config with a free port and a short run; the original stays as shipped.
    let text =
        std::fs::read_to_string(dir.join(SERVER_CONFIG)).map_err(|e| io(&dir.join(SERVER_CONFIG), e))?;
    let mut config: Value = serde_json::from_str(&text).unwrap_or(Value::Null);
    config["bind"] = json!("127.0.0.1:0");
    config["players"] = json!(0);
    config["max_ticks"] = json!(30);
    config["tick_us"] = json!(1000);
    config["status_every_s"] = json!(0);
    let path = tmp.path().join(SERVER_CONFIG);
    std::fs::write(&path, config.to_string()).map_err(|e| io(&path, e))?;
    let mut cmd = Command::new(dir.join(bin));
    cmd.current_dir(dir)
        .args(["--json", "serve", &path.display().to_string()]);
    let out = engine_host::output(cmd).map_err(|e| {
        Errors::from(Diagnostic::error(
            codes::SMOKE,
            format!("cannot start the packaged server: {e}"),
        ))
    })?;
    let v: Value = serde_json::from_slice(&out.stdout).unwrap_or(Value::Null);
    if out.status.success() && v["ok"] == true && v["stopped_by"] == "max_ticks" {
        Ok("ok: the entry scene ran, and the server served 30 ticks and left".into())
    } else {
        Err(Diagnostic::error(
            codes::SMOKE,
            format!(
                "the packaged server did not serve its scene: {}{}",
                String::from_utf8_lossy(&out.stdout)
                    .chars()
                    .take(800)
                    .collect::<String>(),
                String::from_utf8_lossy(&out.stderr)
                    .chars()
                    .take(800)
                    .collect::<String>()
            ),
        )
        .into())
    }
}

/// The third part of the smoke run (decision 0611): a player's settings survive two runs of
/// the packaged binary. One run sets the lowest quality and half music volume in a settings
/// file outside the package; a second run reads them back.
pub fn smoke_settings(dir: &Path, bin: &str) -> Result<String, Errors> {
    let tmp = engine_host::temp_dir("package-smoke-settings").map_err(|e| {
        Errors::from(Diagnostic::error(
            codes::SMOKE,
            format!("cannot make a temp folder: {e}"),
        ))
    })?;
    let file = tmp.path().join("settings.json").display().to_string();
    let op = |name: &str, input: Value| -> Result<Value, String> {
        let mut cmd = Command::new(dir.join(bin));
        cmd.current_dir(dir)
            .args(["--json", "op", name, &input.to_string()]);
        let out = engine_host::output(cmd).map_err(|e| e.to_string())?;
        let v: Value = serde_json::from_slice(&out.stdout).unwrap_or(Value::Null);
        if v["ok"] == true {
            Ok(v["result"].clone())
        } else {
            Err(String::from_utf8_lossy(&out.stdout).chars().take(800).collect())
        }
    };
    let fail = |m: String| -> Errors {
        Diagnostic::error(
            codes::SMOKE,
            format!("the packaged game did not keep a player's settings: {m}"),
        )
        .fix("run `settings_set` and `settings_get` with the packaged binary to see the error")
        .into()
    };
    op(
        "settings_set",
        json!({ "settings": file, "values": { "quality": "low", "volume.music": 0.5 } }),
    )
    .map_err(fail)?;
    let back = op("settings_get", json!({ "settings": file })).map_err(fail)?;
    if back["values"]["quality"] == "low" && back["values"]["volume.music"] == 0.5 {
        Ok("passed".into())
    } else {
        Err(fail(format!("the second run read {}", back["values"])))
    }
}

/// The second half of the smoke run (decision 0510): a game with an action map keeps a
/// player's bindings between two runs of the packaged binary. One run binds an extra key to
/// the first action in a bindings file outside the package; a second run reads it back.
/// `passed` either way; an error when the file is not kept.
pub fn smoke_bindings(dir: &Path, bin: &str, entry: &str) -> Result<String, Errors> {
    let tmp = engine_host::temp_dir("package-smoke-bindings").map_err(|e| {
        Errors::from(Diagnostic::error(
            codes::SMOKE,
            format!("cannot make a temp folder: {e}"),
        ))
    })?;
    let file = tmp.path().join("input-bindings.json").display().to_string();
    let op = |name: &str, input: Value| -> Result<Value, String> {
        let mut cmd = Command::new(dir.join(bin));
        cmd.current_dir(dir)
            .args(["--json", "op", name, &input.to_string()]);
        let out = engine_host::output(cmd).map_err(|e| e.to_string())?;
        let v: Value = serde_json::from_slice(&out.stdout).unwrap_or(Value::Null);
        if v["ok"] == true {
            Ok(v["result"].clone())
        } else {
            Err(String::from_utf8_lossy(&out.stdout).chars().take(800).collect())
        }
    };
    let fail = |m: String| -> Errors {
        Diagnostic::error(
            codes::SMOKE,
            format!("the packaged game did not keep a player's bindings: {m}"),
        )
        .fix("run `input_rebind` and `input_bindings` with the packaged binary to see the error")
        .into()
    };
    let first = match op("input_bindings", json!({ "scene": entry })) {
        // No action map, nothing to bind.
        Err(m) if m.contains("input.map") => return Ok("passed".into()),
        Err(m) => return Err(fail(m)),
        Ok(v) => v["actions"][0]["action"].as_str().unwrap_or_default().to_string(),
    };
    if first.is_empty() {
        return Ok("passed".into());
    }
    op(
        "input_rebind",
        json!({ "scene": entry, "bindings": file, "action": first, "slot": 99, "input": "key:F13" }),
    )
    .map_err(fail)?;
    let back = op(
        "input_bindings",
        json!({ "scene": entry, "bindings": file, "actions": [first] }),
    )
    .map_err(fail)?;
    let kept = back["actions"][0]["bindings"]
        .as_array()
        .is_some_and(|b| b.iter().any(|x| x == "key:F13"));
    if kept {
        Ok("passed".into())
    } else {
        Err(fail(format!("`{first}` lost its new binding: {back}")))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A game with no files and default settings, for tests of names and lists.
    pub(crate) fn game_named(name: &str) -> Game {
        Game {
            name: name.into(),
            version: None,
            settings: GameSettings::default(),
            rust_package: None,
            files: Vec::new(),
            left_out: Vec::new(),
            entry: "scenes/main.scene.json".into(),
            features: Vec::new(),
            vr: false,
            variant: None,
        }
    }

    /// Decision 0911: a VR game with its own binary gets the VR notes back: the loader on
    /// Windows and the `xr` feature its binary must be built with.
    #[test]
    fn a_vr_game_with_its_own_binary_is_told_what_vr_needs() {
        let mut g = game_named("own");
        g.rust_package = Some("own".into());
        g.vr = true;
        let win = warnings(&g, &target("windows-x64").unwrap());
        assert!(win.iter().any(|w| w.contains("`xr` feature")), "{win:?}");
        assert!(win.iter().any(|w| w.contains("openxr_loader.dll")), "{win:?}");
        let linux = warnings(&g, &target("linux-x64").unwrap());
        assert_eq!(linux.len(), 1, "{linux:?}");
        g.vr = false;
        assert!(warnings(&g, &target("windows-x64").unwrap()).is_empty());
    }

    /// PLT-3 (decisions 0592 and 0593): `android` is asked for by name, never by `all`, and
    /// its packs carry phone blocks while every other target's carry BC7.
    #[test]
    fn android_target_is_named_and_takes_phone_blocks() {
        let a = target("android").unwrap();
        assert!(a.is_android() && !a.is_web() && !a.linux);
        assert_eq!(a.blocks(), ["astc", "etc2"]);
        assert_eq!(target("linux-x64").unwrap().blocks(), ["bc7"]);
        let all = targets(&["all".to_string()]).unwrap();
        assert!(all.iter().all(|t| !t.is_android()), "{all:?}");
        for t in TARGETS {
            assert!(t.blocks().iter().all(|b| BLOCK_FORMATS.contains(b)));
        }
    }

    #[test]
    fn glibc_versions_are_read_from_binary_bytes() {
        let bytes = b"\0libc.so.6\0GLIBC_2.17\0GLIBC_2.28\0GLIBC_2.3.4\0GLIBC_PRIVATE\0GLIBC_2.30\0";
        assert_eq!(glibc_required(bytes), Some((2, 30)));
        assert_eq!(glibc_required(b"no versions"), None);
    }

    /// TLS-6 (decision 0638): a release package holds no development console. Its binary is
    /// built with `--no-default-features` and the features its files use, and neither the
    /// detection nor the server list ever names `console`, whatever the game's files say.
    #[test]
    fn a_release_package_has_no_console_in_its_feature_list() {
        let dir = std::env::temp_dir().join(format!("sproutyard-nocon-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("a.ts"),
            "export function start(self: Entity): void { engine.command(\"god\", \"\"); }\nexport function update(self: Entity): void {}\n",
        )
        .unwrap();
        let features = detect_features(&dir, &["a.ts".to_string()]);
        std::fs::remove_dir_all(&dir).unwrap();
        assert!(features.contains(&"script".to_string()), "{features:?}");
        assert!(!features.iter().any(|f| f == "console"), "{features:?}");
        assert!(!SERVER_FEATURES.contains(&"console"));
    }

    /// NET-5 (decision 0572): the server target is its own name, `all` never picks it, and its
    /// binary gets `netplay` plus only the features a server can use.
    #[test]
    fn server_target_is_named_left_out_of_all_and_lean() {
        let t = target("server-linux-x64").unwrap();
        assert!(t.server && t.linux);
        let all = targets(&["all".to_string()]).unwrap();
        assert!(all.iter().all(|t| !t.server), "{all:?}");
        let game = Game {
            name: "g".into(),
            version: None,
            settings: GameSettings::default(),
            rust_package: None,
            files: Vec::new(),
            left_out: Vec::new(),
            entry: "scenes/main.scene.json".into(),
            features: [
                "gamepad", "save", "physics", "audio", "anim", "ui3d", "script", "xr",
            ]
            .map(String::from)
            .to_vec(),
            vr: true,
            variant: None,
        };
        assert_eq!(
            server_features(&game),
            [
                "netplay", "save", "physics", "audio", "anim", "ui3d", "script", "xr"
            ]
        );
    }

    #[test]
    fn targets_resolve_by_name_and_unknown_names_are_errors() {
        assert_eq!(target("steam-frame").unwrap().triple, "aarch64-unknown-linux-gnu");
        assert_eq!(target("steamdeck").unwrap().window, "1280x800");
        let e = target("quest").unwrap_err();
        assert_eq!(e.0[0].code, codes::UNKNOWN_TARGET);
        let two = targets(&["linux-x64".into(), "linux-x64".into()]).unwrap();
        assert_eq!(two.len(), 1);
    }

    #[test]
    fn windows_packages_need_a_windows_machine() {
        let w = target("windows-x64").unwrap();
        let r = can_build(&w);
        if cfg!(windows) {
            assert_eq!(r.unwrap(), Builder::Cargo);
        } else {
            assert_eq!(r.unwrap_err().0[0].code, codes::TOOLCHAIN);
        }
    }
}
