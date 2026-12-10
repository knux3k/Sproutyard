//! Gamepads for windowed play (decisions 0172 and 0515).
//!
//! [`Gamepads::poll`] drains the OS controller events and returns device inputs in the action
//! map format: `pad:<Button>` (value 0..1, analog for triggers) and `axis:<Axis>` (-1..1, stick
//! up and right are +). Names are gilrs's (`pad:South`, `pad:LeftTrigger2`, `pad:DPadUp`,
//! `axis:LeftStickX`, `axis:RightStickY`). By default all connected pads feed the same names
//! (one local player). With [`Gamepads::set_players`] a pad joins a local player slot by its
//! first button press and [`Gamepads::poll_players`] names its inputs `p<slot>:pad:South`
//! (see `engine_input::split_player`). Pads that connect, leave or join are reported as
//! [`Notice`]s, and a pad that goes away releases everything it held. [`Gamepads::rumble`]
//! shakes a player's pad.
//!
//! This crate knows nothing about the simulation: the caller queues the inputs for the next
//! tick, exactly like keys, so recordings replay without a controller. The slot and release
//! logic is plain data ([`PadState`]), tested without a controller.
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
#![deny(clippy::clone_on_ref_ptr)]

use gilrs::ff::{BaseEffect, BaseEffectType, Effect, EffectBuilder, Replay, Ticks};
use gilrs::{EventType, GamepadId, Gilrs};
use std::collections::BTreeMap;
use std::time::{Duration, Instant};

/// Axis values are rounded to this step so stick noise does not flood the input queue.
pub const AXIS_STEP: f32 = 1.0 / 256.0;

/// A button pushed past this joins a pad to a free player slot.
pub const JOIN_AT: f32 = 0.5;

/// Most local players (slots 0 to 3).
pub const MAX_PLAYERS: u8 = 4;

/// Rumble effects playing at once; an older one is cut short for a newer request.
const MAX_EFFECTS: usize = 8;

/// One input change from one controller.
#[derive(Debug, Clone, PartialEq)]
pub struct PadInput {
    pub pad: usize,
    pub input: String,
    pub value: f32,
}

/// What happened to the set of controllers, for a game to show ("pad 2 unplugged").
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Notice {
    /// A controller was plugged in (or found at start).
    Connected { pad: usize },
    /// A controller went away; what it held was released.
    Disconnected { pad: usize },
    /// A pad took a free player slot with its first button press.
    Joined { pad: usize, slot: u8 },
    /// A pad that held a slot went away; the slot is free again.
    Left { pad: usize, slot: u8 },
}

/// One event of the controller backend, reduced to what the slot logic needs.
#[derive(Debug, Clone, PartialEq)]
pub enum Raw {
    Button { pad: usize, name: String, value: f32 },
    Axis { pad: usize, name: String, value: f32 },
    Connected { pad: usize },
    Disconnected { pad: usize },
}

/// An input change with the slot its pad held when it happened.
#[derive(Debug, Clone, PartialEq)]
pub struct Routed {
    pub input: PadInput,
    pub slot: Option<u8>,
}

impl Routed {
    /// The device name for the simulation: `p<slot>:<input>` for a pad with a slot, `None`
    /// for a pad without one (it has not joined, so its input is not heard).
    pub fn player_name(&self) -> Option<String> {
        self.slot.map(|s| format!("p{s}:{}", self.input.input))
    }
}

/// Slots, held inputs and pending notices: everything but the controller backend. Owned
/// by [`Gamepads`]; public so tests and other hosts can drive it with [`Raw`] events.
#[derive(Debug, Default)]
pub struct PadState {
    /// Last value sent per (pad, input), so repeats are dropped and focus loss can release.
    held: BTreeMap<(usize, String), f32>,
    /// Pad to slot; `None` keeps every pad on the shared names.
    players: Option<BTreeMap<usize, u8>>,
    max_players: u8,
    notices: Vec<Notice>,
}

impl PadState {
    /// Turns local players on (up to `max`, at most [`MAX_PLAYERS`]) or, with 0, off.
    pub fn set_players(&mut self, max: u8) {
        self.max_players = max.min(MAX_PLAYERS);
        self.players = (self.max_players > 0).then(BTreeMap::new);
    }

    /// The slot of a pad, when players are on and it joined.
    pub fn slot_of(&self, pad: usize) -> Option<u8> {
        self.players.as_ref()?.get(&pad).copied()
    }

    /// The pad that holds a slot.
    pub fn pad_of(&self, slot: u8) -> Option<usize> {
        self.players
            .as_ref()?
            .iter()
            .find_map(|(p, s)| (*s == slot).then_some(*p))
    }

    /// Pads that hold a slot now.
    pub fn joined(&self) -> usize {
        self.players.as_ref().map_or(0, BTreeMap::len)
    }

    /// Notices since the last call.
    pub fn take_notices(&mut self) -> Vec<Notice> {
        std::mem::take(&mut self.notices)
    }

    /// Applies one backend event: the input changes it causes (repeats dropped, a leaving pad
    /// releasing all it held), in order.
    pub fn feed(&mut self, raw: Raw) -> Vec<Routed> {
        let (pad, input, value) = match raw {
            Raw::Button { pad, name, value } => {
                if value > JOIN_AT {
                    self.join(pad);
                }
                (pad, format!("pad:{name}"), value.clamp(0.0, 1.0))
            }
            Raw::Axis { pad, name, value } => (pad, format!("axis:{name}"), quantize(value)),
            Raw::Connected { pad } => {
                self.notices.push(Notice::Connected { pad });
                return Vec::new();
            }
            Raw::Disconnected { pad } => {
                let out = self.release_pad(Some(pad));
                self.notices.push(Notice::Disconnected { pad });
                if let Some(slot) = self.players.as_mut().and_then(|p| p.remove(&pad)) {
                    self.notices.push(Notice::Left { pad, slot });
                }
                return out;
            }
        };
        if input.ends_with("Unknown") {
            return Vec::new();
        }
        let last = self.held.get(&(pad, input.clone())).copied().unwrap_or(0.0);
        if last == value {
            return Vec::new();
        }
        if value == 0.0 {
            self.held.remove(&(pad, input.clone()));
        } else {
            self.held.insert((pad, input.clone()), value);
        }
        vec![self.route(PadInput { pad, input, value })]
    }

    /// Releases everything one pad (or all pads) holds, as input changes to 0.
    pub fn release_pad(&mut self, pad: Option<usize>) -> Vec<Routed> {
        let keys: Vec<_> = self
            .held
            .keys()
            .filter(|(p, _)| pad.is_none_or(|x| x == *p))
            .cloned()
            .collect();
        keys.into_iter()
            .map(|k| {
                self.held.remove(&k);
                self.route(PadInput {
                    pad: k.0,
                    input: k.1,
                    value: 0.0,
                })
            })
            .collect()
    }

    fn route(&self, input: PadInput) -> Routed {
        let slot = self.slot_of(input.pad);
        Routed { input, slot }
    }

    /// The lowest free slot goes to a pad pressing a button for the first time.
    fn join(&mut self, pad: usize) {
        let Some(players) = self.players.as_mut() else {
            return;
        };
        if players.contains_key(&pad) {
            return;
        }
        let free = (0..self.max_players).find(|s| !players.values().any(|t| t == s));
        if let Some(slot) = free {
            players.insert(pad, slot);
            self.notices.push(Notice::Joined { pad, slot });
        }
    }
}

/// Connected controllers.
pub struct Gamepads {
    gilrs: Gilrs,
    state: PadState,
    /// Rumble effects that are playing: an effect stops when dropped, so they are kept until
    /// their time is up.
    effects: Vec<(Effect, Instant)>,
}

impl Gamepads {
    /// Opens the controller backend. Fails (with a message) when the OS backend is missing,
    /// for example no udev on Linux; windowed play then runs without gamepads.
    pub fn new() -> Result<Self, String> {
        let gilrs = match Gilrs::new() {
            Ok(g) => g,
            Err(gilrs::Error::NotImplemented(g)) => g,
            Err(e) => return Err(format!("gamepads unavailable: {e}")),
        };
        Ok(Self {
            gilrs,
            state: PadState::default(),
            effects: Vec::new(),
        })
    }

    /// Turns local players on for up to `max` players (0 turns them off, the default).
    pub fn set_players(&mut self, max: u8) {
        self.state.set_players(max);
    }

    /// Names of the controllers connected now.
    pub fn connected(&self) -> Vec<String> {
        self.gilrs.gamepads().map(|(_, g)| g.name().to_string()).collect()
    }

    /// Number of controllers connected now.
    pub fn count(&self) -> usize {
        self.gilrs.gamepads().count()
    }

    /// Pads that hold a player slot now.
    pub fn joined(&self) -> usize {
        self.state.joined()
    }

    /// Whether a pad holds a slot, and which.
    pub fn slot_of(&self, pad: usize) -> Option<u8> {
        self.state.slot_of(pad)
    }

    /// Notices since the last call (connect, leave, join).
    pub fn take_notices(&mut self) -> Vec<Notice> {
        self.state.take_notices()
    }

    fn drain(&mut self) -> Vec<Routed> {
        self.effects.retain(|(_, end)| *end > Instant::now());
        let mut out = Vec::new();
        while let Some(ev) = self.gilrs.next_event() {
            let pad = usize::from(ev.id);
            let raw = match ev.event {
                EventType::ButtonChanged(b, value, _) => Raw::Button {
                    pad,
                    name: format!("{b:?}"),
                    value,
                },
                EventType::AxisChanged(a, value, _) => Raw::Axis {
                    pad,
                    name: format!("{a:?}"),
                    value,
                },
                EventType::Connected => Raw::Connected { pad },
                EventType::Disconnected => Raw::Disconnected { pad },
                _ => continue,
            };
            out.extend(self.state.feed(raw));
        }
        out
    }

    /// Every change since the last call, per controller.
    pub fn poll_by_pad(&mut self) -> Vec<PadInput> {
        self.drain().into_iter().map(|r| r.input).collect()
    }

    /// Every change since the last call, all controllers merged (one local player): per input
    /// name the value of the controller that changed last.
    pub fn poll(&mut self) -> Vec<(String, f32)> {
        merge(self.poll_by_pad())
    }

    /// Every change since the last call as `p<slot>:<input>` for the pads that hold a slot
    /// (the press that joins one is included). Pads without a slot are not heard.
    pub fn poll_players(&mut self) -> Vec<(String, f32)> {
        named(self.drain())
    }

    /// Sets every held button and axis back to 0 (window lost focus, pad unplugged).
    pub fn release_all(&mut self) -> Vec<(String, f32)> {
        merge(
            self.state
                .release_pad(None)
                .into_iter()
                .map(|r| r.input)
                .collect(),
        )
    }

    /// [`Gamepads::release_all`] with the players' names.
    pub fn release_all_players(&mut self) -> Vec<(String, f32)> {
        named(self.state.release_pad(None))
    }

    /// Shakes the pad of local player `player` (every connected pad when players are off): the
    /// heavy motor at `low`, the light one at `high` (0 to 1), for `seconds`. Returns how many
    /// pads got the effect; a pad without motors is skipped.
    pub fn rumble(&mut self, player: u32, low: f32, high: f32, seconds: f32) -> Result<usize, String> {
        let ids: Vec<GamepadId> = self
            .gilrs
            .gamepads()
            .filter(|(id, g)| {
                g.is_ff_supported()
                    && match (self.state.players.is_some(), u8::try_from(player)) {
                        (false, _) => true,
                        (true, Ok(slot)) => self.state.pad_of(slot) == Some(usize::from(*id)),
                        (true, Err(_)) => false,
                    }
            })
            .map(|(id, _)| id)
            .collect();
        if ids.is_empty() {
            return Ok(0);
        }
        let ms = (seconds.clamp(0.0, 10.0) * 1000.0).round() as u32;
        if ms == 0 {
            return Ok(0);
        }
        let play = Replay {
            play_for: Ticks::from_ms(ms),
            ..Default::default()
        };
        let effect = EffectBuilder::new()
            .add_effect(BaseEffect {
                kind: BaseEffectType::Strong {
                    magnitude: magnitude(low),
                },
                scheduling: play,
                ..Default::default()
            })
            .add_effect(BaseEffect {
                kind: BaseEffectType::Weak {
                    magnitude: magnitude(high),
                },
                scheduling: play,
                ..Default::default()
            })
            .gamepads(&ids)
            .finish(&mut self.gilrs)
            .map_err(|e| format!("rumble failed: {e}"))?;
        effect.play().map_err(|e| format!("rumble failed: {e}"))?;
        if self.effects.len() >= MAX_EFFECTS {
            self.effects.remove(0);
        }
        self.effects
            .push((effect, Instant::now() + Duration::from_millis(u64::from(ms))));
        Ok(ids.len())
    }
}

/// A strength 0..1 as the motor's 16-bit magnitude (not a number is off).
pub fn magnitude(v: f32) -> u16 {
    if v.is_finite() {
        (v.clamp(0.0, 1.0) * f32::from(u16::MAX)).round() as u16
    } else {
        0
    }
}

/// Rounds an axis value to [`AXIS_STEP`] and clamps it to -1..1.
pub fn quantize(v: f32) -> f32 {
    ((v / AXIS_STEP).round() * AXIS_STEP).clamp(-1.0, 1.0)
}

/// Keeps the last change per input name, in first-seen order.
fn merge(inputs: Vec<PadInput>) -> Vec<(String, f32)> {
    let mut out: Vec<(String, f32)> = Vec::new();
    for i in inputs {
        match out.iter_mut().find(|(n, _)| *n == i.input) {
            Some(slot) => slot.1 = i.value,
            None => out.push((i.input, i.value)),
        }
    }
    out
}

/// The player-named changes, the last per name, in first-seen order.
fn named(routed: Vec<Routed>) -> Vec<(String, f32)> {
    let mut out: Vec<(String, f32)> = Vec::new();
    for r in routed {
        let Some(name) = r.player_name() else {
            continue;
        };
        match out.iter_mut().find(|(n, _)| *n == name) {
            Some(slot) => slot.1 = r.input.value,
            None => out.push((name, r.input.value)),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn button(pad: usize, name: &str, value: f32) -> Raw {
        Raw::Button {
            pad,
            name: name.into(),
            value,
        }
    }
    fn axis(pad: usize, name: &str, value: f32) -> Raw {
        Raw::Axis {
            pad,
            name: name.into(),
            value,
        }
    }
    fn feed_all(s: &mut PadState, raws: Vec<Raw>) -> Vec<Routed> {
        raws.into_iter().flat_map(|r| s.feed(r)).collect()
    }

    #[test]
    fn axis_values_are_quantized_and_clamped() {
        assert_eq!(quantize(0.0), 0.0);
        assert_eq!(quantize(0.001), 0.0);
        assert_eq!(quantize(0.5), 0.5);
        assert_eq!(quantize(1.7), 1.0);
        assert_eq!(quantize(-1.2), -1.0);
    }

    #[test]
    fn merge_keeps_the_last_value_per_name() {
        let p = |pad, input: &str, value| PadInput {
            pad,
            input: input.into(),
            value,
        };
        let merged = merge(vec![
            p(0, "axis:LeftStickX", 0.5),
            p(0, "pad:South", 1.0),
            p(1, "axis:LeftStickX", -0.25),
        ]);
        assert_eq!(
            merged,
            vec![("axis:LeftStickX".into(), -0.25), ("pad:South".into(), 1.0)]
        );
    }

    #[test]
    fn rumble_strength_becomes_a_motor_magnitude() {
        assert_eq!(magnitude(0.0), 0);
        assert_eq!(magnitude(1.0), u16::MAX);
        assert_eq!(magnitude(2.0), u16::MAX);
        assert_eq!(magnitude(-1.0), 0);
        assert_eq!(magnitude(f32::NAN), 0);
        assert_eq!(magnitude(0.5), 32768);
    }

    #[test]
    fn without_players_every_pad_keeps_the_shared_names() {
        let mut s = PadState::default();
        let out = feed_all(&mut s, vec![button(0, "South", 1.0), button(1, "South", 1.0)]);
        assert_eq!(out.len(), 2);
        assert!(out.iter().all(|r| r.slot.is_none()));
        assert!(s.take_notices().is_empty(), "nobody joins with players off");
    }

    #[test]
    fn pads_join_slots_by_their_first_press_and_free_them_on_leaving() {
        let mut s = PadState::default();
        s.set_players(2);
        // A stick moved before any press is not heard: the pad has no slot yet.
        let out = feed_all(&mut s, vec![axis(7, "LeftStickX", 1.0)]);
        assert_eq!(out[0].slot, None);
        assert_eq!(out[0].player_name(), None);
        // Pad 7 presses a button: slot 0, and the press itself is heard under it.
        let out = feed_all(&mut s, vec![button(7, "South", 1.0)]);
        assert_eq!(out[0].player_name().as_deref(), Some("p0:pad:South"));
        // Pad 3 joins slot 1; a third pad finds both taken.
        feed_all(&mut s, vec![button(3, "Start", 1.0), button(9, "South", 1.0)]);
        assert_eq!(
            (s.slot_of(7), s.slot_of(3), s.slot_of(9)),
            (Some(0), Some(1), None)
        );
        assert_eq!(
            s.take_notices(),
            vec![
                Notice::Joined { pad: 7, slot: 0 },
                Notice::Joined { pad: 3, slot: 1 }
            ]
        );
        // Pad 7 holds South and a stick, then unplugs: all of it is released under slot 0.
        feed_all(&mut s, vec![axis(7, "LeftStickX", 0.5)]);
        let out = s.feed(Raw::Disconnected { pad: 7 });
        let mut names: Vec<_> = out
            .iter()
            .map(|r| (r.player_name().unwrap(), r.input.value))
            .collect();
        names.sort_by(|a, b| a.0.cmp(&b.0));
        assert_eq!(
            names,
            vec![
                ("p0:axis:LeftStickX".to_string(), 0.0),
                ("p0:pad:South".to_string(), 0.0)
            ]
        );
        assert_eq!(
            s.take_notices(),
            vec![Notice::Disconnected { pad: 7 }, Notice::Left { pad: 7, slot: 0 }]
        );
        // Slot 0 is free: the waiting pad 9 takes it with its next press.
        feed_all(&mut s, vec![button(9, "South", 0.0), button(9, "South", 1.0)]);
        assert_eq!(s.slot_of(9), Some(0));
        assert_eq!(s.pad_of(0), Some(9));
        assert_eq!(s.joined(), 2);
    }

    #[test]
    fn repeats_are_dropped_and_focus_loss_releases_everything() {
        let mut s = PadState::default();
        s.set_players(2);
        let out = feed_all(
            &mut s,
            vec![
                button(0, "South", 1.0),
                button(0, "South", 1.0),
                axis(0, "LeftStickY", 0.001),
            ],
        );
        assert_eq!(out.len(), 1, "the repeat and the noise are dropped");
        let out = s.release_pad(None);
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].player_name().as_deref(), Some("p0:pad:South"));
        assert_eq!(out[0].input.value, 0.0);
        assert!(s.release_pad(None).is_empty());
    }

    #[test]
    fn connecting_is_reported_without_an_input() {
        let mut s = PadState::default();
        assert!(s.feed(Raw::Connected { pad: 2 }).is_empty());
        assert_eq!(s.take_notices(), vec![Notice::Connected { pad: 2 }]);
        assert!(s.take_notices().is_empty());
    }
}
