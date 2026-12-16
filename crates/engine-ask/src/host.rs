//! The host side (decision 0665): what a window or a headless run with `ask` does between
//! ticks. [`AskHost`] reads the game's `ask` events from the log, answers each with the
//! language provider or a fallback, and returns the answers as `answer` input events for a
//! later tick. It never writes the world; everything the simulation sees is queued input.
//!
//! Ownership: the host owns only counters (budget used, events read) and a short report. The
//! rules are borrowed from the world each call; the provider line ([`Line`]) is borrowed from
//! the caller, which owns the provider config, the ledger path and the transport.

use crate::{ASK_EVENT, Answer, MAX_ASK_BYTES, Rules};
use bevy_ecs::world::World;
use engine_core::builtin::FixedStep;
use engine_core::module::EventLog;
use engine_core::ui::UiText;
use engine_input::{InputEvent, MAX_ANSWER_BYTES};
use engine_providers::{
    self as providers, Env, Kind, Output, ProvidersConfig, Readiness, Request, TextRequest,
};
use serde_json::{Map, Value};
use std::collections::{BTreeMap, VecDeque};

/// The way out to a provider: the project's `providers.json` and the outside world. `None`
/// where a host is given no line (tests, `ask: "fallback"`): every ask gets a fallback.
pub struct Line<'a> {
    pub config: &'a ProvidersConfig,
    pub env: &'a Env<'a>,
}

/// Most problems kept for the report (a bound: a long session must not grow it).
const MAX_PROBLEMS: usize = 20;

/// Counts for a host's report.
#[derive(Debug, Clone, Default, PartialEq, serde::Serialize)]
pub struct Report {
    /// Asks answered.
    pub asks: u64,
    /// Answered by the model.
    pub model: u64,
    /// Answered by a fallback, by reason.
    pub fallback: BTreeMap<String, u64>,
    /// Tokens used (in and out).
    pub tokens: u64,
    /// US dollars spent.
    pub usd: f64,
    /// Provider errors and bad answers, the first few.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub problems: Vec<String>,
}

#[derive(Default)]
pub struct AskHost {
    /// Absolute position in the event log after the last event read.
    seen: u64,
    /// Ticks of the requests sent in the last minute of game time (the per-minute budget).
    sent: VecDeque<u64>,
    /// Answers given without a `when` match, for the fallback rotation.
    rotation: u64,
    pub report: Report,
}

/// An ask as the host reads it from the log.
struct Asked {
    id: Value,
    entity: Option<u64>,
    text: String,
    player: bool,
}

impl AskHost {
    pub fn new() -> Self {
        Self::default()
    }

    /// Whether the log holds an ask the host has not read: a caller builds its provider line
    /// only then, not on every tick.
    pub fn has_new(&self, world: &World) -> bool {
        world.get_resource::<EventLog>().is_some_and(|log| {
            let from = if log.end() < self.seen { 0 } else { self.seen };
            log.since(from).any(|e| e.kind == ASK_EVENT)
        })
    }

    /// Reads the asks logged since the last call and answers them; call after each step with
    /// the tick about to run. The answers arrive `wait_ticks` later. A world that has not
    /// opted in ([`Rules`] absent) gets nothing.
    pub fn after_step(&mut self, world: &World, tick: u64, line: Option<&Line>) -> Vec<InputEvent> {
        let Some(log) = world.get_resource::<EventLog>() else {
            return Vec::new();
        };
        // A log that restarted (a new world without the old log) is read from its start.
        if log.end() < self.seen {
            self.seen = 0;
        }
        let asks: Vec<Asked> = log
            .since(self.seen)
            .filter(|e| e.kind == ASK_EVENT)
            .map(|e| Asked {
                id: e.detail.get("id").cloned().unwrap_or(Value::Null),
                entity: e.entity,
                text: e
                    .detail
                    .get("text")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_string(),
                player: e.detail.get("player").and_then(Value::as_bool).unwrap_or(false),
            })
            .collect();
        self.seen = log.end();
        let Some(rules) = world.get_resource::<Rules>() else {
            return Vec::new();
        };
        if asks.is_empty() {
            return Vec::new();
        }
        let notice_shown = notice_on_screen(world, rules);
        let per_minute_ticks = ticks_per_minute(world);
        let at = tick + u64::from(rules.file.wait_ticks);
        let mut out = Vec::with_capacity(asks.len());
        for ask in asks {
            let (from, why, data) =
                match self.ask_model(rules, &ask, tick, per_minute_ticks, notice_shown, line) {
                    Ok(data) => ("model", None, data),
                    Err(why) => ("fallback", Some(why), self.fallback(rules, &ask.text)),
                };
            self.report.asks += 1;
            match why {
                None => self.report.model += 1,
                Some(w) => *self.report.fallback.entry(w.to_string()).or_insert(0) += 1,
            }
            let answer = Answer {
                id: ask.id,
                entity: ask.entity,
                from: from.to_string(),
                why: why.map(str::to_string),
                data,
            };
            let text = serde_json::to_string(&answer).unwrap_or_default();
            if text.is_empty() || text.len() > MAX_ANSWER_BYTES {
                self.problem(format!("an answer of {} bytes was dropped", text.len()));
                continue;
            }
            out.push(InputEvent::answer(at, text));
        }
        out
    }

    /// The model's answer, or why a fallback answers instead.
    fn ask_model(
        &mut self,
        rules: &Rules,
        ask: &Asked,
        tick: u64,
        per_minute_ticks: u64,
        notice_shown: bool,
        line: Option<&Line>,
    ) -> Result<Map<String, Value>, &'static str> {
        let Some(line) = line else {
            return Err("no_provider");
        };
        if ask.text.len() > MAX_ASK_BYTES || ask.text.trim().is_empty() {
            return Err("too_long");
        }
        // Player text reaches a provider only while the game says so on screen (AI-7).
        if ask.player && !notice_shown {
            return Err("player_text");
        }
        let b = rules.budget;
        while self.sent.front().is_some_and(|t| t + per_minute_ticks <= tick) {
            self.sent.pop_front();
        }
        if self.sent.len() >= b.per_minute as usize
            || self.report.tokens + u64::from(b.tokens_per_answer) > b.tokens
        {
            return Err("budget");
        }
        let (provider, model) = providers::resolve(line.config, Kind::Language).map_err(|_| "offline")?;
        if providers::readiness(provider.info(), line.env.var, line.env.transport) != Readiness::Ready {
            return Err("offline");
        }
        let request = Request::Text(TextRequest {
            system: (!rules.file.system.trim().is_empty()).then(|| rules.file.system.clone()),
            prompt: ask.text.clone(),
            max_tokens: b.tokens_per_answer,
            // A copy of the schema: the request owns its parts and the rules stay in the world.
            answer: Some(rules.schema.clone()),
        });
        if self.report.usd + provider.estimate_usd(&model, &request) > b.usd {
            return Err("budget");
        }
        self.sent.push_back(tick);
        let generation = match providers::generate(line.config, line.env, &request) {
            Ok(g) => g,
            Err(e) => {
                self.problem(e.to_string());
                return Err("failed");
            }
        };
        let used = generation
            .generated
            .usage
            .map_or(u64::from(b.tokens_per_answer), |u| {
                u.input_tokens + u.output_tokens
            });
        self.report.tokens += used;
        self.report.usd += generation.generated.cost_usd;
        let Output::Text(text) = generation.generated.output else {
            return Err("failed");
        };
        let data = object_in(&text).ok_or("invalid")?;
        if let Err(e) = crate::check(&rules.file.answer, &data) {
            self.problem(format!("the model's answer was refused: {e}"));
            return Err("invalid");
        }
        Ok(data)
    }

    /// The first fallback whose `when` is in the text (ASCII case ignored), else the next of
    /// those without `when`. The rules were checked to hold at least one of those.
    fn fallback(&mut self, rules: &Rules, text: &str) -> Map<String, Value> {
        let lower = text.to_ascii_lowercase();
        let all = &rules.file.fallback;
        if let Some(f) = all.iter().find(|f| {
            f.when
                .as_deref()
                .is_some_and(|w| lower.contains(&w.to_ascii_lowercase()))
        }) {
            return f.answer.clone();
        }
        let open: Vec<&crate::Fallback> = all.iter().filter(|f| f.when.is_none()).collect();
        if open.is_empty() {
            return Map::new();
        }
        let pick = open[(self.rotation % open.len() as u64) as usize];
        self.rotation += 1;
        pick.answer.clone()
    }

    fn problem(&mut self, p: String) {
        if self.report.problems.len() < MAX_PROBLEMS {
            self.report.problems.push(p);
        }
    }
}

/// Ticks in one minute of game time (`FixedStep`, 60 ticks a second without one).
fn ticks_per_minute(world: &World) -> u64 {
    let dt = world.get_resource::<FixedStep>().map_or(1.0 / 60.0, |s| s.dt);
    if dt.is_finite() && dt > 0.0 {
        (60.0 / f64::from(dt)).round().max(1.0) as u64
    } else {
        3_600
    }
}

/// The game's notice is set and some `UiText` shows it.
fn notice_on_screen(world: &World, rules: &Rules) -> bool {
    let Some(notice) = rules.file.notice.as_deref().filter(|n| !n.trim().is_empty()) else {
        return false;
    };
    world
        .iter_entities()
        .filter_map(|e| e.get::<UiText>())
        .any(|t| t.text.contains(notice))
}

/// The JSON object in a model's reply: the whole text, or the span from the first `{` to the
/// last `}` (models wrap answers in prose or code fences).
fn object_in(text: &str) -> Option<Map<String, Value>> {
    if let Ok(Value::Object(m)) = serde_json::from_str::<Value>(text.trim()) {
        return Some(m);
    }
    let start = text.find('{')?;
    let end = text.rfind('}')?;
    match serde_json::from_str::<Value>(text.get(start..=end)?) {
        Ok(Value::Object(m)) => Some(m),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_the_object_in_prose() {
        let m = object_in("Sure!\n```json\n{\"a\": 1}\n```").unwrap();
        assert_eq!(m["a"], 1);
        assert!(object_in("no json here").is_none());
    }
}
