//! Space (decisions 0499 and 0500, roadmap AUD-4): reverb zones and occlusion.
//!
//! What the game decides is scene data: a [`ReverbZone`] is a box that says how a room rings,
//! and [`SoundOcclusion`] on a spatial source says how a wall between it and the listener
//! changes it. What a machine hears is the player's work, like the rest of the hearing in
//! `lib.rs`: every frame it blends the zones around the listener into one [`Space`] that
//! steers one reverb send, and casts a few rays to see which occluded sources are behind a
//! wall. Neither changes the simulation, its hash or its log, so scenes without the two
//! components render the same bytes as before.
//!
//! Ownership: [`SpaceSend`] owns the player's send track, its gain stage and kira's reverb
//! handle. Everything else here is plain values computed from a borrowed `&World`.

use crate::fx::{FxBuilder, FxHandle};
use crate::{Ear, Heard, OPEN_HZ, dot, place, rotate};
use bevy_ecs::prelude::*;
use bevy_reflect::Reflect;
use engine_core::active::Off;
use engine_core::frame::{CellPoint, cell_of, raycast};
use engine_core::hierarchy::ChildOf;
use engine_core::module::{HitKind, HitKinds, RayFilter};
use engine_core::scene::SceneId;
use engine_core::spatial::Vec3;
use kira::backend::Backend;
use kira::effect::reverb::{ReverbBuilder, ReverbHandle};
use kira::track::{SendTrackBuilder, SendTrackHandle};
use kira::{AudioManager, Mix, Tween};

/// A box (centred on the entity, turned with it) where sound rings like a room. Where zones
/// overlap or fade out, the listener hears their blend. Spatial sources (with `SoundSpatial`)
/// started while a zone exists send to the reverb; others stay dry.
#[derive(Component, Reflect, Debug, Clone, Copy, PartialEq)]
pub struct ReverbZone {
    /// Full size of the box in metres along the entity's own axes.
    pub size: Vec3,
    /// Metres outside the box over which the zone fades out (0: a hard edge).
    pub fade: f32,
    /// Seconds for the tail to fall by 60 dB (0.1 to 10; a bathroom about 1, a hall 2 to 3,
    /// a cathedral 6).
    pub decay: f32,
    /// 0..1: how much of a source is sent to the reverb.
    pub wet: f32,
}

impl Default for ReverbZone {
    fn default() -> Self {
        Self {
            size: Vec3::new(10.0, 4.0, 10.0),
            fade: 2.0,
            decay: 1.5,
            wet: 0.3,
        }
    }
}

/// On a spatial source: a wall between it and the listener lowers it by `db` and closes a
/// low-pass to `lowpass_hz`. Every collider blocks except sensors, the listener's own body
/// (its entity and those it is a child of) and what a module calls a moving agent or body
/// (`HitKinds`). Needs `SoundSpatial` for the low-pass (without it only the level drops).
#[derive(Component, Reflect, Debug, Clone, Copy, PartialEq)]
pub struct SoundOcclusion {
    /// Decibels lower when blocked (positive; 12 is a thin wall, 24 a thick one).
    pub db: f32,
    /// Low-pass cutoff when blocked, in hertz.
    pub lowpass_hz: f32,
}

impl Default for SoundOcclusion {
    fn default() -> Self {
        Self {
            db: 12.0,
            lowpass_hz: 1_000.0,
        }
    }
}

/// The room the listener is in, blended from the zones around it.
#[derive(Debug, Clone, Copy, PartialEq, serde::Serialize)]
pub struct Space {
    /// Seconds to fall by 60 dB.
    pub decay: f32,
    /// Send level 0..1 (fades to 0 at the zones' outer edges).
    pub wet: f32,
    /// Zones that count here now.
    pub zones: usize,
}

/// Shortest and longest decay a zone may ask for (seconds).
pub const DECAY_RANGE: (f32, f32) = (0.1, 10.0);
/// Most occlusion rays the player casts per frame (one tick in a mixdown).
pub const MAX_OCCLUSION_RAYS: usize = 16;
/// Seconds an occlusion change takes, so a source walking past a door edge does not click.
pub const OCCLUSION_GLIDE: f32 = 0.15;
/// Walls a ray looks past bodies for: a body in front of a wall must not hide the wall.
const MAX_HOPS: usize = 4;
/// A hit this close to the listener's end of the ray is the listener's own body (a camera
/// inside its character), not a wall.
const EAR_CLEARANCE: f32 = 0.05;
/// Comb delay of kira's reverb the decay is mapped for: the middle of its eight combs at
/// 44.1 kHz (Freeverb's 1356 samples).
const COMB_SECONDS: f32 = 1356.0 / 44_100.0;
/// High-frequency loss in the tail (kira's own default is 0.1; a little darker sounds like a
/// room rather than a spring).
const DAMPING: f64 = 0.3;
/// Gain before the reverb: kira's Freeverb scales its input by 0.015, so a send of 1 would
/// start the tail about 20 dB under the dry sound. Twice that puts a `wet` of 0.5 at about
/// 15 dB under it at first, as a hall heard from a few metres.
const SEND_MAKEUP: f32 = 2.0;

/// How much zone `z` at `center`, turned by `rotation`, counts for a listener at `ear`:
/// 1 inside, falling to 0 over `fade` metres outside.
pub fn zone_weight(z: &ReverbZone, center: [f32; 3], rotation: [f32; 4], ear: [f32; 3]) -> f32 {
    let d = [ear[0] - center[0], ear[1] - center[1], ear[2] - center[2]];
    // Into the zone's own axes: the inverse of a unit quaternion is its conjugate.
    let [x, y, z_, w] = rotation;
    let local = rotate([-x, -y, -z_, w], d);
    let half = [z.size.x * 0.5, z.size.y * 0.5, z.size.z * 0.5];
    let out = [0, 1, 2].map(|i| (local[i].abs() - half[i].abs()).max(0.0));
    let outside = dot(out, out).sqrt();
    if outside <= 0.0 {
        return 1.0;
    }
    if z.fade <= 0.0 {
        return 0.0;
    }
    (1.0 - outside / z.fade).max(0.0)
}

/// The blend of every zone that is on, heard at `ear` (`None` when the world has none).
/// Decay is the weighted mean of the zones that count; the send level is their weighted
/// mean too, scaled down where the weights sum below 1 (fading out at the edges).
pub fn space_at(world: &mut World, ear: Option<&Ear>) -> Option<Space> {
    let mut q = world.query_filtered::<(Entity, &SceneId, &ReverbZone), Without<Off>>();
    let mut zones: Vec<(u64, Entity, ReverbZone)> = q.iter(world).map(|(e, id, z)| (id.0, e, *z)).collect();
    if zones.is_empty() {
        return None;
    }
    // Scene id order, so the sums add in the same order on every machine.
    zones.sort_by_key(|z| z.0);
    let Some(ear) = ear else {
        return Some(Space {
            decay: DECAY_RANGE.0,
            wet: 0.0,
            zones: 0,
        });
    };
    let (mut sum_w, mut sum_decay, mut sum_wet, mut n) = (0.0f32, 0.0f32, 0.0f32, 0usize);
    for (_, e, z) in &zones {
        let (center, rotation) = place(world, *e);
        let w = zone_weight(z, center, rotation, ear.position);
        if w > 0.0 {
            sum_w += w;
            sum_decay += w * z.decay.clamp(DECAY_RANGE.0, DECAY_RANGE.1);
            sum_wet += w * z.wet.clamp(0.0, 1.0);
            n += 1;
        }
    }
    if sum_w <= 0.0 {
        return Some(Space {
            decay: DECAY_RANGE.0,
            wet: 0.0,
            zones: 0,
        });
    }
    Some(Space {
        decay: sum_decay / sum_w,
        wet: sum_wet / sum_w.max(1.0),
        zones: n,
    })
}

/// kira's comb feedback for a decay: each pass round a comb of [`COMB_SECONDS`] multiplies
/// the tail by the feedback, so falling 60 dB in `decay` seconds takes
/// `10^(-3 * COMB_SECONDS / decay)`. `libm`, so the same bits on every platform.
pub fn feedback_for(decay: f32) -> f32 {
    let decay = decay.clamp(DECAY_RANGE.0, DECAY_RANGE.1);
    libm::powf(10.0, -3.0 * COMB_SECONDS / decay)
}

/// Whether a wall stands between `source` (scene id `id`, at `from` in its cell) and the ear
/// `to_ear` metres away along the ray. `None` when the world offers no rays (no physics).
/// Hits on the scene ids in `own` (the listener's body, [`listener_body`]) are looked past.
pub fn blocked(world: &World, id: u64, from: CellPoint, to_ear: [f32; 3], own: &[u64]) -> Option<bool> {
    let dist = dot(to_ear, to_ear).sqrt();
    if dist < 1e-3 {
        return Some(false);
    }
    let dir = to_ear.map(|c| c / dist);
    let mut start = from;
    let mut left = dist;
    let mut exclude = id;
    // Look past moving bodies for a wall behind them, a few hops at most.
    for _ in 0..MAX_HOPS {
        let filter = RayFilter {
            exclude: Some(exclude),
            skip_sensors: true,
        };
        let Some(hit) = raycast(world, start, dir, left, filter) else {
            // Without a ray caster `raycast` is `None` too: say so on the first hop only.
            return if left == dist && !has_rays(world) {
                None
            } else {
                Some(false)
            };
        };
        if hit.distance >= left - EAR_CLEARANCE {
            return Some(false);
        }
        let passes = own.contains(&hit.entity)
            || scene_entity(world, hit.entity)
                .and_then(|e| HitKinds::of(world, e))
                .is_some_and(|k| matches!(k, HitKind::Body | HitKind::Agent));
        if !passes {
            return Some(true);
        }
        let step = hit.distance + 1e-3;
        start = CellPoint::new(
            start.cell,
            [
                start.offset[0] + dir[0] * step,
                start.offset[1] + dir[1] * step,
                start.offset[2] + dir[2] * step,
            ],
        );
        left -= step;
        exclude = hit.entity;
    }
    Some(false)
}

fn has_rays(world: &World) -> bool {
    world.contains_resource::<engine_core::module::RayCaster>()
        || world.contains_resource::<engine_core::frame::CellRayCaster>()
}

/// The entity with scene id `id` (a short scan; only hits that need a kind ask).
fn scene_entity(world: &World, id: u64) -> Option<Entity> {
    let mut q = world.try_query::<(Entity, &SceneId)>()?;
    q.iter(world).find(|(_, s)| s.0 == id).map(|(e, _)| e)
}

/// Most entities [`listener_body`] lists (the listener and the parents above it).
pub const MAX_BODY: usize = 8;

/// The scene ids of the listener (as [`crate::listener_ear`] picks it) and of the entities
/// it is a child of, nearest first: a camera inside its character's capsule.
pub fn listener_body(world: &mut World) -> Vec<u64> {
    let mut q =
        world.query_filtered::<(&SceneId, Option<&ChildOf>), (With<crate::AudioListener>, Without<Off>)>();
    let Some((id, parent)) = q.iter(world).min_by_key(|(id, _)| id.0) else {
        return Vec::new();
    };
    let mut own = vec![id.0];
    let mut next = parent.map(|c| c.parent.0);
    while let Some(p) = next
        && own.len() < MAX_BODY
        && !own.contains(&p)
    {
        own.push(p);
        next = scene_entity(world, p).and_then(|e| world.get::<ChildOf>(e).map(|c| c.parent.0));
    }
    own
}

/// Whether a wall stands between the source entity `e` (scene id `id`, heard at `pos` as
/// `place` gives it) and `ear`: [`blocked`] with the ray set up. `None` without rays.
pub fn wall_between(
    world: &World,
    e: Entity,
    id: u64,
    pos: [f32; 3],
    ear: &Ear,
    own: &[u64],
) -> Option<bool> {
    let to_ear = [
        ear.position[0] - pos[0],
        ear.position[1] - pos[1],
        ear.position[2] - pos[2],
    ];
    // The ray starts in the source's own cell (cell zero without cell positions); the
    // vector to the ear is the same in any cell.
    let raw = engine_core::frame::point_of(world, e).map_or(pos, |p| p.offset);
    blocked(world, id, CellPoint::new(cell_of(world, e), raw), to_ear, own)
}

/// `h` with an occlusion of `amount` (0 clear .. 1 behind a wall): lower by up to `o.db`, and
/// the low-pass closed toward `o.lowpass_hz` (geometrically, so halfway sounds halfway).
pub fn occlude(h: Heard, o: &SoundOcclusion, amount: f32) -> Heard {
    let a = amount.clamp(0.0, 1.0);
    if a <= 0.0 {
        return h;
    }
    let gain = h.gain * libm::powf(10.0, -o.db.max(0.0) * a / 20.0);
    let target = o.lowpass_hz.clamp(20.0, OPEN_HZ);
    let cutoff = OPEN_HZ * libm::powf(target / OPEN_HZ, a);
    Heard {
        gain,
        lowpass_hz: h.lowpass_hz.min(cutoff),
        ..h
    }
}

/// The player's reverb for the listener's space: one send track (gain stage, then kira's
/// reverb fully wet). Made the first time the world has a zone.
pub(crate) struct SpaceSend {
    pub track: SendTrackHandle,
    fx: FxHandle,
    reverb: ReverbHandle,
    /// The space last applied (reported by the player).
    pub now: Space,
    feedback: f32,
}

impl SpaceSend {
    pub(crate) fn new<B: Backend>(manager: &mut AudioManager<B>) -> Result<Self, String> {
        let mut sb = SendTrackBuilder::new();
        let fx = sb.add_effect(FxBuilder::voice(0.0, None));
        let feedback = feedback_for(DECAY_RANGE.0);
        let reverb = sb.add_effect(
            ReverbBuilder::new()
                .feedback(f64::from(feedback))
                .damping(DAMPING)
                .mix(Mix::WET),
        );
        let track = manager.add_send_track(sb).map_err(|e| e.to_string())?;
        Ok(Self {
            track,
            fx,
            reverb,
            now: Space {
                decay: DECAY_RANGE.0,
                wet: 0.0,
                zones: 0,
            },
            feedback,
        })
    }

    /// Steers the reverb toward `space`. The send level glides in the gain stage; the
    /// feedback is set at once (kira's tweens are not used, see `fx.rs`) and only when it
    /// moved, since a feedback step does not click.
    pub(crate) fn follow(&mut self, space: Space) {
        self.fx.set_gain(space.wet * SEND_MAKEUP);
        let fb = feedback_for(space.decay);
        if (fb - self.feedback).abs() > 1e-4 {
            self.feedback = fb;
            self.reverb.set_feedback(
                f64::from(fb),
                Tween {
                    duration: std::time::Duration::ZERO,
                    ..Default::default()
                },
            );
        }
        self.now = space;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn zone(decay: f32, wet: f32) -> ReverbZone {
        ReverbZone {
            size: Vec3::new(4.0, 2.0, 6.0),
            fade: 2.0,
            decay,
            wet,
        }
    }

    #[test]
    fn a_zone_counts_inside_and_fades_out_over_its_fade() {
        let z = zone(2.0, 0.5);
        let id = [0.0, 0.0, 0.0, 1.0];
        assert_eq!(zone_weight(&z, [0.0; 3], id, [1.9, 0.9, -2.9]), 1.0);
        assert!((zone_weight(&z, [0.0; 3], id, [3.0, 0.0, 0.0]) - 0.5).abs() < 1e-6);
        assert_eq!(zone_weight(&z, [0.0; 3], id, [4.0, 0.0, 0.0]), 0.0);
        // Turned 90 degrees about +Y: the long side now runs along X.
        let s = std::f32::consts::FRAC_1_SQRT_2;
        let turned = [0.0, s, 0.0, s];
        assert_eq!(zone_weight(&z, [0.0; 3], turned, [2.9, 0.0, 0.0]), 1.0);
        assert!(zone_weight(&z, [0.0; 3], turned, [0.0, 0.0, 2.9]) < 1.0);
        let hard = ReverbZone { fade: 0.0, ..z };
        assert_eq!(zone_weight(&hard, [0.0; 3], id, [2.01, 0.0, 0.0]), 0.0);
    }

    #[test]
    fn longer_decays_feed_back_more() {
        let short = feedback_for(0.5);
        let long = feedback_for(3.0);
        assert!(short < long && long < 1.0, "{short} {long}");
        // 60 dB in `decay` seconds: feedback^(decay / comb) = 1/1000.
        let passes = 3.0 / COMB_SECONDS;
        assert!((libm::powf(long, passes) - 1e-3).abs() < 1e-5);
        assert_eq!(feedback_for(100.0), feedback_for(DECAY_RANGE.1));
    }

    #[test]
    fn occlusion_lowers_and_darkens_halfway_by_half() {
        let h = Heard {
            gain: 1.0,
            pan: 0.2,
            lowpass_hz: OPEN_HZ,
            pitch: 1.0,
        };
        let o = SoundOcclusion {
            db: 20.0,
            lowpass_hz: 2_000.0,
        };
        assert_eq!(occlude(h, &o, 0.0), h);
        let full = occlude(h, &o, 1.0);
        assert!((full.gain - 0.1).abs() < 1e-6);
        assert!((full.lowpass_hz - 2_000.0).abs() < 0.5);
        let half = occlude(h, &o, 0.5);
        assert!((half.gain - libm::powf(10.0, -0.5)).abs() < 1e-6);
        assert!((half.lowpass_hz - libm::sqrtf(2_000.0 * OPEN_HZ)).abs() < 1.0);
        assert_eq!(half.pan, 0.2);
    }
}
