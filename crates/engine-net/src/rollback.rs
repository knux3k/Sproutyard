//! Rollback sessions for fast action (decision 0566).
//!
//! Lockstep ([`crate::lockstep`]) runs a tick only when the host has stamped it, so every
//! player feels the round trip to the host. Here every player runs its own input at once and
//! guesses the others': the guess is "nothing changed", which with inputs sent as changes
//! means every remote action keeps its last known value. When a remote input arrives for a
//! tick already run and it holds a change, the guess was wrong: the session names the first
//! such tick ([`Step::rollback_to`]) and the caller restores its snapshot of that tick and runs
//! the ticks again with what is now known ([`crate::RollbackSim`] does this on a
//! [`engine_core::Sim`]).
//!
//! The session knows nothing about the simulation; it only says which ticks to run with which
//! inputs. The roster is fixed at the start: every player sends its inputs straight to every
//! other (no host), so a peer that falls silent past `timeout_us` ends confirmation
//! ([`RollbackEvent::PeerLost`]) and the game decides what happens to the match.
//!
//! Ticks below [`RollbackSession::confirmed`] have every player's input and are final: the
//! same on every peer. Only those feed state hashes (compared like lockstep's, but between
//! every pair of players) and, when the game wants it, sound and one-shot effects
//! ([`crate::EffectFeed`]).
//!
//! Settings: `input_delay` holds local input back that many ticks (fewer and shorter
//! rollbacks, more felt delay; 0 shows local input on the next tick); `max_rollback` is how
//! far a peer may run past the last confirmed tick before it waits.
//!
//! Peers that run at slightly different speeds drift apart; the one ahead rolls back more
//! and the one behind less. Each input message carries the sender's tick and how far it sees
//! itself ahead of the receiver; half the difference of the two views is how far ahead one
//! really is, whatever the latency. A peer more than a tick ahead on average skips one step
//! (at most one in [`SYNC_COOLDOWN`]), so the two meet.
//!
//! Wire messages (first byte the kind, second [`VERSION`]; a peer that reads another version
//! reports [`RollbackEvent::Refused`] once and ignores the peer):
//! - channel 0, unreliable: `INPUTS` (sender slot, sender tick, its advantage over the
//!   receiver, how far it has the receiver's input, then the sender's input changes for a run
//!   of ticks: everything the receiver has not acknowledged, in every packet, so one lost
//!   packet costs nothing);
//! - channel 1, reliable: `HASH` (slot, tick, hash).
//!
//! Every decoder has a limit and returns on bad bytes; nothing here panics on input.

use crate::lockstep::{Frame, RosterEvent};
use crate::transport::{Delivery, MAX_UNRELIABLE, Micros, PeerId, Transport};
use crate::wire::{Reader, Writer};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, VecDeque};

/// Wire version of rollback messages. Bump on any change of their layout.
pub const VERSION: u8 = 1;

const INPUTS: u8 = 20;
const HASH: u8 = 21;

const CH_FAST: u8 = 0;
const CH_CONTROL: u8 = 1;

/// Players in one rollback session: every pair talks, so the traffic grows with the square.
pub const MAX_PLAYERS: u8 = 8;
/// Largest `max_rollback`: snapshots are kept for this many ticks (about 1 s at 60 ticks).
pub const MAX_ROLLBACK_LIMIT: u16 = 60;
/// Largest `input_delay`.
pub const MAX_INPUT_DELAY: u8 = 15;
/// Action changes one player may make in one tick; more are cut (a hostile packet cannot
/// make a frame grow without end).
pub const MAX_CHANGES_PER_TICK: usize = 64;
/// Ticks of input kept ahead of the next one to run. No honest player gets there: it waits
/// for ours after [`MAX_ROLLBACK_LIMIT`].
const MAX_AHEAD: u64 = 256;
/// Ticks after a time-sync wait before another may happen.
pub const SYNC_COOLDOWN: u64 = 20;
/// Own state hashes kept for comparison, and remote ones waiting for ours.
const KEEP_HASHES: usize = 64;
const KEEP_REMOTE_HASHES: usize = 256;
/// Advantage samples a time-sync decision needs.
const SYNC_SAMPLES: u32 = 10;

/// Session settings. Every player must use the same `actions` (same order).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct RollbackConfig {
    /// Action names that travel, in a fixed order (index = position).
    pub actions: Vec<String>,
    /// Local input runs this many ticks after it is read (0 to [`MAX_INPUT_DELAY`]).
    pub input_delay: u8,
    /// Ticks a peer may run past the last confirmed one before it waits (1 to
    /// [`MAX_ROLLBACK_LIMIT`]); also the deepest rollback.
    pub max_rollback: u16,
    /// Compare state hashes of confirmed ticks every this many ticks (0 = never).
    pub hash_interval: u64,
    /// A peer silent this long (microseconds) is lost.
    pub timeout_us: Micros,
}

impl Default for RollbackConfig {
    fn default() -> Self {
        Self {
            actions: Vec::new(),
            input_delay: 0,
            max_rollback: 12,
            hash_interval: 60,
            timeout_us: 10_000_000,
        }
    }
}

impl RollbackConfig {
    /// Why these settings cannot run, if they cannot.
    pub fn check(&self) -> Result<(), String> {
        if self.input_delay > MAX_INPUT_DELAY {
            return Err(format!("input_delay must be 0 to {MAX_INPUT_DELAY}"));
        }
        if self.max_rollback == 0 || self.max_rollback > MAX_ROLLBACK_LIMIT {
            return Err(format!("max_rollback must be 1 to {MAX_ROLLBACK_LIMIT}"));
        }
        if self.actions.len() > usize::from(u16::MAX) {
            return Err("too many actions".into());
        }
        Ok(())
    }
}

/// Something the game should know about.
#[derive(Clone, Debug, PartialEq)]
pub enum RollbackEvent {
    /// A player's state hash differed from ours at a confirmed `tick`.
    Desync { slot: u8, tick: u64 },
    /// A player stopped answering. No tick after its last input can be confirmed: the game
    /// ends or pauses the match.
    PeerLost { slot: u8, peer: PeerId },
    /// A player speaks another version of the rollback messages (`theirs`); it is ignored.
    Refused { slot: u8, peer: PeerId, theirs: u8 },
}

/// What to do in this fixed step ([`RollbackSession::advance`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct Step {
    /// Restore the snapshot of this tick and run again every tick from it up to
    /// [`RollbackSession::next_tick`] (not included), with [`RollbackSession::frame`].
    pub rollback_to: Option<u64>,
    /// Then run this tick (the new [`RollbackSession::next_tick`] is one more). `None`: wait
    /// this step (too far past the confirmed tick, or ahead of the other players).
    pub run: Option<u64>,
}

/// Counters for reports and budgets.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, schemars::JsonSchema)]
pub struct RollbackStats {
    /// Rollbacks made.
    pub rollbacks: u64,
    /// Ticks run again, over all rollbacks.
    pub rerun_ticks: u64,
    /// Deepest rollback, in ticks.
    pub max_depth: u64,
    /// Steps spent waiting at `max_rollback`.
    pub stalls: u64,
    /// Steps skipped to let slower players catch up.
    pub sync_waits: u64,
    /// State hash comparisons made.
    pub hash_checks: u64,
}

/// One remote player.
struct Remote {
    slot: u8,
    peer: PeerId,
    /// Its input changes from tick `base` on (one entry per tick, `known` of them).
    inputs: VecDeque<Vec<(u16, f32)>>,
    /// Ticks below this have its input.
    known: u64,
    /// Ticks of our input below this it has (from its last packet).
    acked: u64,
    /// Highest tick it said it was at.
    tick: u64,
    /// Its own view of how far it is ahead of us (ticks).
    adv_theirs: i64,
    /// Sum and count of time-sync samples since the last wait.
    sync_sum: f64,
    sync_n: u32,
    last_heard: Option<Micros>,
    lost: bool,
    refused: bool,
}

/// One player's rollback session. Call order each fixed step: [`Self::poll`],
/// [`Self::set_local`], [`Self::advance`] (then run what it says), [`Self::flush`].
pub struct RollbackSession {
    cfg: RollbackConfig,
    local_slot: u8,
    /// Every slot in play, ascending (the roster of the first frame).
    slots: Vec<u8>,
    peers: Vec<(u8, PeerId)>,
    remotes: Vec<Remote>,
    /// The first tick of the session: its frame carries the roster.
    start: u64,
    /// The next tick to run.
    next: u64,
    /// All kept inputs start at this tick (the oldest a rollback or a resend may need).
    base: u64,
    /// Local input changes from `base` on; ticks below `local_end` are decided.
    local: VecDeque<Vec<(u16, f32)>>,
    local_end: u64,
    /// The action values last read, and those decided last (for changes).
    pending: BTreeMap<String, f32>,
    decided: BTreeMap<u16, f32>,
    /// The earliest run tick whose guess turned out wrong.
    wrong: Option<u64>,
    /// No time-sync wait before this tick.
    sync_after: u64,
    /// No tick at or after this one runs ([`Self::stop_at`]).
    stop: u64,
    hashes: BTreeMap<u64, Vec<u8>>,
    remote_hashes: BTreeMap<(u64, u8), Vec<u8>>,
    events: VecDeque<RollbackEvent>,
    stats: RollbackStats,
    now: Micros,
}

impl RollbackSession {
    /// A session for the player in `local_slot`, with the other players in `peers` (slot and
    /// address each), starting at `start_tick` from the same scene on every peer.
    pub fn new(
        cfg: RollbackConfig,
        local_slot: u8,
        peers: &[(u8, PeerId)],
        start_tick: u64,
    ) -> Result<Self, String> {
        cfg.check()?;
        let mut slots: Vec<u8> = peers.iter().map(|(s, _)| *s).collect();
        slots.push(local_slot);
        slots.sort_unstable();
        slots.dedup();
        if slots.len() != peers.len() + 1 {
            return Err("every player needs its own slot".into());
        }
        if slots.len() > usize::from(MAX_PLAYERS) {
            return Err(format!("at most {MAX_PLAYERS} players"));
        }
        let remotes = peers
            .iter()
            .map(|&(slot, peer)| Remote {
                slot,
                peer,
                inputs: VecDeque::new(),
                known: start_tick,
                acked: start_tick,
                tick: start_tick,
                adv_theirs: 0,
                sync_sum: 0.0,
                sync_n: 0,
                last_heard: None,
                lost: false,
                refused: false,
            })
            .collect();
        // The first `input_delay` ticks have no local input: nobody had a chance to press.
        let delay = u64::from(cfg.input_delay);
        Ok(Self {
            local: (0..delay).map(|_| Vec::new()).collect(),
            local_end: start_tick + delay,
            cfg,
            local_slot,
            slots,
            peers: peers.to_vec(),
            remotes,
            start: start_tick,
            next: start_tick,
            base: start_tick,
            pending: BTreeMap::new(),
            decided: BTreeMap::new(),
            wrong: None,
            sync_after: start_tick,
            stop: u64::MAX,
            hashes: BTreeMap::new(),
            remote_hashes: BTreeMap::new(),
            events: VecDeque::new(),
            stats: RollbackStats::default(),
            now: 0,
        })
    }

    pub fn config(&self) -> &RollbackConfig {
        &self.cfg
    }

    pub fn local_slot(&self) -> u8 {
        self.local_slot
    }

    /// The next tick to run.
    pub fn next_tick(&self) -> u64 {
        self.next
    }

    /// Ticks below this have every player's input: they are final and the same everywhere.
    pub fn confirmed(&self) -> u64 {
        let remote = self.remotes.iter().map(|r| r.known).min().unwrap_or(u64::MAX);
        remote.min(self.local_end).min(self.next)
    }

    pub fn stats(&self) -> RollbackStats {
        self.stats
    }

    pub fn event(&mut self) -> Option<RollbackEvent> {
        self.events.pop_front()
    }

    /// This player's current action values (read from its devices this step). They become
    /// the input of tick `next_tick() + input_delay` when [`Self::advance`] runs a tick.
    pub fn set_local(&mut self, values: &BTreeMap<String, f32>) {
        self.pending.clone_from(values);
    }

    /// Runs no tick at or after `tick` from now on (rollbacks still happen): the end of a
    /// match, after which the session only waits for the last inputs to confirm it.
    pub fn stop_at(&mut self, tick: u64) {
        self.stop = tick;
    }

    /// Decides this step: a rollback when a guess was wrong, then the next tick unless this
    /// peer is too far past the confirmed tick or ahead of the others.
    pub fn advance(&mut self) -> Step {
        let rollback_to = self.wrong.take();
        if let Some(t) = rollback_to {
            let depth = self.next - t;
            self.stats.rollbacks += 1;
            self.stats.rerun_ticks += depth;
            self.stats.max_depth = self.stats.max_depth.max(depth);
        }
        if self.next >= self.stop {
            return Step {
                rollback_to,
                run: None,
            };
        }
        let ahead = self.next - self.confirmed();
        if ahead >= u64::from(self.cfg.max_rollback) {
            self.stats.stalls += 1;
            return Step {
                rollback_to,
                run: None,
            };
        }
        if self.should_wait() {
            self.stats.sync_waits += 1;
            return Step {
                rollback_to,
                run: None,
            };
        }
        self.decide_local();
        let run = self.next;
        self.next += 1;
        Step {
            rollback_to,
            run: Some(run),
        }
    }

    /// Time sync: this peer is on average more than a tick ahead of some other player.
    fn should_wait(&mut self) -> bool {
        if self.next < self.sync_after {
            return false;
        }
        let ahead = self
            .remotes
            .iter()
            .filter(|r| !r.lost && r.sync_n >= SYNC_SAMPLES)
            .any(|r| r.sync_sum / f64::from(r.sync_n) > 1.0);
        if ahead {
            self.sync_after = self.next + SYNC_COOLDOWN;
            for r in &mut self.remotes {
                r.sync_sum = 0.0;
                r.sync_n = 0;
            }
        }
        ahead
    }

    /// Fixes the local input of tick `next + input_delay` from the values last read.
    fn decide_local(&mut self) {
        let mut changes = Vec::new();
        for (i, name) in self.cfg.actions.iter().enumerate() {
            if changes.len() == MAX_CHANGES_PER_TICK {
                break; // the rest is still a change at the next tick
            }
            let v = self
                .pending
                .get(name)
                .copied()
                .filter(|v| v.is_finite())
                .unwrap_or(0.0);
            let old = self.decided.get(&(i as u16)).copied().unwrap_or(0.0);
            if v.to_bits() != old.to_bits() {
                self.decided.insert(i as u16, v);
                changes.push((i as u16, v));
            }
        }
        self.local.push_back(changes);
        self.local_end += 1;
    }

    /// The inputs of `tick` as known now: every player's known changes, nothing for a player
    /// whose input has not arrived (its actions keep their values). The first tick of the
    /// session also brings every player in.
    pub fn frame(&self, tick: u64) -> Frame {
        let mut f = Frame {
            tick,
            ..Frame::default()
        };
        if tick == self.start {
            let peer_of = |slot: u8| {
                self.peers
                    .iter()
                    .find(|(s, _)| *s == slot)
                    .map_or(PeerId(u64::from(slot)), |(_, p)| *p)
            };
            f.roster = self
                .slots
                .iter()
                .map(|&slot| RosterEvent::Join {
                    slot,
                    peer: peer_of(slot),
                })
                .collect();
        }
        let Some(i) = tick.checked_sub(self.base).map(|i| i as usize) else {
            return f;
        };
        for &slot in &self.slots {
            let changes = if slot == self.local_slot {
                self.local.get(i)
            } else {
                self.remotes
                    .iter()
                    .find(|r| r.slot == slot)
                    .and_then(|r| r.inputs.get(i))
            };
            for &(a, v) in changes.into_iter().flatten() {
                f.inputs.push((slot, a, v));
            }
        }
        f
    }

    /// Hash the state at `tick` (the state before running it) once it is confirmed?
    pub fn should_hash(&self, tick: u64) -> bool {
        self.cfg.hash_interval > 0 && tick > self.start && tick.is_multiple_of(self.cfg.hash_interval)
    }

    /// Our state hash at a confirmed `tick`; sent to every player and compared with theirs.
    pub fn record_hash(&mut self, t: &mut dyn Transport, tick: u64, hash: &[u8]) {
        let mut w = Writer::with(HASH);
        w.u8(VERSION).u8(self.local_slot).u64(tick).bytes(hash);
        for r in self.remotes.iter().filter(|r| !r.lost && !r.refused) {
            let _ = t.send(r.peer, Delivery::Reliable, CH_CONTROL, &w.buf);
        }
        self.hashes.insert(tick, hash.to_vec());
        while self.hashes.len() > KEEP_HASHES {
            self.hashes.pop_first();
        }
        let theirs: Vec<(u64, u8)> = self
            .remote_hashes
            .range((tick, 0)..=(tick, u8::MAX))
            .map(|(k, _)| *k)
            .collect();
        for k in theirs {
            if let Some(h) = self.remote_hashes.remove(&k) {
                self.compare(k.1, tick, &h);
            }
        }
    }

    fn compare(&mut self, slot: u8, tick: u64, theirs: &[u8]) {
        if let Some(ours) = self.hashes.get(&tick) {
            self.stats.hash_checks += 1;
            if ours.as_slice() != theirs {
                self.events.push_back(RollbackEvent::Desync { slot, tick });
            }
        }
    }

    /// Reads the network and notices silent players.
    pub fn poll(&mut self, t: &mut dyn Transport, now: Micros) {
        self.now = now;
        t.poll(now);
        while let Some(p) = t.receive() {
            self.handle(p.from, p.channel, &p.data);
        }
        for r in self.remotes.iter_mut().filter(|r| !r.lost) {
            let heard = *r.last_heard.get_or_insert(now);
            if now.saturating_sub(heard) > self.cfg.timeout_us {
                r.lost = true;
                t.forget(r.peer);
                self.events.push_back(RollbackEvent::PeerLost {
                    slot: r.slot,
                    peer: r.peer,
                });
            }
        }
    }

    fn handle(&mut self, from: PeerId, channel: u8, data: &[u8]) {
        let Some(ri) = self.remotes.iter().position(|r| r.peer == from) else {
            return;
        };
        let mut rd = Reader::new(data);
        let (Some(kind), Some(version)) = (rd.u8(), rd.u8()) else {
            return;
        };
        if kind != INPUTS && kind != HASH {
            return;
        }
        if version != VERSION {
            let r = &mut self.remotes[ri];
            if !r.refused {
                r.refused = true;
                self.events.push_back(RollbackEvent::Refused {
                    slot: r.slot,
                    peer: from,
                    theirs: version,
                });
            }
            return;
        }
        if self.remotes[ri].lost || self.remotes[ri].refused {
            return;
        }
        self.remotes[ri].last_heard = Some(self.now);
        match (kind, channel) {
            (INPUTS, CH_FAST) => self.read_inputs(ri, &mut rd),
            (HASH, CH_CONTROL) => {
                let (Some(slot), Some(tick), Some(hash)) = (rd.u8(), rd.u64(), rd.bytes()) else {
                    return;
                };
                if slot != self.remotes[ri].slot || hash.len() > 64 {
                    return;
                }
                if self.hashes.contains_key(&tick) {
                    self.compare(slot, tick, hash);
                } else if self.hashes.last_key_value().is_none_or(|(t, _)| *t < tick) {
                    // Ours comes later; one we no longer keep never will.
                    self.remote_hashes.insert((tick, slot), hash.to_vec());
                    while self.remote_hashes.len() > KEEP_REMOTE_HASHES {
                        self.remote_hashes.pop_first();
                    }
                }
            }
            _ => {}
        }
    }

    fn read_inputs(&mut self, ri: usize, rd: &mut Reader) {
        let (Some(slot), Some(tick), Some(adv), Some(acked), Some(first), Some(count)) =
            (rd.u8(), rd.u64(), rd.u32(), rd.u64(), rd.u64(), rd.u16())
        else {
            return;
        };
        let next = self.next;
        let local_end = self.local_end;
        let r = &mut self.remotes[ri];
        if slot != r.slot {
            return;
        }
        // Acknowledgements and ticks only move forward (packets may be reordered), and never
        // past what we have sent or what could exist.
        r.acked = r.acked.max(acked.min(local_end));
        if tick > r.tick {
            r.tick = tick;
            r.adv_theirs = i64::from(adv as i32);
            // Half the difference of the two views of the gap is how far ahead we are.
            let ours = next as i64 - tick as i64;
            r.sync_sum += (ours - r.adv_theirs) as f64 / 2.0;
            r.sync_n = r.sync_n.saturating_add(1);
        }
        let mut wrong: Option<u64> = None;
        for k in 0..u64::from(count) {
            let Some(n) = rd.u8() else { return };
            let mut changes = Vec::with_capacity(usize::from(n).min(MAX_CHANGES_PER_TICK));
            for _ in 0..n {
                let (Some(a), Some(v)) = (rd.u16(), rd.f32()) else {
                    return;
                };
                // What no honest player sends: the input queue would refuse the whole tick.
                if usize::from(a) < self.cfg.actions.len()
                    && v.is_finite()
                    && changes.len() < MAX_CHANGES_PER_TICK
                {
                    changes.push((a, v));
                }
            }
            let at = first.saturating_add(k);
            if at != r.known || at >= next + MAX_AHEAD {
                // Already known, or after a gap (cannot happen while acks are honest): skip.
                continue;
            }
            // A tick already run was run with "no change" for this player: wrong if it had one.
            if at < next && !changes.is_empty() && wrong.is_none() {
                wrong = Some(at);
            }
            r.inputs.push_back(changes);
            r.known += 1;
        }
        if let Some(w) = wrong {
            self.wrong = Some(self.wrong.map_or(w, |o| o.min(w)));
        }
    }

    /// Sends this player's unacknowledged input to every other player, and drops what no
    /// rollback or resend can need any more.
    pub fn flush(&mut self, t: &mut dyn Transport) {
        for r in self.remotes.iter().filter(|r| !r.lost && !r.refused) {
            let mut w = Writer::with(INPUTS);
            let adv =
                (self.next as i64 - r.tick as i64).clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32;
            let first = r.acked.max(self.base);
            w.u8(VERSION)
                .u8(self.local_slot)
                .u64(self.next)
                .u32(adv as u32)
                .u64(r.known)
                .u64(first);
            let at = w.len();
            w.u16(0);
            let mut count: u16 = 0;
            for tick in first..self.local_end {
                let Some(changes) = self.local.get((tick - self.base) as usize) else {
                    break;
                };
                if w.len() + 1 + changes.len() * 6 > MAX_UNRELIABLE {
                    break;
                }
                w.u8(changes.len() as u8);
                for &(a, v) in changes {
                    w.u16(a).f32(v);
                }
                count += 1;
            }
            w.buf[at..at + 2].copy_from_slice(&count.to_le_bytes());
            let _ = t.send(r.peer, Delivery::Unreliable, CH_FAST, &w.buf);
        }
        self.trim();
    }

    /// Inputs below the confirmed tick that every live player has acknowledged are no longer
    /// needed: no rollback goes before the confirmed tick.
    fn trim(&mut self) {
        let acked = self
            .remotes
            .iter()
            .filter(|r| !r.lost && !r.refused)
            .map(|r| r.acked)
            .min()
            .unwrap_or(u64::MAX);
        let keep_from = self.confirmed().min(acked);
        while self.base < keep_from {
            self.local.pop_front();
            for r in &mut self.remotes {
                r.inputs.pop_front();
            }
            self.base += 1;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::loopback::{LinkConditions, LoopbackNet};
    use crate::reliable::Endpoint;

    const STEP: Micros = 16_667;

    fn cfg() -> RollbackConfig {
        RollbackConfig {
            actions: vec!["jump".into(), "move_x".into()],
            ..RollbackConfig::default()
        }
    }

    fn pair(
        link: LinkConditions,
        cfg: RollbackConfig,
    ) -> (
        LoopbackNet,
        [(Endpoint<crate::LoopbackSocket>, RollbackSession); 2],
    ) {
        let net = LoopbackNet::new(7, link);
        let a = Endpoint::new(net.endpoint());
        let b = Endpoint::new(net.endpoint());
        let sa = RollbackSession::new(cfg.clone(), 0, &[(1, b.local())], 0).unwrap();
        let sb = RollbackSession::new(cfg, 1, &[(0, a.local())], 0).unwrap();
        (net, [(a, sa), (b, sb)])
    }

    fn values(jump: f32) -> BTreeMap<String, f32> {
        BTreeMap::from([("jump".to_string(), jump)])
    }

    #[test]
    fn local_input_runs_on_the_next_tick_and_remote_input_rolls_back() {
        let link = LinkConditions {
            latency_ms: 50.0,
            jitter_ms: 0.0,
            loss: 0.0,
            duplicate: 0.0,
        };
        let (net, mut peers) = pair(link, cfg());
        let mut steps: Vec<Vec<Step>> = vec![Vec::new(), Vec::new()];
        for i in 0..40u64 {
            net.advance(STEP);
            for (p, (t, s)) in peers.iter_mut().enumerate() {
                s.poll(t, net.now());
                // Player 0 presses at step 10.
                s.set_local(&values(if p == 0 && i >= 10 { 1.0 } else { 0.0 }));
                let step = s.advance();
                if p == 0 && i == 10 {
                    let f = s.frame(step.run.unwrap());
                    assert_eq!(f.inputs, vec![(0, 0, 1.0)], "the press runs at once");
                }
                if p == 1 && step.rollback_to.is_some() {
                    assert_eq!(s.frame(10).inputs, vec![(0, 0, 1.0)], "the re-run has the press");
                }
                steps[p].push(step);
                s.flush(t);
            }
        }
        // Player 1 guessed "no change" for tick 10 and learned otherwise about 3 ticks later.
        let rb: Vec<u64> = steps[1].iter().filter_map(|s| s.rollback_to).collect();
        assert_eq!(rb, vec![10]);
        assert!(steps[0].iter().all(|s| s.rollback_to.is_none()));
        let (_, b) = &peers[1];
        assert!(b.confirmed() > 30, "{}", b.confirmed());
        assert_eq!(b.stats().rollbacks, 1);
        assert!((2..=5).contains(&b.stats().max_depth), "{:?}", b.stats());
    }

    #[test]
    fn a_peer_waits_at_max_rollback_when_nothing_arrives() {
        let link = LinkConditions {
            latency_ms: 0.0,
            jitter_ms: 0.0,
            loss: 1.0,
            duplicate: 0.0,
        };
        let c = RollbackConfig {
            max_rollback: 5,
            ..cfg()
        };
        let (net, mut peers) = pair(link, c);
        let (t, s) = &mut peers[0];
        let mut ran = 0;
        for _ in 0..20 {
            net.advance(STEP);
            s.poll(t, net.now());
            s.set_local(&values(0.0));
            if s.advance().run.is_some() {
                ran += 1;
            }
            s.flush(t);
        }
        assert_eq!(ran, 5);
        assert_eq!(s.stats().stalls, 15);
        assert_eq!(s.confirmed(), 0);
    }

    #[test]
    fn input_delay_holds_local_input_back() {
        let c = RollbackConfig {
            input_delay: 2,
            ..cfg()
        };
        let (net, mut peers) = pair(LinkConditions::default(), c);
        let (t, s) = &mut peers[0];
        net.advance(STEP);
        s.poll(t, net.now());
        s.set_local(&values(1.0));
        let run = s.advance().run.unwrap();
        assert_eq!(run, 0);
        assert!(s.frame(0).inputs.is_empty());
        assert!(s.frame(1).inputs.is_empty());
        assert_eq!(s.frame(2).inputs, vec![(0, 0, 1.0)]);
    }

    #[test]
    fn a_peer_ahead_waits_for_the_other() {
        let link = LinkConditions {
            latency_ms: 30.0,
            jitter_ms: 0.0,
            loss: 0.0,
            duplicate: 0.0,
        };
        let (net, mut peers) = pair(link, cfg());
        // Player 0 starts 6 steps earlier.
        for i in 0..300u64 {
            net.advance(STEP);
            for (p, (t, s)) in peers.iter_mut().enumerate() {
                if p == 1 && i < 6 {
                    continue;
                }
                s.poll(t, net.now());
                s.set_local(&values(0.0));
                s.advance();
                s.flush(t);
            }
        }
        let (a, b) = (&peers[0].1, &peers[1].1);
        assert!(a.stats().sync_waits >= 4, "{:?}", a.stats());
        assert_eq!(b.stats().sync_waits, 0, "{:?}", b.stats());
        assert!(
            a.next_tick().abs_diff(b.next_tick()) <= 2,
            "{} {}",
            a.next_tick(),
            b.next_tick()
        );
    }

    #[test]
    fn hostile_bytes_are_ignored() {
        let (net, mut peers) = pair(LinkConditions::default(), cfg());
        let [(ta, sa), (tb, _)] = &mut peers;
        let to = ta.local();
        for bad in [
            vec![],
            vec![INPUTS],
            vec![INPUTS, VERSION, 1, 0, 0],
            vec![
                INPUTS, VERSION, 1, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
                0, 0, 0, 255, 255,
            ],
            vec![HASH, VERSION, 1, 0, 0, 0, 0, 0, 0, 0, 0, 255, 255, 255, 255],
        ] {
            tb.send(to, Delivery::Unreliable, CH_FAST, &bad).unwrap();
            tb.send(to, Delivery::Reliable, CH_CONTROL, &bad).unwrap();
        }
        tb.send(to, Delivery::Unreliable, CH_FAST, &[INPUTS, VERSION + 1])
            .unwrap();
        for _ in 0..20 {
            net.advance(STEP);
            tb.poll(net.now());
            sa.poll(ta, net.now());
        }
        assert_eq!(sa.confirmed(), 0);
        assert!(
            matches!(sa.event(), Some(RollbackEvent::Refused { slot: 1, theirs, .. }) if theirs == VERSION + 1)
        );
        assert_eq!(sa.event(), None);
    }

    #[test]
    fn a_silent_peer_is_lost() {
        let link = LinkConditions {
            loss: 1.0,
            ..LinkConditions::default()
        };
        let c = RollbackConfig {
            timeout_us: 1_000_000,
            ..cfg()
        };
        let (net, mut peers) = pair(link, c);
        let (t, s) = &mut peers[0];
        for _ in 0..70 {
            net.advance(STEP);
            s.poll(t, net.now());
        }
        assert!(matches!(s.event(), Some(RollbackEvent::PeerLost { slot: 1, .. })));
    }

    #[test]
    fn settings_out_of_range_are_refused() {
        let bad = RollbackConfig {
            max_rollback: 0,
            ..cfg()
        };
        assert!(RollbackSession::new(bad, 0, &[(1, PeerId(9))], 0).is_err());
        let bad = RollbackConfig {
            input_delay: MAX_INPUT_DELAY + 1,
            ..cfg()
        };
        assert!(RollbackSession::new(bad, 0, &[(1, PeerId(9))], 0).is_err());
        assert!(RollbackSession::new(cfg(), 0, &[(0, PeerId(9))], 0).is_err());
    }
}
