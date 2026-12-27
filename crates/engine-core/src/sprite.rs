//! Sprite animation and sprite basics (decisions 0442 and 0443, package TWO-2). All optional
//! components beside [`crate::spatial::Sprite`], which does not change.
//!
//! Simulation (saved, hashed, written by systems):
//! - [`SpriteAnim`]: frames (atlas rectangles with a length in ticks) and named clips. The
//!   system [`animate`] computes the frame from game time alone and writes `SpriteRegion`
//!   when it changes; a clip that does not loop logs `sprite_anim_done` on the tick it ends.
//! - [`SpriteFrame`]: one named region of an atlas regions file (made by the `atlas_pack`
//!   operation), turned into `SpriteRegion` when it changes ([`resolve_frames`]).
//!
//! Presentation (read when a frame is drawn, never by a system): [`SpriteFlip`],
//! [`SpriteAnchor`], [`SpriteSort`], [`SpriteSlice`], [`Parallax`] (decision 0446) and the
//! resource [`PixelArt`].
//!
//! A world without any of these runs two empty queries per tick and draws exactly as before.
//!
//! Ownership: frames and clips live only in the component. The regions files read for
//! `SpriteFrame` are kept in the system's own [`AtlasCache`], bounded to [`AtlasCache::KEEP`]
//! files.

use crate::active::Off;
use crate::builtin::SimClock;
use crate::module::{EventLog, SceneDir};
use crate::scene::SceneId;
use crate::spatial::SpriteRegion;
use bevy_ecs::prelude::*;
use bevy_reflect::Reflect;
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::collections::BTreeMap;

/// Most frames in one [`SpriteAnim`].
pub const MAX_FRAMES: usize = 4096;

/// One frame of a [`SpriteAnim`]: a rectangle of the sprite's image in pixels from its
/// top-left corner (as [`SpriteRegion`]), shown for `ticks` ticks at speed 1.
#[derive(Reflect, Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
pub struct SpriteAnimFrame {
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
    /// At least 1.
    pub ticks: u32,
}

/// A named run of frames: `count` frames from index `from` of [`SpriteAnim::frames`].
#[derive(Reflect, Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct SpriteClip {
    pub name: String,
    pub from: u32,
    /// At least 1.
    pub count: u32,
}

/// Opt-in component: plays frames of the sprite's image (decision 0442). `clip` names one of
/// `clips`; an empty `clip` (or no clips) plays every frame in order. The frame shown at game
/// tick `now` follows from `(now - start_tick) * speed` ticks into the clip, so a restored
/// world continues exactly and a paused game holds its frame. `looping` false holds the last
/// frame and logs `sprite_anim_done` (detail `{ "clip": ... }`) on the tick the clip ends.
/// Writes [`SpriteRegion`] (added when missing). Scripts switch clips with
/// `entity.playSprite(clip, options)`.
#[derive(Component, Reflect, Debug, Clone, PartialEq, Default)]
pub struct SpriteAnim {
    pub frames: Vec<SpriteAnimFrame>,
    pub clips: Vec<SpriteClip>,
    pub clip: String,
    /// Game tick the clip started (`engine.tick` in a script).
    pub start_tick: u64,
    /// Playback rate: 1 is the frames' own lengths, 2 twice as fast, 0 holds the first frame.
    pub speed: f32,
    pub looping: bool,
}

/// Where a [`SpriteAnim`] stands at one tick: the frame index and whether a clip that does
/// not loop has reached its end.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AnimSample {
    pub frame: usize,
    pub done: bool,
}

impl SpriteAnim {
    /// The frame range of the current clip, or `None` when `clip` names no clip.
    pub fn clip_range(&self) -> Option<std::ops::Range<usize>> {
        if self.clip.is_empty() || self.clips.is_empty() {
            return Some(0..self.frames.len());
        }
        let c = self.clips.iter().find(|c| c.name == self.clip)?;
        let from = c.from as usize;
        let to = from.saturating_add(c.count as usize).min(self.frames.len());
        Some(from.min(to)..to)
    }

    /// The frame at game tick `now`, from the component alone; `None` when there is no frame
    /// to show (an unknown clip, or no frames).
    pub fn sample(&self, now: u64) -> Option<AnimSample> {
        let range = self.clip_range()?;
        if range.is_empty() {
            return None;
        }
        let frames = &self.frames[range.clone()];
        let total: u64 = frames.iter().map(|f| u64::from(f.ticks.max(1))).sum();
        let elapsed = now.saturating_sub(self.start_tick);
        // f64 keeps whole ticks exact far beyond any game's length; IEEE multiply and floor
        // give the same bits on every machine.
        let speed = if self.speed.is_finite() && self.speed > 0.0 {
            f64::from(self.speed)
        } else {
            0.0
        };
        let into = (elapsed as f64 * speed).floor();
        let into = if into >= u64::MAX as f64 {
            u64::MAX
        } else {
            into as u64
        };
        let (pos, done) = if self.looping {
            (into % total, false)
        } else if into >= total {
            return Some(AnimSample {
                frame: range.end - 1,
                done: true,
            });
        } else {
            (into, false)
        };
        let mut left = pos;
        for (i, f) in frames.iter().enumerate() {
            let t = u64::from(f.ticks.max(1));
            if left < t {
                return Some(AnimSample {
                    frame: range.start + i,
                    done,
                });
            }
            left -= t;
        }
        Some(AnimSample {
            frame: range.end - 1,
            done,
        })
    }
}

/// The value rule for `SpriteAnim` (see [`crate::registry::CheckFn`]).
pub fn check_anim(value: &mut dyn Reflect) -> Result<(), String> {
    let Some(a) = value.downcast_mut::<SpriteAnim>() else {
        return Err("a value of another type was given for `SpriteAnim`".to_string());
    };
    if a.frames.len() > MAX_FRAMES {
        return Err(format!(
            "`SpriteAnim` has {} frames; at most {MAX_FRAMES}",
            a.frames.len()
        ));
    }
    if let Some(i) = a.frames.iter().position(|f| f.ticks == 0) {
        return Err(format!("`SpriteAnim` frame {i}: `ticks` is 0; give at least 1"));
    }
    if let Some(i) = a.frames.iter().position(|f| f.width == 0 || f.height == 0) {
        return Err(format!(
            "`SpriteAnim` frame {i}: `width` and `height` must be above 0"
        ));
    }
    for c in &a.clips {
        let end = u64::from(c.from) + u64::from(c.count);
        if c.count == 0 || end > a.frames.len() as u64 {
            return Err(format!(
                "`SpriteAnim` clip `{}`: frames {} to {end} are not inside the {} frames (count at least 1)",
                c.name,
                c.from,
                a.frames.len()
            ));
        }
    }
    if !a.clip.is_empty() && !a.clips.is_empty() && !a.clips.iter().any(|c| c.name == a.clip) {
        let names: Vec<&str> = a.clips.iter().map(|c| c.name.as_str()).take(16).collect();
        return Err(format!(
            "`SpriteAnim` has no clip `{}`; its clips are {}",
            a.clip,
            names.join(", ")
        ));
    }
    if !(a.speed.is_finite() && a.speed >= 0.0) {
        return Err(format!(
            "`SpriteAnim` speed is {}; give a number of 0 or more",
            a.speed
        ));
    }
    Ok(())
}

/// Mirrors the sprite's image: `x` left for right, `y` top for bottom. Presentation only.
#[derive(Component, Reflect, Debug, Clone, Copy, PartialEq, Default)]
pub struct SpriteFlip {
    pub x: bool,
    pub y: bool,
}

/// The point of the sprite that sits at the entity's position, as fractions of its size
/// from the bottom-left corner: `{0.5, 0.5}` is the centre (as without it), `{0.5, 0}` the
/// middle of the bottom edge (feet). Presentation only.
#[derive(Component, Reflect, Debug, Clone, Copy, PartialEq)]
pub struct SpriteAnchor {
    pub x: f32,
    pub y: f32,
}

/// Makes a sprite, or a tile map's layers, follow the camera by a fraction when it is drawn
/// (decision 0446): the picture is moved by `factor` times the first camera's position on x
/// and y. `{0, 0}` is no change; `{1, 1}` keeps the picture fixed on the screen; `{0.5, 0.5}`
/// moves it at half the speed of things that are not marked. The entity's own position and
/// everything the simulation reads stay as they are: no system reads this, nothing changes
/// in a tick, and a replay is the same with or without it. Presentation only.
#[derive(Component, Reflect, Debug, Clone, Copy, PartialEq)]
pub struct Parallax {
    pub factor: crate::spatial::Vec2,
}

impl Parallax {
    /// The move of a picture drawn with a camera at `eye` (world x, y, z): `[x, y, 0]`.
    pub fn offset(&self, eye: [f32; 3]) -> [f32; 3] {
        [eye[0] * self.factor.x, eye[1] * self.factor.y, 0.0]
    }
}

/// Sorting for top-down games: with `by_y`, the sprite draws after the plain sprites and the
/// sprite batches of its layer, and among such sprites the one lower on the screen (smaller
/// world Y at its position) draws on top. Presentation only.
#[derive(Component, Reflect, Debug, Clone, Copy, PartialEq, Default)]
pub struct SpriteSort {
    pub by_y: bool,
}

/// Nine-slice scaling: the borders of the image (or of its region), in image pixels, keep
/// their size while the middle stretches to fill `Sprite::size`. Borders are drawn at
/// `pixels_per_unit` image pixels per world unit (for screen UI, per screen pixel); when the
/// sprite is smaller than its two borders together, both shrink evenly. Presentation only.
#[derive(Component, Reflect, Debug, Clone, Copy, PartialEq)]
pub struct SpriteSlice {
    pub left: u32,
    pub right: u32,
    pub top: u32,
    pub bottom: u32,
    pub pixels_per_unit: f32,
}

/// The value rule for `SpriteSlice`: `pixels_per_unit` above 0.
pub fn check_slice(value: &mut dyn Reflect) -> Result<(), String> {
    let Some(s) = value.downcast_mut::<SpriteSlice>() else {
        return Err("a value of another type was given for `SpriteSlice`".to_string());
    };
    if !(s.pixels_per_unit.is_finite() && s.pixels_per_unit > 0.0) {
        return Err(format!(
            "`SpriteSlice` pixels_per_unit is {}; give image pixels per world unit, above 0",
            s.pixels_per_unit
        ));
    }
    Ok(())
}

/// Pixel art (decision 0443): with `on`, sprites and UI images are sampled nearest (no
/// blur), atlas regions use their exact edges, and each sprite is moved by less than a pixel
/// so its corner sits on a whole pixel of the first view. Presentation only.
#[derive(Resource, Reflect, Debug, Clone, Copy, PartialEq, Default)]
pub struct PixelArt {
    pub on: bool,
}

/// Uses the region `name` of an atlas regions file (`atlas`, relative to the scene file;
/// written by the `atlas_pack` operation) as the sprite's [`SpriteRegion`]. The sprite's
/// `image` should be the atlas image the file names. Read when the component changes; a
/// file or name that cannot be found logs `sprite_frame_failed` with a code.
#[derive(Component, Reflect, Debug, Clone, PartialEq, Default)]
pub struct SpriteFrame {
    pub atlas: String,
    pub name: String,
}

/// One region of an atlas regions file.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct AtlasRegion {
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
}

/// An atlas regions file (`*.atlas.json`, decision 0443): the atlas image (relative to this
/// file), its size, and every region by name.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct AtlasFile {
    pub image: String,
    pub width: u32,
    pub height: u32,
    pub regions: BTreeMap<String, AtlasRegion>,
}

/// Stable codes of `sprite_frame_failed`.
pub mod codes {
    /// The regions file cannot be read or parsed.
    pub const ATLAS: &str = "sprite.atlas";
    /// The regions file has no region of that name.
    pub const NO_REGION: &str = "sprite.no_region";
}

/// Regions files read for [`SpriteFrame`], by path: the system's own state, not in the
/// world, saved or hashed. Bounded: past [`AtlasCache::KEEP`] files it is emptied and refilled.
#[derive(Default)]
pub struct AtlasCache {
    files: BTreeMap<std::path::PathBuf, Result<AtlasFile, String>>,
}

impl AtlasCache {
    /// Most regions files kept.
    pub const KEEP: usize = 64;

    fn get(&mut self, path: &std::path::Path) -> &Result<AtlasFile, String> {
        if !self.files.contains_key(path) && self.files.len() >= Self::KEEP {
            self.files.clear();
        }
        self.files
            .entry(path.to_path_buf())
            .or_insert_with(|| read_atlas(path))
    }
}

/// Reads and parses an atlas regions file.
pub fn read_atlas(path: &std::path::Path) -> Result<AtlasFile, String> {
    let text = engine_host::files::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
    serde_json::from_str(&text).map_err(|e| format!("{}: {e}", path.display()))
}

/// Adds the systems: [`resolve_frames`] in `LogicSet::Motion` after tweens, [`animate`] in
/// `LogicSet::Sprites`.
pub fn add_systems(schedule: &mut Schedule) {
    use crate::sets::LogicSet;
    schedule.add_systems(resolve_frames.in_set(LogicSet::Motion).after(crate::tween::run));
    // Crowds and slow systems run between the two (decision 0889).
    schedule.add_systems(animate.in_set(LogicSet::Sprites).after(resolve_frames));
}

type FrameQuery<'w, 's> = Query<
    'w,
    's,
    (
        Entity,
        &'static SceneId,
        &'static SpriteFrame,
        Option<&'static SpriteRegion>,
    ),
    Changed<SpriteFrame>,
>;

/// Turns each changed [`SpriteFrame`] into a [`SpriteRegion`] (entities in scene-id order).
/// Off entities are included (decision 0881): their frame would no longer count as changed
/// once they come on, and a rewind, which marks every frame changed, would write a region a
/// plain run never wrote. The region is derived data and an off entity is not drawn.
pub fn resolve_frames(
    mut commands: Commands,
    q: FrameQuery,
    dir: Option<Res<SceneDir>>,
    clock: Option<Res<SimClock>>,
    mut cache: Local<AtlasCache>,
    mut log: Option<ResMut<EventLog>>,
) {
    if q.is_empty() {
        return;
    }
    let mut found: Vec<_> = q.iter().collect();
    found.sort_unstable_by_key(|(_, id, _, _)| id.0);
    let tick = clock.map_or(0, |c| c.tick);
    for (e, id, frame, region) in found {
        let path = match &dir {
            Some(d) => d.0.join(&frame.atlas),
            None => std::path::PathBuf::from(&frame.atlas),
        };
        let outcome = match cache.get(&path) {
            Err(why) => Err((codes::ATLAS, why.clone())),
            Ok(file) => file
                .regions
                .get(&frame.name)
                .copied()
                .ok_or((codes::NO_REGION, format!("no region `{}`", frame.name))),
        };
        match outcome {
            Ok(r) => {
                let new = SpriteRegion {
                    x: r.x,
                    y: r.y,
                    width: r.width,
                    height: r.height,
                };
                if region != Some(&new) {
                    commands.entity(e).insert(new);
                }
            }
            Err((code, why)) => {
                if let Some(log) = log.as_mut() {
                    log.push(
                        tick,
                        "sprite_frame_failed",
                        Some(id.0),
                        None,
                        json!({ "code": code, "atlas": frame.atlas, "why": why }),
                    );
                }
            }
        }
    }
}

type AnimQuery<'w, 's> = Query<
    'w,
    's,
    (
        Entity,
        &'static SceneId,
        &'static SpriteAnim,
        Option<&'static SpriteRegion>,
    ),
    Without<Off>,
>;

/// Writes the frame of every [`SpriteAnim`] (entities in scene-id order, so events are
/// logged in a fixed order). A region is written only when it changes.
pub fn animate(
    world_q: AnimQuery,
    mut commands: Commands,
    clock: Option<Res<SimClock>>,
    pause: Option<Res<crate::time::TimeControl>>,
    mut log: Option<ResMut<EventLog>>,
    mut order: Local<Vec<(u64, Entity)>>,
) {
    if world_q.is_empty() {
        return;
    }
    let tick = clock.map_or(0, |c| c.tick);
    let now = tick.saturating_sub(pause.map_or(0, |p| p.paused_ticks));
    order.clear();
    order.extend(world_q.iter().map(|(e, id, _, _)| (id.0, e)));
    order.sort_unstable_by_key(|(id, _)| *id);
    for &(id, e) in order.iter() {
        let Ok((_, _, anim, region)) = world_q.get(e) else {
            continue;
        };
        let Some(s) = anim.sample(now) else {
            continue;
        };
        let f = anim.frames[s.frame];
        let new = SpriteRegion {
            x: f.x,
            y: f.y,
            width: f.width,
            height: f.height,
        };
        if region != Some(&new) {
            commands.entity(e).insert(new);
        }
        // Ended on this tick: done now and not at the game tick before (Logic does not run
        // while paused, so `now - 1` is the previous run of this system).
        let ended_before = now
            .checked_sub(1)
            .filter(|p| *p >= anim.start_tick)
            .and_then(|p| anim.sample(p))
            .is_some_and(|p| p.done);
        if s.done
            && !ended_before
            && let Some(log) = log.as_mut()
        {
            log.push(
                tick,
                "sprite_anim_done",
                Some(id),
                None,
                json!({ "clip": anim.clip }),
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame(x: u32, ticks: u32) -> SpriteAnimFrame {
        SpriteAnimFrame {
            x,
            y: 0,
            width: 16,
            height: 16,
            ticks,
        }
    }

    fn walk() -> SpriteAnim {
        SpriteAnim {
            frames: vec![frame(0, 2), frame(16, 2), frame(32, 3), frame(48, 1)],
            clips: vec![
                SpriteClip {
                    name: "idle".into(),
                    from: 0,
                    count: 1,
                },
                SpriteClip {
                    name: "walk".into(),
                    from: 1,
                    count: 3,
                },
            ],
            clip: "walk".into(),
            start_tick: 10,
            speed: 1.0,
            looping: true,
        }
    }

    #[test]
    fn frames_follow_game_time_and_loop() {
        let a = walk();
        let seq: Vec<usize> = (10..22).map(|t| a.sample(t).unwrap().frame).collect();
        assert_eq!(seq, [1, 1, 2, 2, 2, 3, 1, 1, 2, 2, 2, 3]);
        // Before the start: the clip's first frame.
        assert_eq!(a.sample(3).unwrap().frame, 1);
    }

    #[test]
    fn a_clip_that_does_not_loop_holds_its_last_frame() {
        let mut a = walk();
        a.looping = false;
        assert_eq!(
            a.sample(15).unwrap(),
            AnimSample {
                frame: 3,
                done: false
            }
        );
        assert_eq!(a.sample(16).unwrap(), AnimSample { frame: 3, done: true });
        assert_eq!(a.sample(1000).unwrap(), AnimSample { frame: 3, done: true });
    }

    #[test]
    fn speed_scales_and_zero_holds() {
        let mut a = walk();
        a.speed = 2.0;
        let seq: Vec<usize> = (10..14).map(|t| a.sample(t).unwrap().frame).collect();
        assert_eq!(seq, [1, 2, 2, 1]);
        a.speed = 0.0;
        assert_eq!(a.sample(500).unwrap().frame, 1);
    }

    #[test]
    fn an_empty_clip_plays_every_frame_and_an_unknown_one_nothing() {
        let mut a = walk();
        a.clip.clear();
        let seq: Vec<usize> = (10..18).map(|t| a.sample(t).unwrap().frame).collect();
        assert_eq!(seq, [0, 0, 1, 1, 2, 2, 2, 3]);
        a.clip = "run".into();
        assert_eq!(a.sample(10), None);
    }

    #[test]
    fn the_check_names_bad_values() {
        let mut a = walk();
        assert!(check_anim(&mut a).is_ok());
        a.clip = "run".into();
        assert!(check_anim(&mut a).unwrap_err().contains("idle, walk"));
        let mut a = walk();
        a.frames[0].ticks = 0;
        assert!(check_anim(&mut a).is_err());
        let mut a = walk();
        a.clips[1].count = 9;
        assert!(check_anim(&mut a).is_err());
        let mut a = walk();
        a.speed = f32::NAN;
        assert!(check_anim(&mut a).is_err());
        let mut s = SpriteSlice {
            left: 1,
            right: 1,
            top: 1,
            bottom: 1,
            pixels_per_unit: 0.0,
        };
        assert!(check_slice(&mut s).is_err());
    }
}
