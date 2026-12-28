//! Which game files go into a package, and the files the package tool writes itself.

use crate::{Errors, Game, Target, codes, io};
use engine_core::Diagnostic;
use schemars::JsonSchema;
use serde::Serialize;
use sha2::{Digest, Sha256};
use std::path::Path;

/// Paths left out of every package (globs relative to the game folder): tests, build and
/// generation recipes, provider settings, the generation bookkeeping next to generated
/// assets (prompts and costs; CREDITS.txt carries the credit), and the project's own notes
/// (the brief with the person's prompt, agent notes, `docs/`). A game adds its own with
/// `package.exclude`.
pub const DEFAULT_EXCLUDES: &[&str] = &[
    "tests/**",
    "build.ops.json",
    "providers.json",
    "README.md",
    "brief.json",
    "AGENTS.md",
    "CLAUDE.md",
    "docs/**",
    "**/*.provenance.json",
    "**/*.recipe.json",
    "**/*.approval.json",
    "**/*.verdict.json",
    "**/.*",
    "**/.*/**",
];

/// Left out when the game has its own Rust package: its sources and build output.
const RUST_EXCLUDES: &[&str] = &["Cargo.toml", "Cargo.lock", "src/**", "target/**", "build.rs"];

/// Matches `path` (with `/` separators) against a glob: `*` matches within one path part,
/// `**` matches any number of parts (including none), `?` one character.
pub fn glob_match(pattern: &str, path: &str) -> bool {
    let pat: Vec<&str> = pattern.split('/').collect();
    let parts: Vec<&str> = path.split('/').collect();
    match_parts(&pat, &parts)
}

fn match_parts(pat: &[&str], parts: &[&str]) -> bool {
    match pat.split_first() {
        None => parts.is_empty(),
        Some((&"**", rest)) => (0..=parts.len()).any(|i| match_parts(rest, &parts[i..])),
        Some((p, rest)) => match parts.split_first() {
            Some((first, tail)) => match_one(p.as_bytes(), first.as_bytes()) && match_parts(rest, tail),
            None => false,
        },
    }
}

fn match_one(p: &[u8], s: &[u8]) -> bool {
    match p.split_first() {
        None => s.is_empty(),
        Some((b'*', rest)) => (0..=s.len()).any(|i| match_one(rest, &s[i..])),
        Some((b'?', rest)) => !s.is_empty() && match_one(rest, &s[1..]),
        Some((c, rest)) => s.first() == Some(c) && match_one(rest, &s[1..]),
    }
}

/// The game's runtime files, relative to `dir`, sorted.
pub(crate) fn runtime_files(dir: &Path, extra: &[String], rust: bool) -> Result<Vec<String>, Errors> {
    let mut patterns: Vec<&str> = DEFAULT_EXCLUDES.to_vec();
    if rust {
        patterns.extend_from_slice(RUST_EXCLUDES);
    }
    patterns.extend(extra.iter().map(String::as_str));
    let mut out = Vec::new();
    walk(dir, "", &patterns, &mut out)?;
    out.sort();
    Ok(out)
}

/// True when `path` is left out. A folder is left out as a whole (not walked) when a
/// pattern `<folder glob>/**` names it.
fn excluded(patterns: &[&str], path: &str, folder: bool) -> bool {
    patterns.iter().any(|p| {
        if folder {
            p.strip_suffix("/**").is_some_and(|f| glob_match(f, path))
        } else {
            glob_match(p, path)
        }
    })
}

/// Collects the files under `rel` that `patterns` keep. Excludes apply while walking
/// (decision 0886), so an excluded link or folder (`node_modules/**`) is never looked at.
fn walk(root: &Path, rel: &str, patterns: &[&str], out: &mut Vec<String>) -> Result<(), Errors> {
    let here = if rel.is_empty() {
        root.to_path_buf()
    } else {
        root.join(rel)
    };
    let entries = std::fs::read_dir(&here).map_err(|e| io(&here, e))?;
    for entry in entries {
        let entry = entry.map_err(|e| io(&here, e))?;
        let name = entry.file_name().to_string_lossy().into_owned();
        let path = if rel.is_empty() {
            name
        } else {
            format!("{rel}/{name}")
        };
        let kind = entry.file_type().map_err(|e| io(&entry.path(), e))?;
        if excluded(patterns, &path, kind.is_dir()) {
            continue;
        }
        if kind.is_dir() {
            walk(root, &path, patterns, out)?;
        } else if kind.is_file() {
            out.push(path);
        } else {
            return Err(Diagnostic::error(
                codes::GAME,
                format!("`{path}` is a link or special file; packages hold plain files only"),
            )
            .fix("replace it with a copy of the file, or exclude it with package.exclude")
            .into());
        }
    }
    Ok(())
}

/// Whether a file is text the engine reads (scenes, maps, scripts) and may name assets in.
pub(crate) fn is_text(path: &str) -> bool {
    [".json", ".ts", ".js", ".txt", ".md"]
        .iter()
        .any(|e| path.ends_with(e))
}

/// Removes from `files` every non-text file under `assets/` whose file name no text file
/// names, together with its `<stem>.provenance.json`; returns what was removed.
pub(crate) fn drop_unreferenced(dir: &Path, files: &mut Vec<String>) -> Vec<String> {
    let text: String = files
        .iter()
        .filter(|f| is_text(f) && !f.ends_with(".provenance.json"))
        .filter_map(|f| std::fs::read_to_string(dir.join(f)).ok())
        .collect::<Vec<_>>()
        .join("\n");
    let mut gone: Vec<String> = Vec::new();
    for f in files.iter() {
        if !f.starts_with("assets/") || is_text(f) {
            continue;
        }
        let name = f.rsplit('/').next().unwrap_or(f);
        if !text.contains(name) {
            gone.push(f.clone());
        }
    }
    let stems: Vec<String> = gone
        .iter()
        .filter_map(|f| {
            f.rsplit_once('.')
                .map(|(stem, _)| format!("{stem}.provenance.json"))
        })
        .collect();
    let all_assets_of = |prov: &str| {
        // Keep a provenance file while another asset with the same stem stays.
        let stem = prov.trim_end_matches(".provenance.json");
        !files
            .iter()
            .any(|f| !gone.contains(f) && f != prov && f.rsplit_once('.').is_some_and(|(s, _)| s == stem))
    };
    let extra: Vec<String> = stems
        .into_iter()
        .filter(|p| files.contains(p) && all_assets_of(p))
        .collect();
    gone.extend(extra);
    files.retain(|f| !gone.contains(f));
    gone.sort();
    gone
}

/// One file in a package, as listed in the manifest.
#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct PackageFile {
    pub path: String,
    pub bytes: u64,
    pub sha256: String,
}

/// Every file under `dir` with size and SHA-256, sorted by path.
pub(crate) fn list(dir: &Path) -> Result<Vec<PackageFile>, Errors> {
    let mut paths = Vec::new();
    walk(dir, "", &[], &mut paths)?;
    paths.sort();
    paths
        .into_iter()
        .map(|p| {
            let bytes = std::fs::read(dir.join(&p)).map_err(|e| io(&dir.join(&p), e))?;
            let hash = Sha256::digest(&bytes);
            Ok(PackageFile {
                path: p,
                bytes: bytes.len() as u64,
                sha256: hash.iter().map(|b| format!("{b:02x}")).collect(),
            })
        })
        .collect()
}

/// Writes a file and marks it executable (Unix).
pub(crate) fn write_executable(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    std::fs::write(path, bytes)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755))?;
    }
    Ok(())
}

/// Removes staging folders that a crashed package run left in `out`.
pub(crate) fn sweep_partials(out: &Path) {
    let Ok(entries) = std::fs::read_dir(out) else {
        return;
    };
    for e in entries.flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        if let Some(pid) = name.rsplit_once(".partial-").map(|(_, p)| p.to_string())
            && name.starts_with('.')
            && pid.parse::<u32>().ok() != Some(std::process::id())
        {
            let _ = std::fs::remove_dir_all(e.path());
        }
    }
}

/// A SteamVR application manifest for a Windows VR package (decision 0728), so the game can be
/// listed in SteamVR and started from inside the headset with the controllers. Paths are
/// relative to the manifest, which sits beside the executable.
pub(crate) fn vr_manifest(game: &Game, bin: &str) -> String {
    let title = game.settings.title.clone().unwrap_or_else(|| game.name.clone());
    let v = serde_json::json!({
        "source": "builtin",
        "applications": [{
            "app_key": format!("sproutyard.{}", game.name),
            "launch_type": "binary",
            "binary_path_windows": bin,
            "arguments": "",
            "strings": { "en_us": { "name": title, "description": title } },
        }],
    });
    serde_json::to_string_pretty(&v).unwrap_or_default() + "\n"
}

/// The player-facing README of a package.
pub(crate) fn readme(game: &Game, target: &Target, bin: &str) -> String {
    let title = game.settings.title.clone().unwrap_or_else(|| game.name.clone());
    let mut s = format!(
        "{title}\n\nMade with the Sproutyard engine. Package target: {} ({}).\n\n",
        target.name, target.summary
    );
    if target.server {
        s += &format!(
            "Serve: run ./{bin} (it reads server.json beside it), or `./{bin} serve <config>`.\n\
             server.json: scene, bind (default 0.0.0.0:27015, a UDP port to open), players to wait for,\n\
             optional max_ticks, tick_us, timeout_s, status_every_s. It prints one JSON status line every\n\
             status_every_s seconds and stops cleanly on Ctrl-C or SIGTERM. Players join with the same game\n\
             package: `./<game> netplay join --host <address>`. It opens no GPU, window, audio or headset device.\n"
        );
        return s;
    }
    match target.name {
        "windows-x64" => s += &format!("Play: double-click {bin}.\n"),
        _ => s += &format!("Play: run ./{bin} (or double-click it in a file manager).\n"),
    }
    s += "Needs a GPU with Vulkan (Linux), or DirectX 12 or Vulkan (Windows).\n\
          Escape closes the game. F5 saves, F9 loads; saves are kept in %APPDATA% (Windows) or\n\
          ~/.local/share (Linux), in a folder named after the game.\n\n";
    if crate::is_vr(game) {
        s += "VR: with an OpenXR runtime active (SteamVR, Monado) and a headset on, the game starts\n\
              in the headset; otherwise it opens in a window.\n";
        if target.name == "windows-x64" {
            s += &format!(
                "To start it from inside the headset with the controllers (no keyboard): add {name}.vrmanifest\n\
                 to SteamVR's application list (SteamVR launches it from its dashboard Library).\n",
                name = game.name
            );
        }
        s += "\n";
    }
    match target.name {
        "steamdeck" => {
            s += &format!(
                "Steam Deck\n\
                 - As a non-Steam game: copy this folder to the Deck, add {bin} with \"Add a Non-Steam Game\" in desktop mode.\n\
                 - Through the SteamOS Devkit Client: Start Command `{bin}`, Runtime \"Steam Linux Runtime 3.0 (sniper)\".\n\
                 - On Steam: Linux depot with this folder, launch option `{bin}`, Linux Runtime \"Steam Linux Runtime 3.0 (sniper)\".\n\
                 - Controls: the game reads gamepads; for keyboard-and-mouse games pick the Steam Input template \"Keyboard (WASD) and Mouse\".\n"
            )
        }
        "steam-frame" => {
            s += &format!(
                "Steam Frame (Linux ARM64)\n\
                 - Through the SteamOS Devkit Client: Title Upload with this folder, Start Command `{bin}`, Runtime \"Steam Linux Runtime 3.0 ARM64 (sniper)\".\n\
                 - VR games start in the headset through OpenXR; other games run as a flat window.\n\
                 - Flat games read gamepads (or a Steam Input keyboard-and-mouse layout); VR games read the controllers through OpenXR.\n"
            )
        }
        _ => {}
    }
    s += "\nCredits: see CREDITS.txt. Licenses: see the licenses folder.\n";
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn vr_manifest_names_the_executable_beside_it() {
        let game = Game {
            name: "demo".into(),
            version: None,
            settings: crate::GameSettings::default(),
            rust_package: None,
            files: Vec::new(),
            left_out: Vec::new(),
            entry: "scenes/main.scene.json".into(),
            features: vec!["xr".into()],
            vr: true,
            variant: None,
        };
        let v: serde_json::Value = serde_json::from_str(&vr_manifest(&game, "demo.exe")).expect("valid json");
        let app = &v["applications"][0];
        assert_eq!(app["app_key"], "sproutyard.demo");
        assert_eq!(app["launch_type"], "binary");
        assert_eq!(app["binary_path_windows"], "demo.exe");
        assert_eq!(app["strings"]["en_us"]["name"], "demo");
    }

    #[test]
    fn globs_match_parts_and_any_depth() {
        assert!(glob_match("tests/**", "tests/a/b.json"));
        assert!(glob_match(
            "**/*.recipe.json",
            "assets/generated/hero.recipe.json"
        ));
        assert!(glob_match("**/*.recipe.json", "x.recipe.json"));
        assert!(!glob_match("*.json", "scenes/main.scene.json"));
        assert!(glob_match("scenes/*.json", "scenes/main.scene.json"));
        assert!(glob_match("**/.*", "assets/.cache"));
        assert!(!glob_match("**/.*", "assets/hero.glb"));
        assert!(glob_match("a?c", "abc"));
    }

    /// Prefab files ship with the game, and so do the assets only a prefab names (decision
    /// 0346: what `PrefabSet` lists must be there at run time).
    #[test]
    fn prefab_files_and_the_assets_they_name_are_shipped() {
        let d = std::env::temp_dir().join(format!("sproutyard-package-prefab-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        for (f, text) in [
            (
                "scenes/main.scene.json",
                r#"{"resources":{"PrefabSet":{"files":["../prefabs/tree.prefab.json"]}}}"#,
            ),
            (
                "prefabs/tree.prefab.json",
                r#"{"entities":[{"components":{"Model":{"asset":"../assets/tree.glb"}}}]}"#,
            ),
            ("assets/tree.glb", "glb"),
            ("assets/unused.glb", "glb"),
        ] {
            let p = d.join(f);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, text).unwrap();
        }
        let mut files = runtime_files(&d, &[], false).unwrap();
        assert!(files.contains(&"prefabs/tree.prefab.json".to_string()));
        let gone = drop_unreferenced(&d, &mut files);
        assert_eq!(gone, ["assets/unused.glb"]);
        assert!(files.contains(&"assets/tree.glb".to_string()));
        let _ = std::fs::remove_dir_all(&d);
    }

    /// The project's own notes stay home: the brief (the person's prompt), agent notes and
    /// the generation records with prompts and costs. CREDITS.txt carries the credit.
    #[test]
    fn private_notes_are_left_out() {
        let tmp = engine_host::temp_dir("package-notes").expect("temp dir");
        let d = tmp.path();
        for f in [
            "scenes/main.scene.json",
            "brief.json",
            "AGENTS.md",
            "CLAUDE.md",
            "docs/ai/STATE.md",
            "assets/hero.png",
            "assets/hero.provenance.json",
        ] {
            let p = d.join(f);
            std::fs::create_dir_all(p.parent().expect("parent")).expect("mkdir");
            std::fs::write(p, "{}").expect("write");
        }
        let files = runtime_files(d, &[], false).expect("files");
        assert_eq!(files, ["assets/hero.png", "scenes/main.scene.json"]);
    }

    /// `package.exclude` leaves out a link, as the error about links says (decision 0886).
    #[cfg(unix)]
    #[test]
    fn an_excluded_link_or_folder_of_links_is_not_refused() {
        let tmp = engine_host::temp_dir("package-links").expect("temp dir");
        let d = tmp.path();
        std::fs::create_dir_all(d.join("scenes")).expect("mkdir");
        std::fs::create_dir_all(d.join("node_modules/.bin")).expect("mkdir");
        std::fs::write(d.join("scenes/main.scene.json"), "{}").expect("write");
        std::os::unix::fs::symlink("../x", d.join("node_modules/tool")).expect("link");
        std::os::unix::fs::symlink("main.scene.json", d.join("scenes/alias.json")).expect("link");
        assert!(
            runtime_files(d, &[], false).is_err(),
            "a link that is not excluded is refused"
        );
        let extra = ["node_modules/**".to_string(), "scenes/alias.json".to_string()];
        let files = runtime_files(d, &extra, false).expect("files");
        assert_eq!(files, ["scenes/main.scene.json"]);
    }
}
