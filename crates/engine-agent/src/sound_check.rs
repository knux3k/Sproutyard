//! `audio_check` (decision 0502): a sound file, or every sound file under a folder, measured as
//! numbers, so an agent finds a clipped file, a loop that clicks or a track that is far too
//! quiet without listening. The measuring is `engine_audio::check_sound`; this file reads
//! files through the game file layer and bounds the answer.

use crate::{Agent, Op, codes, op};
use engine_audio::check_sound;
use engine_core::{Diagnostic, Errors};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

/// Files one call reads at most, so a huge folder cannot stall an agent.
const MAX_FILES: usize = 200;
/// Largest file read (bytes); a longer one is reported, not decoded.
const MAX_BYTES: u64 = 64 * 1024 * 1024;
/// Folder depth searched below the path given.
const MAX_DEPTH: usize = 4;
const EXTENSIONS: [&str; 5] = ["wav", "ogg", "flac", "mp3", "oga"];

pub(crate) fn ops() -> Vec<Op> {
    vec![op(
        "audio_check",
        "Measure a sound file (WAV, OGG, FLAC, MP3) or every one under a folder: peak and clipped \
         samples, integrated loudness (LUFS, BS.1770), silence at the ends, the jump where a loop \
         meets itself, sample rate, and a suggested gain in dB toward `target_lufs` that keeps \
         the peak under -1 dBFS. `flags` name problems: clipped, peak_hot, silent, silence_lead, \
         silence_tail, and with `looping` loop_click and short_loop. Files with flags come first; \
         paged by `limit`.",
        false,
        check,
    )]
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CheckInput {
    /// A file or folder, relative to the project.
    pub path: String,
    /// The sound repeats (music bed, ambience): a click at its seam is a problem.
    pub looping: Option<bool>,
    /// Loudness the suggested gain aims at, LUFS (default -16).
    pub target_lufs: Option<f64>,
    /// Files listed, flagged ones first (default 8, at most 50).
    pub limit: Option<usize>,
}

#[derive(Serialize, JsonSchema)]
pub struct Checked {
    /// Path relative to the project.
    pub file: String,
    /// `None` when the file could not be decoded (see `error`).
    #[serde(flatten)]
    pub numbers: Option<serde_json::Value>,
    pub error: Option<String>,
}

#[derive(Serialize, JsonSchema)]
pub struct CheckOutput {
    pub files: Vec<Checked>,
    /// Sound files found, and how many of them have a flag or an error.
    pub found: usize,
    pub flagged: usize,
    /// Files found beyond `limit` and not listed.
    pub more: usize,
    /// True when the folder had more than the files one call reads.
    pub truncated: bool,
}

fn bad(code: &'static str, msg: String) -> Errors {
    Diagnostic::error(code, msg).into()
}

/// Sound files under `dir`, sorted by path, down to [`MAX_DEPTH`] and [`MAX_FILES`].
fn collect(dir: &Path, depth: usize, out: &mut Vec<PathBuf>) -> bool {
    let Ok(read) = std::fs::read_dir(dir) else {
        return false;
    };
    let mut entries: Vec<PathBuf> = read.filter_map(|e| e.ok().map(|e| e.path())).collect();
    entries.sort();
    for p in entries {
        if p.is_dir() {
            if depth < MAX_DEPTH && collect(&p, depth + 1, out) {
                return true;
            }
        } else if p
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| EXTENSIONS.contains(&e.to_ascii_lowercase().as_str()))
        {
            if out.len() >= MAX_FILES {
                return true;
            }
            out.push(p);
        }
    }
    false
}

fn check(agent: &mut Agent, input: CheckInput) -> Result<CheckOutput, Errors> {
    let root = agent.resolve(".")?;
    let start = agent.resolve(&input.path)?;
    if input
        .target_lufs
        .is_some_and(|t| !t.is_finite() || !(-70.0..=0.0).contains(&t))
    {
        return Err(bad(
            codes::BAD_INPUT,
            "`target_lufs` is a loudness between -70 and 0".into(),
        ));
    }
    let mut paths = Vec::new();
    let truncated = if start.is_dir() {
        collect(&start, 0, &mut paths)
    } else if start.is_file() {
        paths.push(start.clone());
        false
    } else {
        return Err(bad(
            codes::PATH,
            format!("`{}` is not a file or folder of the project", input.path),
        ));
    };
    let looping = input.looping.unwrap_or(false);
    let mut files: Vec<Checked> = paths
        .iter()
        .map(|p| {
            let file = p
                .strip_prefix(&root)
                .unwrap_or(p)
                .to_string_lossy()
                .replace('\\', "/");
            let read = match engine_host::files::size(p) {
                Ok(n) if n > MAX_BYTES => {
                    Err(format!("{n} bytes is more than the {MAX_BYTES} one read decodes"))
                }
                Ok(_) => engine_host::files::read(p).map_err(|e| e.to_string()),
                Err(e) => Err(e.to_string()),
            };
            match read.and_then(|b| check_sound(&b, looping, input.target_lufs)) {
                Ok(n) => Checked {
                    file,
                    numbers: serde_json::to_value(n).ok(),
                    error: None,
                },
                Err(error) => Checked {
                    file,
                    numbers: None,
                    error: Some(error),
                },
            }
        })
        .collect();
    let is_flagged = |c: &Checked| {
        c.error.is_some()
            || c.numbers
                .as_ref()
                .and_then(|n| n["flags"].as_array())
                .is_some_and(|f| !f.is_empty())
    };
    // Problems first; the sort is stable, so each group stays in path order.
    files.sort_by_key(|c| !is_flagged(c));
    let found = files.len();
    let flagged = files.iter().filter(|c| is_flagged(c)).count();
    let limit = input.limit.unwrap_or(8).clamp(1, 50);
    files.truncate(limit);
    Ok(CheckOutput {
        more: found.saturating_sub(files.len()),
        files,
        found,
        flagged,
        truncated,
    })
}
