//! A packaged game's files in one pack (decisions 0558 and 0560, roadmap package AST-12).
//!
//! By default `package_build` puts the game's runtime files and the results prepared from them
//! (decision 0559) into `game.pack` beside the binary, and names it in `game.package.json`;
//! the binary mounts it before anything loads. A few files stay loose because something
//! outside the game's loaders opens them by path: the game manifest, a server's config,
//! the icon and splash, and native libraries the operating system loads. `--loose` keeps
//! today's layout: every file loose and no pack.

use crate::{Errors, Game, io};
use engine_core::Diagnostic;
use std::path::Path;

/// The pack's file name beside the binary, and the manifest key that names it.
pub const PACK_FILE: &str = "game.pack";

/// A result prepared at build time for the pack: stored as `<what>/<key>` (decision 0559).
#[derive(Debug, Clone, PartialEq)]
pub struct Prepared {
    pub what: String,
    pub key: String,
    pub bytes: Vec<u8>,
}

/// What a pack holds, for the build's report.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, serde::Serialize, schemars::JsonSchema)]
pub struct PackStats {
    /// Game files in the pack.
    pub files: usize,
    /// Prepared results in the pack.
    pub prepared: usize,
    /// Distinct blobs (equal files share one).
    pub blobs: usize,
    /// Size of the pack file.
    pub bytes: u64,
}

/// Whether a game file also stays loose beside the pack: opened by path outside the loaders.
pub fn stays_loose(game: &Game, file: &str) -> bool {
    let lower = file.to_ascii_lowercase();
    let native = [".dll", ".so", ".dylib"].iter().any(|x| lower.ends_with(x)) || lower.contains(".so.");
    native
        || file == "marionette.json"
        || file == crate::SERVER_CONFIG
        // Mods shipped with the game are found by looking in the folder, as a player's are.
        || file.starts_with("mods/")
        || game.settings.icon.as_deref() == Some(file)
        || game.settings.splash.as_deref() == Some(file)
}

/// Writes `game.pack` in `dir` from the game's files in `from` and the prepared results.
/// Prepared GPU blocks ([`crate::BLOCK_FORMATS`]) go in only in the formats of `blocks`, the
/// target's ([`crate::Target::blocks`]): a phone pack holds no BC7, a desktop one no ASTC.
pub fn write(
    from: &Path,
    game: &Game,
    prepared: &[Prepared],
    blocks: &[&str],
    dir: &Path,
) -> Result<PackStats, Errors> {
    let mut w = engine_host::pack::Writer::new();
    for f in &game.files {
        let bytes = std::fs::read(from.join(f)).map_err(|e| io(&from.join(f), e))?;
        w.file(f, bytes).map_err(|e| pack_error(f, &e))?;
    }
    let wanted =
        |p: &&Prepared| !crate::BLOCK_FORMATS.contains(&p.what.as_str()) || blocks.contains(&p.what.as_str());
    for p in prepared.iter().filter(wanted) {
        // Cloned: the same list goes into the pack of every target of one build.
        w.prepared(&p.what, &p.key, p.bytes.clone())
            .map_err(|e| pack_error(&p.key, &e))?;
    }
    let path = dir.join(PACK_FILE);
    let bytes = w.write(&path, true).map_err(|e| io(&path, e))?;
    let pack = engine_host::pack::Pack::open(&path).map_err(|e| io(&path, e))?;
    Ok(PackStats {
        files: game.files.len(),
        prepared: pack
            .entries()
            .iter()
            .filter(|e| e.kind == engine_host::pack::Kind::Prepared)
            .count(),
        blobs: pack.blobs().len(),
        bytes,
    })
}

fn pack_error(name: &str, e: &std::io::Error) -> Errors {
    Diagnostic::error(crate::codes::PACK, format!("cannot pack `{name}`: {e}"))
        .fix("rename the file to a relative path with `/` between parts, or build with --loose")
        .into()
}
