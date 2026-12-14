//! The `web` package target (PLT-2 stage three, decision 0590): a folder for any static web
//! host. The engine's simulation and renderer built for WebAssembly (`engine-web`), its
//! JavaScript glue from `wasm-bindgen`, the page that plays the game (`index.html`), the
//! game's files in `game.pack`, and the same licenses, credits and `game.package.json` as a
//! desktop package.
//!
//! Ownership: [`build`] returns the folder `wasm-bindgen` wrote into (under the workspace's
//! `target/`); [`fill`] copies from it into the staging folder the caller owns. Nothing here
//! keeps state between calls.

use crate::{Errors, Game, Options, Target, codes, io, pack};
use engine_core::Diagnostic;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// The Rust target the web package is built for.
pub const TRIPLE: &str = "wasm32-unknown-unknown";
/// The page a player opens.
pub const PAGE: &str = "index.html";
/// The files `wasm-bindgen` writes that the page loads.
const GLUE: [&str; 2] = ["engine_web.js", "engine_web_bg.wasm"];

/// Why this machine cannot build a web package, or `Ok` when it can: the Rust target and a
/// `wasm-bindgen` command (its version is checked against `Cargo.lock` when building).
pub fn can_build() -> Result<(), Errors> {
    let mut cmd = Command::new("rustc");
    cmd.args(["--print", "target-libdir", "--target", TRIPLE]);
    let installed = engine_host::output(cmd)
        .ok()
        .filter(|o| o.status.success())
        .is_some_and(|o| Path::new(String::from_utf8_lossy(&o.stdout).trim()).is_dir());
    if !installed {
        return Err(missing(format!("the Rust target {TRIPLE} is not installed"))
            .fix(format!("rustup target add {TRIPLE}"))
            .into());
    }
    if bindgen_version().is_none() {
        return Err(missing("no wasm-bindgen command (wasm-bindgen-cli)".into())
            .fix("cargo install wasm-bindgen-cli --version <the wasm-bindgen version in Cargo.lock> --locked")
            .into());
    }
    Ok(())
}

fn missing(why: String) -> Diagnostic {
    Diagnostic::error(codes::TOOLCHAIN, format!("cannot build `web` here: {why}"))
}

fn bindgen_version() -> Option<String> {
    let mut cmd = Command::new("wasm-bindgen");
    cmd.arg("--version");
    let out = engine_host::output(cmd).ok().filter(|o| o.status.success())?;
    // "wasm-bindgen 0.2.130"
    String::from_utf8_lossy(&out.stdout)
        .split_whitespace()
        .nth(1)
        .map(str::to_string)
}

/// The `wasm-bindgen` version `Cargo.lock` pins: the command must equal it, since the glue
/// and the module are made by the two halves of one release.
fn locked_bindgen(workspace: &Path) -> Option<String> {
    let lock = std::fs::read_to_string(workspace.join("Cargo.lock")).ok()?;
    let mut lines = lock.lines();
    while let Some(line) = lines.next() {
        if line == "name = \"wasm-bindgen\"" {
            let version = lines.next()?.strip_prefix("version = \"")?;
            return version.strip_suffix('"').map(str::to_string);
        }
    }
    None
}

/// Refuses a game the web package cannot play yet: one with its own Rust binary (the page
/// links the engine's modules only) or TypeScript jobs (they run in wasmtime, which has no
/// WebAssembly build; part `jobs` of PLT-2).
pub fn check_game(game: &Game, loose: bool) -> Result<(), Errors> {
    let refuse = |why: String, fix: &str| -> Result<(), Errors> {
        Err(Diagnostic::error(codes::GAME, why).fix(fix).into())
    };
    if game.rust_package.is_some() {
        return refuse(
            format!(
                "`{}` has its own Rust binary; a web package plays the engine's modules only",
                game.name
            ),
            "package the desktop targets for this game, or move its Rust module behind a game without a Cargo.toml",
        );
    }
    if game.features.iter().any(|f| f == "jobs-ts") {
        return refuse(
            format!(
                "`{}` uses TypeScript jobs, which do not run in a page yet",
                game.name
            ),
            "package a desktop target, or write the hot loop as a script until jobs run in a page (docs/ai/WEB.md)",
        );
    }
    if loose {
        return refuse(
            "a web package reads its files from game.pack; it cannot be loose".into(),
            "build the web target without `loose`",
        );
    }
    Ok(())
}

/// Builds `engine-web` for WebAssembly (profile `web` when the workspace has one, else
/// release) and runs `wasm-bindgen`; returns the folder holding the glue and the module.
pub fn build(opts: &Options) -> Result<PathBuf, Errors> {
    let want = locked_bindgen(&opts.workspace);
    let have = bindgen_version();
    if want.is_some() && want != have {
        return Err(Diagnostic::error(
            codes::TOOLCHAIN,
            format!(
                "wasm-bindgen {} is installed, Cargo.lock pins {}",
                have.as_deref().unwrap_or("(none)"),
                want.as_deref().unwrap_or_default()
            ),
        )
        .fix(format!(
            "cargo install wasm-bindgen-cli --version {} --locked",
            want.as_deref().unwrap_or_default()
        ))
        .into());
    }
    let profile = if !opts.release {
        "dev"
    } else if has_profile(&opts.workspace, "web") {
        "web"
    } else {
        "release"
    };
    let mut cmd = Command::new("cargo");
    cmd.current_dir(&opts.workspace).args([
        "build",
        "--locked",
        "-p",
        "engine-web",
        "--lib",
        "--target",
        TRIPLE,
        "--profile",
        profile,
    ]);
    run(cmd, "cargo build for web")?;
    let dir_name = if profile == "dev" { "debug" } else { profile };
    let module = target_dir(&opts.workspace)
        .join(TRIPLE)
        .join(dir_name)
        .join("engine_web.wasm");
    let out = target_dir(&opts.workspace).join("web-package");
    let _ = std::fs::remove_dir_all(&out);
    let mut cmd = Command::new("wasm-bindgen");
    cmd.current_dir(&opts.workspace)
        .args(["--target", "web", "--out-dir"])
        .arg(&out)
        .args(["--remove-producers-section"]);
    if opts.release {
        // Smaller: function names only help a debugger.
        cmd.arg("--remove-name-section");
    }
    cmd.arg(&module);
    run(cmd, "wasm-bindgen")?;
    Ok(out)
}

fn has_profile(workspace: &Path, name: &str) -> bool {
    let header = format!("[profile.{name}]");
    std::fs::read_to_string(workspace.join("Cargo.toml")).is_ok_and(|t| t.lines().any(|l| l.trim() == header))
}

fn target_dir(workspace: &Path) -> PathBuf {
    std::env::var_os("CARGO_TARGET_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| workspace.join("target"))
}

fn run(mut cmd: Command, what: &str) -> Result<(), Errors> {
    cmd.stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let child = engine_host::spawn(cmd).map_err(|e| crate::toolchain(format!("cannot run {what}: {e}")))?;
    let out = child
        .wait_with_output()
        .map_err(|e| crate::toolchain(format!("{what} did not finish: {e}")))?;
    if out.status.success() {
        Ok(())
    } else {
        Err(crate::build_error(what, &out.stderr))
    }
}

/// Fills the staging folder `dir`: the page, the glue and module from `built`, the pack, and
/// the README; the caller adds licenses, credits and the manifest. Returns the pack's stats.
pub fn fill(opts: &Options, game: &Game, built: &Path, dir: &Path) -> Result<pack::PackStats, Errors> {
    let page_dir = opts.workspace.join("crates/engine-web/web");
    for (from, to) in [
        (page_dir.join("play.html"), dir.join(PAGE)),
        (page_dir.join("env.js"), dir.join("env.js")),
    ] {
        std::fs::copy(&from, &to).map_err(|e| io(&from, e))?;
    }
    for f in GLUE {
        std::fs::copy(built.join(f), dir.join(f)).map_err(|e| io(&built.join(f), e))?;
    }
    let stats = pack::write(&opts.game, game, &opts.prepared, dir)?;
    // The icon is the page's tab icon when the game has one; nothing else is opened by path.
    if let Some(icon) = &game.settings.icon {
        let to = dir.join(icon);
        if let Some(parent) = to.parent() {
            std::fs::create_dir_all(parent).map_err(|e| io(parent, e))?;
        }
        std::fs::copy(opts.game.join(icon), &to).map_err(|e| io(&to, e))?;
    }
    Ok(stats)
}

/// The manifest keys a web package adds: the page, and the module's size raw and as served
/// compressed (most hosts send it gzipped).
pub fn manifest_extra(dir: &Path) -> Result<Value, Errors> {
    let module = dir.join(GLUE[1]);
    let bytes = std::fs::read(&module).map_err(|e| io(&module, e))?;
    Ok(json!({
        "page": PAGE,
        "module_bytes": bytes.len(),
        "module_gzip_bytes": gzip_len(&bytes),
    }))
}

/// Bytes of `data` gzipped at the default level, as a host would serve it.
fn gzip_len(data: &[u8]) -> usize {
    use std::io::Write;
    let mut z = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
    // Writing to a Vec cannot fail; a failure would only make the reported size 0.
    if z.write_all(data).is_err() {
        return 0;
    }
    z.finish().map_or(0, |v| v.len())
}

/// The README of a web package: how to host it and which browsers play it.
pub fn readme(title: &str, target: &Target) -> String {
    format!(
        "{title}\n\nMade with the Sproutyard engine. Package target: {} ({}).\n\n\
         Host: upload this folder as it is to any static web host (or run a local one, for\n\
         example `python3 -m http.server` in this folder) and open {PAGE} over http or https;\n\
         opening the file from disk does not work, browsers refuse to load the module from it.\n\
         The host must send .wasm files as application/wasm (most do). Compression (gzip or\n\
         brotli) roughly quarters the download; game.package.json lists the sizes.\n\n\
         Play: needs a browser with WebGPU (Chrome or Edge 113 or newer on Windows, macOS and\n\
         ChromeOS; others as their WebGPU support lands). Keys and the mouse work as on desktop;\n\
         sound starts on the first key or click. Saves are not kept between visits yet.\n",
        target.name, target.summary
    )
}
