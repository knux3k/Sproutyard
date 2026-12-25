//! The studio's state and commands with no window, so every command is tested headless (the
//! same split as the scene editor, decision 0130).
//!
//! Ownership: [`Studio`] owns the scene editor (simulation, camera), the chat items and the
//! running agent. The program that opens the studio lends its operation table through
//! [`StudioHost`] (`&mut dyn StudioHost`, a vtable pointer) for the length of each call.

use crate::agent::{AgentEvent, AgentRun};
use crate::chips;
use crate::diff::{self, Row};
use engine_core::Errors;
use engine_editor::Editor;
use serde_json::Value;
use std::time::Instant;

/// What the studio needs from the program that opens it, on top of the editor's needs.
pub trait StudioHost: engine_editor::Host {
    /// The scene file's text as it is on disk now.
    fn scene_text(&mut self) -> Result<String, Errors>;
    /// Writes `text` back as the scene file: only the last resort when undo through
    /// operations fails part way.
    fn restore(&mut self, text: &str) -> Result<(), Errors>;
    /// Runs the project's tests (or, without tests, the scene for a few seconds).
    fn check(&mut self) -> Check;
    /// Starts the agent for one request. `resume` continues its earlier conversation.
    fn start_agent(&mut self, prompt: &str, resume: Option<&str>) -> Result<AgentRun, String>;
    /// The agent's display name ("Claude").
    fn agent_name(&self) -> &str {
        "Claude"
    }
}

/// The result shown at the bottom of a change card.
#[derive(Debug, Clone, PartialEq)]
pub enum Check {
    /// `passed` scenario tests, none failed.
    Passed(u32),
    /// Some failed; `first` says which and why.
    Failed { passed: u32, failed: u32, first: String },
    /// No tests: the scene ran `ticks` ticks without an error.
    Ran(u64),
    /// The scene does not load or run.
    Broken(String),
}

impl Check {
    pub fn ok(&self) -> bool {
        matches!(self, Check::Passed(_) | Check::Ran(_))
    }
    pub fn words(&self) -> String {
        match self {
            Check::Passed(1) => "1 test passed".into(),
            Check::Passed(n) => format!("{n} tests passed"),
            Check::Failed { passed, failed, .. } => format!("{failed} of {} tests failed", passed + failed),
            Check::Ran(t) => format!("Scene runs ({:.0} s, no errors)", *t as f64 / 60.0),
            Check::Broken(_) => "The scene does not run".into(),
        }
    }
    pub fn detail(&self) -> Option<&str> {
        match self {
            Check::Failed { first, .. } => Some(first),
            Check::Broken(m) => Some(m),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CardState {
    Open,
    Kept,
    Undone,
}

/// One AI change: what moved, how the check went, and how to take it back.
#[derive(Debug)]
pub struct Card {
    pub id: u32,
    /// The request that made it, for the history list.
    pub request: String,
    pub rows: Vec<Row>,
    /// Rows not shown (past [`diff::MAX_ROWS`]).
    pub more: usize,
    pub check: Check,
    pub state: CardState,
    undo: Vec<(String, Value)>,
    /// The scene text before the change (last-resort restore).
    before: String,
}

#[derive(Debug)]
pub enum Item {
    User(String),
    Reply(String),
    Card(Card),
    /// Something went wrong outside a card (the agent could not start, or failed).
    Problem {
        title: String,
        detail: String,
        fixable: bool,
    },
}

/// The request in progress.
pub struct Working {
    pub request: String,
    pub steps: Vec<String>,
    pub started: Instant,
    reply: String,
    before: String,
    /// Scene text last shown in the game view while live edits are on.
    shown: String,
    /// When the scene file was last read for live edits.
    looked: Instant,
    run: AgentRun,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Screen {
    Main,
    Focus,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tab {
    Scene,
    Assets,
    Tests,
    Settings,
}

pub struct Studio {
    pub editor: Editor,
    pub items: Vec<Item>,
    pub working: Option<Working>,
    pub chips: Vec<String>,
    pub screen: Screen,
    pub tab: Tab,
    pub dark: bool,
    /// Reload the game while the AI edits (on by default); off shows the result only when
    /// the turn ends.
    pub live: bool,
    pub input: String,
    pub history_open: bool,
    /// Last check run, for the Tests tab.
    pub last_check: Option<Check>,
    /// Frames per second shown on the game view.
    pub fps: f32,
    session: Option<String>,
    next_card: u32,
}

/// Items past this many are dropped from the top (cards keep their undo through history
/// only while they are kept here; bounded memory).
const MAX_ITEMS: usize = 400;

/// How often the scene file is read for live edits while the AI works.
const LIVE_EVERY: std::time::Duration = std::time::Duration::from_millis(250);

impl Studio {
    pub fn new(editor: Editor, scene_text: &str) -> Self {
        let chips = parse(scene_text).map(|v| chips::suggest(&v)).unwrap_or_default();
        Self {
            editor,
            items: Vec::new(),
            working: None,
            chips,
            screen: Screen::Main,
            tab: Tab::Scene,
            dark: true,
            live: true,
            input: String::new(),
            history_open: false,
            last_check: None,
            fps: 0.0,
            session: None,
            next_card: 1,
        }
    }

    pub fn busy(&self) -> bool {
        self.working.is_some()
    }

    /// Cards newest first (the history list).
    pub fn cards(&self) -> impl Iterator<Item = &Card> {
        self.items.iter().rev().filter_map(|i| match i {
            Item::Card(c) => Some(c),
            _ => None,
        })
    }

    /// Sends a request to the agent. Ignored while one runs or when it is blank.
    pub fn send(&mut self, host: &mut dyn StudioHost, request: &str) {
        let request = request.trim();
        if request.is_empty() || self.busy() {
            return;
        }
        self.push(Item::User(request.to_string()));
        let before = match host.scene_text() {
            Ok(t) => t,
            Err(e) => {
                self.problem("Cannot read the scene", &first_line(&e), false);
                return;
            }
        };
        match host.start_agent(request, self.session.as_deref()) {
            Ok(run) => {
                self.working = Some(Working {
                    request: request.to_string(),
                    steps: Vec::new(),
                    started: Instant::now(),
                    reply: String::new(),
                    // Two copies of the starting text: one stays for the card's diff and
                    // undo, the other moves as live edits are shown.
                    shown: before.clone(),
                    before,
                    looked: Instant::now(),
                    run,
                })
            }
            Err(m) => self.problem("The AI could not start", &m, false),
        }
    }

    /// Reads what the agent did since the last frame; finishes the turn when it is done.
    pub fn poll(&mut self, host: &mut dyn StudioHost) {
        let Some(w) = self.working.as_mut() else { return };
        let mut end = None;
        for e in w.run.poll() {
            match e {
                AgentEvent::Session(s) => self.session = Some(s),
                AgentEvent::Text(t) => w.reply = t,
                AgentEvent::Step(s) => {
                    if w.steps.len() < 64 {
                        w.steps.push(s);
                    }
                }
                AgentEvent::Done { ok, text } => {
                    end = Some((
                        ok,
                        if text.is_empty() {
                            std::mem::take(&mut w.reply)
                        } else {
                            text
                        },
                    ));
                }
                AgentEvent::Failed(m) => end = Some((false, m)),
            }
        }
        if let Some((ok, text)) = end {
            self.finish(host, ok, text);
        } else if self.live {
            self.show_live(host);
        }
    }

    /// Reloads the game when the AI has changed the scene file since it was last shown.
    /// Reads the file about four times a second: a scene file is small, and the AI writes
    /// it from another process, so there is no in-process event to wait on. A half-written
    /// or broken file is skipped; the next good one is shown.
    fn show_live(&mut self, host: &mut dyn StudioHost) {
        let Some(w) = self.working.as_mut() else { return };
        if w.looked.elapsed() < LIVE_EVERY {
            return;
        }
        w.looked = Instant::now();
        let Ok(text) = host.scene_text() else { return };
        if text == w.shown || parse(&text).is_none() {
            return;
        }
        w.shown = text;
        self.reload(host);
    }

    /// Stops the agent; whatever it already changed still gets a card, so it can be undone.
    pub fn stop(&mut self, host: &mut dyn StudioHost) {
        if let Some(w) = self.working.as_mut() {
            w.run.stop();
            self.finish(host, true, "Stopped.".into());
        }
    }

    fn finish(&mut self, host: &mut dyn StudioHost, ok: bool, text: String) {
        let Some(w) = self.working.take() else { return };
        let after = match host.scene_text() {
            Ok(t) => t,
            Err(e) => {
                self.problem("Cannot read the scene", &first_line(&e), false);
                return;
            }
        };
        if !text.is_empty() && ok {
            self.push(Item::Reply(text.clone())); // the text is also kept for a failure card
        }
        let changed = after != w.before;
        if !ok {
            // With a change card below, its own Fix it and Undo cover this problem.
            self.problem(
                "The AI ran into a problem",
                if text.is_empty() {
                    "It stopped without saying why."
                } else {
                    &text
                },
                !changed,
            );
        }
        if !changed {
            // Live edits may have shown a step the AI later took back.
            if self.live && w.shown != after {
                self.reload(host);
            }
            return;
        }
        let (Some(a), Some(b)) = (parse(&w.before), parse(&after)) else {
            const BROKEN: &str = "The scene file is not valid JSON any more";
            self.problem(BROKEN, "Undo it or ask the AI to fix it.", true);
            if parse(&w.before).is_some() {
                // No rows to show, but the card keeps the last good text: its Undo puts it
                // back whole.
                let id = self.next_card;
                self.next_card += 1;
                self.push(Item::Card(Card {
                    id,
                    request: w.request,
                    rows: Vec::new(),
                    more: 0,
                    check: Check::Broken(BROKEN.into()),
                    state: CardState::Open,
                    undo: Vec::new(),
                    before: w.before,
                }));
            }
            return;
        };
        let mut d = diff::diff(&self.editor.scene, &a, &b);
        let more = d.rows.len().saturating_sub(diff::MAX_ROWS);
        d.rows.truncate(diff::MAX_ROWS);
        let check = host.check();
        self.last_check = Some(check.clone()); // one copy for the Tests tab
        let id = self.next_card;
        self.next_card += 1;
        self.push(Item::Card(Card {
            id,
            request: w.request.clone(), // also compared with the chips below
            rows: d.rows,
            more,
            check,
            state: CardState::Open,
            undo: d.undo,
            before: w.before,
        }));
        // Do not offer the request that was just made again.
        self.chips = chips::suggest(&b)
            .into_iter()
            .filter(|c| !same_request(c, &w.request))
            .collect();
        // With live edits the game may already show this text; reloading again would
        // restart a game the person is playing for nothing.
        if !(self.live && w.shown == after) {
            self.reload(host);
        }
    }

    /// Marks a card kept (it stays undoable from the history list).
    pub fn keep(&mut self, id: u32) {
        if let Some(c) = self.card_mut(id)
            && c.state == CardState::Open
        {
            c.state = CardState::Kept;
        }
    }

    /// Undoes card `id` and every later change still in place, newest first, so each undo
    /// runs on the scene it was made against.
    pub fn undo(&mut self, host: &mut dyn StudioHost, id: u32) {
        if self.busy() {
            return;
        }
        let mut ids: Vec<u32> = self
            .cards()
            .filter(|c| c.id >= id && c.state != CardState::Undone)
            .map(|c| c.id)
            .collect();
        ids.sort_unstable_by(|a, b| b.cmp(a));
        for cid in ids {
            let Some(card) = self.card_mut(cid) else { continue };
            let calls = std::mem::take(&mut card.undo);
            // No calls (the change could not be read as a diff): the saved text goes back.
            let mut failed = calls.is_empty().then(String::new);
            for (op, input) in calls {
                if let Err(e) = host.call(&op, input) {
                    failed = Some(first_line(&e));
                    break;
                }
            }
            if failed.is_some() {
                // Part of the undo went in: put the saved text back whole.
                let before = std::mem::take(&mut card.before);
                if let Err(e) = host.restore(&before) {
                    self.problem("Undo did not finish", &first_line(&e), false);
                    self.reload(host);
                    return;
                }
            }
            if let Some(card) = self.card_mut(cid) {
                card.state = CardState::Undone;
            }
        }
        if let Ok(t) = host.scene_text()
            && let Some(v) = parse(&t)
        {
            self.chips = chips::suggest(&v);
        }
        self.reload(host);
    }

    /// Asks the agent to fix what the last check found.
    pub fn fix(&mut self, host: &mut dyn StudioHost, detail: &str) {
        let request = format!("The last change broke something: {detail}. Fix it with the smallest change.");
        self.send(host, &request);
    }

    fn reload(&mut self, host: &mut dyn StudioHost) {
        let playing = self.editor.playing;
        self.editor.reset(host);
        self.editor.playing = playing;
    }

    fn card_mut(&mut self, id: u32) -> Option<&mut Card> {
        self.items.iter_mut().find_map(|i| match i {
            Item::Card(c) if c.id == id => Some(c),
            _ => None,
        })
    }

    fn problem(&mut self, title: &str, detail: &str, fixable: bool) {
        self.push(Item::Problem {
            title: title.into(),
            detail: detail.into(),
            fixable,
        });
    }

    fn push(&mut self, item: Item) {
        if self.items.len() >= MAX_ITEMS {
            self.items.remove(0);
        }
        self.items.push(item);
    }
}

/// True when every word of `chip` is in `request` ("Make Hero jump higher" was asked as
/// "make the hero jump higher").
fn same_request(chip: &str, request: &str) -> bool {
    let asked: Vec<String> = request.split_whitespace().map(str::to_lowercase).collect();
    chip.split_whitespace()
        .all(|w| asked.iter().any(|a| *a == w.to_lowercase()))
}

fn parse(text: &str) -> Option<Value> {
    serde_json::from_str(text).ok()
}

fn first_line(e: &Errors) -> String {
    e.to_string().lines().next().unwrap_or("").to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use engine_core::Sim;
    use serde_json::json;

    /// A scene held in memory; operations are applied by hand for the few the studio uses.
    struct Fake {
        text: String,
        next: Vec<AgentEvent>,
        after: Option<String>,
        calls: Vec<String>,
        /// Keep the scripted agent running after its events (a turn still in progress).
        open: bool,
        loads: u32,
    }

    impl engine_editor::Host for Fake {
        fn load(&mut self) -> Result<Sim, Errors> {
            self.loads += 1;
            Ok(sim())
        }
        fn call(&mut self, op: &str, input: Value) -> Result<Value, Errors> {
            self.calls.push(op.to_string());
            let mut v: Value = serde_json::from_str(&self.text).unwrap();
            if op == "entity_update" {
                let id = input["id"].as_u64().unwrap();
                for e in v["entities"].as_array_mut().unwrap() {
                    if e["id"] == json!(id) {
                        for (k, c) in input["set"].as_object().unwrap() {
                            e["components"][k] = c.clone();
                        }
                    }
                }
            }
            self.text = v.to_string();
            Ok(json!({}))
        }
    }

    impl StudioHost for Fake {
        fn scene_text(&mut self) -> Result<String, Errors> {
            if let Some(a) = self.after.take() {
                self.text = a;
            }
            Ok(self.text.clone())
        }
        fn restore(&mut self, text: &str) -> Result<(), Errors> {
            self.text = text.into();
            Ok(())
        }
        fn check(&mut self) -> Check {
            Check::Passed(14)
        }
        fn start_agent(&mut self, _p: &str, _r: Option<&str>) -> Result<AgentRun, String> {
            Ok(AgentRun::scripted(std::mem::take(&mut self.next), self.open))
        }
    }

    fn sim() -> Sim {
        let mut r = engine_core::registry::Registry::new();
        engine_core::builtin::register_builtins(&mut r);
        Sim::from_text(
            r#"{"format":"marionette.scene","version":1,"entities":[]}"#,
            None,
            r,
            0,
        )
        .unwrap()
    }

    fn hero(jump: f64) -> String {
        json!({ "format": "marionette.scene", "version": 1, "resources": {},
                "entities": [{ "id": 1, "name": "hero", "components": { "CharacterController": { "jump_speed": jump } } }] })
        .to_string()
    }

    #[test]
    fn a_turn_makes_a_card_and_undo_puts_the_value_back() {
        let mut host = Fake {
            text: hero(2.4),
            next: vec![
                AgentEvent::Step("Entity update #1".into()),
                AgentEvent::Done {
                    ok: true,
                    text: "Done. The hero jumps higher.".into(),
                },
            ],
            after: None,
            calls: Vec::new(),
            open: false,
            loads: 0,
        };
        let editor = Editor::new("s.scene.json", sim());
        let mut s = Studio::new(editor, &host.text);
        assert_eq!(s.chips, vec!["Make Hero jump higher"]);
        assert!(same_request("Make Hero jump higher", "make the hero jump higher"));
        assert!(!same_request("Add fog", "make the hero jump higher"));
        s.send(&mut host, "make the hero jump higher");
        assert!(s.busy());
        // The agent's edit lands on disk while it runs.
        host.after = Some(hero(3.8));
        s.poll(&mut host);
        assert!(!s.busy());
        let card = s.cards().next().unwrap();
        assert_eq!(card.rows[0].before, "2.4");
        assert_eq!(card.rows[0].after, "3.8");
        assert_eq!(card.check, Check::Passed(14));
        assert!(matches!(&s.items[1], Item::Reply(t) if t.starts_with("Done.")));
        s.undo(&mut host, 1);
        assert_eq!(host.calls, vec!["entity_update"]);
        assert_eq!(
            host.text,
            serde_json::from_str::<Value>(&hero(2.4)).unwrap().to_string()
        );
        assert_eq!(s.cards().next().unwrap().state, CardState::Undone);
    }

    /// The agent left the scene file broken: a card still holds the text before, and its
    /// Undo puts that text back whole.
    #[test]
    fn a_scene_left_broken_gets_a_card_whose_undo_restores_it() {
        let mut host = Fake {
            text: hero(2.4),
            next: vec![AgentEvent::Done {
                ok: true,
                text: "Done.".into(),
            }],
            after: None,
            calls: Vec::new(),
            open: false,
            loads: 0,
        };
        let mut s = Studio::new(Editor::new("s.scene.json", sim()), &host.text);
        s.send(&mut host, "make the hero jump higher");
        host.after = Some("{ \"format\": ".into());
        s.poll(&mut host);
        assert!(!s.busy());
        assert_eq!(s.cards().count(), 1, "no card holds the scene before the change");
        s.undo(&mut host, 1);
        assert_eq!(host.text, hero(2.4));
        assert_eq!(s.cards().next().map(|c| c.state), Some(CardState::Undone));
    }

    #[test]
    fn an_agent_that_cannot_start_leaves_a_problem() {
        struct NoAgent(Fake);
        impl engine_editor::Host for NoAgent {
            fn load(&mut self) -> Result<Sim, Errors> {
                Ok(sim())
            }
            fn call(&mut self, o: &str, i: Value) -> Result<Value, Errors> {
                self.0.call(o, i)
            }
        }
        impl StudioHost for NoAgent {
            fn scene_text(&mut self) -> Result<String, Errors> {
                self.0.scene_text()
            }
            fn restore(&mut self, t: &str) -> Result<(), Errors> {
                self.0.restore(t)
            }
            fn check(&mut self) -> Check {
                Check::Ran(120)
            }
            fn start_agent(&mut self, _p: &str, _r: Option<&str>) -> Result<AgentRun, String> {
                Err("could not start `claude`".into())
            }
        }
        let mut host = NoAgent(Fake {
            text: hero(1.0),
            next: Vec::new(),
            after: None,
            calls: Vec::new(),
            open: false,
            loads: 0,
        });
        let mut s = Studio::new(Editor::new("s", sim()), &hero(1.0));
        s.send(&mut host, "hello");
        assert!(!s.busy());
        assert!(matches!(&s.items[1], Item::Problem { fixable: false, .. }));
    }

    /// Lets the next poll read the scene file again (no waiting in tests).
    fn look_now(s: &mut Studio) {
        if let Some(w) = s.working.as_mut() {
            w.looked = Instant::now() - LIVE_EVERY;
        }
    }

    #[test]
    fn live_edits_reload_the_game_during_the_turn_and_undo_covers_all() {
        let mut host = Fake {
            text: hero(2.4),
            next: vec![AgentEvent::Step("Entity update #1".into())],
            after: None,
            calls: Vec::new(),
            open: true,
            loads: 0,
        };
        let mut s = Studio::new(Editor::new("s", sim()), &host.text);
        assert!(s.live, "live edits are the default");
        s.send(&mut host, "make the hero jump higher");
        // Nothing changed on disk yet: no reload.
        look_now(&mut s);
        s.poll(&mut host);
        assert_eq!(host.loads, 0);
        // The first step lands: the game reloads while the agent still runs.
        host.after = Some(hero(3.0));
        look_now(&mut s);
        s.poll(&mut host);
        assert!(s.busy());
        assert_eq!(host.loads, 1);
        // A broken half-written file is skipped.
        host.after = Some("{\"entities\": [".into());
        look_now(&mut s);
        s.poll(&mut host);
        assert_eq!(host.loads, 1);
        // The second step lands, then the turn ends on that same text: one reload for the
        // step and none extra at the end.
        host.after = Some(hero(3.8));
        look_now(&mut s);
        s.poll(&mut host);
        assert_eq!(host.loads, 2);
        s.stop(&mut host);
        assert_eq!(host.loads, 2);
        let card = s.cards().next().unwrap();
        assert_eq!(
            (card.rows[0].before.as_str(), card.rows[0].after.as_str()),
            ("2.4", "3.8")
        );
    }

    #[test]
    fn with_live_edits_off_the_game_reloads_only_at_the_end() {
        let mut host = Fake {
            text: hero(2.4),
            next: Vec::new(),
            after: None,
            calls: Vec::new(),
            open: true,
            loads: 0,
        };
        let mut s = Studio::new(Editor::new("s", sim()), &host.text);
        s.live = false;
        s.send(&mut host, "make the hero jump higher");
        host.after = Some(hero(3.8));
        look_now(&mut s);
        s.poll(&mut host);
        assert_eq!(host.loads, 0);
        s.stop(&mut host);
        assert_eq!(host.loads, 1);
    }
}
