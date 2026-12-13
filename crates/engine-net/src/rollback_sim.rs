//! Running a [`RollbackSession`] on a [`Sim`] (decisions 0566 and 0567), and handing its
//! events to sound and effects without playing a re-run tick twice (decision 0568).
//!
//! [`RollbackSim`] keeps a snapshot of every tick from the last confirmed one on
//! ([`Sim::checkpoint`]: copies of every component and resource, no text) and on a wrong
//! guess restores one ([`Sim::rewind`]) and runs the ticks again. It also hashes
//! confirmed ticks for the session, and reports scripts whose module state a restore would
//! lose ([`RollbackSim::warnings`]).
//!
//! [`EffectFeed`] reads the sim's event log after each step: either only confirmed ticks (late
//! by the confirmation delay, never wrong), or predicted ticks at once, with a cancel list for
//! those a rollback took back.

use crate::lockstep::LockstepConfig;
use crate::rollback::{RollbackSession, Step};
use crate::sim::apply_frame;
use crate::transport::Transport;
use engine_core::{Checkpoint, EngineEvent, EventLog, Sim};
use std::collections::{BTreeMap, VecDeque};

/// The diagnostic code scripts log when a file keeps state outside entities (SCR-2).
const MODULE_STATE: &str = "script.module_state";

/// Snapshots, hashing and warnings of one rollback player's sim.
pub struct RollbackSim {
    /// Only `actions` is used (by [`apply_frame`] for a leaving player).
    frame_cfg: LockstepConfig,
    /// Snapshots by tick (the state before running the tick), ascending, contiguous.
    snapshots: VecDeque<Checkpoint>,
    /// Hash ticks up to this one are done.
    hashed_to: u64,
    /// Event log position read for warnings.
    log_pos: u64,
    warnings: Vec<String>,
}

impl RollbackSim {
    /// For `session`, whose first tick must be `sim`'s current tick.
    pub fn new(sim: &Sim, session: &RollbackSession) -> Result<Self, String> {
        if sim.tick() != session.next_tick() {
            return Err(format!(
                "the session starts at tick {} but the sim is at {}",
                session.next_tick(),
                sim.tick()
            ));
        }
        let mut s = Self {
            frame_cfg: LockstepConfig {
                actions: session.config().actions.clone(),
                ..LockstepConfig::default()
            },
            snapshots: VecDeque::new(),
            hashed_to: sim.tick(),
            log_pos: 0,
            warnings: Vec::new(),
        };
        s.read_warnings(sim.events());
        Ok(s)
    }

    /// Scripts that keep state in top-level variables (`script.module_state`, SCR-2), as
    /// `file:line: message`. Such state is not in a snapshot: a restore starts the file
    /// again, so after a rollback this peer may differ from the others. Empty when every
    /// script keeps its state on entities.
    pub fn warnings(&self) -> &[String] {
        &self.warnings
    }

    /// Snapshots kept now.
    pub fn snapshots(&self) -> usize {
        self.snapshots.len()
    }

    /// One fixed step: asks the session what to do ([`RollbackSession::advance`]), restores
    /// and runs again on a wrong guess, runs the next tick, hashes newly confirmed ticks and
    /// drops snapshots no rollback can need. Returns what the session decided.
    pub fn step(
        &mut self,
        sim: &mut Sim,
        session: &mut RollbackSession,
        t: &mut dyn Transport,
    ) -> Result<Step, String> {
        let step = session.advance();
        let end = step.run.unwrap_or(session.next_tick());
        if let Some(from) = step.rollback_to {
            let i = self
                .snapshots
                .iter()
                .position(|s| s.tick() == from)
                .ok_or_else(|| format!("no snapshot of tick {from} to roll back to"))?;
            self.snapshots.truncate(i + 1);
            let snap = self.snapshots.back().ok_or("no snapshot")?;
            sim.rewind(snap).map_err(|e| e.to_string())?;
            self.log_pos = self.log_pos.min(sim.events().end());
            for tick in from..end {
                if tick > from {
                    self.snapshots.push_back(sim.checkpoint());
                }
                self.run(sim, session, tick)?;
            }
        }
        if let Some(tick) = step.run {
            if sim.tick() != tick {
                return Err(format!(
                    "the session runs tick {tick} but the sim is at {}",
                    sim.tick()
                ));
            }
            self.snapshots.push_back(sim.checkpoint());
            self.run(sim, session, tick)?;
        }
        self.hash_confirmed(sim, session, t);
        let confirmed = session.confirmed();
        while self.snapshots.front().is_some_and(|s| s.tick() < confirmed) {
            self.snapshots.pop_front();
        }
        self.read_warnings(sim.events());
        Ok(step)
    }

    fn run(&mut self, sim: &mut Sim, session: &RollbackSession, tick: u64) -> Result<(), String> {
        apply_frame(sim, &self.frame_cfg, &session.frame(tick)).map_err(|e| e.to_string())?;
        sim.step();
        Ok(())
    }

    /// Hashes every hash tick that became confirmed: from its snapshot, or from the sim when
    /// it is the current tick.
    fn hash_confirmed(&mut self, sim: &mut Sim, session: &mut RollbackSession, t: &mut dyn Transport) {
        let confirmed = session.confirmed();
        let interval = session.config().hash_interval;
        if interval == 0 || confirmed <= self.hashed_to {
            return;
        }
        let mut tick = (self.hashed_to / interval + 1) * interval;
        while tick <= confirmed {
            if session.should_hash(tick) {
                let hash = if tick == sim.tick() {
                    Some(sim.state_hash())
                } else {
                    self.snapshots
                        .iter()
                        .find(|s| s.tick() == tick)
                        .map(|s| s.state_hash(sim.registry()))
                };
                if let Some(h) = hash {
                    session.record_hash(t, tick, h.as_bytes());
                }
            }
            tick += interval;
        }
        self.hashed_to = confirmed;
    }

    fn read_warnings(&mut self, log: &EventLog) {
        for e in log.since(self.log_pos) {
            if e.kind != "script_warning"
                || e.detail.get("code").and_then(|c| c.as_str()) != Some(MODULE_STATE)
            {
                continue;
            }
            let file = e.detail.get("file").and_then(|f| f.as_str()).unwrap_or("?");
            let line = e.detail.get("line").and_then(|l| l.as_u64()).unwrap_or(0);
            let message = e.detail.get("message").and_then(|m| m.as_str()).unwrap_or("");
            let w = format!("{file}:{line}: {message}");
            if !self.warnings.contains(&w) {
                self.warnings.push(w);
            }
        }
        self.log_pos = log.end();
    }
}

/// What to present after a step ([`EffectFeed::update`]).
#[derive(Debug, Default, Clone, PartialEq)]
pub struct Effects {
    /// Events to start now, each with its id.
    pub play: Vec<(u64, EngineEvent)>,
    /// Ids of events started earlier that a rollback took back: stop or hide them.
    pub cancel: Vec<u64>,
}

/// Hands a rollback sim's events to sound and one-shot visuals once each (decision 0568).
///
/// Confirmed only ([`EffectFeed::confirmed`]): an event plays when its tick is confirmed:
/// never wrong, never cancelled, late by the time the other players' input takes to arrive.
/// Predicted ([`EffectFeed::predicted`]): an event plays the step it first appears; when a
/// rollback runs its tick again and it is no longer there, its id is in `cancel`. An event
/// that a rollback runs again unchanged keeps its id and is not played twice. The id is made
/// from the tick, kind, entities and detail, and which of identical events it is in its tick.
pub struct EffectFeed {
    predicted: bool,
    /// Ticks below this are finished.
    done: u64,
    /// Predicted events started and not yet confirmed: id to tick.
    shown: BTreeMap<u64, u64>,
}

impl EffectFeed {
    /// Plays only confirmed ticks. `start` is the session's first tick.
    pub fn confirmed(start: u64) -> Self {
        Self {
            predicted: false,
            done: start,
            shown: BTreeMap::new(),
        }
    }

    /// Plays predicted ticks at once and cancels what a rollback took back.
    pub fn predicted(start: u64) -> Self {
        Self {
            predicted: true,
            ..Self::confirmed(start)
        }
    }

    /// Events not yet presented, given the log after this step and the session's confirmed
    /// tick.
    pub fn update(&mut self, log: &EventLog, confirmed: u64) -> Effects {
        let mut out = Effects::default();
        // Only ticks from `done` on matter: found from the end of the log.
        let from = log
            .events
            .iter()
            .rposition(|e| e.tick < self.done)
            .map_or(0, |i| i + 1);
        let mut seen: BTreeMap<u64, u32> = BTreeMap::new();
        let mut present: Vec<u64> = Vec::new();
        for e in log.events.range(from..) {
            if !self.predicted && e.tick >= confirmed {
                break;
            }
            let base = event_key(e);
            let n = seen.entry(base).or_insert(0);
            let id = mix(base, u64::from(*n));
            *n += 1;
            if self.predicted {
                present.push(id);
                if let std::collections::btree_map::Entry::Vacant(v) = self.shown.entry(id) {
                    v.insert(e.tick);
                    out.play.push((id, e.clone()));
                }
            } else {
                out.play.push((id, e.clone()));
            }
        }
        if self.predicted {
            present.sort_unstable();
            let gone: Vec<u64> = self
                .shown
                .keys()
                .copied()
                .filter(|id| present.binary_search(id).is_err())
                .collect();
            for id in gone {
                self.shown.remove(&id);
                out.cancel.push(id);
            }
            // Confirmed ticks are final: their events cannot be taken back any more.
            self.shown.retain(|_, tick| *tick >= confirmed);
        }
        self.done = self.done.max(confirmed);
        out
    }
}

/// FNV-1a of what identifies an event within the run.
fn event_key(e: &EngineEvent) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    let mut feed = |bytes: &[u8]| {
        for b in bytes {
            h ^= u64::from(*b);
            h = h.wrapping_mul(0x0100_0000_01b3);
        }
    };
    feed(&e.tick.to_le_bytes());
    feed(e.kind.as_bytes());
    feed(&e.entity.unwrap_or(0).to_le_bytes());
    feed(&e.other.unwrap_or(0).to_le_bytes());
    feed(e.detail.to_string().as_bytes());
    h
}

fn mix(a: u64, b: u64) -> u64 {
    let mut z = a ^ b.wrapping_mul(0x9E37_79B9_7F4A_7C15);
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z ^ (z >> 31)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn log(events: &[(u64, &str)]) -> EventLog {
        let mut l = EventLog::default();
        for (t, k) in events {
            l.push(*t, k, None, None, serde_json::Value::Null);
        }
        l
    }

    #[test]
    fn confirmed_feed_plays_each_confirmed_event_once() {
        let mut f = EffectFeed::confirmed(0);
        let l = log(&[(1, "hit"), (3, "jump")]);
        let a = f.update(&l, 2);
        assert_eq!(a.play.len(), 1);
        assert_eq!(a.play[0].1.kind, "hit");
        let b = f.update(&l, 2);
        assert!(b.play.is_empty());
        let c = f.update(&l, 5);
        assert_eq!(c.play.len(), 1);
        assert_eq!(c.play[0].1.kind, "jump");
    }

    #[test]
    fn predicted_feed_cancels_what_a_rollback_took_back() {
        let mut f = EffectFeed::predicted(0);
        let a = f.update(&log(&[(1, "hit"), (3, "jump")]), 1);
        assert_eq!(a.play.len(), 2);
        let jump = a.play[1].0;
        // Tick 3 ran again: the jump is gone, a land took its place; the hit is unchanged.
        let b = f.update(&log(&[(1, "hit"), (3, "land")]), 2);
        assert_eq!(b.play.len(), 1);
        assert_eq!(b.play[0].1.kind, "land");
        assert_eq!(b.cancel, vec![jump]);
        // Twin events in one tick are two events.
        let c = f.update(&log(&[(1, "hit"), (3, "land"), (4, "coin"), (4, "coin")]), 2);
        assert_eq!(c.play.len(), 2);
        assert_ne!(c.play[0].0, c.play[1].0);
    }
}
