//! What an agent reads back stays small (package AI-2, decision 0657).
//!
//! Three parts live here: a cap on error answers ([`cap_errors`]), the discovery operations
//! `ops_find` and `ops_call` (find an operation by words and call one the server does not
//! list, so a client started with `--tools core` never needs a restart), and a bounded
//! per-server call record read through `ops_stats` (calls, errors by code and bytes per
//! operation, so a person or the agent benchmark can see what cost the most).
//!
//! Ownership, for readers from C: [`CallStats`] is owned by the [`Agent`] (one heap map keyed
//! by operation name; its size is bounded by the operation table and `MAX_CODES` codes per
//! operation, never by the number of calls). Handlers borrow the agent; nothing is shared.

use crate::{Agent, Op, codes, op};
use engine_core::{Diagnostic, Errors, Severity};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;

/// Bytes of diagnostics an answer may carry; more are cut and counted (decision 0657).
pub const ERROR_BYTES: usize = 1600;
/// Longest `message` or `fix` kept when diagnostics are cut.
const TEXT_CHARS: usize = 300;
/// Error codes kept per operation in [`CallStats`]; others count under `other`.
const MAX_CODES: usize = 16;
/// Operations `ops_stats` and `ops_find` list when no limit is given.
const DEFAULT_ROWS: usize = 8;
/// Most rows either returns.
const MAX_ROWS: usize = 30;

pub(crate) fn ops() -> Vec<Op> {
    vec![
        op(
            "ops_find",
            "Find operations by words in their name or description: names with one line each. With `name`, one operation's full description and input schema, which is what `ops_call` needs for an operation this server does not list.",
            false,
            find,
        ),
        op(
            "ops_call",
            "Call any operation by name with its input, listed by this server or not (find it with ops_find). Returns what the operation returns under `result`, or its errors unchanged.",
            true,
            call,
        ),
        op(
            "ops_stats",
            "What calls to this server have cost so far: calls, failures by error code and bytes returned, per operation, biggest first. Counts since the server started; empty for a one-shot CLI call.",
            false,
            stats,
        ),
    ]
}

// ------------------------------------------------------------------------- error cap

/// `errors` as an agent should read them: unchanged when they fit in [`ERROR_BYTES`] (plus a
/// little), else the first diagnostics that fit, each with its `message` and `fix` cut to
/// `TEXT_CHARS`, and one `agent.errors_truncated` warning that counts the rest.
pub fn cap_errors(errors: Errors) -> Errors {
    let size = |d: &Diagnostic| serde_json::to_string(d).map_or(0, |s| s.len() + 1);
    let total: usize = errors.0.iter().map(size).sum();
    if total <= ERROR_BYTES + 400 {
        return errors;
    }
    let all = errors.0.len();
    let mut kept = Vec::new();
    let mut bytes = 0usize;
    for mut d in errors.0 {
        d.message = cut(d.message);
        d.fix = d.fix.map(cut);
        bytes += size(&d);
        if bytes > ERROR_BYTES && !kept.is_empty() {
            break;
        }
        kept.push(d);
    }
    let left = all - kept.len();
    if left > 0 {
        kept.push(
            Diagnostic::warning(
                codes::TRUNCATED,
                format!(
                    "{left} more diagnostics left out ({all} in all, {} shown)",
                    kept.len()
                ),
            )
            .fix("fix the ones shown and call again; the rest appear as these are fixed"),
        );
    }
    Errors(kept)
}

/// An answer with its lists of diagnostics capped together as [`cap_errors`] caps an error:
/// the first that fit [`ERROR_BYTES`], then one warning per cut list that counts the rest.
/// Checks such as `project_validate` return what they found in the answer itself. A list whose
/// object counts a `total` is a page already: cutting it would lose the rows between the cut
/// and the next page.
pub fn cap_answer(mut answer: Value) -> Value {
    let mut left = ERROR_BYTES;
    cap_lists(&mut answer, &mut left);
    answer
}

fn cap_lists(v: &mut Value, left: &mut usize) {
    match v {
        Value::Object(m) => {
            let paged = m.contains_key("total");
            for x in m.values_mut() {
                let page = paged && x.as_array().is_some_and(|l| l.iter().all(is_diagnostic));
                if !page {
                    cap_lists(x, left);
                }
            }
        }
        Value::Array(list) if !list.is_empty() && list.iter().all(is_diagnostic) => {
            let all = list.len();
            let mut kept = 0;
            for d in list.iter() {
                let size = serde_json::to_string(d).map_or(0, |s| s.len() + 1);
                // Each list shows its first one, so its codes are never all hidden.
                if size > *left && kept > 0 {
                    break;
                }
                *left = left.saturating_sub(size);
                kept += 1;
            }
            if kept < all {
                list.truncate(kept);
                let note = Diagnostic::warning(
                    codes::TRUNCATED,
                    format!("{} more left out ({all} in all)", all - kept),
                )
                .fix("fix the ones shown and call again");
                list.extend(serde_json::to_value(note));
            }
        }
        Value::Array(list) => list.iter_mut().for_each(|x| cap_lists(x, left)),
        _ => {}
    }
}

fn is_diagnostic(v: &Value) -> bool {
    ["code", "severity", "message"]
        .iter()
        .all(|k| v.get(k).is_some_and(Value::is_string))
}

fn cut(mut text: String) -> String {
    if text.chars().count() > TEXT_CHARS {
        let end = text.char_indices().nth(TEXT_CHARS).map_or(text.len(), |(i, _)| i);
        text.truncate(end);
        text.push_str("...");
    }
    text
}

// ------------------------------------------------------------------------- call stats

/// Calls, failures and bytes of one operation.
#[derive(Debug, Default, Clone, Serialize, JsonSchema)]
pub struct OpStats {
    pub op: String,
    pub calls: u64,
    /// Failed calls by error code (`other` after the first 16 codes of the operation).
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub errors: BTreeMap<String, u64>,
    /// Bytes of JSON returned over all calls.
    pub bytes: u64,
    /// Bytes of the biggest single answer.
    pub max_bytes: u64,
}

/// Per-operation call record of one [`Agent`], on only when the host asks for it.
#[derive(Debug, Default)]
pub struct CallStats {
    ops: BTreeMap<String, OpStats>,
}

impl CallStats {
    /// Records one outermost call. `name` outside the operation table counts under
    /// `(unknown)`, so the map never grows with what a client sends.
    pub(crate) fn record(&mut self, known: bool, name: &str, result: &Result<Value, Errors>) {
        let key = if known { name } else { "(unknown)" };
        let row = self.ops.entry(key.to_string()).or_insert_with(|| OpStats {
            op: key.to_string(),
            ..Default::default()
        });
        row.calls += 1;
        let bytes = match result {
            Ok(v) => serde_json::to_string(v).map_or(0, |s| s.len()),
            Err(e) => {
                for code in
                    e.0.iter()
                        .filter(|d| d.severity == Severity::Error)
                        .map(|d| d.code)
                {
                    let slot = if row.errors.contains_key(code) || row.errors.len() < MAX_CODES {
                        code
                    } else {
                        "other"
                    };
                    *row.errors.entry(slot.to_string()).or_default() += 1;
                }
                serde_json::to_string(e).map_or(0, |s| s.len())
            }
        } as u64;
        row.bytes += bytes;
        row.max_bytes = row.max_bytes.max(bytes);
    }

    fn rows_by_bytes(&self) -> Vec<OpStats> {
        let mut rows: Vec<OpStats> = self.ops.values().cloned().collect();
        rows.sort_by(|a, b| b.bytes.cmp(&a.bytes).then_with(|| a.op.cmp(&b.op)));
        rows
    }
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct StatsInput {
    /// Rows to return (default 8, at most 30).
    pub limit: Option<usize>,
}

#[derive(Serialize, JsonSchema)]
pub struct StatsOutput {
    /// False when this process does not record calls (`sproutyard op`).
    pub recording: bool,
    pub calls: u64,
    pub failed: u64,
    pub bytes: u64,
    /// The operations that returned the most bytes, biggest first.
    pub ops: Vec<OpStats>,
    /// Operations left out of `ops`.
    pub more: usize,
}

fn stats(agent: &mut Agent, input: StatsInput) -> Result<StatsOutput, Errors> {
    let Some(stats) = agent.stats.as_ref() else {
        return Ok(StatsOutput {
            recording: false,
            calls: 0,
            failed: 0,
            bytes: 0,
            ops: Vec::new(),
            more: 0,
        });
    };
    let rows = stats.rows_by_bytes();
    let limit = input.limit.unwrap_or(DEFAULT_ROWS).clamp(1, MAX_ROWS);
    Ok(StatsOutput {
        recording: true,
        calls: rows.iter().map(|r| r.calls).sum(),
        failed: rows.iter().map(|r| r.errors.values().sum::<u64>()).sum(),
        bytes: rows.iter().map(|r| r.bytes).sum(),
        more: rows.len().saturating_sub(limit),
        ops: rows.into_iter().take(limit).collect(),
    })
}

// ------------------------------------------------------------------------- discovery

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct FindInput {
    /// Words to look for (all are optional; more matches rank higher): `pose animation`.
    pub query: Option<String>,
    /// One operation by exact name: its full description and input schema.
    pub name: Option<String>,
    /// Rows to return (default 8, at most 30).
    pub limit: Option<usize>,
}

#[derive(Serialize, JsonSchema)]
pub struct Found {
    pub name: String,
    /// The first sentence of the description.
    pub summary: String,
    /// Changes files or live sessions (refused when the server is read-only).
    pub mutating: bool,
}

#[derive(Serialize, JsonSchema)]
pub struct FindOutput {
    /// Best matches first.
    pub operations: Vec<Found>,
    /// Operations that match, so a cut list is visible.
    pub total: usize,
    /// With `name`: the full description.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    /// With `name`: what the operation takes (JSON Schema).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub input_schema: Option<Value>,
}

/// The first sentence of an operation description, at most 120 characters: its one line.
pub fn summary(description: &str) -> String {
    let first = description.split(". ").next().unwrap_or(description);
    cut_to(first.trim_end_matches('.'), 120)
}

fn cut_to(text: &str, chars: usize) -> String {
    match text.char_indices().nth(chars) {
        Some((i, _)) => format!("{}...", &text[..i]),
        None => text.to_string(),
    }
}

fn find(agent: &mut Agent, input: FindInput) -> Result<FindOutput, Errors> {
    if let Some(name) = &input.name {
        let Some(info) = agent.operations().find(|o| o.name == name) else {
            return Err(
                Diagnostic::error(codes::UNKNOWN_OPERATION, format!("unknown operation `{name}`"))
                    .fix("search by words with ops_find `query`")
                    .into(),
            );
        };
        return Ok(FindOutput {
            operations: vec![Found {
                name: info.name.into(),
                summary: summary(info.description),
                mutating: info.mutating,
            }],
            total: 1,
            description: Some(info.description.into()),
            input_schema: Some(info.input_schema.clone()),
        });
    }
    let words: Vec<String> = input
        .query
        .as_deref()
        .unwrap_or("")
        .split(|c: char| !c.is_alphanumeric() && c != '_')
        .filter(|w| !w.is_empty())
        .map(str::to_lowercase)
        .collect();
    let mut scored: Vec<(usize, &crate::OpInfo)> = agent
        .operations()
        .filter_map(|o| {
            let name = o.name.to_lowercase();
            let text = o.description.to_lowercase();
            let score: usize = if words.is_empty() {
                1
            } else {
                words
                    .iter()
                    .map(|w| {
                        usize::from(name.split('_').any(|p| p == w)) * 4
                            + usize::from(name.contains(w.as_str())) * 2
                            + usize::from(text.contains(w.as_str()))
                    })
                    .sum()
            };
            (score > 0).then_some((score, o))
        })
        .collect();
    scored.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.name.cmp(b.1.name)));
    let limit = input.limit.unwrap_or(DEFAULT_ROWS).clamp(1, MAX_ROWS);
    Ok(FindOutput {
        total: scored.len(),
        operations: scored
            .into_iter()
            .take(limit)
            .map(|(_, o)| Found {
                name: o.name.into(),
                summary: summary(o.description),
                mutating: o.mutating,
            })
            .collect(),
        description: None,
        input_schema: None,
    })
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CallInput {
    /// Operation name (from ops_find).
    pub name: String,
    /// Its input object (default `{}`).
    #[serde(default)]
    pub input: Value,
}

#[derive(Serialize, JsonSchema)]
pub struct CallOutput {
    /// What the operation returned.
    pub result: Value,
}

fn call(agent: &mut Agent, input: CallInput) -> Result<CallOutput, Errors> {
    if input.name == "ops_call" {
        return Err(
            Diagnostic::error(codes::BAD_INPUT, "`ops_call` cannot call itself")
                .fix("name the operation to run")
                .into(),
        );
    }
    // The call record counts the operation that ran, not this wrapper.
    agent.forwarded = Some(input.name.clone());
    agent
        .call(&input.name, input.input)
        .map(|result| CallOutput { result })
}
