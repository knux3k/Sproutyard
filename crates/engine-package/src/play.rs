//! The `google-play` package target (decision 0991): the app bundle (`.aab`) Google Play takes
//! for a game, checked against the store's technical rules, with a checklist of what is left.
//!
//! The app is the `android` target's ([`crate::android`]): the same libraries, pack and
//! manifest. This module holds what the store adds:
//!
//! - [`can_build`]: the tools, and an SDK new enough for the target level Play asks for;
//! - [`check_pages`]: every library must load on devices with 16 KB memory pages;
//! - [`bundle`]: Google's `bundletool` makes the bundle, `jarsigner` signs it;
//! - [`review`] and [`checklist`]: what the game still misses, written for its owner.
//!
//! The rules were read on Google's own pages on [`RULES_READ`]; the links are in the checklist.
//! They change about once a year, so the numbers are constants at the top of this file.
//!
//! Ownership: every function borrows its input. [`bundle`] writes into folders the caller owns
//! and removes; the only heap data given back is text.

use crate::android::{self, Tools};
use crate::{Errors, Game, codes, io, toolchain};
use engine_core::Diagnostic;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::process::Command;

/// The day the rules below were read.
pub const RULES_READ: &str = "2026-12-27";
/// The oldest Android a new game or an update may target: Android 16, since 2026-08-31.
pub const MIN_TARGET_SDK: u32 = 36;
/// The memory page size every 64-bit library must support.
pub const PAGE: u64 = 16 * 1024;
/// The most Play lets a player download for the base module, in bytes.
pub const MAX_DOWNLOAD: u64 = 500_000_000;
/// The largest version code Play takes.
pub const MAX_VERSION_CODE: u64 = 2_100_000_000;
/// Names the `bundletool-all-<version>.jar` from <https://github.com/google/bundletool/releases>.
pub const BUNDLETOOL_VAR: &str = "SPROUTYARD_BUNDLETOOL";
/// The checklist's file name in the package folder.
pub const CHECKLIST: &str = "PLAY-CHECKLIST.md";

/// Why this machine cannot build a bundle for Play, or `Ok`.
pub fn can_build() -> Result<(), Errors> {
    let tools = android::tools()?;
    check_target_sdk(tools.target_sdk)?;
    check_jdk()?;
    bundletool().map(|_| ())
}

fn check_target_sdk(sdk: u32) -> Result<(), Errors> {
    if sdk >= MIN_TARGET_SDK {
        return Ok(());
    }
    Err(Diagnostic::error(
        codes::TOOLCHAIN,
        format!("google-play: the newest SDK platform here is {sdk}; Play takes {MIN_TARGET_SDK} or newer"),
    )
    .fix(format!("sdkmanager \"platforms;android-{MIN_TARGET_SDK}\""))
    .into())
}

fn bundletool() -> Result<PathBuf, Errors> {
    std::env::var_os(BUNDLETOOL_VAR)
        .map(PathBuf::from)
        .filter(|p| p.is_file())
        .ok_or_else(|| {
            Diagnostic::error(codes::TOOLCHAIN, "google-play: no bundletool")
                .fix(format!(
                    "set {BUNDLETOOL_VAR} to bundletool-all-<version>.jar (github.com/google/bundletool)"
                ))
                .into()
        })
}

/// Little-endian unsigned number of `N` bytes at `at`, or `None` past the end.
fn number<const N: usize>(bytes: &[u8], at: u64) -> Option<u64> {
    let at = usize::try_from(at).ok()?;
    let part = bytes.get(at..at.checked_add(N)?)?;
    Some(part.iter().rev().fold(0, |n, b| (n << 8) | u64::from(*b)))
}

/// Checks that a 64-bit library loads where memory pages are 16 KB, from its program headers
/// (the table at the start of an ELF file that says which parts go where in memory):
/// every loaded segment is aligned to 16 KB, and the part made read-only after loading ends on
/// a page boundary or with its segment, else data that must stay writable shares its last page.
pub fn check_pages(elf: &[u8]) -> Result<(), String> {
    const LOAD: u64 = 1;
    const RELRO: u64 = 0x6474_e552;
    if elf.get(..6) != Some(b"\x7fELF\x02\x01") {
        return Err("not a 64-bit little-endian library".into());
    }
    let short = || "its program headers are cut short".to_string();
    let table = number::<8>(elf, 32).ok_or_else(short)?;
    let size = number::<2>(elf, 54).ok_or_else(short)?;
    let count = number::<2>(elf, 56).ok_or_else(short)?;
    let mut load_ends = Vec::new();
    let mut relro_end = None;
    for i in 0..count {
        let at = table.checked_add(i * size).ok_or_else(short)?;
        let field = |offset: u64| number::<8>(elf, at.checked_add(offset)?);
        let kind = number::<4>(elf, at).ok_or_else(short)?;
        let start = field(16).ok_or_else(short)?;
        let end = start
            .checked_add(field(40).ok_or_else(short)?)
            .ok_or_else(short)?;
        let align = field(48).ok_or_else(short)?;
        if kind == LOAD {
            if align < PAGE {
                return Err(format!(
                    "a segment is aligned to {align} bytes, not {PAGE}: devices with 16 KB pages cannot load it"
                ));
            }
            load_ends.push(end);
        } else if kind == RELRO {
            relro_end = Some(end);
        }
    }
    if load_ends.is_empty() {
        return Err("it has no loaded segment".into());
    }
    match relro_end {
        Some(end) if end % PAGE != 0 && !load_ends.contains(&end) => {
            Err("its read-only part ends inside a 16 KB page that also holds writable data".into())
        }
        _ => Ok(()),
    }
}

/// How `bundletool` makes the APKs Play sends out: libraries uncompressed and aligned to 16 KB
/// inside the APK, so a device maps them without unpacking a copy.
const BUNDLE_CONFIG: &str = r#"{"optimizations": {"uncompressNativeLibraries": {"enabled": true, "alignment": "PAGE_ALIGNMENT_16K"}}}
"#;

/// Makes `out` (an `.aab`) from the base module's zip and signs it. `work` is a scratch folder.
pub(crate) fn bundle(
    module: &Path,
    work: &Path,
    signing: &android::Signing,
    out: &Path,
) -> Result<(), Errors> {
    let config = work.join("BundleConfig.json");
    std::fs::write(&config, BUNDLE_CONFIG).map_err(|e| io(&config, e))?;
    let unsigned = work.join("unsigned.aab");
    let mut cmd = Command::new("java");
    cmd.arg("-jar")
        .arg(bundletool()?)
        .arg("build-bundle")
        .arg(format!("--modules={}", module.display()))
        .arg(format!("--config={}", config.display()))
        .arg(format!("--output={}", unsigned.display()));
    android::run(cmd, "bundletool build-bundle")?;
    let mut cmd = Command::new("jarsigner");
    cmd.arg("-keystore").arg(&signing.keystore);
    match signing.pass_env {
        // As with the APK, the password never appears on a command line.
        Some(var) => cmd.args(["-storepass:env", var]),
        None => cmd.args(["-storepass", "android"]),
    };
    cmd.arg("-signedjar").arg(out).arg(&unsigned).arg(&signing.alias);
    android::run(cmd, "jarsigner")
}

/// Refuses a library that 16 KB devices cannot load, naming it.
pub(crate) fn check_library(path: &Path, abi: &str) -> Result<(), Errors> {
    let bytes = std::fs::read(path).map_err(|e| io(path, e))?;
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    check_pages(&bytes).map_err(|why| {
        Diagnostic::error(codes::BUILD, format!("{name} for {abi}: {why}"))
            .fix("build with NDK r27 or newer (sdkmanager \"ndk;28.2.13676358\")")
            .into()
    })
}

/// Something the game's owner still has to do before Play accepts the bundle.
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct Problem {
    /// A stable name.
    pub id: &'static str,
    pub what: String,
    pub fix: String,
}

/// What [`review`] looks at beside the game's settings.
pub struct Facts<'a> {
    pub app_id: &'a str,
    pub version_code: u64,
    pub debug_signed: bool,
    pub bundle_bytes: u64,
    /// The privacy policy's address stands in one of the game's text files.
    pub policy_in_game: bool,
}

/// What is missing from the game itself. The build's own rules (target level, page size, 64-bit)
/// are not here: a bundle that breaks one is never written.
pub fn review(game: &Game, facts: &Facts) -> Vec<Problem> {
    let s = &game.settings;
    let mut out = Vec::new();
    let mut add = |id, what: String, fix: &str| {
        out.push(Problem {
            id,
            what,
            fix: fix.into(),
        })
    };
    if s.android_id.is_none() || facts.app_id.starts_with("com.example.") {
        add(
            "app_id",
            format!("the app id `{}` is a placeholder", facts.app_id),
            "set package.android_id to your own, like com.yourname.game: it can never change once published",
        );
    }
    if facts.debug_signed {
        add(
            "signing",
            "it is signed with the debug key and marked debuggable, which Play refuses".into(),
            "make an upload key with keytool, then set SPROUTYARD_ANDROID_KEYSTORE, _KEY_ALIAS and _KEY_PASS",
        );
    }
    if game.version.is_none() {
        add(
            "version",
            "marionette.json has no `version`, so every build has version code 1".into(),
            "set `version` to a whole number and raise it for every upload",
        );
    }
    if facts.version_code > MAX_VERSION_CODE {
        add(
            "version",
            format!(
                "version code {} is over Play's largest, {MAX_VERSION_CODE}",
                facts.version_code
            ),
            "set a smaller `version` in marionette.json",
        );
    }
    if s.icon.is_none() {
        add(
            "icon",
            "the game has no icon".into(),
            "set package.icon to a square PNG",
        );
    }
    match &s.privacy_url {
        None => add(
            "privacy_policy",
            "no privacy policy: Play asks every app for one, also one that collects nothing".into(),
            "publish the policy as a web page and set package.privacy_url to its https address",
        ),
        Some(url) if !url.starts_with("https://") || url.to_ascii_lowercase().ends_with(".pdf") => add(
            "privacy_policy",
            format!("package.privacy_url `{url}` is not an https web page"),
            "give the https address of a public page (Play takes no PDF)",
        ),
        Some(url) if !facts.policy_in_game => add(
            "privacy_policy",
            format!("the game never shows its privacy policy ({url})"),
            "show the address in the game: with the menus kit, set `privacy` in the controller's parameters",
        ),
        Some(_) => {}
    }
    if facts.bundle_bytes > MAX_DOWNLOAD {
        add(
            "size",
            format!(
                "the bundle is {} MB; Play lets players download {} MB at most",
                facts.bundle_bytes / 1_000_000,
                MAX_DOWNLOAD / 1_000_000
            ),
            "leave files out or shrink textures and sounds",
        );
    }
    out
}

/// Whether one of the game's text files holds the policy's address (with or without `https://`).
pub fn shows_policy(dir: &Path, game: &Game) -> bool {
    let Some(url) = &game.settings.privacy_url else {
        return false;
    };
    let address = url.trim_start_matches("https://").trim_end_matches('/');
    game.files
        .iter()
        // The setting itself is in marionette.json, which no player sees.
        .filter(|f| *f != "marionette.json")
        .filter(|f| [".json", ".ts", ".txt", ".md"].iter().any(|x| f.ends_with(x)))
        .filter_map(|f| std::fs::read_to_string(dir.join(f)).ok())
        .any(|text| text.contains(address))
}

/// The checklist for the game's owner: what is missing, what the build made sure of, the
/// answers Play's forms ask for as far as the engine knows them, and the steps only a person
/// can take.
pub fn checklist(title: &str, bundle: &str, tools: &Tools, problems: &[Problem]) -> String {
    let mut t =
        format!("# {title} on Google Play\n\nUpload file: `{bundle}`. Rules read on {RULES_READ}.\n\n");
    if problems.is_empty() {
        t.push_str("## Missing from the game\n\nNothing the packager can see.\n");
    } else {
        t.push_str("## Missing from the game (Play refuses it as it is)\n\n");
        for p in problems {
            let _ = writeln!(t, "- [ ] {}. Fix: {}.", p.what, p.fix);
        }
    }
    let _ = write!(
        t,
        r#"
## Checked by this build

- [x] App bundle, not an APK.
- [x] Targets Android API {sdk}; Play takes {MIN_TARGET_SDK} or newer
  (https://support.google.com/googleplay/android-developer/answer/11926878).
- [x] Every library loads with 16 KB memory pages
  (https://developer.android.com/guide/practices/page-sizes).
- [x] 64-bit libraries.
- [x] Asks for no permission. Without the internet permission the app can send nothing anywhere.
- [x] Marked as a game, so its screen orientation also holds on tablets.
- [x] Licence texts and credits are inside the app.

## Answers for "App content" in Play Console

True of what the engine puts in the app. You know what the game shows: check each one.

| Question | Answer |
| --- | --- |
| Data safety: does the app collect or share user data? | No. Saves and settings stay on the device and in the player's own Android backup. |
| Advertising ID | Not used |
| Ads | No |
| Sign-in details | Nothing is restricted |
| Permissions declaration | None needed |
| Privacy policy | The address in `package.privacy_url` |
| Content rating | Yours: the questionnaire asks about violence, fear, gambling and language |
| Target audience | Yours: ages under 13 bring the Families policy with them |

## Only you can do

1. Open a Play developer account, verify your identity and accept the terms.
2. Make the upload key and keep a copy somewhere safe. Never put it or its password in the game.
3. Publish the privacy policy as a web page. It names you or the game, gives a contact, and says
   what is collected (nothing), kept and deleted
   (https://support.google.com/googleplay/android-developer/answer/10144311).
4. Fill in the store page: texts, a 512x512 icon, a feature graphic, screenshots.
5. With a personal account made after 2023-11-13, run a closed test first: 12 testers for 14 days
   in a row (https://support.google.com/googleplay/android-developer/answer/14151465).
6. Upload, read the pre-launch report, and publish.

## Not in the engine yet

Purchases and ads. Selling digital things in the app needs Google Play's own billing
(https://support.google.com/googleplay/android-developer/answer/10281818). A game that adds
either needs new answers above.
"#,
        sdk = tools.target_sdk,
    );
    t
}

/// The README of a `google-play` package.
pub fn readme(title: &str, bundle: &str) -> String {
    format!(
        "{title}\n\nMade with the Sproutyard engine. Package target: google-play.\n\n\
         {bundle} is the file Play Console takes. A phone cannot install it: make an APK with the\n\
         `android` target, or let bundletool do it (build-apks, then install-apks).\n\n\
         Read {CHECKLIST} before you upload: what is missing, the answers for Play's forms, and\n\
         the steps only you can take.\n"
    )
}

/// The base module of a bundle as `bundletool` wants it: where a file of the app goes in it.
/// `aapt2`'s output names the manifest at the top; a module keeps it in a folder.
pub(crate) fn module_path(name: &str) -> String {
    if name == "AndroidManifest.xml" {
        "manifest/AndroidManifest.xml".into()
    } else {
        name.into()
    }
}

/// `jarsigner` comes with the JDK, as `keytool` does; says so when it is missing.
pub(crate) fn check_jdk() -> Result<(), Errors> {
    let mut cmd = Command::new("jarsigner");
    cmd.arg("-help");
    engine_host::output(cmd)
        .map(|_| ())
        .map_err(|e| toolchain(format!("cannot run jarsigner (install a JDK): {e}")))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A library with the given program headers: (kind, start, size in memory, alignment).
    fn library(headers: &[(u32, u64, u64, u64)]) -> Vec<u8> {
        let mut b = vec![0u8; 64];
        b[..6].copy_from_slice(b"\x7fELF\x02\x01");
        b[32..40].copy_from_slice(&64u64.to_le_bytes());
        b[54..56].copy_from_slice(&56u16.to_le_bytes());
        b[56..58].copy_from_slice(&(headers.len() as u16).to_le_bytes());
        for (kind, start, size, align) in headers {
            let mut h = [0u8; 56];
            h[..4].copy_from_slice(&kind.to_le_bytes());
            h[16..24].copy_from_slice(&start.to_le_bytes());
            h[40..48].copy_from_slice(&size.to_le_bytes());
            h[48..56].copy_from_slice(&align.to_le_bytes());
            b.extend_from_slice(&h);
        }
        b
    }

    #[test]
    fn libraries_for_small_pages_are_refused() {
        const RELRO: u32 = 0x6474_e552;
        assert_eq!(
            check_pages(&library(&[(1, 0, 100, PAGE), (1, PAGE, 9, PAGE)])),
            Ok(())
        );
        let small = check_pages(&library(&[(1, 0, 100, PAGE), (1, PAGE, 9, 4096)]));
        assert!(small.is_err_and(|e| e.contains("4096")));
        // The read-only part ends on a page, or with its segment, or in the middle of one.
        assert_eq!(
            check_pages(&library(&[(1, 0, PAGE * 2, PAGE), (RELRO, 0, PAGE, 1)])),
            Ok(())
        );
        assert_eq!(
            check_pages(&library(&[(1, 0, 5000, PAGE), (RELRO, 0, 5000, 1)])),
            Ok(())
        );
        assert!(check_pages(&library(&[(1, 0, 9000, PAGE), (RELRO, 0, 5000, 1)])).is_err());
        // Broken files are an error, never a panic.
        assert!(check_pages(b"").is_err());
        assert!(check_pages(&library(&[])).is_err());
        let mut cut = library(&[(1, 0, 100, PAGE)]);
        cut.truncate(100);
        assert!(check_pages(&cut).is_err());
        cut[32..40].copy_from_slice(&u64::MAX.to_le_bytes());
        assert!(check_pages(&cut).is_err());
    }

    #[test]
    fn an_old_sdk_is_refused() {
        assert!(check_target_sdk(MIN_TARGET_SDK).is_ok());
        assert!(check_target_sdk(MIN_TARGET_SDK - 1).is_err());
    }

    fn ids(game: &Game, facts: &Facts) -> Vec<&'static str> {
        review(game, facts).iter().map(|p| p.id).collect()
    }

    #[test]
    fn a_bare_game_misses_what_its_owner_must_give() {
        let mut game = crate::tests::game_named("g");
        let mut facts = Facts {
            app_id: "org.sproutyard.g",
            version_code: 1,
            debug_signed: true,
            bundle_bytes: 1,
            policy_in_game: false,
        };
        assert_eq!(
            ids(&game, &facts),
            ["app_id", "signing", "version", "icon", "privacy_policy"]
        );
        game.settings.android_id = Some("com.acme.g".into());
        game.settings.icon = Some("icon.png".into());
        game.settings.privacy_url = Some("https://acme.test/privacy".into());
        game.version = Some(3);
        facts.app_id = "com.acme.g";
        facts.debug_signed = false;
        assert_eq!(ids(&game, &facts), ["privacy_policy"], "the game never shows it");
        facts.policy_in_game = true;
        assert!(ids(&game, &facts).is_empty());
        for bad in ["http://acme.test/privacy", "https://acme.test/privacy.pdf"] {
            game.settings.privacy_url = Some(bad.into());
            assert_eq!(ids(&game, &facts), ["privacy_policy"], "{bad}");
        }
        game.settings.privacy_url = None;
        facts.bundle_bytes = MAX_DOWNLOAD + 1;
        facts.version_code = MAX_VERSION_CODE + 1;
        assert_eq!(ids(&game, &facts), ["version", "privacy_policy", "size"]);
    }

    #[test]
    fn the_policy_counts_only_where_a_player_can_see_it() {
        let tmp = engine_host::temp_dir("play-policy").unwrap();
        let mut game = crate::tests::game_named("g");
        game.settings.privacy_url = Some("https://acme.test/privacy/".into());
        game.files = vec!["marionette.json".into(), "menu.json".into()];
        std::fs::write(tmp.path().join("marionette.json"), "https://acme.test/privacy/").unwrap();
        std::fs::write(tmp.path().join("menu.json"), "{}").unwrap();
        assert!(!shows_policy(tmp.path(), &game));
        std::fs::write(
            tmp.path().join("menu.json"),
            r#"{"privacy": "acme.test/privacy"}"#,
        )
        .unwrap();
        assert!(shows_policy(tmp.path(), &game));
    }
}
