//! Verdicts on assets (package AST-16, decision 0628): a small file `<asset>.verdict.json`
//! beside the asset holds `approved`, `rejected` or `needs_work` for one version of the file
//! (its SHA-256), a note, and whether a person or an agent gave it, never a name.
//!
//! Approval is a person's act: only `sproutyard view` writes it, when a person presses its key
//! ([`write_by_person`]). Operations read verdicts and write the other two ([`asset_verdict`]
//! takes no `approved`), and the engine's write helper refuses any verdict file that says
//! `approved` (`engine_core::person_only::refuse_content`). An agent's verdict does not replace
//! a person's on the same version. A verdict for an older version of the file is `stale`:
//! listed, but it no longer counts.
//!
//! Ownership: every call reads the file into a small owned [`VerdictFile`] and drops it; nothing
//! is cached.

use crate::{Agent, Op, op};
use engine_core::{Diagnostic, Errors};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

/// Format name in every verdict file.
pub const FORMAT: &str = "sproutyard.verdict";
/// Longest note kept, in characters.
pub const NOTE_CHARS: usize = 280;
/// Largest verdict file read.
const FILE_BYTES: u64 = 16 * 1024;

pub mod codes {
    /// An agent tried to replace a person's verdict on the same version.
    pub const PERSON_VERDICT: &str = "asset.verdict_person";
    /// The verdict file is not a verdict.
    pub const BAD_VERDICT: &str = "asset.bad_verdict";
    pub use engine_core::person_only::VERDICT_APPROVE_REFUSED;
}

pub(crate) fn ops() -> Vec<Op> {
    vec![op(
        "asset_verdict",
        "Write `rejected` or `needs_work` with a note on the current version of an asset (`<file>.verdict.json`). Only a person approves, in `sproutyard view`; a person's verdict on the same version is kept. `asset_list` filters by verdict.",
        true,
        asset_verdict,
    )]
}

// What a verdict says.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize, JsonSchema, PartialOrd, Ord)]
#[serde(rename_all = "snake_case")]
pub enum Verdict {
    Approved,
    Rejected,
    NeedsWork,
}

// Who gave a verdict: a person at the window, or an agent through an operation.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum By {
    Person,
    Agent,
}

/// The file's content.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct VerdictFile {
    pub format: String,
    pub verdict: Verdict,
    /// SHA-256 of the asset file the verdict was given on.
    pub asset_sha256: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub note: String,
    pub by: By,
}

// A verdict as listings show it.
#[derive(Clone, Debug, Serialize, JsonSchema, PartialEq)]
pub struct VerdictRow {
    pub verdict: Verdict,
    pub by: By,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub stale: bool,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub note: String,
}

/// The verdict file of the asset at `path`.
pub fn verdict_path(path: &Path) -> PathBuf {
    let mut name = path.as_os_str().to_os_string();
    name.push(engine_core::person_only::VERDICT_SUFFIX);
    PathBuf::from(name)
}

/// SHA-256 of a file, as lowercase hex.
pub fn file_sha256(path: &Path) -> Result<String, String> {
    engine_host::files::read(path)
        .map(|b| crate::sha256_hex(&b))
        .map_err(|e| format!("cannot read {}: {e}", path.display()))
}

/// Reads the verdict file of the asset at `path`; `Ok(None)` when there is none.
pub fn read(path: &Path) -> Result<Option<VerdictFile>, String> {
    let file = verdict_path(path);
    let Ok(meta) = std::fs::metadata(&file) else {
        return Ok(None);
    };
    if meta.len() > FILE_BYTES {
        return Err(format!("{} is larger than {FILE_BYTES} bytes", file.display()));
    }
    let text = std::fs::read_to_string(&file).map_err(|e| format!("cannot read {}: {e}", file.display()))?;
    let v: VerdictFile =
        serde_json::from_str(&text).map_err(|e| format!("{} is not a verdict: {e}", file.display()))?;
    if v.format != FORMAT {
        return Err(format!("{}: format is not `{FORMAT}`", file.display()));
    }
    Ok(Some(v))
}

/// The verdict on the asset at `path` as it is now: stale when the file changed since. `None`
/// without a verdict file or with one that cannot be read.
pub fn current(path: &Path) -> Option<VerdictRow> {
    let v = read(path).ok()??;
    let stale = !file_sha256(path).is_ok_and(|h| h == v.asset_sha256);
    Some(VerdictRow {
        verdict: v.verdict,
        by: v.by,
        stale,
        note: v.note,
    })
}

fn bytes_of(v: &VerdictFile) -> Result<Vec<u8>, Errors> {
    crate::json_text(v).map(String::into_bytes)
}

fn trim_note(note: &str) -> String {
    note.chars().take(NOTE_CHARS).collect()
}

/// Writes a person's verdict, `approved` included. Only the viewer window calls this, from a
/// key a person pressed (decision 0628); it is not reachable from any operation. It writes the
/// file directly, past the engine's write helper, which refuses approvals.
pub fn write_by_person(path: &Path, verdict: Verdict, note: &str) -> Result<VerdictRow, Errors> {
    let sha = file_sha256(path).map_err(|m| Errors::from(Diagnostic::error(crate::codes::NOT_FOUND, m)))?;
    let v = VerdictFile {
        format: FORMAT.into(),
        verdict,
        asset_sha256: sha,
        note: trim_note(note),
        by: By::Person,
    };
    let file = verdict_path(path);
    let shown = file.display().to_string();
    let bytes = bytes_of(&v)?;
    let tmp = file.with_extension("tmp-write");
    std::fs::write(&tmp, &bytes)
        .and_then(|()| std::fs::rename(&tmp, &file))
        .map_err(|e| {
            Errors::from(Diagnostic::error(
                engine_core::error::codes::IO_WRITE,
                format!("cannot write {shown}: {e}"),
            ))
        })?;
    Ok(VerdictRow {
        verdict,
        by: By::Person,
        stale: false,
        note: v.note,
    })
}

// What an agent may write.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum AgentVerdict {
    Rejected,
    NeedsWork,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct VerdictInput {
    pub path: String,
    pub verdict: AgentVerdict,
    /// Why, in a sentence (280 characters kept).
    #[serde(default)]
    pub note: String,
}

#[derive(Serialize, JsonSchema)]
pub struct VerdictOutput {
    pub path: String,
    pub file: String,
    #[serde(flatten)]
    pub row: VerdictRow,
}

fn asset_verdict(agent: &mut Agent, input: VerdictInput) -> Result<VerdictOutput, Errors> {
    let path = agent.resolve(&input.path)?;
    if !path.is_file() {
        return Err(
            Diagnostic::error(crate::codes::NOT_FOUND, format!("no file `{}`", input.path))
                .fix("`asset_list` shows the paths")
                .into(),
        );
    }
    let sha = file_sha256(&path).map_err(|m| Errors::from(Diagnostic::error(crate::codes::NOT_FOUND, m)))?;
    let shown = format!("{}{}", input.path, engine_core::person_only::VERDICT_SUFFIX);
    // A broken verdict file is replaced: it holds nothing that counts.
    if let Ok(Some(old)) = read(&path)
        && old.by == By::Person
        && old.asset_sha256 == sha
    {
        return Err(Diagnostic::error(
            codes::PERSON_VERDICT,
            format!("a person already gave `{shown}` a verdict on this version"),
        )
        .file(shown.as_str())
        .fix("say what you found in your answer instead; a changed file takes a new verdict")
        .into());
    }
    let verdict = match input.verdict {
        AgentVerdict::Rejected => Verdict::Rejected,
        AgentVerdict::NeedsWork => Verdict::NeedsWork,
    };
    let v = VerdictFile {
        format: FORMAT.into(),
        verdict,
        asset_sha256: sha,
        note: trim_note(&input.note),
        by: By::Agent,
    };
    agent.write_file(&shown, &bytes_of(&v)?)?;
    Ok(VerdictOutput {
        path: input.path,
        file: shown,
        row: VerdictRow {
            verdict,
            by: By::Agent,
            stale: false,
            note: v.note,
        },
    })
}
