//! Language models inside a running game (decision 0665, roadmap AI-7). Off unless a scene
//! opts in with [`AskConfig`] (RULES.md rule 5).
//!
//! - **Asking** is the event `ask` with `{ id, text, player }` (a script:
//!   `engine.emit("ask", { id: 1, text: "..." })`). `id` is the game's own and comes back in
//!   the answer; `player: true` marks text a player typed.
//! - **The host** ([`host::AskHost`]) reads the asks between ticks and answers each with the
//!   game's language provider or a scripted fallback, within the budget the game set.
//! - **The answer is recorded input** (an `answer` input event), so a recording replays with
//!   the provider removed. This module checks it against the fields the game declared and logs
//!   the event `ask_answer` (entity: the asker; detail `{ id, from, why, data }`), or
//!   `ask_refused` with a code. Scripts hear it with `engine.listen("ask_answer")`.
//!
//! The game's file (`*.ask.json`, next to the scene) holds the system text, the answer's
//! fields, the budget, the fallback answers, the on-screen notice for player text and the
//! ticks an answer waits. In C terms the parsed file is one plain struct ([`Rules`]) owned by
//! the world as a resource; the host and the system borrow it, nothing copies it per tick.

#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
#![deny(clippy::clone_on_ref_ptr)]

pub mod host;

use bevy_ecs::prelude::*;
use bevy_reflect::Reflect;
use engine_core::builtin::SimClock;
use engine_core::module::{EventLog, Module, SceneDir};
use engine_core::{Diagnostic, Errors, Registry, Result};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use std::collections::BTreeMap;

pub use host::{AskHost, Line};

/// Stable error codes (never reused for another meaning).
pub mod codes {
    /// The ask file cannot be read or parsed, or breaks a rule of its format.
    pub const CONFIG: &str = "ask.config";
    /// The game opted in but set no budget, or a zero one: the module refuses to start.
    pub const NO_BUDGET: &str = "ask.no_budget";
    /// A fallback answer does not fit the declared fields, or none applies to every ask.
    pub const BAD_FALLBACK: &str = "ask.bad_fallback";
    /// An arrived answer does not fit the declared fields (logged as `ask_refused`).
    pub const BAD_ANSWER: &str = "ask.bad_answer";
    /// An answer arrived in a scene that has not opted in (logged as `ask_refused`).
    pub const OFF: &str = "ask.off";
}

/// The event a game emits to ask.
pub const ASK_EVENT: &str = "ask";
/// The event this module logs for an answer that fits.
pub const ANSWER_EVENT: &str = "ask_answer";
/// The event this module logs for an answer it refused.
pub const REFUSED_EVENT: &str = "ask_refused";

pub const FORMAT: &str = "sproutyard.ask";
/// Longest ask text a host sends, in bytes; a longer ask gets a fallback.
pub const MAX_ASK_BYTES: usize = 2_000;
/// Most fields an answer may declare.
pub const MAX_FIELDS: usize = 16;
/// Longest `text` field, in bytes.
pub const MAX_TEXT_FIELD: u32 = 1_000;

/// Opts a scene in: the ask file, relative to the scene file.
#[derive(Resource, Reflect, Debug, Clone, PartialEq, Default)]
pub struct AskConfig {
    pub file: String,
}

/// One field of an answer. In the file: `{"text": 160}` (at most 160 bytes), `{"choice":
/// ["calm", "wary"]}`, `{"int": [-2, 2]}` (inclusive) or `"flag"` (true or false).
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum Field {
    Text(u32),
    Choice(Vec<String>),
    Int([i64; 2]),
    Flag,
}

/// What a session may spend. Every number must be above zero except `usd`, which may be 0
/// for a game that only allows free providers.
#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Budget {
    /// Requests sent to the provider per minute of game time.
    pub per_minute: u32,
    /// Most tokens one answer may use (the request's `max_tokens`).
    pub tokens_per_answer: u32,
    /// Most tokens (in and out) a session may use.
    pub tokens: u64,
    /// Most US dollars a session may spend.
    pub usd: f64,
}

/// A scripted answer: used when `when` is in the ask's text (any case), or, without `when`,
/// in turn with the others that have none.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Fallback {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub when: Option<String>,
    pub answer: Map<String, Value>,
}

fn default_wait() -> u32 {
    20
}

/// The game's ask file.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct AskFile {
    pub format: String,
    pub version: u32,
    /// Who the model is and how it answers (the request's system text).
    #[serde(default)]
    pub system: String,
    /// The answer's fields by name (a `BTreeMap`: name order, so the schema's bytes are
    /// stable).
    pub answer: BTreeMap<String, Field>,
    pub budget: Option<Budget>,
    pub fallback: Vec<Fallback>,
    /// The text the game shows on screen while player text may go to a provider. Without
    /// it, or while no `UiText` shows it, an ask with `player: true` gets a fallback.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub notice: Option<String>,
    /// Ticks from the host reading an ask to its answer arriving.
    #[serde(default = "default_wait")]
    pub wait_ticks: u32,
}

/// The parsed, checked ask file of the current scene (unregistered: not hashed or saved; it
/// is read again when the world is built).
#[derive(Resource, Debug, Clone, PartialEq)]
pub struct Rules {
    pub file: AskFile,
    /// The checked budget (the file's `budget`, never `None` here).
    pub budget: Budget,
    /// The answer's JSON Schema, made once.
    pub schema: Value,
}

fn config_error(file: &str, msg: String, fix: &str) -> Errors {
    Diagnostic::error(codes::CONFIG, msg)
        .file(file)
        .fix(fix.to_string())
        .into()
}

/// Reads and checks an ask file's text. `shown` names it in errors.
pub fn parse(text: &str, shown: &str) -> Result<Rules> {
    let file: AskFile = serde_json::from_str(text).map_err(|e| {
        Errors::from(
            Diagnostic::error(codes::CONFIG, format!("invalid ask file: {e}"))
                .file(shown)
                .at(Some(e.line()), Some(e.column()))
                .fix("see the ask file format in engine-ask's documentation"),
        )
    })?;
    if file.format != FORMAT || file.version != 1 {
        return Err(config_error(
            shown,
            "not a version 1 ask file".into(),
            "set \"format\": \"sproutyard.ask\", \"version\": 1",
        ));
    }
    let budget = check_budget(file.budget, shown)?;
    check_fields(&file.answer, shown)?;
    check_fallbacks(&file, shown)?;
    let schema = schema(&file.answer);
    Ok(Rules { file, budget, schema })
}

fn check_budget(budget: Option<Budget>, shown: &str) -> Result<Budget> {
    let no_budget = |msg: &str| -> Errors {
        Diagnostic::error(codes::NO_BUDGET, msg.to_string())
            .file(shown)
            .fix(
                "set \"budget\": { \"per_minute\": 6, \"tokens_per_answer\": 200, \"tokens\": 20000, \
                 \"usd\": 0.05 } (numbers above zero; usd may be 0 for free providers only)",
            )
            .into()
    };
    let Some(b) = budget else {
        return Err(no_budget("the game asks models while playing but set no budget"));
    };
    if b.per_minute == 0 || b.tokens_per_answer == 0 || b.tokens == 0 {
        return Err(no_budget("the budget allows no request (a zero number)"));
    }
    if !b.usd.is_finite() || b.usd < 0.0 {
        return Err(no_budget("the budget's usd must be 0 or more"));
    }
    if b.tokens_per_answer > engine_providers::MAX_TOKENS_LIMIT {
        return Err(no_budget("tokens_per_answer is above the providers' limit"));
    }
    Ok(b)
}

fn check_fields(fields: &BTreeMap<String, Field>, shown: &str) -> Result<()> {
    let bad = |msg: String| {
        config_error(
            shown,
            msg,
            "fields are {\"text\": N}, {\"choice\": [..]}, {\"int\": [lo, hi]} or \"flag\"",
        )
    };
    if fields.is_empty() || fields.len() > MAX_FIELDS {
        return Err(bad(format!("the answer needs 1 to {MAX_FIELDS} fields")));
    }
    for (name, f) in fields {
        let ok = match f {
            Field::Text(n) => (1..=MAX_TEXT_FIELD).contains(n),
            Field::Choice(list) => !list.is_empty() && list.iter().all(|c| !c.is_empty()),
            Field::Int([lo, hi]) => lo <= hi,
            Field::Flag => true,
        };
        if !ok {
            return Err(bad(format!(
                "field `{name}` is empty or out of range (text 1 to {MAX_TEXT_FIELD} bytes, a choice with \
                 names, an int range low to high)"
            )));
        }
    }
    Ok(())
}

fn check_fallbacks(file: &AskFile, shown: &str) -> Result<()> {
    let bad = |msg: String| -> Errors {
        Diagnostic::error(codes::BAD_FALLBACK, msg)
            .file(shown)
            .fix("give every fallback answer exactly the declared fields, and at least one without `when`")
            .into()
    };
    if !file.fallback.iter().any(|f| f.when.is_none()) {
        return Err(bad(
            "no fallback answer applies to every ask (one without `when`)".into(),
        ));
    }
    for (i, f) in file.fallback.iter().enumerate() {
        if f.when.as_deref().is_some_and(|w| w.trim().is_empty()) {
            return Err(bad(format!("fallback {i}: `when` is empty")));
        }
        check(&file.answer, &f.answer).map_err(|e| bad(format!("fallback {i}: {e}")))?;
    }
    Ok(())
}

/// Checks an answer's data against the declared fields: exactly those names, each value of
/// its kind and in range. The message names the first problem.
pub fn check(fields: &BTreeMap<String, Field>, data: &Map<String, Value>) -> std::result::Result<(), String> {
    if let Some(extra) = data.keys().find(|k| !fields.contains_key(*k)) {
        return Err(format!("`{extra}` is not a declared field"));
    }
    for (name, f) in fields {
        let Some(v) = data.get(name) else {
            return Err(format!("`{name}` is missing"));
        };
        let ok = match f {
            Field::Text(n) => v.as_str().is_some_and(|s| s.len() <= *n as usize),
            Field::Choice(list) => v.as_str().is_some_and(|s| list.iter().any(|c| c == s)),
            Field::Int([lo, hi]) => v.as_i64().is_some_and(|i| (*lo..=*hi).contains(&i)),
            Field::Flag => v.is_boolean(),
        };
        if !ok {
            return Err(format!("`{name}` is not {}", describe(f)));
        }
    }
    Ok(())
}

fn describe(f: &Field) -> String {
    match f {
        Field::Text(n) => format!("text of at most {n} bytes"),
        Field::Choice(list) => format!("one of {}", list.join(", ")),
        Field::Int([lo, hi]) => format!("a whole number from {lo} to {hi}"),
        Field::Flag => "true or false".into(),
    }
}

/// The answer's JSON Schema, the subset `TextRequest::answer` names.
pub fn schema(fields: &BTreeMap<String, Field>) -> Value {
    let props: Map<String, Value> = fields
        .iter()
        .map(|(name, f)| {
            let p = match f {
                Field::Text(n) => json!({ "type": "string", "maxLength": n }),
                Field::Choice(list) => json!({ "type": "string", "enum": list }),
                Field::Int([lo, hi]) => json!({ "type": "integer", "minimum": lo, "maximum": hi }),
                Field::Flag => json!({ "type": "boolean" }),
            };
            (name.clone(), p)
        })
        .collect();
    let required: Vec<&String> = fields.keys().collect();
    json!({ "type": "object", "properties": props, "required": required, "additionalProperties": false })
}

/// The `answer` input event's JSON: what the host sends and the module reads.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Answer {
    /// The ask's `id`, as the game gave it.
    #[serde(default)]
    pub id: Value,
    /// The entity that asked, if any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub entity: Option<u64>,
    /// `model` or `fallback`.
    pub from: String,
    /// Why a fallback answered: `no_provider`, `budget`, `offline`, `failed`, `invalid`,
    /// `player_text` or `too_long`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub why: Option<String>,
    pub data: Map<String, Value>,
}

pub struct AskModule;

impl Module for AskModule {
    fn name(&self) -> &'static str {
        "ask"
    }

    fn register(&self, r: &mut Registry) {
        r.register_resource::<AskConfig>();
    }

    fn add_systems(&self, schedule: &mut Schedule) {
        schedule.add_systems(
            deliver
                .in_set(engine_core::sets::InputSet::Ask)
                .after(engine_input::InputApplied),
        );
    }

    fn reload_on_edit(&self) -> &'static [&'static str] {
        &["AskConfig"]
    }

    /// Reads the ask file when the world is built; a scene that opted in without a budget
    /// does not start (`ask.no_budget`).
    fn init(&self, world: &mut World) -> Result<()> {
        world.remove_resource::<Rules>();
        let Some(cfg) = world.get_resource::<AskConfig>() else {
            return Ok(());
        };
        let shown = cfg.file.clone();
        if shown.trim().is_empty() {
            return Err(config_error(
                &shown,
                "AskConfig names no file".into(),
                "set `file` to the ask file, relative to the scene",
            ));
        }
        let dir = world
            .get_resource::<SceneDir>()
            .map(|d| d.0.clone())
            .unwrap_or_default();
        let text = engine_host::files::read_to_string(&dir.join(&shown)).map_err(|e| {
            config_error(
                &shown,
                format!("cannot read ask file {shown}: {e}"),
                "the path is relative to the scene file",
            )
        })?;
        world.insert_resource(parse(&text, &shown)?);
        Ok(())
    }
}

/// Turns this tick's answers into log events, checked against the declared fields again: a
/// recording is input like any other and may have been edited by hand.
fn deliver(
    answers: Option<Res<engine_input::Answers>>,
    rules: Option<Res<Rules>>,
    clock: Res<SimClock>,
    log: Option<ResMut<EventLog>>,
) {
    let (Some(answers), Some(mut log)) = (answers, log) else {
        return;
    };
    for text in &answers.0 {
        let parsed: std::result::Result<Answer, String> =
            serde_json::from_str(text).map_err(|e| format!("not an answer: {e}"));
        let checked = match (&parsed, &rules) {
            (Err(e), _) => Err((codes::BAD_ANSWER, e.clone())),
            (Ok(_), None) => Err((codes::OFF, "this scene has no AskConfig".to_string())),
            (Ok(a), Some(r)) => check(&r.file.answer, &a.data).map_err(|e| (codes::BAD_ANSWER, e)),
        };
        let entity = parsed.as_ref().ok().and_then(|a| a.entity);
        match (parsed, checked) {
            (Ok(a), Ok(())) => {
                let mut detail = json!({ "id": a.id, "from": a.from, "data": a.data });
                if let Some(why) = a.why {
                    detail["why"] = Value::String(why);
                }
                log.push(clock.tick, ANSWER_EVENT, entity, None, detail);
            }
            (parsed, Err((code, message))) => {
                let id = parsed.map(|a| a.id).unwrap_or(Value::Null);
                log.push(
                    clock.tick,
                    REFUSED_EVENT,
                    entity,
                    None,
                    json!({ "id": id, "code": code, "message": message }),
                );
            }
            (Err(_), Ok(())) => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    pub(crate) const FILE: &str = r#"{
      "format": "sproutyard.ask", "version": 1,
      "system": "You are the ferry keeper.",
      "answer": { "say": {"text": 80}, "mood": {"choice": ["calm", "wary"]}, "trust": {"int": [-2, 2]} },
      "budget": { "per_minute": 2, "tokens_per_answer": 100, "tokens": 1000, "usd": 0.01 },
      "fallback": [
        { "when": "fare", "answer": { "say": "One coin.", "mood": "calm", "trust": 0 } },
        { "answer": { "say": "Hm.", "mood": "wary", "trust": 0 } }
      ]
    }"#;

    #[test]
    fn parses_and_makes_a_schema() {
        let r = parse(FILE, "f").unwrap();
        assert_eq!(r.budget.per_minute, 2);
        assert_eq!(r.schema["properties"]["trust"]["maximum"], 2);
        assert_eq!(r.schema["required"], json!(["mood", "say", "trust"]));
    }

    #[test]
    fn refuses_no_budget_and_a_zero_one() {
        let none = FILE.replace(
            r#""budget": { "per_minute": 2, "tokens_per_answer": 100, "tokens": 1000, "usd": 0.01 },"#,
            "",
        );
        let e = parse(&none, "f").unwrap_err();
        assert_eq!(e.0[0].code, codes::NO_BUDGET);
        let zero = FILE.replace(r#""per_minute": 2"#, r#""per_minute": 0"#);
        assert_eq!(parse(&zero, "f").unwrap_err().0[0].code, codes::NO_BUDGET);
    }

    #[test]
    fn refuses_bad_fallbacks() {
        let only_when = FILE.replace(
            r#"{ "answer": { "say": "Hm.""#,
            r#"{ "when": "x", "answer": { "say": "Hm.""#,
        );
        assert_eq!(parse(&only_when, "f").unwrap_err().0[0].code, codes::BAD_FALLBACK);
        let wrong = FILE.replace(r#""mood": "wary""#, r#""mood": "angry""#);
        assert_eq!(parse(&wrong, "f").unwrap_err().0[0].code, codes::BAD_FALLBACK);
    }

    #[test]
    fn checks_answers() {
        let r = parse(FILE, "f").unwrap();
        let ok = json!({ "say": "Aye.", "mood": "calm", "trust": 2 });
        assert!(check(&r.file.answer, ok.as_object().unwrap()).is_ok());
        for bad in [
            json!({ "say": "Aye.", "mood": "calm" }),
            json!({ "say": "Aye.", "mood": "calm", "trust": 3 }),
            json!({ "say": "Aye.", "mood": "glad", "trust": 0 }),
            json!({ "say": "x".repeat(81), "mood": "calm", "trust": 0 }),
            json!({ "say": "Aye.", "mood": "calm", "trust": 0, "extra": 1 }),
        ] {
            assert!(check(&r.file.answer, bad.as_object().unwrap()).is_err(), "{bad}");
        }
    }
}
