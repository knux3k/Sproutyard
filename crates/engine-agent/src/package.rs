//! Packaging operations (decision 0140): list package targets and what this machine can build,
//! and build a game into a folder and zip per target (`engine-package`). A package holds its
//! game's files in one pack with results prepared from them (decisions 0558 to 0560), which
//! `package_pack_check` reads back.

use crate::{Agent, Op, op};
use engine_core::Errors;
use engine_package as pkg;
use engine_render::assets::compress::Codec;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

pub(crate) fn ops() -> Vec<Op> {
    vec![
        op(
            "package_targets",
            "List package targets (windows-x64, linux-x64, steamdeck, steam-frame, server-linux-x64, web) and whether this \
             machine can build each; with `game`, also the files a package of it would hold and \
             any asset without a license record (`unlicensed`), which package_build refuses.",
            false,
            targets,
        ),
        op(
            "package_build",
            "Package a game: build its binary for each target (release, glibc 2.31 floor on Linux), copy \
             its runtime files, licenses, credits (CREDITS.txt from every asset's license record; an \
             asset without one refuses the build) and a game.package.json, then write <out>/<game>-<target>/ and \
             a zip. Game files go into one checked game.pack with prepared textures, mesh levels and \
             stripped scripts, after every scene validates (`loose` keeps them as loose files). The binary \
             plays the entry scene when started with no arguments. Takes minutes.",
            true,
            build,
        ),
        op(
            "package_pack_check",
            "Check a pack file (game.pack, or a package folder holding one): its counts and size, and \
             every blob read back against its SHA-256. Lists at most 20 damaged entries.",
            false,
            pack_check,
        ),
    ]
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct TargetsInput {
    /// Game folder (holds marionette.json), relative to the project root.
    #[serde(default)]
    pub game: Option<String>,
}

#[derive(Serialize, JsonSchema)]
pub struct TargetRow {
    pub name: &'static str,
    pub triple: &'static str,
    pub summary: &'static str,
    /// `cargo`, `zigbuild`, or null when this machine cannot build it.
    pub builder: Option<pkg::Builder>,
    /// Why not, and the fix.
    pub missing: Option<String>,
}

#[derive(Serialize, JsonSchema)]
pub struct TargetsOutput {
    pub host: &'static str,
    pub targets: Vec<TargetRow>,
    /// With `game`: what a package would hold.
    pub game: Option<pkg::Game>,
    /// With `game`: number of assets `CREDITS.txt` names.
    pub credited: Option<usize>,
    /// With `game`: assets with no license record, as `path: why`; `package_build` refuses
    /// the game until this is empty (decision 0621).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub unlicensed: Vec<String>,
}

fn targets(agent: &mut Agent, input: TargetsInput) -> Result<TargetsOutput, Errors> {
    let (game, credits) = match &input.game {
        Some(g) => {
            let dir = agent.resolve(g)?;
            let game = pkg::read_game(&dir)?;
            let credits = pkg::credits::collect(&dir, &game.files);
            (Some(game), Some(credits))
        }
        None => (None, None),
    };
    // Targets with one triple fail for one reason: the first row says it, the others point at it
    // (keeps the listing under the 2 KB read budget as targets are added).
    let mut seen: Vec<(&pkg::Target, String)> = Vec::new();
    let targets = pkg::TARGETS
        .iter()
        .map(|t| {
            let r = pkg::can_build(t);
            let missing = r.as_ref().err().map(|e| {
                let text =
                    e.0.iter()
                        .map(|d| format!("{} Fix: {}", d.message, d.fix.clone().unwrap_or_default()))
                        .collect::<Vec<_>>()
                        .join("; ");
                // A message may name its own target; compare as if it named the first row's.
                let first = seen.iter().find(|(f, first_text)| {
                    f.triple == t.triple && text.replace(t.name, f.name) == *first_text
                });
                match first {
                    Some((f, _)) => format!("as `{}`", f.name),
                    None => {
                        // Two owners: this row prints the text, `seen` compares later rows with it.
                        seen.push((t, text.clone()));
                        text
                    }
                }
            });
            TargetRow {
                name: t.name,
                triple: t.triple,
                summary: t.summary,
                missing,
                builder: r.ok(),
            }
        })
        .collect();
    Ok(TargetsOutput {
        host: pkg::host_triple(),
        targets,
        game,
        credited: credits.as_ref().map(|c| c.assets.len()),
        unlicensed: credits.map(|c| c.missing).unwrap_or_default(),
    })
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct BuildInput {
    /// Game folder (holds marionette.json), relative to the project root.
    pub game: String,
    /// Targets, or `["all"]` for every target this machine can build. Default: this machine's own.
    #[serde(default)]
    pub targets: Vec<String>,
    /// Output folder, relative to the project root.
    #[serde(default = "default_out")]
    pub out: String,
    /// Write a zip next to each folder (default true).
    #[serde(default = "yes")]
    pub archive: bool,
    /// Run the packaged binary headless for a few ticks when this machine can (default true).
    #[serde(default = "yes")]
    pub smoke: bool,
    /// A key of `package.variants`.
    #[serde(default)]
    pub variant: Option<String>,
    /// Debug build instead of release (faster to build, slow to play).
    #[serde(default)]
    pub debug: bool,
    /// Link-time sysroots by architecture (`x86_64`, `aarch64`) for zigbuild builds (default:
    /// SPROUTYARD_SYSROOT_X86_64 / SPROUTYARD_SYSROOT_AARCH64; scripts/package-sysroots.sh makes them).
    #[serde(default)]
    pub sysroots: std::collections::BTreeMap<String, String>,
    /// Keep every runtime file loose, with no pack and nothing prepared (as before 0560).
    #[serde(default)]
    pub loose: bool,
}

fn default_out() -> String {
    "dist".into()
}

fn yes() -> bool {
    true
}

#[derive(Serialize, JsonSchema)]
pub struct BuildOutput {
    pub packages: Vec<pkg::Built>,
}

fn build(agent: &mut Agent, input: BuildInput) -> Result<BuildOutput, Errors> {
    let names = if input.targets.is_empty() {
        let host = pkg::host_triple();
        let own = pkg::TARGETS
            .iter()
            .find(|t| t.triple == host)
            .map(|t| t.name)
            .unwrap_or("linux-x64");
        vec![own.to_string()]
    } else {
        input.targets.clone()
    };
    let game_dir = agent.resolve(&input.game)?;
    let targets = pkg::targets(&names)?;
    let prepared = if input.loose {
        Vec::new()
    } else {
        let game = pkg::read_game_as(&game_dir, input.variant.as_deref())?;
        validate_scenes(agent, &game_dir, &game.files)?;
        prepare(&game_dir, &game.files, &codecs_for(&targets))?
    };
    let opts = pkg::Options {
        workspace: agent.root().to_path_buf(),
        game: game_dir,
        out: agent.resolve(&input.out)?,
        targets,
        release: !input.debug,
        archive: input.archive,
        smoke: input.smoke,
        variant: input.variant,
        sysroots: input
            .sysroots
            .into_iter()
            .map(|(k, v)| (k, PathBuf::from(v)))
            .collect(),
        loose: input.loose,
        prepared,
    };
    // Progress and cancel between targets (decision 0668); a target's own cargo build runs
    // to its end once started.
    let packages = pkg::package_with(&opts, |i, n, name| {
        agent.step(i as u64, n as u64, || format!("building {name}").into())
    })?;
    Ok(BuildOutput { packages })
}

/// Every scene of a packed game must load (decision 0560): a broken scene is found at build
/// time, not by a player. The first errors refuse the build.
fn validate_scenes(agent: &mut Agent, dir: &std::path::Path, files: &[String]) -> Result<(), Errors> {
    let mut problems = Errors(Vec::new());
    for f in files.iter().filter(|f| f.ends_with(".scene.json")) {
        if let Err(e) = crate::project::check_scene(agent, &dir.join(f), f) {
            problems.0.extend(e.0.into_iter().take(4));
        }
        if problems.0.len() >= 8 {
            break;
        }
    }
    if problems.0.is_empty() {
        Ok(())
    } else {
        Err(problems)
    }
}

/// The texture block codecs the packs of `targets` hold (decision 0593): each target's
/// [`pkg::Target::blocks`], once.
pub fn codecs_for(targets: &[pkg::Target]) -> Vec<Codec> {
    Codec::ALL
        .iter()
        .copied()
        .filter(|c| targets.iter().any(|t| t.blocks().contains(&c.prepared_name())))
        .collect()
}

/// Results prepared from a game's files for its pack (decision 0559): for each STEP model, its
/// converted blob (decision 0793); for each model, its
/// meshes' vertex-cache order and reduced levels, its textures' mip chains and GPU blocks in
/// each of `codecs`; for each script, its JavaScript. Made by the same functions the loaders
/// call, so a packed game draws and runs exactly as a loose one.
pub fn prepare(
    dir: &std::path::Path,
    files: &[String],
    codecs: &[Codec],
) -> Result<Vec<pkg::pack::Prepared>, Errors> {
    let mut out = Vec::new();
    for f in files {
        let lower = f.to_ascii_lowercase();
        let step = engine_assets::step_cache::is_step(std::path::Path::new(&lower));
        // A STEP model's converted blob (decision 0793): the packaged binary has no reader.
        if step {
            let (key, bytes) =
                engine_assets::step_cache::prepare(&dir.join(f)).map_err(|e| pack_error(f, &e))?;
            out.push(pkg::pack::Prepared {
                what: engine_assets::step_cache::PREPARED.to_string(),
                key,
                bytes,
            });
        }
        if step || lower.ends_with(".glb") || lower.ends_with(".gltf") {
            let made =
                engine_render::prepared::prepare_model_for(f, dir, codecs).map_err(|e| pack_error(f, &e))?;
            out.extend(made.into_iter().map(|p| pkg::pack::Prepared {
                what: p.what.to_string(),
                key: p.key,
                bytes: p.bytes,
            }));
        }
        #[cfg(feature = "script")]
        if lower.ends_with(".ts") {
            let source = std::fs::read_to_string(dir.join(f)).map_err(|e| pack_error(f, &e.to_string()))?;
            let (key, bytes) =
                engine_script::strip::prepare(&source, f).map_err(|e| pack_error(f, &e.message))?;
            out.push(pkg::pack::Prepared {
                what: engine_script::strip::PREPARED.to_string(),
                key,
                bytes,
            });
        }
    }
    Ok(out)
}

fn pack_error(file: &str, why: &str) -> Errors {
    engine_core::Diagnostic::error(pkg::codes::PACK, format!("cannot prepare `{file}`: {why}"))
        .file(file.to_string())
        .fix("fix the file so it loads, or build with `loose` to skip packing")
        .into()
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PackCheckInput {
    /// A pack file, or a package folder holding game.pack, relative to the project root.
    pub pack: String,
}

#[derive(Serialize, JsonSchema)]
pub struct PackCheckOutput {
    pub files: usize,
    pub prepared: usize,
    pub blobs: usize,
    pub bytes: u64,
    /// True when every blob reads back and matches its SHA-256.
    pub ok: bool,
    /// Damaged entries with why, at most 20.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub damaged: Vec<String>,
}

fn pack_check(agent: &mut Agent, input: PackCheckInput) -> Result<PackCheckOutput, Errors> {
    let mut path = agent.resolve(&input.pack)?;
    if path.is_dir() {
        path = path.join(pkg::pack::PACK_FILE);
    }
    let shown = input.pack.clone();
    let open = |e: std::io::Error| -> Errors {
        engine_core::Diagnostic::error(pkg::codes::PACK, format!("{shown}: {e}"))
            .file(shown.clone())
            .fix("build the package again; a damaged pack is never repaired in place")
            .into()
    };
    let bytes = std::fs::metadata(&path).map_err(open)?.len();
    let pack = engine_host::pack::Pack::open(&path).map_err(open)?;
    let prepared = pack
        .entries()
        .iter()
        .filter(|e| e.kind == engine_host::pack::Kind::Prepared)
        .count();
    let mut damaged = pack.check();
    let ok = damaged.is_empty();
    damaged.truncate(20);
    Ok(PackCheckOutput {
        files: pack.entries().len() - prepared,
        prepared,
        blobs: pack.blobs().len(),
        bytes,
        ok,
        damaged,
    })
}
