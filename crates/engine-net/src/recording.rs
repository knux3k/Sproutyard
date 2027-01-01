//! The recording of a session (decision 0819): the state a peer started from and every frame
//! it ran. Frames are the same on every peer, so any peer may keep one, and running it again
//! gives the session's own state hashes.
//!
//! A session that goes back ([`Host::resume_from`](crate::Host::resume_from)) cuts the
//! recording at that tick and goes on from the state it went back to, which is kept too: it
//! may come from another run (an older save), where the frames kept do not lead.
//!
//! Ownership: the recording owns its bytes (one encoded snapshot per part and the encoded
//! frames) up to a limit the caller gives; past it, it stops and says so.

use crate::lockstep::{Frame, LockstepConfig, decode_frame, encode_frame};
use crate::sim::{apply_frame, encode_snapshot, restore_snapshot};
use crate::wire::{Reader, Writer};
use engine_core::Sim;

/// A state and the frames run from it.
struct Part {
    tick: u64,
    snapshot: Vec<u8>,
    /// Where each frame starts in `bytes`; frame `i` is for tick `tick + i`.
    starts: Vec<u32>,
    bytes: Vec<u8>,
}

/// What one peer ran, from where it joined. Call [`SessionRecording::start`] with the sim at
/// every `Welcomed` (and on the host at the start and after it goes back), and
/// [`SessionRecording::frame`] with every frame that runs.
pub struct SessionRecording {
    parts: Vec<Part>,
    limit: usize,
    size: usize,
    full: bool,
}

impl SessionRecording {
    /// A recording of at most `limit` bytes (4 GiB at the very most).
    pub fn new(limit: usize) -> Self {
        Self {
            parts: Vec::new(),
            limit: limit.min(u32::MAX as usize),
            size: 0,
            full: false,
        }
    }

    /// The frames that follow lead on from `sim` as it is now. What was recorded up to its
    /// tick stays; anything from that tick on is cut, as the session made those ticks again.
    /// Starting at a tick the recording never reached (a resync) keeps nothing before it.
    pub fn start(&mut self, sim: &mut Sim) {
        let tick = sim.tick();
        while self.parts.last().is_some_and(|p| p.tick >= tick) {
            self.parts.pop();
        }
        if let Some(p) = self.parts.last_mut() {
            let keep = (tick - p.tick) as usize;
            if keep > p.starts.len() {
                self.parts.clear();
            } else if let Some(&end) = p.starts.get(keep) {
                p.starts.truncate(keep);
                p.bytes.truncate(end as usize);
            }
        }
        self.parts.push(Part {
            tick,
            snapshot: encode_snapshot(sim),
            starts: Vec::new(),
            bytes: Vec::new(),
        });
        self.size = self.parts.iter().map(Part::size).sum();
        self.full = self.size > self.limit;
    }

    /// A frame the sim runs. False when it is not kept: before a start, out of order, or past
    /// the limit (nothing is kept after that until the next [`SessionRecording::start`]).
    pub fn frame(&mut self, frame: &Frame) -> bool {
        let Some(p) = self.parts.last_mut().filter(|_| !self.full) else {
            return false;
        };
        if frame.tick != p.tick + p.starts.len() as u64 {
            return false;
        }
        let mut w = Writer::new();
        encode_frame(&mut w, frame);
        let size = w.len() + size_of::<u32>();
        if self.size + size > self.limit {
            self.full = true;
            return false;
        }
        p.starts.push(p.bytes.len() as u32);
        p.bytes.extend_from_slice(&w.buf);
        self.size += size;
        true
    }

    /// Whether it reached its limit: it ends before the session does.
    pub fn is_full(&self) -> bool {
        self.full
    }

    /// Bytes held.
    pub fn size(&self) -> usize {
        self.size
    }

    /// The ticks it covers: from the first state to the one after its last frame. `None`
    /// before a start.
    pub fn ticks(&self) -> Option<(u64, u64)> {
        let last = self.parts.last()?;
        Some((self.parts.first()?.tick, last.tick + last.starts.len() as u64))
    }

    /// The ticks the session went back to (or was resynced at) in what is recorded.
    pub fn resumed_at(&self) -> Vec<u64> {
        self.parts.iter().skip(1).map(|p| p.tick).collect()
    }

    /// Runs the whole recording on `sim` (same engine and scene), which ends in the state the
    /// peer was in after its last frame. `cfg` is the session's.
    pub fn replay(&self, sim: &mut Sim, cfg: &LockstepConfig) -> Result<(), String> {
        for p in &self.parts {
            if !restore_snapshot(sim, &p.snapshot) {
                return Err(format!("the state at tick {} could not be restored", p.tick));
            }
            let mut r = Reader::new(&p.bytes);
            for i in 0..p.starts.len() as u64 {
                let tick = p.tick + i;
                let f = decode_frame(&mut r, tick).ok_or_else(|| format!("frame {tick} is damaged"))?;
                apply_frame(sim, cfg, &f).map_err(|e| e.to_string())?;
                sim.step();
            }
        }
        Ok(())
    }
}

impl Part {
    fn size(&self) -> usize {
        self.snapshot.len() + self.bytes.len() + self.starts.len() * size_of::<u32>()
    }
}
