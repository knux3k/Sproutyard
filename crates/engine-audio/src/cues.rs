//! Music on the beat (decision 0504) and music that goes on across a scene change (decision
//! 0503).
//!
//! [`MusicCues`] beside a [`Music`] gives the piece a tempo and named sections. Its playing
//! state is [`MusicBar`], which the engine adds on the first tick: how many ticks the piece
//! has played, the section and intensity the layers follow now, and the requests waiting for
//! the next beat or bar line (a section, a stinger, a cross-fade to another `Music`). Every
//! field is simulation state, so it is saved, hashed and replayed; the player only places the
//! stems where `MusicBar::tick` says.
//!
//! A bar line is the first tick at or after it: tick `t` covers the music from `t * dt`, so a
//! change lands at most one tick after the line. The test is integer ticks times `dt` in
//! `f64`, which every platform rounds the same way.
//!
//! Ownership: [`step`] reads the components through shared borrows of the world, builds the
//! new `MusicBar` as an owned value, and writes it back once the borrows end.

use crate::SoundBus;
use crate::music::Music;
use bevy_ecs::prelude::*;
use bevy_reflect::Reflect;
use engine_core::scene::SceneId;
use serde_json::{Value, json};

/// Most sections or stingers one `MusicCues` may name (bounded scan per tick).
pub const MAX_CUES: usize = 64;
/// Seconds kira's music clock waits before the stems start (one tick of a 100 Hz clock); the
/// player starts a placed piece this much further in, so stem time equals music time.
pub const CLOCK_LEAD: f64 = 0.01;

/// A named intensity: while the section plays, the layers whose `at` is at most `intensity`
/// sound.
#[derive(Reflect, Debug, Clone, PartialEq)]
pub struct MusicSection {
    pub name: String,
    pub intensity: f32,
}

/// A short sound played over the music on the next beat (or, with `on_bar`, the next bar
/// line), at `mix` times the music's volume, on the music's bus.
#[derive(Reflect, Debug, Clone, PartialEq)]
pub struct MusicStinger {
    pub name: String,
    /// A file, `builtin:` or `bank:` sound.
    pub sound: String,
    pub mix: f32,
    pub on_bar: bool,
}

/// Tempo and named sections for the `Music` on the same entity (decision 0504). With it,
/// a change of section or of `Music::intensity` lands on the next bar line.
#[derive(Component, Reflect, Debug, Clone, PartialEq)]
pub struct MusicCues {
    /// Beats per minute, 1 to 999.
    pub bpm: f32,
    /// Beats in a bar, 1 to 32.
    pub beats_per_bar: u32,
    pub sections: Vec<MusicSection>,
    pub stingers: Vec<MusicStinger>,
}

impl MusicCues {
    /// Seconds of one beat.
    pub fn beat_seconds(&self) -> f64 {
        60.0 / f64::from(self.bpm)
    }

    /// Seconds of one bar.
    pub fn bar_seconds(&self) -> f64 {
        self.beat_seconds() * f64::from(self.beats_per_bar)
    }

    pub fn section(&self, name: &str) -> Option<&MusicSection> {
        self.sections.iter().find(|s| s.name == name)
    }

    pub fn stinger(&self, name: &str) -> Option<&MusicStinger> {
        self.stingers.iter().find(|s| s.name == name)
    }
}

/// Whether music tick `t` is the first tick at or after a line of `period` seconds.
pub fn on_line(t: u64, dt: f64, period: f64) -> bool {
    // The small bias keeps a line that falls exactly on a tick on that tick, whichever way the
    // product rounds.
    let index = |t: u64| (t as f64 * dt / period + 1e-9).floor() as u64;
    t == 0 || index(t) != index(t - 1)
}

/// The playing state of a `MusicCues` piece (decision 0504), added by the engine on the
/// first tick. A scene may give it to start in a section. Requests are names (empty: none)
/// and an entity id (0: none); each is cleared when it lands.
#[derive(Component, Reflect, Debug, Clone, PartialEq, Default)]
pub struct MusicBar {
    /// Ticks the piece has played since it started (0 again once it fell silent).
    pub tick: u64,
    /// The section playing now (empty: none named).
    pub section: String,
    /// The intensity the layers follow now; `Music::intensity` is what was asked for.
    pub intensity: f32,
    /// Section to play from the next bar line.
    pub next: String,
    /// Stinger to play on the next beat or bar line.
    pub stinger: String,
    /// `SceneId` of another `Music` to cross-fade to on the next bar line: this one stops
    /// playing and that one starts, each fading over its own `fade`.
    pub crossfade_to: u64,
}

/// An event for the log: kind, entity, detail.
pub(crate) type Event = (&'static str, Option<u64>, Value);

/// What one tick of the bar clock changed.
#[derive(Debug, Clone, PartialEq)]
pub struct BarStep {
    pub bar: MusicBar,
    /// The asked intensity, when a section set it.
    pub intensity: Option<f32>,
    /// The `Music` to start, when a cross-fade landed.
    pub crossfade_to: Option<u64>,
}

/// One tick of the bar clock of the piece `id`: lands what waits for this beat or bar line
/// and counts the tick. `bar` is the state before the tick (`None`: the piece's first).
pub fn bar_step(
    id: u64,
    cues: &MusicCues,
    music: &Music,
    bar: Option<&MusicBar>,
    bus: Option<&str>,
    dt: f32,
    events: &mut Vec<Event>,
) -> BarStep {
    let mut b = bar.cloned().unwrap_or_else(|| MusicBar {
        intensity: music.intensity,
        ..MusicBar::default()
    });
    let mut out = BarStep {
        bar: MusicBar::default(),
        intensity: None,
        crossfade_to: None,
    };
    let sounding = music.playing || music.layers.iter().any(|l| l.level > 0.0);
    if !sounding {
        // A silent piece starts again from its first bar.
        b.tick = 0;
        b.intensity = music.intensity;
        out.bar = b;
        return out;
    }
    let dt = f64::from(dt);
    let t = b.tick;
    let bar_line = on_line(t, dt, cues.bar_seconds());
    let beat_line = on_line(t, dt, cues.beat_seconds());
    if bar_line {
        if !b.next.is_empty() {
            let next = std::mem::take(&mut b.next);
            match cues.section(&next) {
                Some(s) => {
                    events.push((
                        "music_section",
                        Some(id),
                        json!({ "section": next, "music_tick": t }),
                    ));
                    b.section = next;
                    b.intensity = s.intensity;
                    out.intensity = Some(s.intensity);
                }
                None => events.push(("music_cue_unknown", Some(id), json!({ "section": next }))),
            }
        } else if b.intensity != music.intensity {
            b.intensity = music.intensity;
            events.push((
                "music_intensity",
                Some(id),
                json!({ "intensity": b.intensity, "music_tick": t }),
            ));
        }
        if b.crossfade_to != 0 {
            let to = std::mem::take(&mut b.crossfade_to);
            events.push(("music_crossfade", Some(id), json!({ "to": to, "music_tick": t })));
            out.crossfade_to = Some(to);
        }
    }
    if !b.stinger.is_empty() {
        match cues.stinger(&b.stinger) {
            Some(s) if (s.on_bar && bar_line) || (!s.on_bar && beat_line) => {
                let mut detail =
                    json!({ "sound": s.sound, "gain": s.mix * music.volume, "pan": 0.0, "looping": false });
                if let Some(bus) = bus {
                    detail["bus"] = json!(bus);
                }
                events.push(("sound", None, detail));
                events.push((
                    "music_stinger",
                    Some(id),
                    json!({ "stinger": b.stinger, "music_tick": t }),
                ));
                b.stinger.clear();
            }
            Some(_) => {}
            None => {
                events.push(("music_cue_unknown", Some(id), json!({ "stinger": b.stinger })));
                b.stinger.clear();
            }
        }
    }
    b.tick += 1;
    out.bar = b;
    out
}

/// Runs the bar clock of every piece with `MusicCues` in `all` (sorted by id, none off) and
/// returns the intensity each one's layers follow this tick.
pub(crate) fn step(world: &mut World, all: &[(u64, Entity)], dt: f32, events: &mut Vec<Event>) {
    let mut starts = Vec::new();
    for &(id, e) in all {
        let (Some(cues), Some(music)) = (world.get::<MusicCues>(e), world.get::<Music>(e)) else {
            continue;
        };
        let before = world.get::<MusicBar>(e);
        let bus = world.get::<SoundBus>(e).map(|b| b.bus.as_str());
        let s = bar_step(id, cues, music, before, bus, dt, events);
        let changed = before != Some(&s.bar);
        if let Some(x) = s.intensity
            && let Some(mut m) = world.get_mut::<Music>(e)
        {
            m.intensity = x;
        }
        if let Some(to) = s.crossfade_to {
            if let Some(mut m) = world.get_mut::<Music>(e) {
                m.playing = false;
            }
            starts.push(to);
        }
        if changed {
            world.entity_mut(e).insert(s.bar);
        }
    }
    for to in starts {
        // The target may be any `Music`, also one without cues or one that is off.
        let target = all.iter().find(|(id, _)| *id == to).map(|(_, e)| *e);
        match target.and_then(|e| world.get_mut::<Music>(e)) {
            Some(mut m) => m.playing = true,
            None => events.push(("music_cue_unknown", None, json!({ "crossfade_to": to }))),
        }
    }
}

/// Value rule for `MusicCues`.
pub fn check_cues(value: &mut dyn Reflect) -> Result<(), String> {
    let Some(c) = value.downcast_mut::<MusicCues>() else {
        return Err("a value of another type was given for `MusicCues`".into());
    };
    if !(c.bpm >= 1.0 && c.bpm <= 999.0) {
        return Err("`bpm` must be 1 to 999".into());
    }
    if !(1..=32).contains(&c.beats_per_bar) {
        return Err("`beats_per_bar` must be 1 to 32".into());
    }
    if c.sections.len() > MAX_CUES || c.stingers.len() > MAX_CUES {
        return Err(format!("at most {MAX_CUES} sections and {MAX_CUES} stingers"));
    }
    for (i, s) in c.sections.iter().enumerate() {
        if s.name.is_empty() || c.sections[..i].iter().any(|o| o.name == s.name) {
            return Err(format!("section {i}: names must be set and different"));
        }
        if !s.intensity.is_finite() {
            return Err(format!("section `{}`: `intensity` must be a number", s.name));
        }
    }
    for (i, s) in c.stingers.iter().enumerate() {
        if s.name.is_empty() || c.stingers[..i].iter().any(|o| o.name == s.name) {
            return Err(format!("stinger {i}: names must be set and different"));
        }
        if s.sound.is_empty() || !(0.0..=4.0).contains(&s.mix) {
            return Err(format!(
                "stinger `{}`: needs a `sound` and a `mix` of 0 to 4",
                s.name
            ));
        }
    }
    Ok(())
}

/// A `Music` of a world as the carry-over sees it.
struct Piece {
    id: u64,
    sounds: Vec<String>,
    levels: Vec<f32>,
    bar: Option<MusicBar>,
}

fn pieces(world: &mut World) -> Vec<Piece> {
    let mut q =
        world.query_filtered::<(&SceneId, &Music, Option<&MusicBar>), Without<engine_core::active::Off>>();
    let mut out: Vec<Piece> = q
        .iter(world)
        .map(|(id, m, bar)| Piece {
            id: id.0,
            sounds: m.layers.iter().map(|l| l.sound.clone()).collect(),
            levels: m.layers.iter().map(|l| l.level).collect(),
            // Owned: the old world is dropped after the change.
            bar: bar.cloned(),
        })
        .collect();
    out.sort_by_key(|p| p.id);
    out
}

/// After a scene change (decision 0503): each `Music` of the new scene whose stems are the
/// stems of one still sounding in the old scene, in the same order, takes over its layer
/// levels and, when both have `MusicCues`, its `MusicBar` (without a cross-fade request, as
/// ids are the old scene's). Pairs match in id order, each old piece once. What the new file
/// says it wants (`intensity`, `playing`) stays the new file's; with `MusicCues` an intensity
/// change then lands on the next bar line, as any other.
pub(crate) fn carry(old: &mut World, new: &mut World) {
    let mut from: Vec<Piece> = pieces(old)
        .into_iter()
        .filter(|p| p.levels.iter().any(|l| *l > 0.0))
        .collect();
    if from.is_empty() {
        return;
    }
    let mut q = new.query::<(Entity, &SceneId, &Music)>();
    let mut to: Vec<(u64, Entity)> = q.iter(new).map(|(e, id, _)| (id.0, e)).collect();
    to.sort_by_key(|(id, _)| *id);
    for (_, e) in to {
        let Some(m) = new.get::<Music>(e) else { continue };
        let Some(i) = from.iter().position(|p| {
            p.sounds.len() == m.layers.len() && p.sounds.iter().zip(&m.layers).all(|(s, l)| *s == l.sound)
        }) else {
            continue;
        };
        let p = from.remove(i);
        let cued = new.get::<MusicCues>(e).is_some();
        if let Some(mut m) = new.get_mut::<Music>(e) {
            for (l, level) in m.layers.iter_mut().zip(&p.levels) {
                l.level = *level;
            }
        }
        if cued && let Some(mut bar) = p.bar {
            bar.crossfade_to = 0;
            new.entity_mut(e).insert(bar);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::music::MusicLayer;

    fn cues() -> MusicCues {
        MusicCues {
            bpm: 120.0,
            beats_per_bar: 4,
            sections: vec![
                MusicSection {
                    name: "calm".into(),
                    intensity: 0.0,
                },
                MusicSection {
                    name: "fight".into(),
                    intensity: 2.0,
                },
            ],
            stingers: vec![MusicStinger {
                name: "hit".into(),
                sound: "builtin:beep".into(),
                mix: 0.5,
                on_bar: false,
            }],
        }
    }

    fn music() -> Music {
        Music {
            layers: vec![MusicLayer {
                sound: "a".into(),
                at: 0.0,
                mix: 1.0,
                level: 0.0,
            }],
            intensity: 0.0,
            volume: 1.0,
            fade: 0.0,
            playing: true,
        }
    }

    #[test]
    fn lines_fall_on_the_first_tick_at_or_after_them() {
        let dt = f64::from(1.0f32 / 60.0);
        // 120 BPM in 4/4 at 60 Hz: a bar every 120 ticks, a beat every 30.
        let bars: Vec<u64> = (0..400).filter(|&t| on_line(t, dt, 2.0)).collect();
        assert_eq!(bars, vec![0, 120, 240, 360]);
        let beats = (0..400).filter(|&t| on_line(t, dt, 0.5)).count();
        assert_eq!(beats, 14);
        // 100 BPM in 3/4 (1.8 s bars) is no whole number of ticks: never more than a tick late.
        for t in (1..2000).filter(|&t| on_line(t, dt, 1.8)) {
            let late = t as f64 * dt - (t as f64 * dt / 1.8).floor() * 1.8;
            assert!((0.0..dt + 1e-9).contains(&late), "tick {t} is {late} s late");
        }
    }

    #[test]
    fn a_section_asked_mid_bar_lands_on_the_next_bar_line() {
        let (c, mut m) = (cues(), music());
        let mut bar: Option<MusicBar> = None;
        let mut events = Vec::new();
        let mut landed = None;
        for t in 0..300u64 {
            if t == 50 {
                let b = bar.as_mut().unwrap();
                b.next = "fight".into();
            }
            let s = bar_step(7, &c, &m, bar.as_ref(), None, 1.0 / 60.0, &mut events);
            if let Some(x) = s.intensity {
                m.intensity = x;
                landed.get_or_insert(t);
            }
            bar = Some(s.bar);
        }
        assert_eq!(landed, Some(120));
        let b = bar.unwrap();
        assert_eq!((b.section.as_str(), b.intensity, b.tick), ("fight", 2.0, 300));
        assert_eq!(events[0].0, "music_section");
        // A plain intensity change also waits for the bar line.
        m.intensity = 1.0;
        let mut bar = Some(b);
        let mut at = None;
        for t in 300..500u64 {
            let s = bar_step(7, &c, &m, bar.as_ref(), None, 1.0 / 60.0, &mut events);
            if s.bar.intensity == 1.0 {
                at.get_or_insert(t);
            }
            bar = Some(s.bar);
        }
        assert_eq!(at, Some(360));
    }

    #[test]
    fn stingers_wait_for_the_beat_and_crossfades_for_the_bar() {
        let (c, m) = (cues(), music());
        let mut bar = MusicBar {
            tick: 31,
            stinger: "hit".into(),
            crossfade_to: 9,
            ..MusicBar::default()
        };
        let mut events = Vec::new();
        let mut sting = None;
        let mut cross = None;
        for t in 31..130u64 {
            let s = bar_step(7, &c, &m, Some(&bar), Some("music"), 1.0 / 60.0, &mut events);
            if s.crossfade_to == Some(9) {
                cross = Some(t);
            }
            if sting.is_none() && s.bar.stinger.is_empty() {
                sting = Some(t);
            }
            bar = s.bar;
        }
        assert_eq!((sting, cross), (Some(60), Some(120)));
        let sound = events.iter().find(|e| e.0 == "sound").unwrap();
        assert_eq!(
            (sound.2["gain"].as_f64(), sound.2["bus"].as_str()),
            (Some(0.5), Some("music"))
        );
        // An unknown name is dropped and logged.
        let mut b = bar;
        b.next = "nope".into();
        b.tick = 0;
        let s = bar_step(7, &c, &m, Some(&b), None, 1.0 / 60.0, &mut events);
        assert!(s.bar.next.is_empty());
        assert_eq!(events.last().unwrap().0, "music_cue_unknown");
    }

    #[test]
    fn a_silent_piece_starts_again_from_its_first_bar() {
        let (c, mut m) = (cues(), music());
        m.playing = false;
        let bar = MusicBar {
            tick: 77,
            ..MusicBar::default()
        };
        let s = bar_step(7, &c, &m, Some(&bar), None, 1.0 / 60.0, &mut Vec::new());
        assert_eq!(s.bar.tick, 0);
    }

    #[test]
    fn the_value_rule_refuses_bad_tempos_and_names() {
        let mut c = cues();
        assert!(check_cues(&mut c).is_ok());
        c.bpm = 0.0;
        assert!(check_cues(&mut c).is_err());
        let mut c = cues();
        c.sections[1].name = "calm".into();
        assert!(check_cues(&mut c).is_err());
        let mut c = cues();
        c.beats_per_bar = 0;
        assert!(check_cues(&mut c).is_err());
    }
}
