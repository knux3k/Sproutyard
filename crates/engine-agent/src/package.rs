//! Packaging operations (decision 0140): list package targets and what this machine can build,
//! and build a game into a folder and zip per target (`engine-package`).

use crate::{Agent, Op, op};
use engine_core::Errors;
use engine_package as pkg;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

pub(crate) fn ops() -> Vec<Op> {
    vec![
        op(
            "package_targets",
            "List package targets (windows-x64, linux-x64, steamdeck, steam-frame, server-linux-x64) and whether this \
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
             a zip. The binary plays the entry scene when started with no arguments. Takes minutes.",
            true,
            build,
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
    /// With `game`: assets `CREDITS.txt` would name, each by its license record.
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
    let mut seen: Vec<(String, &'static str)> = Vec::new();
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
                // The message names the target; compare without it.
                let key = format!("{}|{}", t.triple, text.replace(t.name, ""));
                match seen.iter().find(|(k, _)| *k == key) {
                    Some((_, first)) => format!("as `{first}`"),
                    None => {
                        seen.push((key, t.name));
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
    /// A build variant from `package.variants` (SHP-6): its entry scene, excludes and constant;
    /// the package folder is named `<game>-<target>-<variant>`.
    #[serde(default)]
    pub variant: Option<String>,
    /// Debug build instead of release (faster to build, slow to play).
    #[serde(default)]
    pub debug: bool,
    /// Link-time sysroots by architecture (`x86_64`, `aarch64`) for zigbuild builds (default:
    /// SPROUTYARD_SYSROOT_X86_64 / SPROUTYARD_SYSROOT_AARCH64; scripts/package-sysroots.sh makes them).
    #[serde(default)]
    pub sysroots: std::collections::BTreeMap<String, String>,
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
    let opts = pkg::Options {
        workspace: agent.root().to_path_buf(),
        game: agent.resolve(&input.game)?,
        out: agent.resolve(&input.out)?,
        targets: pkg::targets(&names)?,
        release: !input.debug,
        archive: input.archive,
        smoke: input.smoke,
        variant: input.variant,
        sysroots: input
            .sysroots
            .into_iter()
            .map(|(k, v)| (k, PathBuf::from(v)))
            .collect(),
    };
    // Progress and cancel between targets (decision 0668); a target's own cargo build runs
    // to its end once started.
    let packages = pkg::package_with(&opts, |i, n, name| {
        agent.step(i as u64, n as u64, || format!("building {name}").into())
    })?;
    Ok(BuildOutput { packages })
}
