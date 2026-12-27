//! Ghost tracks (decision 0573, package NET-6): one entity's placement, tick by tick, recorded
//! into a bounded track and played back on another entity (a race ghost, a "best lap").
//!
//! [`GhostTrack`] is an optional component. With `mode: "record"` the system `record` appends
//! the entity's placement once per tick to the world resource [`GhostRecordings`] (memory only,
//! never saved or hashed); `ghost_save` (an operation) or `GhostRecordings::encode` turns it
//! into the track file. With `mode: "play"` the system `play` reads that file once and sets
//! the entity's placement from it each tick, so playback is simulation state: the same track
//! gives the same hash on every machine. A world without a `GhostTrack` runs two empty
//! queries per tick and hashes exactly as before.
//!
//! Placement is the entity's `Position` (else `Transform` translation) in whole millimetres and
//! its `Transform` rotation as a quaternion in 16-bit steps, so a replayed placement is within
//! 0.5 mm of the recorded one.
//!
//! Ownership: the recorded frames live in one `Vec` per recorded entity inside
//! [`GhostRecordings`] (bounded: [`MAX_TICKS`] frames each, [`MAX_RECORDERS`] entities). A
//! played track is read once into the system's own cache (an `Arc<Track>` per file, at most
//! [`TrackCache::KEEP`] files). `GhostTrack::frame` is the only per-entity progress, and it
//! sits in the component so a snapshot restore rewinds it.

use crate::active::Off;
use crate::builtin::{Position, SimClock};
use crate::module::{EventLog, SceneDir};
use crate::scene::SceneId;
use crate::sets::{EffectsSet, LogicSet};
use crate::spatial::{Quat, Transform};
use bevy_ecs::prelude::*;
use bevy_reflect::Reflect;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// Most frames in one track (one hour at 60 ticks per second).
pub const MAX_TICKS: u32 = 216_000;
/// Entities recorded at once; more are ignored with a `ghost_failed` event.
pub const MAX_RECORDERS: usize = 64;
/// First bytes of a track file.
pub const MAGIC: &[u8; 8] = b"SGHOST01";
/// Bytes of one frame in a track file.
pub const FRAME_BYTES: usize = 20;

/// Stable error codes of this module.
pub mod codes {
    /// The track file cannot be read or is not a track.
    pub const FILE: &str = "ghost.file";
    /// The component's values are out of range.
    pub const VALUE: &str = "ghost.value";
    /// Too many entities record at once.
    pub const RECORDERS: &str = "ghost.recorders";
}

/// Records the entity's placement each tick (`mode: "record"`) or sets it from a track file
/// (`mode: "play"`).
#[derive(Component, Reflect, Debug, Clone, PartialEq, Default)]
pub struct GhostTrack {
    /// `record` or `play`.
    pub mode: String,
    /// The track file (`*.ghost`), relative to the scene's folder. `play` reads it; `ghost_save`
    /// writes it for a recording entity unless it is given another path.
    pub file: String,
    /// Most ticks a recording keeps (1 to 216000); a recording past it stops. Not used by `play`.
    pub ticks: u32,
    /// Ticks recorded or played so far: 0 in a scene file.
    pub frame: u32,
}

/// The value rule for [`GhostTrack`]: a known mode, a file name, ticks in range.
pub fn check_track(value: &mut dyn Reflect) -> Result<(), String> {
    let Some(g) = value.downcast_mut::<GhostTrack>() else {
        return Err("a value of another type was given for `GhostTrack`".to_string());
    };
    if g.mode != "record" && g.mode != "play" {
        return Err(format!(
            "`GhostTrack` mode is `{}`; use `record` or `play`",
            g.mode
        ));
    }
    if g.file.trim().is_empty() {
        return Err("`GhostTrack` needs a `file`, relative to the scene's folder".to_string());
    }
    if g.mode == "record" && !(1..=MAX_TICKS).contains(&g.ticks) {
        return Err(format!(
            "`GhostTrack` ticks is {}; a recording keeps 1 to {MAX_TICKS} ticks",
            g.ticks
        ));
    }
    Ok(())
}

/// One recorded tick: millimetres and a quaternion in 16-bit steps (`x y z w` / 32767).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Placement {
    pub mm: [i32; 3],
    pub rot: [i16; 4],
}

impl Placement {
    /// Quantises a translation in metres and a rotation. Not-a-number values become 0.
    pub fn new(t: [f32; 3], q: Quat) -> Self {
        let mm = |v: f32| (v * 1000.0).round() as i32; // `as` saturates and maps NaN to 0
        let step = |v: f32| (v * 32767.0).round().clamp(-32767.0, 32767.0) as i16;
        Self {
            mm: [mm(t[0]), mm(t[1]), mm(t[2])],
            rot: [step(q.x), step(q.y), step(q.z), step(q.w)],
        }
    }

    /// Translation in metres.
    pub fn translation(&self) -> [f32; 3] {
        self.mm.map(|v| v as f32 / 1000.0)
    }

    /// Rotation as a quaternion.
    pub fn rotation(&self) -> Quat {
        let f = |v: i16| v as f32 / 32767.0;
        Quat {
            x: f(self.rot[0]),
            y: f(self.rot[1]),
            z: f(self.rot[2]),
            w: f(self.rot[3]),
        }
    }
}

/// A whole track: what a file holds.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Track {
    pub frames: Vec<Placement>,
}

impl Track {
    /// File bytes: [`MAGIC`], the frame count (u32) and the frames, little-endian.
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(12 + self.frames.len() * FRAME_BYTES);
        out.extend_from_slice(MAGIC);
        out.extend_from_slice(&(self.frames.len() as u32).to_le_bytes());
        for f in &self.frames {
            for v in f.mm {
                out.extend_from_slice(&v.to_le_bytes());
            }
            for v in f.rot {
                out.extend_from_slice(&v.to_le_bytes());
            }
        }
        out
    }

    /// Reads file bytes; the error says what is wrong (never panics on any input).
    pub fn from_bytes(bytes: &[u8]) -> Result<Self, String> {
        let body = bytes
            .strip_prefix(MAGIC.as_slice())
            .ok_or("not a ghost track (wrong first bytes)")?;
        let (count, rest) = body.split_first_chunk::<4>().ok_or("truncated ghost track")?;
        let count = u32::from_le_bytes(*count);
        if count > MAX_TICKS {
            return Err(format!("{count} frames, over the {MAX_TICKS} frame limit"));
        }
        if rest.len() != count as usize * FRAME_BYTES {
            return Err(format!(
                "{} frames announced but {} bytes follow (need {})",
                count,
                rest.len(),
                count as usize * FRAME_BYTES
            ));
        }
        let mut frames = Vec::with_capacity(count as usize);
        // The length was checked above, so no bytes are left over after the whole frames.
        for chunk in rest.as_chunks::<FRAME_BYTES>().0 {
            let word = |i: usize| {
                let mut b = [0u8; 4];
                b.copy_from_slice(&chunk[i * 4..i * 4 + 4]);
                i32::from_le_bytes(b)
            };
            let half = |i: usize| i16::from_le_bytes([chunk[12 + i * 2], chunk[13 + i * 2]]);
            frames.push(Placement {
                mm: [word(0), word(1), word(2)],
                rot: [half(0), half(1), half(2), half(3)],
            });
        }
        Ok(Self { frames })
    }

    /// Reads a track file (through the game file layer, so a pack works).
    pub fn read(path: &Path) -> Result<Self, String> {
        let max = (12 + MAX_TICKS as usize * FRAME_BYTES) as u64;
        let size = engine_host::files::size(path).map_err(|e| format!("{}: {e}", path.display()))?;
        if size > max {
            return Err(format!(
                "{}: {size} bytes, over the {max} byte limit",
                path.display()
            ));
        }
        let bytes = engine_host::files::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
        Self::from_bytes(&bytes).map_err(|e| format!("{}: {e}", path.display()))
    }
}

/// What recording entities have kept so far, by scene id. Memory only: not registered, so
/// never saved or hashed. A restore to an earlier tick rewinds `GhostTrack::frame`, and the
/// next ticks write over the frames after it.
#[derive(Resource, Default, Debug)]
pub struct GhostRecordings {
    frames: BTreeMap<u64, Vec<Placement>>,
}

impl GhostRecordings {
    /// The first `count` frames recorded for the entity with scene id `id`.
    pub fn track(&self, id: u64, count: usize) -> Option<Track> {
        let f = self.frames.get(&id)?;
        Some(Track {
            frames: f[..count.min(f.len())].to_vec(),
        })
    }

    fn put(&mut self, id: u64, at: usize, p: Placement) -> bool {
        if !self.frames.contains_key(&id) && self.frames.len() >= MAX_RECORDERS {
            return false;
        }
        let v = self.frames.entry(id).or_default();
        if at < v.len() {
            v[at] = p;
        } else if at == v.len() {
            v.push(p);
        } else {
            // A gap (a track made for another timeline): start again from this frame.
            v.resize(at, Placement::default());
            v.push(p);
        }
        true
    }
}

/// Tracks read for `play`, by path: the system's own state. Bounded.
#[derive(Default)]
pub struct TrackCache {
    files: BTreeMap<PathBuf, Result<Arc<Track>, String>>,
}

impl TrackCache {
    /// Most track files kept.
    pub const KEEP: usize = 16;

    fn get(&mut self, path: &Path) -> &Result<Arc<Track>, String> {
        if !self.files.contains_key(path) && self.files.len() >= Self::KEEP {
            self.files.clear();
        }
        self.files
            .entry(path.to_path_buf())
            .or_insert_with(|| Track::read(path).map(Arc::new))
    }
}

/// Adds the systems: `play` in `Stage::Logic` after tweens, `record` in `Stage::Effects`
/// (the finished tick).
pub fn add_systems(schedule: &mut Schedule) {
    schedule.add_systems(
        play.in_set(LogicSet::Motion)
            .after(crate::tween::run)
            .before(crate::sprite::resolve_frames),
    );
    schedule.add_systems(record.in_set(EffectsSet::Ghosts));
}

type PlayQuery<'w, 's> = Query<
    'w,
    's,
    (
        &'static SceneId,
        &'static mut GhostTrack,
        Option<&'static mut Position>,
        Option<&'static mut Transform>,
    ),
    Without<Off>,
>;

fn play(
    mut q: PlayQuery,
    dir: Option<Res<SceneDir>>,
    clock: Option<Res<SimClock>>,
    mut cache: Local<TrackCache>,
    mut failed: Local<BTreeSet<PathBuf>>,
    mut log: Option<ResMut<EventLog>>,
) {
    if q.is_empty() {
        return;
    }
    let tick = clock.map_or(0, |c| c.tick);
    let mut found: Vec<_> = q.iter_mut().filter(|(_, g, _, _)| g.mode == "play").collect();
    found.sort_unstable_by_key(|(id, _, _, _)| id.0);
    for (id, mut g, pos, tr) in found {
        let path = match &dir {
            Some(d) => d.0.join(&g.file),
            None => PathBuf::from(&g.file),
        };
        let track = match cache.get(&path) {
            Ok(t) => Arc::clone(t), // a cheap pointer copy; the frames stay in the cache
            Err(why) => {
                if failed.len() < 64
                    && failed.insert(path.clone())
                    && let Some(log) = log.as_mut()
                {
                    log.push(
                        tick,
                        "ghost_failed",
                        Some(id.0),
                        None,
                        serde_json::json!({ "code": codes::FILE, "message": why }),
                    );
                }
                continue;
            }
        };
        let at = g.frame as usize;
        let Some(p) = track.frames.get(at) else {
            continue; // the track ended: the entity stays where the last frame put it
        };
        let t = p.translation();
        match (pos, tr) {
            (Some(mut pos), tr) => {
                (pos.x, pos.y, pos.z) = (t[0], t[1], t[2]);
                if let Some(mut tr) = tr {
                    tr.rotation = p.rotation();
                }
            }
            (None, Some(mut tr)) => {
                tr.translation = crate::spatial::Vec3::new(t[0], t[1], t[2]);
                tr.rotation = p.rotation();
            }
            (None, None) => {}
        }
        g.frame += 1;
        if g.frame as usize == track.frames.len()
            && let Some(log) = log.as_mut()
        {
            log.push(tick, "ghost_done", Some(id.0), None, serde_json::json!({}));
        }
    }
}

type RecordQuery<'w, 's> = Query<
    'w,
    's,
    (
        &'static SceneId,
        &'static mut GhostTrack,
        Option<&'static Position>,
        Option<&'static Transform>,
    ),
    Without<Off>,
>;

fn record(
    mut q: RecordQuery,
    recordings: Option<ResMut<GhostRecordings>>,
    mut commands: Commands,
    clock: Option<Res<SimClock>>,
    mut log: Option<ResMut<EventLog>>,
) {
    if q.is_empty() {
        return;
    }
    let tick = clock.map_or(0, |c| c.tick);
    let mut found: Vec<_> = q.iter_mut().filter(|(_, g, _, _)| g.mode == "record").collect();
    if found.is_empty() {
        return;
    }
    found.sort_unstable_by_key(|(id, _, _, _)| id.0);
    // The resource is made by the first recording tick (a world that never records has none).
    let mut fresh = GhostRecordings::default();
    let mut existing = recordings;
    let store: &mut GhostRecordings = match existing.as_mut() {
        Some(r) => r,
        None => &mut fresh,
    };
    for (id, mut g, pos, tr) in found {
        if g.frame >= g.ticks.min(MAX_TICKS) {
            continue; // full: recording stopped
        }
        let t = match (pos, tr) {
            (Some(p), _) => [p.x, p.y, p.z],
            (None, Some(t)) => [t.translation.x, t.translation.y, t.translation.z],
            (None, None) => [0.0; 3],
        };
        let q = tr.map_or_else(Quat::default, |t| t.rotation);
        if store.put(id.0, g.frame as usize, Placement::new(t, q)) {
            g.frame += 1;
        } else if let Some(log) = log.as_mut() {
            log.push(
                tick,
                "ghost_failed",
                Some(id.0),
                None,
                serde_json::json!({
                    "code": codes::RECORDERS,
                    "message": format!("more than {MAX_RECORDERS} entities record at once")
                }),
            );
        }
    }
    if existing.is_none() {
        commands.insert_resource(fresh);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_track_round_trips_and_bad_bytes_are_refused() {
        let t = Track {
            frames: vec![
                Placement::new([1.2345, -2.0, 300.0], Quat::default()),
                Placement::new(
                    [0.0, 0.0004, 0.0006],
                    Quat {
                        x: 0.5,
                        y: -0.5,
                        z: 0.5,
                        w: 0.5,
                    },
                ),
            ],
        };
        let bytes = t.to_bytes();
        assert_eq!(bytes.len(), 12 + 2 * FRAME_BYTES);
        assert_eq!(Track::from_bytes(&bytes).unwrap(), t);
        assert_eq!(t.frames[0].mm, [1235, -2000, 300_000]);
        assert_eq!(t.frames[1].mm, [0, 0, 1]);
        for bad in [
            &b""[..],
            b"SGHOST01",
            b"SGHOST01\x01\0\0\0",
            b"nonsense bytes here",
            &bytes[..bytes.len() - 1],
        ] {
            assert!(Track::from_bytes(bad).is_err());
        }
        // A count over the limit is refused before anything is allocated for it.
        let mut huge = MAGIC.to_vec();
        huge.extend_from_slice(&u32::MAX.to_le_bytes());
        assert!(Track::from_bytes(&huge).is_err());
    }

    #[test]
    fn placements_are_within_half_a_millimetre() {
        for v in [0.0f32, 0.0004, 1.2344, -87.6543, 1234.5678] {
            let p = Placement::new([v, v, v], Quat::default());
            assert!((p.translation()[0] - v).abs() <= 0.0005 + 1e-4 * v.abs(), "{v}");
        }
        assert_eq!(Placement::new([f32::NAN; 3], Quat::default()).mm, [0; 3]);
    }

    #[test]
    fn the_value_rule_names_the_problem() {
        let mut g = GhostTrack {
            mode: "record".into(),
            file: "lap.ghost".into(),
            ticks: 600,
            frame: 0,
        };
        assert!(check_track(&mut g).is_ok());
        g.mode = "rewind".into();
        assert!(check_track(&mut g).unwrap_err().contains("record"));
        g.mode = "record".into();
        g.ticks = 0;
        assert!(check_track(&mut g).is_err());
        g.ticks = 5;
        g.file.clear();
        assert!(check_track(&mut g).is_err());
    }
}
