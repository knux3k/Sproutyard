//! Captions for sounds (decision 0687, roadmap A11Y-1): the sounds a player cannot hear, shown
//! as text.
//!
//! What a game decides is scene data. The resource [`SoundCaptions`] names the sounds that get
//! a caption (a text key, an importance, a speaker), and a scene draws them with a `UiText`
//! holding the token `{captions}` (and, to give it a background that follows the player's
//! settings, a [`CaptionBox`] on the text and on the panel behind it). A script can post a
//! caption with no sound (`engine.caption`, or [`post_caption`] from Rust).
//!
//! What a machine shows is presentation. [`CaptionBoard`] is never registered, saved or hashed
//! and no system reads it: the settings host calls [`update`] before each tick, which reads the
//! new `sound` and `caption_request` events of the event log (the same events the sound player
//! acts on) and keeps the lines that are still showing. A scene with no caption table, or a
//! player with captions off, draws nothing and runs and hashes as before.
//!
//! The rules that keep it readable: a sound too quiet to hear (after its bus and master volume)
//! gets no line; a caption already showing is extended, never doubled; a looping sound captions
//! once until its entity stops it; at most [`MAX_LINES`] lines show, and the least important
//! (then the oldest) go first.
//!
//! Ownership: the board owns its lines as plain `String`s; [`update`] takes the board out of
//! the world, reads the log through shared borrows, and puts the board back (in C terms: a
//! struct copied out, changed and written back, so no pointer into the log outlives the call).

use crate::builtin::FixedStep;
use crate::module::EventLog;
use crate::strings::Translations;
use bevy_ecs::prelude::*;
use bevy_reflect::Reflect;
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};

/// Event kind of a caption with no sound.
pub const REQUEST: &str = "caption_request";
/// Most lines showing at once.
pub const MAX_LINES: usize = 4;
/// Most entries of a [`SoundCaptions`] that are looked at.
pub const MAX_ENTRIES: usize = 256;
/// A sound whose gain (after bus and master volume) is under this is not audible.
pub const AUDIBLE: f32 = 0.02;
/// A source this far to one side (a pan from -1 to 1) gets a direction mark.
pub const SIDE: f32 = 0.35;
/// Seconds a caption shows: this plus one per importance step.
pub const BASE_SECONDS: f32 = 2.0;
/// Longest a request may ask a caption to show, in seconds.
pub const MAX_SECONDS: f32 = 30.0;
/// Highest importance (0 is background, 1 usual, 2 important, 3 must not be missed).
pub const MAX_IMPORTANCE: u8 = 3;
/// Largest and smallest text scale a player may set.
pub const SIZE: (f32, f32) = (0.75, 2.0);

/// One sound's caption.
#[derive(Reflect, Debug, Clone, PartialEq)]
pub struct CaptionEntry {
    /// The sound it is for: a file, `builtin:` or `bank:` name, as the sound event names it.
    pub sound: String,
    /// The text key (`{t:key}`, decision 0680) drawn for it.
    pub key: String,
    /// The text drawn when the game has no string tables (the key itself when empty).
    pub text: String,
    /// 0 to 3: how long it shows and how late it is dropped when the lines are full.
    pub importance: u8,
    /// Who speaks, for a spoken line: text or a `{t:key}`. Empty for none.
    pub speaker: String,
}

/// The sounds that get a caption (a scene resource). Without it nothing is captioned from
/// sounds; posted captions still show.
#[derive(Resource, Reflect, Debug, Clone, PartialEq, Default)]
pub struct SoundCaptions {
    /// The sounds that get a caption.
    pub entries: Vec<CaptionEntry>,
}

/// Marks the nodes of the caption area: the `UiText` with `{captions}` and the panel behind
/// it. They are drawn only while a caption shows, the text at the player's caption size and
/// the panel at the player's background opacity. Presentation only: no system reads it.
#[derive(Component, Reflect, Debug, Clone, Copy, PartialEq, Default)]
pub struct CaptionBox {}

/// One line showing.
#[derive(Debug, Clone, PartialEq)]
pub struct CaptionLine {
    /// What was captioned (key and speaker), to extend a line instead of doubling it.
    pub id: String,
    /// The text to draw, tokens unresolved (so a language switch changes it at once).
    pub template: String,
    /// 0 to 3 (see [`MAX_IMPORTANCE`]).
    pub importance: u8,
    /// The tick it was heard.
    pub born: u64,
    /// The tick it goes.
    pub until: u64,
}

/// What a machine shows now (never registered, saved or hashed).
#[derive(Resource, Debug, Clone, Default, PartialEq)]
pub struct CaptionBoard {
    /// The lines showing, oldest first.
    pub lines: Vec<CaptionLine>,
    /// The player's text scale.
    pub size: f32,
    /// The player's panel opacity, 0 to 1.
    pub background: f32,
    /// Events of the log already read (an absolute position, [`EventLog::end`]).
    pub read_to: u64,
    /// Looping sounds already captioned: `(sound, entity)`.
    looping: BTreeSet<(String, Option<u64>)>,
}

impl CaptionBoard {
    /// The lines as one text, oldest first, still holding tokens.
    pub fn text(&self) -> String {
        let mut out = String::new();
        for (i, l) in self.lines.iter().enumerate() {
            if i > 0 {
                out.push('\n');
            }
            out.push_str(&l.template);
        }
        out
    }
}

/// What the player chose (the settings host fills it).
#[derive(Debug, Clone, PartialEq)]
pub struct CaptionOptions {
    /// Captions on.
    pub on: bool,
    /// Text scale ([`SIZE`]).
    pub size: f32,
    /// Panel opacity, 0 to 1.
    pub background: f32,
    /// Volume per bus, `master` included (1 for a bus not listed).
    pub volumes: BTreeMap<String, f32>,
}

impl Default for CaptionOptions {
    fn default() -> Self {
        Self {
            on: false,
            size: 1.0,
            background: 0.6,
            volumes: BTreeMap::new(),
        }
    }
}

/// A caption with no sound.
#[derive(Debug, Clone, PartialEq)]
pub struct CaptionRequest {
    /// The text key.
    pub key: String,
    /// Drawn when the game has no string tables.
    pub text: String,
    /// Who speaks; empty for none.
    pub speaker: String,
    /// 0 to 3 (see [`MAX_IMPORTANCE`]).
    pub importance: u8,
    /// How long it shows; 0 takes the importance's time.
    pub seconds: f32,
    /// -1 (left) to 1 (right); inside [`SIDE`] draws no mark.
    pub pan: f32,
}

impl CaptionRequest {
    /// A caption for `key` with the usual importance, no speaker and no side.
    pub fn new(key: &str) -> Self {
        Self {
            key: key.to_string(),
            text: String::new(),
            speaker: String::new(),
            importance: 1,
            seconds: 0.0,
            pan: 0.0,
        }
    }

    /// The event detail the log keeps.
    pub fn detail(&self) -> Value {
        json!({
            "key": self.key,
            "text": self.text,
            "speaker": self.speaker,
            "importance": self.importance,
            "seconds": self.seconds,
            "pan": self.pan,
        })
    }
}

/// Posts a caption from Rust game code: the same as `engine.caption`.
pub fn post_caption(world: &mut World, request: &CaptionRequest) {
    let tick = world
        .get_resource::<crate::builtin::SimClock>()
        .map_or(0, |c| c.tick);
    if let Some(mut log) = world.get_resource_mut::<EventLog>() {
        log.push(tick, REQUEST, None, None, request.detail());
    }
}

/// How the tokens of `{captions}` are drawn: `text` with the token replaced by the board's lines
/// (nothing without a board). Borrows when the token is absent.
pub fn expand<'a>(text: &'a str, board: Option<&CaptionBoard>) -> std::borrow::Cow<'a, str> {
    if !text.contains("{captions}") {
        return std::borrow::Cow::Borrowed(text);
    }
    let lines = board.map(CaptionBoard::text).unwrap_or_default();
    std::borrow::Cow::Owned(text.replace("{captions}", &lines))
}

/// True when the nodes of the caption area should be drawn: a caption shows.
pub fn showing(board: Option<&CaptionBoard>) -> bool {
    board.is_some_and(|b| !b.lines.is_empty())
}

/// How the caption area is drawn now, read once per frame (decision 0687).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Look {
    shown: Option<Applied>,
}

/// The player's choices for the caption area.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Applied {
    /// Text scale.
    pub size: f32,
    /// Panel opacity, 0 to 1.
    pub background: f32,
}

impl Look {
    /// Reads the board once for a frame.
    pub fn of(world: &World) -> Self {
        let board = world
            .get_resource::<CaptionBoard>()
            .filter(|b| !b.lines.is_empty());
        Self {
            shown: board.map(|b| Applied {
                size: b.size,
                background: b.background,
            }),
        }
    }

    /// `None` for a node outside the caption area, `Some(None)` for one inside it while no
    /// caption shows (not drawn), else the player's size and background.
    pub fn for_entity(&self, world: &World, e: Entity) -> Option<Option<Applied>> {
        world.get::<CaptionBox>(e).map(|_| self.shown)
    }
}

/// Reads the log's new events and keeps `world`'s [`CaptionBoard`] up to date at `tick`; with
/// captions off the board is removed. Cheap when nothing new happened.
pub fn update(world: &mut World, tick: u64, opts: &CaptionOptions) {
    if !opts.on {
        world.remove_resource::<CaptionBoard>();
        return;
    }
    let mut board = world.remove_resource::<CaptionBoard>().unwrap_or_default();
    board.size = opts.size.clamp(SIZE.0, SIZE.1);
    board.background = opts.background.clamp(0.0, 1.0);
    read(world, tick, opts, &mut board);
    board.lines.retain(|l| l.until > tick);
    world.insert_resource(board);
}

fn read(world: &World, tick: u64, opts: &CaptionOptions, board: &mut CaptionBoard) {
    let Some(log) = world.get_resource::<EventLog>() else {
        return;
    };
    // A world restored to an earlier tick has fewer events than were read: start again.
    if board.read_to > log.end() {
        board.read_to = 0;
        board.lines.clear();
        board.looping.clear();
    }
    let dt = world
        .get_resource::<FixedStep>()
        .map_or(crate::builtin::DEFAULT_DT, |s| s.dt);
    let ticks = |seconds: f32| (seconds / dt).ceil().max(1.0) as u64;
    let entries = world.get_resource::<SoundCaptions>();
    // With string tables a text is its key; without them it is the entry's own text.
    let tables = world.contains_resource::<Translations>();
    let master = opts.volumes.get("master").copied().unwrap_or(1.0);
    let mut fresh: Vec<(u64, CaptionLine, i8)> = Vec::new();
    for e in log.since(board.read_to) {
        match e.kind.as_str() {
            "sound" => {
                let Some(entry) = entries.and_then(|c| {
                    c.entries
                        .iter()
                        .take(MAX_ENTRIES)
                        .find(|x| Some(x.sound.as_str()) == e.detail["sound"].as_str())
                }) else {
                    continue;
                };
                let bus = e.detail["bus"]
                    .as_str()
                    .and_then(|b| opts.volumes.get(b))
                    .copied();
                let gain = e.detail["gain"].as_f64().unwrap_or(1.0) as f32 * master * bus.unwrap_or(1.0);
                if gain < AUDIBLE {
                    continue;
                }
                if e.detail["looping"].as_bool() == Some(true)
                    && !board.looping.insert((entry.sound.clone(), e.entity))
                {
                    continue;
                }
                let pan = e.detail["pan"].as_f64().unwrap_or(0.0) as f32;
                let body = if tables {
                    format!("{{t:{}}}", entry.key)
                } else if entry.text.is_empty() {
                    entry.key.clone()
                } else {
                    entry.text.clone()
                };
                let seconds = BASE_SECONDS + f32::from(entry.importance.min(MAX_IMPORTANCE));
                fresh.push((
                    e.tick,
                    line(
                        &entry.key,
                        &entry.speaker,
                        &body,
                        entry.importance,
                        e.tick,
                        ticks(seconds),
                    ),
                    side(pan),
                ));
            }
            "sound_stop" => {
                if let Some(id) = e.detail["entity"].as_u64() {
                    board.looping.retain(|(_, who)| *who != Some(id));
                }
            }
            REQUEST => {
                let d = &e.detail;
                let text = |k: &str| d[k].as_str().unwrap_or_default().to_string();
                let key = text("key");
                if key.is_empty() {
                    continue;
                }
                let own = text("text");
                let body = if tables {
                    format!("{{t:{key}}}")
                } else if own.is_empty() {
                    key.clone()
                } else {
                    own
                };
                let importance = d["importance"]
                    .as_u64()
                    .unwrap_or(1)
                    .min(u64::from(MAX_IMPORTANCE)) as u8;
                let asked = d["seconds"].as_f64().unwrap_or(0.0) as f32;
                let seconds = if asked > 0.0 {
                    asked.min(MAX_SECONDS)
                } else {
                    BASE_SECONDS + f32::from(importance)
                };
                let pan = d["pan"].as_f64().unwrap_or(0.0) as f32;
                fresh.push((
                    e.tick,
                    line(&key, &text("speaker"), &body, importance, e.tick, ticks(seconds)),
                    side(pan),
                ));
            }
            _ => {}
        }
    }
    board.read_to = log.end();
    for (_, mut new, side) in fresh {
        // Already over by now (the first read of a long log): nothing to show.
        if new.until <= tick {
            continue;
        }
        if let Some(old) = board.lines.iter_mut().find(|l| l.id == new.id) {
            old.until = old.until.max(new.until);
            old.importance = old.importance.max(new.importance);
            continue;
        }
        new.template = match side {
            -1 => format!("< {}", new.template),
            1 => format!("{} >", new.template),
            _ => new.template,
        };
        board.lines.push(new);
        if board.lines.len() > MAX_LINES
            && let Some(drop) =
                (0..board.lines.len()).min_by_key(|&i| (board.lines[i].importance, board.lines[i].born, i))
        {
            board.lines.remove(drop);
        }
    }
}

/// -1, 0 or 1: which side a pan puts the sound on.
fn side(pan: f32) -> i8 {
    if pan <= -SIDE {
        -1
    } else if pan >= SIDE {
        1
    } else {
        0
    }
}

/// A line for `body`, spoken by `speaker` when there is one.
fn line(key: &str, speaker: &str, body: &str, importance: u8, born: u64, life: u64) -> CaptionLine {
    CaptionLine {
        id: format!("{key}|{speaker}"),
        template: if speaker.is_empty() {
            body.to_string()
        } else {
            format!("{speaker}: {body}")
        },
        importance: importance.min(MAX_IMPORTANCE),
        born,
        until: born + life,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn world(entries: &[(&str, &str, u8)]) -> World {
        let mut w = World::new();
        w.insert_resource(EventLog::default());
        w.insert_resource(SoundCaptions {
            entries: entries
                .iter()
                .map(|(s, k, i)| CaptionEntry {
                    sound: (*s).into(),
                    key: (*k).into(),
                    text: String::new(),
                    importance: *i,
                    speaker: String::new(),
                })
                .collect(),
        });
        w
    }

    fn sound(w: &mut World, tick: u64, name: &str, gain: f64, pan: f64, looping: bool, entity: Option<u64>) {
        w.resource_mut::<EventLog>().push(
            tick,
            "sound",
            entity,
            None,
            json!({ "sound": name, "gain": gain, "pan": pan, "looping": looping }),
        );
    }

    fn on() -> CaptionOptions {
        CaptionOptions {
            on: true,
            ..CaptionOptions::default()
        }
    }

    fn shown(w: &World) -> Vec<String> {
        w.resource::<CaptionBoard>()
            .lines
            .iter()
            .map(|l| l.template.clone())
            .collect()
    }

    #[test]
    fn a_heard_sound_shows_its_key_with_a_side_mark_and_a_quiet_one_does_not() {
        let mut w = world(&[("door", "door", 1), ("hum", "hum", 0)]);
        sound(&mut w, 1, "door", 0.8, -0.9, false, None);
        sound(&mut w, 1, "hum", 0.001, 0.0, false, None);
        sound(&mut w, 1, "other", 1.0, 0.0, false, None);
        update(&mut w, 1, &on());
        assert_eq!(shown(&w), vec!["< door"]);
    }

    #[test]
    fn a_repeat_extends_the_line_and_a_loop_shows_once_until_stopped() {
        let mut w = world(&[("step", "step", 1), ("wind", "wind", 0)]);
        sound(&mut w, 1, "step", 1.0, 0.0, false, None);
        sound(&mut w, 30, "step", 1.0, 0.0, false, None);
        sound(&mut w, 30, "wind", 1.0, 0.0, true, Some(4));
        sound(&mut w, 31, "wind", 1.0, 0.0, true, Some(4));
        update(&mut w, 31, &on());
        let b = w.resource::<CaptionBoard>();
        assert_eq!(b.lines.len(), 2);
        // The step was extended by the second one at tick 30, not shown twice.
        assert!(b.lines.iter().any(|l| l.template == "step" && l.until > 150));
        w.resource_mut::<EventLog>()
            .push(32, "sound_stop", None, None, json!({ "entity": 4, "fade": 0.0 }));
        sound(&mut w, 33, "wind", 1.0, 0.0, true, Some(4));
        update(&mut w, 33, &on());
        assert_eq!(shown(&w).iter().filter(|t| *t == "wind").count(), 1);
    }

    #[test]
    fn the_least_important_line_goes_first_when_the_lines_are_full() {
        let mut w = world(&[
            ("a", "a", 0),
            ("b", "b", 2),
            ("c", "c", 2),
            ("d", "d", 2),
            ("e", "e", 2),
        ]);
        for (i, s) in ["a", "b", "c", "d", "e"].iter().enumerate() {
            sound(&mut w, 1 + i as u64, s, 1.0, 0.0, false, None);
        }
        update(&mut w, 5, &on());
        assert_eq!(shown(&w), vec!["b", "c", "d", "e"]);
    }

    #[test]
    fn captions_go_when_their_time_is_over_and_off_removes_the_board() {
        let mut w = world(&[("a", "a", 0)]);
        sound(&mut w, 1, "a", 1.0, 0.0, false, None);
        update(&mut w, 1, &on());
        assert_eq!(shown(&w).len(), 1);
        update(&mut w, 1 + 121, &on());
        assert!(shown(&w).is_empty());
        update(&mut w, 2, &CaptionOptions::default());
        assert!(w.get_resource::<CaptionBoard>().is_none());
    }

    #[test]
    fn a_posted_caption_names_its_speaker_and_the_token_expands_to_the_lines() {
        let mut w = world(&[]);
        let mut r = CaptionRequest::new("npc.hello");
        r.speaker = "Mara".into();
        r.text = "Hello".into();
        post_caption(&mut w, &r);
        update(&mut w, 0, &on());
        assert_eq!(shown(&w), vec!["Mara: Hello"]);
        assert_eq!(
            expand("[{captions}]", w.get_resource::<CaptionBoard>()),
            "[Mara: Hello]"
        );
        assert_eq!(expand("[{captions}]", None), "[]");
    }

    #[test]
    fn a_restored_world_starts_the_board_again() {
        let mut w = world(&[("a", "a", 1)]);
        sound(&mut w, 5, "a", 1.0, 0.0, false, None);
        update(&mut w, 5, &on());
        w.resource_mut::<EventLog>().rewind(5);
        update(&mut w, 4, &on());
        assert!(shown(&w).is_empty());
    }
}
