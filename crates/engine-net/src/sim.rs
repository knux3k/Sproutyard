//! Running lockstep frames on a [`Sim`]: inputs become per-player actions, the roster
//! becomes the `NetPlayers` resource, and snapshots travel as bytes.
//!
//! Player `n`'s action `jump` is the action `p<n>.jump` in the sim (scripts read
//! `engine.action("p1.jump")`). Each peer reads its own devices through its local action
//! map and hands the values to the session; the sim only ever sees the stamped frames.

use crate::lockstep::{Frame, Host, LockstepConfig, RosterEvent};
use crate::stream::StreamSpec;
use crate::wire::{Reader, Writer};
use bevy_ecs::prelude::*;
use bevy_reflect::Reflect;
use engine_core::module::{Module, SimSnapshot};
use engine_core::sim::StateCapture;
use engine_core::{Registry, Sim};
use engine_input::InputEvent;

/// The players in a networked session, by slot (0 is the host). Part of the state hash, so a
/// peer that disagrees about who is playing is caught as a desync.
#[derive(Resource, Reflect, Debug, Clone, PartialEq, Default)]
pub struct NetPlayers {
    /// Occupied slots, ascending.
    pub slots: Vec<u32>,
}

/// Registers [`NetPlayers`]. Add it to the engine of a networked game
/// (`Engine::builder().module(NetModule)`).
pub struct NetModule;

impl Module for NetModule {
    fn name(&self) -> &'static str {
        "net"
    }
    fn register(&self, r: &mut Registry) {
        r.register_resource::<NetPlayers>();
    }
    fn add_systems(&self, _schedule: &mut Schedule) {}
}

/// The sim name of player `slot`'s `action`.
pub fn player_action(slot: u8, action: &str) -> String {
    format!("p{slot}.{action}")
}

/// The slot of a networked player's action name (`p<slot>.<action>`, [`player_action`]).
pub fn player_of(name: &str) -> Option<u8> {
    let (digits, _) = name.strip_prefix('p')?.split_once('.')?;
    if digits.is_empty() || !digits.bytes().all(|c| c.is_ascii_digit()) {
        return None;
    }
    digits.parse().ok()
}

/// Empties a world of its players (decision 0814): no slot in [`NetPlayers`], and no value,
/// held press or queued event of any player's action (`p<slot>.<action>`). A server calls
/// it after loading a save made while people played, so the world starts with nobody in it
/// and each player joins by snapshot; single player calls it on the same file, so both start
/// from the same state hash. Actions without a player prefix are the world's own and stay.
pub fn forget_players(world: &mut World) {
    let of_player = |k: &str| player_of(k).is_some();
    if let Some(mut p) = world.get_resource_mut::<NetPlayers>() {
        p.slots.clear();
    }
    if let Some(mut a) = world.get_resource_mut::<engine_core::actions::ActionState>() {
        a.values.retain(|k, _| !of_player(k));
        a.previous.retain(|k, _| !of_player(k));
    }
    if let Some(mut d) = world.get_resource_mut::<engine_input::DeviceState>() {
        d.devices.retain(|k, _| !of_player(k));
        d.direct.retain(|k, _| !of_player(k));
        d.pressed_at.retain(|k, _| !of_player(k));
        d.previous_press.retain(|k, _| !of_player(k));
    }
    if let Some(mut q) = world.get_resource_mut::<engine_input::InputQueue>() {
        for events in q.events.values_mut() {
            events.retain(|e| !e.action.as_deref().is_some_and(of_player));
        }
        q.events.retain(|_, events| !events.is_empty());
    }
}

/// Queues `frame` on `sim` for its current tick. Call before [`Sim::step`]. The frame's tick
/// must be the sim's tick.
pub fn apply_frame(sim: &mut Sim, cfg: &LockstepConfig, frame: &Frame) -> engine_core::Result<()> {
    debug_assert_eq!(frame.tick, sim.tick(), "frame for another tick");
    // The first frame on this world (also after a restore, which builds a new one) makes
    // the shared-play checks, so a machine-local setup is refused before it drifts.
    if !sim.world.contains_resource::<engine_core::SharedPlay>() {
        sim.begin_shared()?;
    }
    let tick = sim.tick();
    let mut events = Vec::new();
    let mut players = sim
        .world
        .get_resource::<NetPlayers>()
        .cloned()
        .unwrap_or_default();
    for r in &frame.roster {
        match *r {
            RosterEvent::Join { slot, .. } => {
                if !players.slots.contains(&(slot as u32)) {
                    players.slots.push(slot as u32);
                }
            }
            RosterEvent::Leave { slot } => {
                players.slots.retain(|s| *s != slot as u32);
                // A player who leaves lets go of everything, streams included.
                let streamed: Vec<String> = cfg.streams.iter().flat_map(StreamSpec::actions).collect();
                for a in cfg.actions.iter().chain(&streamed) {
                    events.push(InputEvent {
                        tick,
                        input: None,
                        action: Some(player_action(slot, a)),
                        value: 0.0,
                        ..InputEvent::default()
                    });
                }
            }
        }
    }
    players.slots.sort_unstable();
    for &(slot, a, v) in &frame.inputs {
        if let Some(name) = cfg.actions.get(a as usize) {
            events.push(InputEvent {
                tick,
                input: None,
                action: Some(player_action(slot, name)),
                value: v,
                ..InputEvent::default()
            });
        }
    }
    // A stream's new value sets each of its actions to the decoded bits (decision 0812).
    for (slot, index, v) in &frame.streams {
        let Some(spec) = cfg.streams.get(usize::from(*index)) else {
            continue;
        };
        if !v.is(spec.kind) {
            continue;
        }
        for (name, value) in spec.actions().iter().zip(v.decoded()) {
            events.push(InputEvent {
                tick,
                input: None,
                action: Some(player_action(*slot, name)),
                value,
                ..InputEvent::default()
            });
        }
    }
    if !frame.roster.is_empty() {
        sim.world.insert_resource(players);
    }
    if !events.is_empty() {
        engine_input::feed(&mut sim.world, &events)?;
    }
    Ok(())
}

/// A snapshot of `sim` as bytes (for late joins and resyncs), made on the calling thread and
/// not compressed: for small worlds. A big one uses [`pack_snapshot`] off the tick.
pub fn encode_snapshot(sim: &mut Sim) -> Vec<u8> {
    encode_state(&sim.save_state())
}

/// First bytes of a compressed snapshot ([`pack_snapshot`]), then the size unpacked (`u64`)
/// and the deflate stream.
pub const PACKED_MAGIC: &[u8; 8] = b"SYSNAPZ1";
/// Largest snapshot unpacked: a packed one that says more, or inflates past it, is refused.
pub const MAX_UNPACKED: usize = 512 << 20;

/// A snapshot made from a copy taken on the tick (`Sim::capture_state`), compressed (decision
/// 0815): the scene text and the deflate run here, on any thread, with the registry of the
/// sim's modules (`engine_core::module::registry_with`). [`restore_snapshot`] reads it.
pub fn pack_snapshot(capture: StateCapture, registry: &Registry) -> Vec<u8> {
    let raw = encode_state(&capture.into_snapshot(registry));
    // Level 1: a third of the time of level 6 for most of the gain on scene text.
    let packed = miniz_oxide::deflate::compress_to_vec(&raw, 1);
    let mut w = Writer::new();
    w.raw(PACKED_MAGIC).u64(raw.len() as u64).raw(&packed);
    w.buf
}

/// The unpacked bytes of a [`pack_snapshot`] snapshot; other bytes as they are. `None` when
/// the stream is damaged or unpacks past [`MAX_UNPACKED`] or past the size it says.
fn unpack(bytes: &[u8]) -> Option<std::borrow::Cow<'_, [u8]>> {
    let Some(rest) = bytes.strip_prefix(PACKED_MAGIC.as_slice()) else {
        return Some(std::borrow::Cow::Borrowed(bytes));
    };
    let mut r = Reader::new(rest);
    let size = usize::try_from(r.u64()?).ok()?;
    if size > MAX_UNPACKED {
        return None;
    }
    let raw = miniz_oxide::inflate::decompress_to_vec_with_limit(rest.get(8..)?, size).ok()?;
    (raw.len() == size).then_some(std::borrow::Cow::Owned(raw))
}

fn encode_state(s: &SimSnapshot) -> Vec<u8> {
    let mut w = Writer::new();
    w.u64(s.tick).u64(s.rng).bytes(s.scene.as_bytes());
    w.u32(s.modules.len() as u32);
    for (name, b) in &s.modules {
        w.bytes(name.as_bytes()).bytes(b);
    }
    w.buf
}

/// Reads bytes from [`encode_snapshot`] without a sim. Module state is kept for the names in
/// `names` (module names are `&'static str`; state of a module not listed is dropped).
/// `None` when the bytes cannot be read: they may come from the network or a file.
pub fn decode_snapshot(bytes: &[u8], names: &[&'static str]) -> Option<SimSnapshot> {
    let bytes = unpack(bytes)?;
    let mut r = Reader::new(&bytes);
    let tick = r.u64()?;
    let rng = r.u64()?;
    let scene = String::from_utf8(r.bytes()?.to_vec()).ok()?;
    let mut modules = std::collections::BTreeMap::new();
    for _ in 0..r.u32()? {
        let name = std::str::from_utf8(r.bytes()?).ok()?;
        let data = r.bytes()?;
        if let Some(n) = names.iter().find(|n| **n == name) {
            modules.insert(*n, data.to_vec());
        }
    }
    Some(SimSnapshot {
        scene,
        tick,
        rng,
        modules,
    })
}

/// The names of `sim`'s modules, for [`decode_snapshot`].
pub fn module_names(sim: &Sim) -> Vec<&'static str> {
    sim.modules().iter().map(|m| m.name()).collect()
}

/// Restores bytes from [`encode_snapshot`] into `sim` (same engine and scene). Returns false
/// when the bytes cannot be read or restored.
pub fn restore_snapshot(sim: &mut Sim, bytes: &[u8]) -> bool {
    match decode_snapshot(bytes, &module_names(sim)) {
        Some(s) => sim.restore(&s).is_ok(),
        None => false,
    }
}

/// Takes the session of `host` back to `snapshot` (decision 0819): restores it on the host's
/// `sim`, then tells the host ([`Host::resume_from`]). The caller goes on as after a join:
/// [`Host::begin_snapshot`] and [`Host::finish_snapshot`] (or [`Host::provide_snapshot`])
/// before the next frame. False, with nothing told to the host, when the bytes cannot be read
/// or restored. A sim that got its earlier state another way (a loaded save, a sought replay)
/// calls [`resume_session`].
pub fn resume_from(host: &mut Host, sim: &mut Sim, snapshot: &[u8]) -> bool {
    let ok = restore_snapshot(sim, snapshot);
    if ok {
        resume_session(host, sim);
    }
    ok
}

/// The session goes on from the state `sim` is in now, which may be of an earlier tick or of
/// another run of the same game (decision 0819, see [`resume_from`]).
pub fn resume_session(host: &mut Host, sim: &Sim) {
    let in_world: Vec<u8> = sim
        .world
        .get_resource::<NetPlayers>()
        .map(|p| p.slots.iter().filter_map(|&s| u8::try_from(s).ok()).collect())
        .unwrap_or_default();
    host.resume_from(sim.tick(), &in_world);
}
