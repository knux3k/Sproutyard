//! What each track sets at a time `t` (decision 0463): pure functions of the keys and `t`,
//! so a timeline restored from a save, or skipped to its end, writes exactly what playing
//! through writes. Math is `+ - * /` and the core easings.

use crate::file::{CaptionKey, ClipKey, EventKey, SoundKey};
use engine_anim::AnimLayer;
use engine_core::tween::{Easing, ease};

/// The index of the last key whose time is at or before `t`, if any. Keys are sorted.
pub fn last_at(times: impl ExactSizeIterator<Item = f32>, t: f32) -> Option<usize> {
    // Linear: tracks hold a few keys each, and this runs for one tick's state only.
    let mut found = None;
    for (i, at) in times.enumerate() {
        if at <= t {
            found = Some(i);
        } else {
            break;
        }
    }
    found
}

/// Whether a one-shot key at `at` fires on a step that moves play from `from` to `to`: the
/// step covers `[from, to)`, and the step that ends the timeline also covers its end.
pub fn fires(at: f32, from: f32, to: f32, ending: bool) -> bool {
    (from <= at && at < to) || (ending && at == to)
}

/// Eased progress 0..1 of a ranged track at `t` (held at the ends).
pub fn progress(start: f32, end: f32, t: f32, easing: Easing) -> f32 {
    if end <= start {
        return 1.0;
    }
    let u = (t.clamp(start, end) - start) / (end - start);
    ease(easing, u)
}

/// `a + (b - a) * u`.
pub fn lerp(a: f32, b: f32, u: f32) -> f32 {
    a + (b - a) * u
}

/// The `Animator` layers of a clip track at `t`: the current key's clip, and while its fade
/// runs, the key before it at the remaining weight. Each layer's time is its seconds since
/// its key times its speed; weights are set with their targets equal, so the animation step
/// leaves them alone. Empty before the first key.
pub fn clip_layers(keys: &[ClipKey], t: f32) -> Vec<AnimLayer> {
    let Some(i) = last_at(keys.iter().map(|k| k.at), t) else {
        return Vec::new();
    };
    let layer = |k: &ClipKey, weight: f32| AnimLayer {
        clip: k.clip.clone(), // the layer owns its clip name (Animator is scene data)
        time: (t - k.at) * k.speed,
        speed: k.speed,
        looping: k.looping,
        weight,
        target_weight: weight,
        fade: 0.0,
    };
    let k = &keys[i];
    let w = if i > 0 && k.fade > 0.0 {
        ((t - k.at) / k.fade).min(1.0)
    } else {
        1.0
    };
    if w < 1.0 {
        vec![layer(&keys[i - 1], 1.0 - w), layer(k, w)]
    } else {
        vec![layer(k, 1.0)]
    }
}

/// The caption shown at `t`: the last key's text while its time lasts, else empty. `None`
/// before the first key.
pub fn caption_at(keys: &[CaptionKey], t: f32) -> Option<&str> {
    let i = last_at(keys.iter().map(|k| k.at), t)?;
    let k = &keys[i];
    Some(if t < k.at + k.seconds { k.text.as_str() } else { "" })
}

/// Sound keys that fire on a step from `from` to `to`.
pub fn sounds_fired(keys: &[SoundKey], from: f32, to: f32, ending: bool) -> impl Iterator<Item = &SoundKey> {
    keys.iter().filter(move |k| fires(k.at, from, to, ending))
}

/// Event keys that fire on a step from `from` to `to`.
pub fn events_fired(keys: &[EventKey], from: f32, to: f32, ending: bool) -> impl Iterator<Item = &EventKey> {
    keys.iter().filter(move |k| fires(k.at, from, to, ending))
}

/// Where a camera is: position, rotation and, for a perspective lens, its vertical angle.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Pose {
    pub position: [f32; 3],
    pub rotation: [f32; 4],
    pub fov: Option<f32>,
}

/// `a` moved toward `b` by `u` (0..1): positions and angles straight, rotations by
/// normalized lerp on the shorter arc.
pub fn mix(a: &Pose, b: &Pose, u: f32) -> Pose {
    let p = |i: usize| lerp(a.position[i], b.position[i], u);
    let d = a
        .rotation
        .iter()
        .zip(&b.rotation)
        .map(|(x, y)| x * y)
        .sum::<f32>();
    let s = if d < 0.0 { -1.0 } else { 1.0 };
    let q = [
        lerp(a.rotation[0], s * b.rotation[0], u),
        lerp(a.rotation[1], s * b.rotation[1], u),
        lerp(a.rotation[2], s * b.rotation[2], u),
        lerp(a.rotation[3], s * b.rotation[3], u),
    ];
    Pose {
        position: [p(0), p(1), p(2)],
        rotation: engine_core::vmath::qnorm(q),
        fov: match (a.fov, b.fov) {
            (Some(x), Some(y)) => Some(lerp(x, y, u)),
            (_, f) => f,
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(at: f32, clip: &str, fade: f32) -> ClipKey {
        ClipKey {
            at,
            clip: clip.into(),
            fade,
            speed: 1.0,
            looping: true,
        }
    }

    #[test]
    fn clips_cross_fade_from_the_key_before() {
        let keys = [key(1.0, "idle", 0.0), key(3.0, "walk", 0.5)];
        assert!(clip_layers(&keys, 0.5).is_empty());
        let l = clip_layers(&keys, 2.0);
        assert_eq!(
            (l.len(), l[0].clip.as_str(), l[0].time, l[0].weight),
            (1, "idle", 1.0, 1.0)
        );
        let l = clip_layers(&keys, 3.25);
        assert_eq!(l.len(), 2);
        assert_eq!((l[0].clip.as_str(), l[0].weight, l[0].time), ("idle", 0.5, 2.25));
        assert_eq!((l[1].clip.as_str(), l[1].weight, l[1].time), ("walk", 0.5, 0.25));
        assert!(l.iter().all(|l| l.weight == l.target_weight));
        let l = clip_layers(&keys, 4.0);
        assert_eq!((l.len(), l[0].weight), (1, 1.0));
    }

    #[test]
    fn one_shots_fire_once_on_chained_steps() {
        let dt = 1.0 / 60.0_f32;
        let at = [0.0, 0.5, 1.0];
        let mut count = [0; 3];
        let mut t = 0.0_f32;
        loop {
            let to = (t + dt).min(1.0);
            let ending = to >= 1.0;
            for (i, a) in at.iter().enumerate() {
                if fires(*a, t, to, ending) {
                    count[i] += 1;
                }
            }
            t = to;
            if ending {
                break;
            }
        }
        assert_eq!(count, [1, 1, 1]);
    }

    #[test]
    fn progress_holds_at_the_ends_and_eases() {
        assert_eq!(progress(2.0, 4.0, 1.0, Easing::Linear), 0.0);
        assert_eq!(progress(2.0, 4.0, 3.0, Easing::Linear), 0.5);
        assert_eq!(progress(2.0, 4.0, 9.0, Easing::QuadIn), 1.0);
        assert_eq!(progress(2.0, 4.0, 3.0, Easing::QuadIn), 0.25);
        assert_eq!(progress(3.0, 3.0, 0.0, Easing::Linear), 1.0);
    }

    #[test]
    fn captions_clear_after_their_time() {
        let keys = [CaptionKey {
            at: 1.0,
            text: "hi".into(),
            seconds: 2.0,
        }];
        assert_eq!(caption_at(&keys, 0.5), None);
        assert_eq!(caption_at(&keys, 2.9), Some("hi"));
        assert_eq!(caption_at(&keys, 3.0), Some(""));
    }

    #[test]
    fn mixing_poses_takes_the_short_way_round() {
        let a = Pose {
            position: [0.0; 3],
            rotation: [0.0, 0.0, 0.0, 1.0],
            fov: Some(40.0),
        };
        let b = Pose {
            position: [2.0, 0.0, 0.0],
            rotation: [0.0, 0.0, 0.0, -1.0],
            fov: Some(60.0),
        };
        let m = mix(&a, &b, 0.5);
        assert_eq!(m.position, [1.0, 0.0, 0.0]);
        assert_eq!(m.rotation, [0.0, 0.0, 0.0, 1.0]);
        assert_eq!(m.fov, Some(50.0));
    }
}
