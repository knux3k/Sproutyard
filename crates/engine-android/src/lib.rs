//! Sproutyard on Android phones, tablets and standalone headsets (roadmap PLT-3, decision 0592).
//!
//! This crate is the native library an APK carries (`lib/<abi>/libengine_android.so`).
//! Android's `NativeActivity` loads it, and the `android-activity` crate (under winit) calls
//! `android_main` on a thread of its own. That function, in the module `activity`, is the only
//! Android-only code: it unpacks the package's files from the APK into the app's own folder
//! ([`unpack`]) and plays them with `engine_cli::phone::play`, the desktop packaged player on
//! the activity's event loop. Everything in this file is plain Rust and is tested on any
//! machine.
//!
//! Ownership: [`unpack`] borrows the folder and the manifest text and streams each file from
//! the reader its caller opens (an APK asset) straight to disk; nothing is kept in memory.

#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
#![deny(clippy::clone_on_ref_ptr)]

use serde_json::Value;
use std::io::Read;
use std::path::{Path, PathBuf};

#[cfg(target_os = "android")]
mod activity;

/// The folder under the app's internal data folder that holds the unpacked package.
pub const PACKAGE_DIR: &str = "game";
/// The folder under the app's internal data folder that holds run folders (a phone has no
/// shared temp folder; `engine_host::set_runs_root`).
pub const RUNS_DIR: &str = "runs";
/// Written in the app's internal data folder when the game cannot start, for `adb` and the
/// owner's device session to read (an app has no console).
pub const ERROR_FILE: &str = "error.txt";
/// The package manifest, as in every package (`engine_package::MANIFEST`).
pub const MANIFEST: &str = "game.package.json";

/// The files of the package to take from the APK's assets: the manifest, its pack, and the
/// icon and splash it names. Licenses and credits stay in the APK, where a player reads them.
pub fn files_to_unpack(manifest: &str) -> Result<Vec<String>, String> {
    let v: Value = serde_json::from_str(manifest).map_err(|e| format!("{MANIFEST}: {e}"))?;
    let pack = v["pack"]
        .as_str()
        .ok_or_else(|| format!("{MANIFEST} names no pack: build the package without `loose`"))?;
    let mut out = vec![MANIFEST.to_string(), pack.to_string()];
    for key in ["icon", "splash"] {
        if let Some(f) = v[key].as_str() {
            out.push(f.to_string());
        }
    }
    for f in &out {
        if !is_plain_relative(f) {
            return Err(format!(
                "{MANIFEST} names `{f}`, which is not a file inside the package"
            ));
        }
    }
    out.dedup();
    Ok(out)
}

/// A relative path that stays inside its folder: no root, no `..`, no backslashes.
fn is_plain_relative(f: &str) -> bool {
    !f.is_empty()
        && !f.starts_with('/')
        && !f.contains('\\')
        && f.split('/')
            .all(|part| !part.is_empty() && part != "." && part != "..")
}

/// True when `dir` already holds the package of `manifest` (the manifest lists every file's
/// hash, so equal manifests mean equal files). An app update with a new package unpacks again.
pub fn up_to_date(dir: &Path, manifest: &str) -> bool {
    std::fs::read_to_string(dir.join(MANIFEST)).is_ok_and(|t| t == manifest)
}

/// Unpacks the package of `manifest` into `dir`, reading each file from `open(name)`. Each
/// file is written beside its place and renamed into it; the manifest goes last, so an unpack
/// cut short is done again at the next start. Returns the files written (none when
/// [`up_to_date`]).
pub fn unpack<R: Read>(
    dir: &Path,
    manifest: &str,
    mut open: impl FnMut(&str) -> Result<R, String>,
) -> Result<Vec<PathBuf>, String> {
    if up_to_date(dir, manifest) {
        return Ok(Vec::new());
    }
    let files = files_to_unpack(manifest)?;
    let mut written = Vec::with_capacity(files.len());
    // The manifest is first in the list: write the others, then it.
    for name in files.iter().skip(1).chain(files.first()) {
        let to = dir.join(name);
        if let Some(parent) = to.parent() {
            std::fs::create_dir_all(parent).map_err(|e| format!("cannot make {}: {e}", parent.display()))?;
        }
        let tmp = to.with_extension("unpacking");
        let mut from = open(name)?;
        let mut file =
            std::fs::File::create(&tmp).map_err(|e| format!("cannot write {}: {e}", tmp.display()))?;
        std::io::copy(&mut from, &mut file).map_err(|e| format!("cannot unpack {name}: {e}"))?;
        file.sync_all()
            .map_err(|e| format!("cannot write {}: {e}", tmp.display()))?;
        drop(file);
        std::fs::rename(&tmp, &to).map_err(|e| format!("cannot write {}: {e}", to.display()))?;
        written.push(to);
    }
    Ok(written)
}

#[cfg(test)]
mod tests {
    use super::*;

    const MANIFEST_TEXT: &str = r#"{"format":"marionette.package","entry":"scenes/main.scene.json","pack":"game.pack","icon":"face/icon.png"}"#;

    #[test]
    fn the_manifest_names_what_to_unpack() {
        assert_eq!(
            files_to_unpack(MANIFEST_TEXT).unwrap(),
            [MANIFEST, "game.pack", "face/icon.png"]
        );
        let loose = r#"{"format":"marionette.package","entry":"a.scene.json"}"#;
        assert!(files_to_unpack(loose).unwrap_err().contains("loose"));
        for bad in ["../x", "/etc/x", "a/../b", "a\\b", ""] {
            let m = format!(r#"{{"pack":"{}"}}"#, bad.replace('\\', "\\\\"));
            assert!(files_to_unpack(&m).is_err(), "{bad}");
        }
    }

    #[test]
    fn unpacking_writes_once_and_again_after_an_update() {
        let tmp = engine_host::temp_dir("android-unpack").unwrap();
        let dir = tmp.path().join("game");
        let mut opened = Vec::new();
        let mut open = |name: &str| {
            opened.push(name.to_string());
            let bytes = if name == MANIFEST {
                MANIFEST_TEXT.as_bytes().to_vec()
            } else {
                format!("bytes of {name}").into_bytes()
            };
            Ok::<_, String>(std::io::Cursor::new(bytes))
        };
        let written = unpack(&dir, MANIFEST_TEXT, &mut open).unwrap();
        assert_eq!(written.len(), 3);
        assert_eq!(
            written.last().unwrap(),
            &dir.join(MANIFEST),
            "the manifest goes last"
        );
        assert_eq!(
            std::fs::read_to_string(dir.join("face/icon.png")).unwrap(),
            "bytes of face/icon.png"
        );
        assert!(up_to_date(&dir, MANIFEST_TEXT));
        assert!(
            unpack(&dir, MANIFEST_TEXT, &mut open).unwrap().is_empty(),
            "nothing new"
        );
        let newer = MANIFEST_TEXT.replace("main.scene", "other.scene");
        assert!(!up_to_date(&dir, &newer));
        assert_eq!(opened.len(), 3);
        let failing = |_: &str| Err::<std::io::Cursor<Vec<u8>>, _>("no such asset".to_string());
        assert!(unpack(&dir, &newer, failing).is_err());
        assert!(
            up_to_date(&dir, MANIFEST_TEXT),
            "a failed unpack leaves the old manifest"
        );
    }
}
