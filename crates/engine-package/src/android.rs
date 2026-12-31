//! The `android` package target (roadmap PLT-3, decision 0592): an APK for Android phones,
//! tablets and standalone headsets, signed and ready to install with `adb install`.
//!
//! The APK holds no Java or Kotlin code. Android's `NativeActivity` loads
//! `lib/<abi>/libengine_android.so` (crate `engine-android`, built with the NDK's compilers for
//! each ABI whose Rust target is installed), which unpacks `assets/` (the package manifest,
//! `game.pack` and the icon and splash) into the app's own folder and plays it. Textures in
//! the pack are prepared as ASTC and ETC2 blocks, the formats phone GPUs read (decision 0593).
//!
//! Steps: `cargo build` per ABI ([`build`]), then [`fill`]: the assets, `AndroidManifest.xml`,
//! `aapt2 link` (the binary manifest and resource table), the zip written again with the
//! assets and libraries, `zipalign`, `apksigner`. Tools come from the Android SDK and NDK
//! ([`tools`]); without them [`can_build`] says what to install.
//!
//! Ownership: [`build`] writes the libraries under the workspace's `target/android/`;
//! [`fill`] reads them and writes the APK into the staging folder the caller owns, using a
//! work folder of its own under `target/android/` that it removes. Nothing is kept in memory
//! between calls; the zip is rebuilt in memory one file at a time.

use crate::{Errors, Game, Options, Target, codes, io, pack, play, zip};
use engine_core::Diagnostic;
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// The triple named by the target (the first ABI; every installed one is built).
pub const TRIPLE: &str = "aarch64-linux-android";
/// Android ABIs and their Rust targets: arm64 for phones and headsets, x86-64 for emulators.
pub const ABIS: [(&str, &str); 2] = [
    ("arm64-v8a", "aarch64-linux-android"),
    ("x86_64", "x86_64-linux-android"),
];
/// Oldest Android the APK installs on: 8.0, the first with AAudio (sound) and Vulkan 1.0 on
/// most phones.
pub const MIN_SDK: u32 = 26;
/// The library `NativeActivity` loads (`android.app.lib_name`).
const LIB: &str = "engine_android";
/// The shared C++ runtime that the C++ parts (sound, scripts) link against; it ships beside
/// the game's library.
const CXX_RUNTIME: &str = "libc++_shared.so";
/// Engine features an APK may get: the desktop runtime features without `gamepad` and `xr`,
/// which have no Android backend yet (the `engine-android` crate's feature list).
pub const FEATURES: &[&str] = &["save", "physics", "audio", "anim", "ui3d", "script", "jobs-ts"];
/// Environment variables for an owner's signing key; without them the APK is signed with the
/// debug key (installable with `adb`, not accepted by a store).
pub const KEYSTORE_VAR: &str = "SPROUTYARD_ANDROID_KEYSTORE";
pub const KEY_ALIAS_VAR: &str = "SPROUTYARD_ANDROID_KEY_ALIAS";
pub const KEY_PASS_VAR: &str = "SPROUTYARD_ANDROID_KEY_PASS";

/// The Android SDK and NDK tools a build uses.
#[derive(Debug, Clone)]
pub struct Tools {
    /// The NDK's `toolchains/llvm/prebuilt/<host>` folder (compilers, `llvm-ar`, sysroot).
    pub llvm: PathBuf,
    /// The newest `build-tools/<version>` folder with `aapt2`.
    pub build_tools: PathBuf,
    /// The newest `platforms/android-<n>/android.jar`, and its `n` (the target SDK).
    pub platform: PathBuf,
    pub target_sdk: u32,
    /// The ABIs whose Rust target is installed (always the arm64 one).
    pub abis: Vec<(&'static str, &'static str)>,
}

/// Finds the tools, or says what is missing.
pub fn tools() -> Result<Tools, Errors> {
    let sdk = ["ANDROID_HOME", "ANDROID_SDK_ROOT"]
        .iter()
        .find_map(|v| std::env::var_os(v).map(PathBuf::from).filter(|p| p.is_dir()))
        .ok_or_else(|| missing("no Android SDK".into(), "set ANDROID_HOME (PACKAGING.md)"))?;
    let ndk = ["ANDROID_NDK_HOME", "ANDROID_NDK_ROOT", "ANDROID_NDK_LATEST_HOME"]
        .iter()
        .find_map(|v| std::env::var_os(v).map(PathBuf::from).filter(|p| p.is_dir()))
        .or_else(|| newest(&sdk.join("ndk"), |_| true))
        .ok_or_else(|| {
            missing(
                "no Android NDK".into(),
                "sdkmanager \"ndk;27.2.12479018\", or set ANDROID_NDK_HOME",
            )
        })?;
    let llvm = std::fs::read_dir(ndk.join("toolchains/llvm/prebuilt"))
        .ok()
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .find(|p| p.join("sysroot").is_dir())
        .ok_or_else(|| {
            missing(
                format!("{} has no LLVM toolchain", ndk.display()),
                "install NDK r26 or newer",
            )
        })?;
    let build_tools =
        newest(&sdk.join("build-tools"), |p| p.join(exe("aapt2")).is_file()).ok_or_else(|| {
            missing(
                "no SDK build-tools with aapt2".into(),
                "sdkmanager \"build-tools;35.0.0\"",
            )
        })?;
    let (target_sdk, platform) = std::fs::read_dir(sdk.join("platforms"))
        .ok()
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            let n: u32 = e.file_name().to_str()?.strip_prefix("android-")?.parse().ok()?;
            let jar = e.path().join("android.jar");
            (n >= MIN_SDK && jar.is_file()).then_some((n, jar))
        })
        .max_by_key(|(n, _)| *n)
        .ok_or_else(|| missing("no SDK platform".into(), "sdkmanager \"platforms;android-35\""))?;
    let abis: Vec<_> = ABIS
        .iter()
        .copied()
        .filter(|(_, t)| rust_target_installed(t))
        .collect();
    if !abis.iter().any(|(_, t)| *t == TRIPLE) {
        return Err(missing(
            "no arm64 Rust target".into(),
            &format!("rustup target add {TRIPLE}"),
        ));
    }
    Ok(Tools {
        llvm,
        build_tools,
        platform,
        target_sdk,
        abis,
    })
}

/// Why this machine cannot build an APK, or `Ok`.
pub fn can_build() -> Result<(), Errors> {
    tools().map(|_| ())
}

fn missing(why: String, fix: &str) -> Errors {
    Diagnostic::error(codes::TOOLCHAIN, format!("android: {why}"))
        .fix(fix)
        .into()
}

/// The subfolder of `dir` whose name sorts last as a version (`35.0.0` after `9.0.0`) and
/// passes `ok`.
fn newest(dir: &Path, ok: impl Fn(&Path) -> bool) -> Option<PathBuf> {
    let version = |p: &Path| -> Vec<u64> {
        p.file_name()
            .and_then(|n| n.to_str())
            .map(|n| n.split(['.', '-']).filter_map(|s| s.parse().ok()).collect())
            .unwrap_or_default()
    };
    std::fs::read_dir(dir)
        .ok()?
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.is_dir() && ok(p))
        .max_by_key(|p| version(p))
}

fn rust_target_installed(triple: &str) -> bool {
    let mut cmd = Command::new("rustc");
    cmd.args(["--print", "target-libdir", "--target", triple]);
    engine_host::output(cmd)
        .ok()
        .filter(|o| o.status.success())
        .is_some_and(|o| Path::new(String::from_utf8_lossy(&o.stdout).trim()).is_dir())
}

/// A tool name with this machine's executable suffix (the NDK's compilers are `.cmd` on Windows).
fn exe(name: &str) -> String {
    if cfg!(windows) {
        format!("{name}.exe")
    } else {
        name.to_string()
    }
}

fn script(name: &str, windows_suffix: &str) -> String {
    if cfg!(windows) {
        format!("{name}{windows_suffix}")
    } else {
        name.to_string()
    }
}

/// Refuses a game an APK cannot play: its own Rust binary (the APK carries the engine's
/// library), loose files (the app unpacks one pack), or VR (no OpenXR on Android yet).
pub fn check_game(game: &Game, loose: bool) -> Result<(), Errors> {
    let refuse = |why: String, fix: &str| -> Result<(), Errors> {
        Err(Diagnostic::error(codes::GAME, why).fix(fix).into())
    };
    if game.rust_package.is_some() {
        return refuse(
            format!(
                "`{}` has its own Rust binary; an APK plays the engine's modules only",
                game.name
            ),
            "package the desktop targets for this game",
        );
    }
    if loose {
        return refuse(
            "an APK reads its files from game.pack; it cannot be loose".into(),
            "build the android target without `loose`",
        );
    }
    if crate::is_vr(game) {
        return refuse(
            format!("`{}` plays in VR, and an APK has no OpenXR yet", game.name),
            "package it for steam-frame or windows-x64; Android headsets come with a later package",
        );
    }
    Ok(())
}

/// The engine features of the game's library: its runtime features an APK can have.
pub fn features(game: &Game) -> Vec<String> {
    game.features
        .iter()
        .filter(|f| FEATURES.contains(&f.as_str()))
        .cloned() // a short list of feature names, kept by the caller
        .collect()
}

/// Builds `engine-android` for every installed ABI with the NDK's compilers and gathers each
/// library and the C++ runtime into `target/android/<profile>/lib/<abi>/`; returns that
/// `<profile>` folder.
pub fn build(opts: &Options, game: &Game) -> Result<PathBuf, Errors> {
    let tools = tools()?;
    let bin = tools.llvm.join("bin");
    let profile = if !opts.release {
        "dev"
    } else if crate::has_dist_profile(&opts.workspace) {
        "dist"
    } else {
        "release"
    };
    let out = target_dir(&opts.workspace).join("android").join(profile);
    let _ = std::fs::remove_dir_all(&out);
    for (abi, triple) in &tools.abis {
        let under = triple.replace('-', "_");
        let clang = bin.join(script(&format!("{triple}{MIN_SDK}-clang"), ".cmd"));
        let clangxx = bin.join(script(&format!("{triple}{MIN_SDK}-clang++"), ".cmd"));
        let mut cmd = Command::new("cargo");
        cmd.current_dir(&opts.workspace)
            .args(["build", "--locked", "--message-format=json-render-diagnostics"])
            .args(["-p", "engine-android", "--lib", "--target", triple])
            .args(["--profile", profile, "--no-default-features", "--features"])
            .arg(features(game).join(","))
            .env(format!("CC_{under}"), &clang)
            .env(format!("CXX_{under}"), &clangxx)
            .env(format!("AR_{under}"), bin.join(exe("llvm-ar")))
            .env(
                format!("CARGO_TARGET_{}_LINKER", under.to_ascii_uppercase()),
                &clang,
            )
            // The script crate generates its QuickJS bindings for Android with bindgen, which
            // needs the NDK's headers.
            .env(
                format!("BINDGEN_EXTRA_CLANG_ARGS_{under}"),
                format!("--sysroot={}", tools.llvm.join("sysroot").display()),
            )
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let child =
            engine_host::spawn(cmd).map_err(|e| crate::toolchain(format!("cannot run cargo: {e}")))?;
        let done = child
            .wait_with_output()
            .map_err(|e| crate::toolchain(format!("cargo did not finish: {e}")))?;
        if !done.status.success() {
            return Err(crate::build_error(
                &format!("cargo build for android {abi}"),
                &done.stderr,
            ));
        }
        let lib = library_path(&done.stdout).ok_or_else(|| {
            Errors::from(Diagnostic::error(
                codes::BUILD,
                format!("cargo built no lib{LIB}.so for {abi}"),
            ))
        })?;
        let to = out.join("lib").join(abi);
        std::fs::create_dir_all(&to).map_err(|e| io(&to, e))?;
        let name = format!("lib{LIB}.so");
        std::fs::copy(&lib, to.join(&name)).map_err(|e| io(&lib, e))?;
        let cxx = tools.llvm.join("sysroot/usr/lib").join(triple).join(CXX_RUNTIME);
        std::fs::copy(&cxx, to.join(CXX_RUNTIME)).map_err(|e| io(&cxx, e))?;
    }
    Ok(out)
}

/// The `.so` cargo reported for `engine-android` in its JSON messages.
fn library_path(stdout: &[u8]) -> Option<PathBuf> {
    let want = format!("lib{LIB}.so");
    String::from_utf8_lossy(stdout)
        .lines()
        .filter_map(|l| serde_json::from_str::<Value>(l).ok())
        .filter(|m| m["reason"] == "compiler-artifact" && m["target"]["name"] == LIB)
        .flat_map(|m| {
            m["filenames"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|f| f.as_str().map(PathBuf::from))
                .collect::<Vec<_>>()
        })
        .find(|p| p.file_name().is_some_and(|n| n == want.as_str()))
}

fn target_dir(workspace: &Path) -> PathBuf {
    std::env::var_os("CARGO_TARGET_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| workspace.join("target"))
}

/// The app id: `package.android_id`, else `org.sproutyard.<name>` with the name made a valid
/// Java package part (lowercase letters, digits and `_`, starting with a letter).
pub fn app_id(game: &Game) -> String {
    if let Some(id) = &game.settings.android_id {
        return id.clone(); // the setting stays in the game
    }
    let mut part: String = game
        .name
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() {
                c.to_ascii_lowercase()
            } else {
                '_'
            }
        })
        .collect();
    if !part.starts_with(|c: char| c.is_ascii_lowercase()) {
        part.insert(0, 'g');
    }
    format!("org.sproutyard.{part}")
}

/// Whether `id` is a valid Android application id: two or more dot-separated parts, each a
/// letter then letters, digits or `_`.
pub fn valid_app_id(id: &str) -> bool {
    let parts: Vec<&str> = id.split('.').collect();
    parts.len() >= 2
        && parts.iter().all(|p| {
            p.starts_with(|c: char| c.is_ascii_alphabetic())
                && p.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
        })
}

/// The screen orientation for a window setting: wider than tall is landscape, taller is
/// portrait, anything else (the target's `screen`) follows the device.
pub fn orientation(window: &str) -> &'static str {
    let size = window
        .split_once('x')
        .and_then(|(w, h)| Some((w.trim().parse::<u32>().ok()?, h.trim().parse::<u32>().ok()?)));
    match size {
        Some((w, h)) if w > h => "sensorLandscape",
        Some((w, h)) if h > w => "sensorPortrait",
        _ => "unspecified",
    }
}

fn xml_escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&apos;")
}

/// What an APK's manifest says about the app.
#[derive(Debug, Clone, PartialEq)]
pub struct App<'a> {
    pub id: &'a str,
    pub title: &'a str,
    pub version_code: u64,
    pub version_name: &'a str,
    pub orientation: &'static str,
    /// The platform `aapt2` links against: it refuses attribute values newer than that.
    pub target_sdk: u32,
    pub icon: bool,
    /// The installer unpacks the libraries. An APK packs them, for a smaller file; a bundle's
    /// APKs hold them as they are, and the device loads them from there (decision 0991).
    pub unpacks_libraries: bool,
    /// The game handles Escape, and so Back, itself (`package.keep_escape`, decision 0992).
    pub keeps_back: bool,
    /// Signed with the debug key: `adb shell run-as` may read the app's folder (device checks).
    pub debuggable: bool,
}

/// Every kind of configuration change the platform knows, for `android:configChanges`. For one
/// that is not listed Android destroys the activity and makes it again. winit does not pass
/// that on, so the game thread never ends and the app hangs (decision 0781).
fn config_changes(target_sdk: u32) -> String {
    let mut all = String::from(
        "mcc|mnc|locale|layoutDirection|touchscreen|keyboard|keyboardHidden|navigation|\
         orientation|screenLayout|screenSize|smallestScreenSize|density|uiMode|colorMode|fontScale",
    );
    for (since, name) in [
        (31, "fontWeightAdjustment"),
        (34, "grammaticalGender"),
        (36, "assetsPaths"),
    ] {
        if target_sdk >= since {
            all.push('|');
            all.push_str(name);
        }
    }
    all
}

/// The first platform whose `aapt2` knows `android:enableOnBackInvokedCallback`.
const BACK_CALLBACK_SDK: u32 = 33;

/// `AndroidManifest.xml`: one `NativeActivity` (no app code) that loads the game's library,
/// in its own task, kept across every configuration change (the engine resizes instead).
pub fn manifest_xml(app: &App) -> String {
    let icon = if app.icon {
        "\n        android:icon=\"@mipmap/icon\""
    } else {
        ""
    };
    let debuggable = if app.debuggable {
        "\n        android:debuggable=\"true\""
    } else {
        ""
    };
    // An app that targets Android 16 gets no Back key there: the system answers Back by going to
    // the home screen, with the game kept. A game with a pause menu wants the key (decision 0992).
    let back = if app.keeps_back && app.target_sdk >= BACK_CALLBACK_SDK {
        "\n        android:enableOnBackInvokedCallback=\"false\""
    } else {
        ""
    };
    format!(
        r#"<?xml version="1.0" encoding="utf-8"?>
<manifest xmlns:android="http://schemas.android.com/apk/res/android"
    package="{id}"
    android:versionCode="{code}"
    android:versionName="{name}">
    <uses-feature android:glEsVersion="0x00030000" android:required="true" />
    <application
        android:label="{title}"
        android:hasCode="false"
        android:extractNativeLibs="{extract}"
        android:appCategory="game"{icon}{back}{debuggable}>
        <activity
            android:name="android.app.NativeActivity"
            android:exported="true"
            android:launchMode="singleTask"
            android:screenOrientation="{orientation}"
            android:configChanges="{changes}"
            android:theme="@android:style/Theme.Black.NoTitleBar.Fullscreen">
            <meta-data android:name="android.app.lib_name" android:value="{lib}" />
            <intent-filter>
                <action android:name="android.intent.action.MAIN" />
                <category android:name="android.intent.category.LAUNCHER" />
            </intent-filter>
        </activity>
    </application>
</manifest>
"#,
        id = xml_escape(app.id),
        code = app.version_code,
        name = xml_escape(app.version_name),
        title = xml_escape(app.title),
        extract = app.unpacks_libraries,
        orientation = app.orientation,
        changes = config_changes(app.target_sdk),
        lib = LIB,
    )
}

/// The app's file name in the package folder: an APK, or the bundle Google Play takes.
pub fn app_name(game: &Game, target: &Target) -> String {
    let kind = if target.is_play() { "aab" } else { "apk" };
    format!("{}.{kind}", game.name)
}

/// What [`fill`] made, for the package manifest.
pub struct Filled {
    pub pack: pack::PackStats,
    pub app_id: String,
    pub abis: Vec<&'static str>,
    pub target_sdk: u32,
    pub debug_signed: bool,
    /// What the owner still has to do before Google Play takes it (`google-play` only).
    pub problems: Vec<play::Problem>,
}

/// Writes the signed APK or bundle into `dir` from the libraries under `built` ([`build`]) and
/// the game's files. The licences and credits the caller has put in `dir` go into the app too:
/// a player who gets it from a store sees no other file (decision 0991). `inner` makes the package manifest the app reads from the list of its
/// assets (the caller knows the rest of it).
pub fn fill(
    opts: &Options,
    game: &Game,
    target: &Target,
    built: &Path,
    dir: &Path,
    inner: impl FnOnce(&[crate::PackageFile]) -> String,
) -> Result<Filled, Errors> {
    let tools = tools()?;
    let work = target_dir(&opts.workspace)
        .join("android")
        .join(format!("work-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&work);
    let result = crate::files::list(dir)
        .and_then(|notices| fill_in(opts, game, target, built, dir, &tools, &work, &notices, inner));
    let _ = std::fs::remove_dir_all(&work);
    result
}

#[allow(clippy::too_many_arguments)] // one call site; the pieces are the caller's
fn fill_in(
    opts: &Options,
    game: &Game,
    target: &Target,
    built: &Path,
    dir: &Path,
    tools: &Tools,
    work: &Path,
    notices: &[crate::PackageFile],
    inner: impl FnOnce(&[crate::PackageFile]) -> String,
) -> Result<Filled, Errors> {
    let id = app_id(game);
    if !valid_app_id(&id) {
        return Err(Diagnostic::error(codes::GAME, format!("`{id}` is not a valid Android app id"))
            .fix("set package.android_id to dot-separated parts that start with a letter, like org.example.game")
            .into());
    }
    // The assets: the pack, the icon and splash, then the manifest that names them.
    let assets = work.join("assets");
    std::fs::create_dir_all(&assets).map_err(|e| io(&assets, e))?;
    let stats = pack::write(&opts.game, game, &opts.prepared, target.blocks(), &assets)?;
    let s = &game.settings;
    for f in [&s.icon, &s.splash].into_iter().flatten() {
        let to = assets.join(f);
        if let Some(parent) = to.parent() {
            std::fs::create_dir_all(parent).map_err(|e| io(parent, e))?;
        }
        std::fs::copy(opts.game.join(f), &to).map_err(|e| io(&to, e))?;
    }
    let listed = crate::files::list(&assets)?;
    let text = inner(&listed);
    std::fs::write(assets.join(crate::MANIFEST), text).map_err(|e| io(&assets.join(crate::MANIFEST), e))?;

    // aapt2: the launcher icon as a resource, then the binary manifest and resource table.
    let aapt2 = tools.build_tools.join(exe("aapt2"));
    let mut compiled = None;
    if let Some(icon) = &s.icon {
        let res = work.join("res/mipmap");
        std::fs::create_dir_all(&res).map_err(|e| io(&res, e))?;
        std::fs::copy(opts.game.join(icon), res.join("icon.png")).map_err(|e| io(&res, e))?;
        let flat = work.join("res.zip");
        let mut cmd = Command::new(&aapt2);
        cmd.arg("compile")
            .arg("--dir")
            .arg(work.join("res"))
            .arg("-o")
            .arg(&flat);
        run(cmd, "aapt2 compile")?;
        compiled = Some(flat);
    }
    let signing = signing(&opts.workspace)?;
    let version_code = game.version.unwrap_or(1).max(1);
    let version_name = s
        .version_name
        .clone() // the setting stays in the game
        .unwrap_or_else(|| format!("{version_code}.0.0"));
    let window = s.window.as_deref().unwrap_or(target.window);
    let xml = manifest_xml(&App {
        id: &id,
        title: s.title.as_deref().unwrap_or(&game.name),
        version_code,
        version_name: &version_name,
        orientation: orientation(window),
        target_sdk: tools.target_sdk,
        icon: compiled.is_some(),
        unpacks_libraries: !target.is_play(),
        keeps_back: s.keep_escape,
        debuggable: signing.debug,
    });
    let xml_path = work.join("AndroidManifest.xml");
    std::fs::write(&xml_path, xml).map_err(|e| io(&xml_path, e))?;
    let linked = work.join("linked.apk");
    let mut cmd = Command::new(&aapt2);
    cmd.arg("link")
        .arg("-I")
        .arg(&tools.platform)
        .arg("--manifest")
        .arg(&xml_path)
        .args(["--min-sdk-version", &MIN_SDK.to_string()])
        .args(["--target-sdk-version", &tools.target_sdk.to_string()])
        .arg("-o")
        .arg(&linked);
    if target.is_play() {
        cmd.arg("--proto-format"); // the form bundletool reads
    }
    if let Some(flat) = &compiled {
        cmd.arg(flat);
    }
    run(cmd, "aapt2 link")?;

    // The zip again with the assets and libraries. The resource table and the pack (already
    // compressed) are stored; zipalign then puts stored entries on 4-byte boundaries.
    let mut items: Vec<zip::Item> = zip::read_entries(&linked)
        .map_err(|e| io(&linked, e))?
        .into_iter()
        .map(|(name, bytes)| zip::Item {
            store: name == "resources.arsc",
            name: if target.is_play() {
                play::module_path(&name)
            } else {
                name
            },
            from: zip::Source::Bytes(bytes),
        })
        .collect();
    for f in &listed {
        items.push(zip::Item {
            name: format!("assets/{}", f.path),
            from: zip::Source::File(assets.join(&f.path)),
            store: f.path == pack::PACK_FILE,
        });
    }
    items.push(zip::Item {
        name: format!("assets/{}", crate::MANIFEST),
        from: zip::Source::File(assets.join(crate::MANIFEST)),
        store: false,
    });
    for f in notices {
        items.push(zip::Item {
            name: format!("assets/{}", f.path),
            from: zip::Source::File(dir.join(&f.path)),
            store: false,
        });
    }
    let mut abis = Vec::new();
    for (abi, _) in &tools.abis {
        for lib in [format!("lib{LIB}.so"), CXX_RUNTIME.to_string()] {
            let from = built.join("lib").join(abi).join(&lib);
            if !from.is_file() {
                return Err(io(&from, std::io::ErrorKind::NotFound.into()));
            }
            play::check_library(&from, abi)?;
            items.push(zip::Item {
                name: format!("lib/{abi}/{lib}"),
                from: zip::Source::File(from),
                store: false,
            });
        }
        abis.push(*abi);
    }
    let out = dir.join(app_name(game, target));
    let mut problems = Vec::new();
    if target.is_play() {
        // bundletool names the module after its zip.
        let module = work.join("base.zip");
        zip::write_items(&items, &module).map_err(|e| io(&module, e))?;
        play::bundle(&module, work, &signing, &out)?;
        let facts = play::Facts {
            app_id: &id,
            version_code,
            debug_signed: signing.debug,
            bundle_bytes: std::fs::metadata(&out).map_err(|e| io(&out, e))?.len(),
            policy_in_game: play::shows_policy(&opts.game, game),
        };
        problems = play::review(game, &facts);
        let title = s.title.as_deref().unwrap_or(&game.name);
        let text = play::checklist(title, &app_name(game, target), tools, &problems);
        let to = dir.join(play::CHECKLIST);
        std::fs::write(&to, text).map_err(|e| io(&to, e))?;
    } else {
        sign_apk(&items, tools, work, &signing, &out)?;
    }
    Ok(Filled {
        pack: stats,
        app_id: id,
        abis,
        target_sdk: tools.target_sdk,
        debug_signed: signing.debug,
        problems,
    })
}

/// Writes the APK's zip, aligns its stored entries and signs it into `out`.
fn sign_apk(
    items: &[zip::Item],
    tools: &Tools,
    work: &Path,
    signing: &Signing,
    out: &Path,
) -> Result<(), Errors> {
    let unaligned = work.join("unaligned.apk");
    zip::write_items(items, &unaligned).map_err(|e| io(&unaligned, e))?;
    let aligned = work.join("aligned.apk");
    let mut cmd = Command::new(tools.build_tools.join(exe("zipalign")));
    cmd.args(["-p", "-f", "4"]).arg(&unaligned).arg(&aligned);
    run(cmd, "zipalign")?;
    let mut cmd = Command::new(tools.build_tools.join(script("apksigner", ".bat")));
    cmd.arg("sign")
        .arg("--ks")
        .arg(&signing.keystore)
        .args(["--ks-key-alias", &signing.alias]);
    match &signing.pass_env {
        // The password never appears on a command line: apksigner reads the variable.
        Some(var) => cmd.args(["--ks-pass", &format!("env:{var}")]),
        None => cmd.args(["--ks-pass", "pass:android", "--key-pass", "pass:android"]),
    };
    cmd.arg("--out").arg(out).arg(&aligned);
    run(cmd, "apksigner")?;
    let _ = std::fs::remove_file(out.with_extension("apk.idsig"));
    Ok(())
}

/// The key an APK is signed with.
pub(crate) struct Signing {
    pub(crate) keystore: PathBuf,
    pub(crate) alias: String,
    /// The variable holding the owner's key password; `None` for the debug key.
    pub(crate) pass_env: Option<&'static str>,
    debug: bool,
}

/// The owner's key from [`KEYSTORE_VAR`], [`KEY_ALIAS_VAR`] and [`KEY_PASS_VAR`], else the
/// usual debug key (`~/.android/debug.keystore`, made under `target/android/` with `keytool`
/// when the machine has none).
fn signing(workspace: &Path) -> Result<Signing, Errors> {
    if let Some(ks) = std::env::var_os(KEYSTORE_VAR) {
        let alias = std::env::var(KEY_ALIAS_VAR).map_err(|_| {
            Errors::from(
                Diagnostic::error(
                    codes::TOOLCHAIN,
                    format!("{KEYSTORE_VAR} is set but {KEY_ALIAS_VAR} is not"),
                )
                .fix(format!(
                    "set {KEY_ALIAS_VAR} to the key's alias and {KEY_PASS_VAR} to its password"
                )),
            )
        })?;
        return Ok(Signing {
            keystore: PathBuf::from(ks),
            alias,
            pass_env: Some(KEY_PASS_VAR),
            debug: false,
        });
    }
    let home = std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(PathBuf::from);
    let usual = home
        .map(|h| h.join(".android/debug.keystore"))
        .filter(|p| p.is_file());
    let keystore = match usual {
        Some(p) => p,
        None => {
            let p = target_dir(workspace).join("android/debug.keystore");
            if !p.is_file() {
                if let Some(parent) = p.parent() {
                    std::fs::create_dir_all(parent).map_err(|e| io(parent, e))?;
                }
                let mut cmd = Command::new("keytool");
                cmd.args(["-genkeypair", "-keystore"])
                    .arg(&p)
                    .args([
                        "-storepass",
                        "android",
                        "-keypass",
                        "android",
                        "-alias",
                        "androiddebugkey",
                    ])
                    .args(["-keyalg", "RSA", "-keysize", "2048", "-validity", "10000"])
                    .args(["-dname", "CN=Android Debug,O=Android,C=US"]);
                run(cmd, "keytool (debug key)")?;
            }
            p
        }
    };
    Ok(Signing {
        keystore,
        alias: "androiddebugkey".into(),
        pass_env: None,
        debug: true,
    })
}

pub(crate) fn run(mut cmd: Command, what: &str) -> Result<(), Errors> {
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
        // aapt2 writes its errors to stdout as well.
        let mut text = out.stdout;
        text.extend_from_slice(&out.stderr);
        Err(crate::build_error(what, &text))
    }
}

/// The README of an Android package.
pub fn readme(title: &str, target: &Target, apk: &str, debug_signed: bool) -> String {
    let key = if debug_signed {
        "It is signed with a debug key: fine for testing and sideloading, not for a store. Set\n\
         SPROUTYARD_ANDROID_KEYSTORE, SPROUTYARD_ANDROID_KEY_ALIAS and SPROUTYARD_ANDROID_KEY_PASS\n\
         and package again to sign it with your own key."
    } else {
        "It is signed with the key named by SPROUTYARD_ANDROID_KEYSTORE."
    };
    format!(
        "{title}\n\nMade with the Sproutyard engine. Package target: {} ({}).\n\n\
         Install: `adb install -r {apk}` with the device connected and USB debugging on, or copy\n\
         {apk} to the device and open it (allow installs from that app). Needs Android 8.0 or\n\
         newer and a GPU with Vulkan or OpenGL ES 3.\n\n{key}\n\n\
         Play: touch works as on a touch screen (the first finger is the mouse); a keyboard and\n\
         mouse work when connected. The game pauses when the app leaves the screen and goes on\n\
         when it comes back.\n",
        target.name, target.summary
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn app_ids_are_made_valid() {
        let mut game = crate::tests::game_named("9 Lives-Game");
        assert_eq!(app_id(&game), "org.sproutyard.g9_lives_game");
        assert!(valid_app_id(&app_id(&game)));
        game.settings.android_id = Some("com.example.cat".into());
        assert_eq!(app_id(&game), "com.example.cat");
        for bad in ["single", "com..x", "com.1x", "com.x-y", ""] {
            assert!(!valid_app_id(bad), "{bad}");
        }
    }

    #[test]
    fn orientation_follows_the_window() {
        assert_eq!(orientation("1280x720"), "sensorLandscape");
        assert_eq!(orientation("720x1280"), "sensorPortrait");
        assert_eq!(orientation("screen"), "unspecified");
        assert_eq!(orientation("800x800"), "unspecified");
    }

    #[test]
    fn manifest_names_the_library_and_escapes_text() {
        let xml = manifest_xml(&App {
            id: "org.sproutyard.cats",
            title: "Cats & \"Dogs\"",
            version_code: 3,
            version_name: "3.0.0",
            orientation: "sensorLandscape",
            target_sdk: 36,
            icon: true,
            unpacks_libraries: true,
            keeps_back: true,
            debuggable: false,
        });
        assert!(xml.contains("android:value=\"engine_android\""));
        assert!(xml.contains("Cats &amp; &quot;Dogs&quot;"));
        assert!(xml.contains("@mipmap/icon"));
        assert!(!xml.contains("debuggable"));
        assert!(!xml.contains("uses-permission"), "PLAY-CHECKLIST.md says so");
        assert!(xml.contains("enableOnBackInvokedCallback=\"false\""));
        assert!(xml.contains("android:hasCode=\"false\""));
        assert!(xml.contains("|fontScale|fontWeightAdjustment|grammaticalGender|assetsPaths\""));
    }

    #[test]
    fn config_changes_are_the_ones_the_platform_knows() {
        for (sdk, newest) in [
            (30, "fontScale"),
            (31, "fontWeightAdjustment"),
            (35, "grammaticalGender"),
            (36, "assetsPaths"),
        ] {
            let all = config_changes(sdk);
            assert_eq!(all.rsplit('|').next(), Some(newest), "SDK {sdk}");
            assert!(!all.contains(' '), "{all}");
        }
    }

    #[test]
    fn features_leave_out_what_android_lacks() {
        let mut game = crate::tests::game_named("g");
        game.features = ["gamepad", "save", "script", "xr"].map(String::from).to_vec();
        assert_eq!(features(&game), ["save", "script"]);
    }

    #[test]
    fn library_is_found_in_cargo_messages() {
        let line = r#"{"reason":"compiler-artifact","target":{"name":"engine_android","kind":["cdylib","rlib"]},"filenames":["/t/libengine_android.rlib","/t/libengine_android.so"]}"#;
        assert_eq!(
            library_path(line.as_bytes()),
            Some(PathBuf::from("/t/libengine_android.so"))
        );
        assert_eq!(library_path(b"{\"reason\":\"build-finished\"}"), None);
    }
}
