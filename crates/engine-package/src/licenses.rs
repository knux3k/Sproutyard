//! The licenses folder of a package: the engine's two licenses and every linked Rust crate
//! with its license and license files (from `cargo metadata`, for the target's platform and
//! the features the binary is built with). Identical license texts are written once.

use crate::{Errors, Game, Options, Target, build_error, io, toolchain};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::path::Path;
use std::process::Command;

/// Notices no crate's folder has at its top (decision 0981): C code inside a crate (QuickJS,
/// the web build's C library), crates published without their license text, and the Rust
/// standard library, which `cargo metadata` does not list. Every package gets all of them.
const BUNDLED: &str = include_str!("../notices/BUNDLED.txt");

/// Returns how many third-party crates were listed.
pub(crate) fn write(opts: &Options, game: &Game, target: &Target, dir: &Path) -> Result<usize, Errors> {
    let manifest = game.rust_package.as_ref().map(|_| opts.game.join("Cargo.toml"));
    let engine = if target.is_web() {
        "engine-web"
    } else if target.is_android() {
        "engine-android"
    } else {
        "engine-cli"
    };
    let root_name = game.rust_package.as_deref().unwrap_or(engine);
    write_for(
        &opts.workspace,
        manifest.as_deref(),
        root_name,
        target.triple,
        "Rust crates linked into this game's binary",
        dir,
    )
}

/// Writes `sproutyard-LICENSE-MIT`, `sproutyard-LICENSE-APACHE` and `THIRD-PARTY.txt` into
/// `dir` for the binary built from package `root_name` for `triple`. `manifest` points at a
/// game's own `Cargo.toml`; `None` uses the engine workspace. `heading` starts the list. The
/// release workflow calls this for the `sproutyard` binary itself (decision 0141), through
/// the example `engine_licenses`. Returns how many third-party crates were listed.
pub fn write_for(
    workspace: &Path,
    manifest: Option<&Path>,
    root_name: &str,
    triple: &str,
    heading: &str,
    dir: &Path,
) -> Result<usize, Errors> {
    std::fs::create_dir_all(dir).map_err(|e| io(dir, e))?;
    for name in ["LICENSE-MIT", "LICENSE-APACHE"] {
        let from = workspace.join(name);
        if from.is_file() {
            std::fs::copy(&from, dir.join(format!("sproutyard-{name}"))).map_err(|e| io(&from, e))?;
        }
    }
    let mut cmd = Command::new("cargo");
    cmd.current_dir(workspace).args([
        "metadata",
        "--locked",
        "--format-version",
        "1",
        "--filter-platform",
        triple,
    ]);
    // Features unify across the workspace in `cargo metadata`, so the list can name a few
    // crates the binary leaves out: more attribution than needed, never less.
    if let Some(manifest) = manifest {
        cmd.arg("--manifest-path").arg(manifest);
    }
    let out = engine_host::output(cmd).map_err(|e| toolchain(format!("cannot run cargo: {e}")))?;
    if !out.status.success() {
        return Err(build_error("cargo metadata", &out.stderr));
    }
    let meta: Value = serde_json::from_slice(&out.stdout).unwrap_or(Value::Null);
    let packages: BTreeMap<&str, &Value> = meta["packages"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|p| Some((p["id"].as_str()?, p)))
        .collect();
    let nodes: BTreeMap<&str, &Value> = meta["resolve"]["nodes"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|n| Some((n["id"].as_str()?, n)))
        .collect();
    let Some(root) = packages
        .iter()
        .find(|(_, p)| p["name"] == root_name && p["source"].is_null())
        .map(|(id, _)| *id)
    else {
        return Err(toolchain(format!("cargo metadata did not list `{root_name}`")));
    };
    // Walk normal and build dependencies (not dev) from the root.
    let mut seen = BTreeSet::new();
    let mut todo = vec![root];
    while let Some(id) = todo.pop() {
        if !seen.insert(id) {
            continue;
        }
        let Some(node) = nodes.get(id) else { continue };
        for dep in node["deps"].as_array().into_iter().flatten() {
            let runtime = dep["dep_kinds"]
                .as_array()
                .into_iter()
                .flatten()
                .any(|k| k["kind"].is_null() || k["kind"] == "build");
            if runtime && let Some(d) = dep["pkg"].as_str() {
                todo.push(d);
            }
        }
    }
    let mut list = format!(
        "{heading}, with their licenses.\n\
         License texts follow the list; identical texts appear once.\n\n"
    );
    let mut texts: BTreeMap<String, (String, Vec<String>)> = BTreeMap::new();
    let mut count = 0;
    // The two fonts the assets crate embeds (decision 0520): their licence goes beside the
    // engine's own, since they are compiled into every binary that draws text.
    let mut fonts: Option<std::path::PathBuf> = None;
    for id in &seen {
        let Some(p) = packages.get(id) else { continue };
        if p["name"] == "engine-assets" {
            fonts = p["manifest_path"]
                .as_str()
                .and_then(|m| Path::new(m).parent())
                .map(|d| d.join("fonts").join("LICENSE-fonts.txt"))
                .filter(|f| f.is_file());
        }
        if p["source"].is_null() {
            // The engine's own crates are covered by the sproutyard license files. Code one of
            // them took from another project keeps that project's notice beside it, named
            // `LICENSE-<kind>.<project>` (engine-step from stepmesh, decision 0790).
            vendored(p, &mut list, &mut texts);
            continue;
        }
        count += 1;
        let name = p["name"].as_str().unwrap_or("?");
        let version = p["version"].as_str().unwrap_or("?");
        let license = p["license"].as_str().unwrap_or("see license file");
        let _ = writeln!(list, "{name} {version}: {license}");
        let Some(manifest) = p["manifest_path"].as_str() else {
            continue;
        };
        let Some(crate_dir) = Path::new(manifest).parent() else {
            continue;
        };
        let Ok(entries) = std::fs::read_dir(crate_dir) else {
            continue;
        };
        let mut found: Vec<_> = entries
            .flatten()
            .filter(|e| {
                let n = e.file_name().to_string_lossy().to_ascii_uppercase();
                (n.starts_with("LICENSE")
                    || n.starts_with("LICENCE")
                    || n.starts_with("COPYING")
                    || n.starts_with("NOTICE"))
                    && e.file_type().is_ok_and(|t| t.is_file())
            })
            .map(|e| e.path())
            .collect();
        found.sort();
        for f in found {
            let Ok(text) = std::fs::read_to_string(&f) else {
                continue;
            };
            let key: String = Sha256::digest(text.trim().as_bytes())
                .iter()
                .map(|b| format!("{b:02x}"))
                .collect();
            let label = format!(
                "{name} {version} ({})",
                f.file_name().unwrap_or_default().to_string_lossy()
            );
            texts
                .entry(key)
                .or_insert_with(|| (text, Vec::new()))
                .1
                .push(label);
        }
    }
    if let Some(from) = &fonts {
        std::fs::copy(from, dir.join("fonts-LICENSE.txt")).map_err(|e| io(from, e))?;
        list.push_str(
            "\nFonts embedded by engine-assets (builtin:sans, a subset of Inter; builtin:mono, a \
             subset of JetBrains Mono): OFL-1.1, see fonts-LICENSE.txt\n",
        );
    }
    for (text, users) in texts.values() {
        let _ = write!(
            list,
            "\n{}\nUsed by: {}\n{}\n\n{}\n",
            "=".repeat(72),
            users.join(", "),
            "-".repeat(72),
            text.trim_end()
        );
    }
    list.push('\n');
    list.push_str(BUNDLED);
    let path = dir.join("THIRD-PARTY.txt");
    std::fs::write(&path, list).map_err(|e| io(&path, e))?;
    Ok(count)
}

/// Adds the notices of code a workspace crate took from another project: files named
/// `LICENSE-<kind>.<project>` in the crate's folder.
fn vendored(p: &Value, list: &mut String, texts: &mut BTreeMap<String, (String, Vec<String>)>) {
    let Some(dir) = p["manifest_path"].as_str().and_then(|m| Path::new(m).parent()) else {
        return;
    };
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    let mut found: Vec<_> = entries
        .flatten()
        .map(|e| e.path())
        .filter(|f| {
            f.is_file()
                && f.file_name()
                    .and_then(|n| n.to_str())
                    .is_some_and(|n| n.starts_with("LICENSE-") && n.contains('.'))
        })
        .collect();
    found.sort();
    let name = p["name"].as_str().unwrap_or("?");
    let mut projects = BTreeSet::new();
    for f in found {
        let Some(file) = f.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        let Some((_, project)) = file.split_once('.') else {
            continue;
        };
        let Ok(text) = std::fs::read_to_string(&f) else {
            continue;
        };
        projects.insert(project.to_string());
        let key: String = Sha256::digest(text.trim().as_bytes())
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
        texts
            .entry(key)
            .or_insert_with(|| (text, Vec::new()))
            .1
            .push(format!("{project}, in {name} ({file})"));
    }
    for project in projects {
        let _ = writeln!(
            list,
            "{project}: code in the engine's {name} crate, see its license below"
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The embedded fonts' licence lands in every package whose binary links the assets crate
    /// (decision 0520).
    #[test]
    fn packaged_licences_carry_the_font_licence() {
        let workspace = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let dir = engine_host::temp_dir("font-licence").unwrap();
        let triple = if cfg!(windows) {
            "x86_64-pc-windows-msvc"
        } else {
            "x86_64-unknown-linux-gnu"
        };
        write_for(&workspace, None, "engine-cli", triple, "Crates", dir.path()).unwrap();
        let text = std::fs::read_to_string(dir.path().join("fonts-LICENSE.txt")).unwrap();
        assert!(text.contains("SIL OPEN FONT LICENSE") && text.contains("Inter"));
        let list = std::fs::read_to_string(dir.path().join("THIRD-PARTY.txt")).unwrap();
        assert!(list.contains("fonts-LICENSE.txt"));
        // C code inside a crate, and the standard library (decision 0981).
        for holder in [
            "Fabrice Bellard",
            "Rich Felker",
            "The Rust Project Developers (see",
        ] {
            assert!(list.contains(holder), "{holder}");
        }
        // Code taken into a workspace crate keeps its project's notice (decision 0790).
        assert!(
            list.contains("stepmesh: code in the engine's engine-step crate"),
            "{list:.400}"
        );
        assert!(list.contains("stepmesh, in engine-step (LICENSE-MIT.stepmesh)"));
    }
}
