//! A script for the stand-in: the engine's own input-events file (`marionette.input-events`),
//! so the poses and buttons that drive a scripted in-game test can drive SteamVR too.
//!
//! Read from it: the head and grip poses (`xr.head.px` .. `xr.right.tracked`, directly set
//! actions as `engine-xr` names them), controller inputs (`xr:left/trigger`, ... from
//! `engine_input::XR_INPUTS`) and `standin.worn` (0 takes the headset off, 1 puts it back;
//! worn from the start). Everything else is counted in [`Script::ignored`], not refused, since
//! the same file may carry keys for the game. Aim poses and `pinch` are ignored: SteamVR
//! derives the aim ray from the controller's own profile, and the stand-in has no hand
//! tracking.
//!
//! Ticks are the engine's 60 per second. Poses move in a straight line (rotations by
//! normalised lerp) between one source's keys, so a sparse script plays as smooth motion at
//! the driver's 90 Hz; buttons and `worn` hold their last value. The in-game scripted run holds
//! poses instead, which is the one difference between the two uses of one file.

use crate::wire::{Button, Controls, Frame, Pose};
use engine_input::InputEvent;
use std::collections::BTreeMap;

pub const TICKS_PER_SECOND: f64 = 60.0;

/// Ignored names kept for the report; a script with more distinct names only counts them.
const IGNORED_NAMES: usize = 32;

const SOURCES: [&str; 3] = ["head", "left", "right"];
const IGNORED_SOURCES: [&str; 2] = ["left_aim", "right_aim"];
const POSE_FIELDS: [&str; 8] = ["px", "py", "pz", "qx", "qy", "qz", "qw", "tracked"];

#[derive(Debug, Default)]
pub struct Script {
    /// Per source (head, left, right): keys in tick order.
    poses: [Vec<(u64, Pose)>; 3],
    /// Per hand: state after each tick that changed it.
    controls: [Vec<(u64, Controls)>; 2],
    worn: Vec<(u64, bool)>,
    /// The last tick with an event.
    pub end_tick: u64,
    /// Events read into the stand-in.
    pub used: usize,
    /// Names not for the stand-in, with counts (at most [`IGNORED_NAMES`] names).
    pub ignored: BTreeMap<String, u32>,
    /// Events whose names did not fit in `ignored`.
    pub ignored_other: u32,
}

enum Target {
    Pose(usize, usize),
    Control(usize, Control),
    Worn,
}

#[derive(Clone, Copy)]
enum Control {
    Trigger,
    Squeeze,
    StickX,
    StickY,
    Button(Button),
}

fn target(e: &InputEvent) -> Option<Target> {
    if let Some(a) = &e.action {
        if a == "standin.worn" {
            return Some(Target::Worn);
        }
        let rest = a.strip_prefix("xr.")?;
        let (src, field) = rest.split_once('.')?;
        let s = SOURCES.iter().position(|x| *x == src)?;
        let f = POSE_FIELDS.iter().position(|x| *x == field)?;
        return Some(Target::Pose(s, f));
    }
    let name = e.input.as_deref()?.strip_prefix("xr:")?;
    let (hand, input) = name.split_once('/')?;
    let h = ["left", "right"].iter().position(|x| *x == hand)?;
    let c = match input {
        "trigger" => Control::Trigger,
        "squeeze" => Control::Squeeze,
        "thumbstick_x" => Control::StickX,
        "thumbstick_y" => Control::StickY,
        "thumbstick_click" => Control::Button(Button::StickClick),
        "primary" => Control::Button(Button::Primary),
        "secondary" => Control::Button(Button::Secondary),
        "menu" => Control::Button(Button::Menu),
        _ => return None,
    };
    Some(Target::Control(h, c))
}

fn set_field(p: &mut Pose, field: usize, v: f32) {
    match field {
        0..=2 => p.position[field] = v,
        3..=6 => p.rotation[field - 3] = v,
        _ => p.tracked = v != 0.0,
    }
}

fn set_control(c: &mut Controls, which: Control, v: f32) {
    match which {
        Control::Trigger => c.trigger = v.clamp(0.0, 1.0),
        Control::Squeeze => c.squeeze = v.clamp(0.0, 1.0),
        Control::StickX => c.stick[0] = v.clamp(-1.0, 1.0),
        Control::StickY => c.stick[1] = v.clamp(-1.0, 1.0),
        Control::Button(b) => c.set(b, v >= 0.5),
    }
}

/// Pushes `state` as the key for `tick`, replacing a key already at that tick.
fn key<T: Copy>(keys: &mut Vec<(u64, T)>, tick: u64, state: T) {
    match keys.last_mut() {
        Some(last) if last.0 == tick => last.1 = state,
        _ => keys.push((tick, state)),
    }
}

impl Script {
    /// Builds the timeline. Events need not be sorted; events at one tick apply in file order.
    pub fn from_events(events: &[InputEvent]) -> Script {
        let mut order: Vec<&InputEvent> = events.iter().collect();
        order.sort_by_key(|e| e.tick); // stable: file order within a tick
        let mut s = Script::default();
        let mut pose = [Pose::default(); 3];
        let mut ctl = [Controls::default(); 2];
        for e in order {
            s.end_tick = s.end_tick.max(e.tick);
            match target(e) {
                Some(Target::Pose(src, f)) => {
                    set_field(&mut pose[src], f, e.value);
                    key(&mut s.poses[src], e.tick, pose[src]);
                }
                Some(Target::Control(h, c)) => {
                    set_control(&mut ctl[h], c, e.value);
                    key(&mut s.controls[h], e.tick, ctl[h]);
                }
                Some(Target::Worn) => key(&mut s.worn, e.tick, e.value != 0.0),
                None => {
                    s.note_ignored(e);
                    continue;
                }
            }
            s.used += 1;
        }
        s
    }

    fn note_ignored(&mut self, e: &InputEvent) {
        let name = e
            .action
            .as_deref()
            .or(e.input.as_deref())
            .unwrap_or("(text or edit)");
        let short = match name.strip_prefix("xr.").and_then(|r| r.split_once('.')) {
            Some((src, _)) if IGNORED_SOURCES.contains(&src) => src,
            _ => name,
        };
        if let Some(n) = self.ignored.get_mut(short) {
            *n += 1;
        } else if self.ignored.len() < IGNORED_NAMES {
            self.ignored.insert(short.to_string(), 1);
        } else {
            self.ignored_other += 1;
        }
    }

    /// Seconds from the first tick to the last event.
    pub fn seconds(&self) -> f64 {
        self.end_tick as f64 / TICKS_PER_SECOND
    }

    /// The state at `seconds` into the script (before the first key: untracked, worn).
    pub fn frame_at(&self, seconds: f64) -> Frame {
        let t = seconds * TICKS_PER_SECOND;
        let mut f = Frame {
            worn: held(&self.worn, t).unwrap_or(true),
            head: pose_at(&self.poses[0], t),
            ..Frame::default()
        };
        for h in 0..2 {
            f.hands[h] = (
                pose_at(&self.poses[h + 1], t),
                held(&self.controls[h], t).unwrap_or_default(),
            );
        }
        f
    }
}

fn held<T: Copy>(keys: &[(u64, T)], t: f64) -> Option<T> {
    let i = keys.partition_point(|k| k.0 as f64 <= t);
    i.checked_sub(1).map(|i| keys[i].1)
}

fn pose_at(keys: &[(u64, Pose)], t: f64) -> Pose {
    let i = keys.partition_point(|k| k.0 as f64 <= t);
    let Some(a) = i.checked_sub(1).map(|i| keys[i]) else {
        return Pose::default();
    };
    let Some(b) = keys.get(i) else {
        return a.1;
    };
    // Tracking is lost or found at a key, never part way.
    if !a.1.tracked || !b.1.tracked {
        return a.1;
    }
    let w = ((t - a.0 as f64) / (b.0 - a.0) as f64) as f32;
    let mut p = a.1;
    for k in 0..3 {
        p.position[k] += (b.1.position[k] - a.1.position[k]) * w;
    }
    p.rotation = nlerp(a.1.rotation, b.1.rotation, w);
    p
}

/// Normalised lerp along the shorter way round.
fn nlerp(a: [f32; 4], b: [f32; 4], w: f32) -> [f32; 4] {
    let dot: f32 = a.iter().zip(&b).map(|(x, y)| x * y).sum();
    let s = if dot < 0.0 { -1.0 } else { 1.0 };
    let mut q = [0f32; 4];
    for k in 0..4 {
        q[k] = a[k] + (s * b[k] - a[k]) * w;
    }
    let len = q.iter().map(|x| x * x).sum::<f32>().sqrt();
    if len < 1e-6 {
        return a;
    }
    q.map(|x| x / len)
}

#[cfg(test)]
mod tests {
    use super::*;
    use engine_xr::pose::{self as xp, XrSource};

    fn act(tick: u64, name: &str, value: f32) -> InputEvent {
        InputEvent {
            tick,
            action: Some(name.into()),
            value,
            ..InputEvent::default()
        }
    }
    fn inp(tick: u64, name: &str, value: f32) -> InputEvent {
        InputEvent {
            tick,
            input: Some(name.into()),
            value,
            ..InputEvent::default()
        }
    }
    fn head_at(tick: u64, y: f32) -> Vec<InputEvent> {
        let p = xp::Pose {
            position: engine_core::spatial::Vec3::new(0.0, y, 0.0),
            rotation: engine_core::spatial::Quat::default(),
            tracked: true,
        };
        xp::events(tick, XrSource::Head, &p).to_vec()
    }

    #[test]
    fn names_are_the_engines_own() {
        for (i, src) in [XrSource::Head, XrSource::LeftGrip, XrSource::RightGrip]
            .iter()
            .enumerate()
        {
            assert_eq!(src.name(), SOURCES[i]);
        }
        assert_eq!(xp::FIELDS, POSE_FIELDS);
        for input in engine_input::XR_INPUTS {
            let e = inp(0, &format!("xr:left/{input}"), 1.0);
            // The stand-in shows Index controllers: no pinch, and none of the Frame's extra
            // buttons (decision 0914), so those are counted as ignored.
            let on_index = !matches!(
                input,
                "pinch" | "bumper" | "button_x" | "button_y" | "dpad_left" | "dpad_right"
            );
            assert_eq!(target(&e).is_some(), on_index, "{input}");
        }
    }

    #[test]
    fn poses_move_smoothly_between_keys_and_hold_after() {
        let mut ev = head_at(0, 1.0);
        ev.extend(head_at(60, 2.0));
        let s = Script::from_events(&ev);
        assert_eq!(s.end_tick, 60);
        assert_eq!(s.used, 16);
        let mid = s.frame_at(0.5).head;
        assert!((mid.position[1] - 1.5).abs() < 1e-5);
        assert!(mid.tracked);
        assert_eq!(s.frame_at(5.0).head.position[1], 2.0);
        assert!(!Script::from_events(&[]).frame_at(0.0).head.tracked);
    }

    #[test]
    fn rotations_take_the_short_way_and_stay_unit() {
        let q = nlerp([0.0, 0.0, 0.0, 1.0], [0.0, 0.0, 0.0, -1.0], 0.5);
        assert_eq!(q, [0.0, 0.0, 0.0, 1.0]);
        let h = std::f32::consts::FRAC_1_SQRT_2;
        let q = nlerp([0.0, 0.0, 0.0, 1.0], [0.0, h, 0.0, h], 0.5);
        let len: f32 = q.iter().map(|x| x * x).sum();
        assert!((len - 1.0).abs() < 1e-5);
    }

    #[test]
    fn buttons_and_worn_hold_and_others_are_counted() {
        let ev = vec![
            inp(10, "xr:right/trigger", 1.0),
            inp(10, "xr:right/primary", 1.0),
            inp(20, "xr:right/trigger", 0.0),
            act(30, "standin.worn", 0.0),
            inp(5, "key:Space", 1.0),
            inp(5, "xr:left/pinch", 1.0),
            act(5, "xr.left_aim.px", 1.0),
            act(6, "xr.left_aim.py", 1.0),
        ];
        let s = Script::from_events(&ev);
        let f = s.frame_at(15.0 / 60.0);
        assert_eq!(f.hands[1].1.trigger, 1.0);
        assert!(f.hands[1].1.pressed(Button::Primary));
        assert!(f.worn);
        let g = s.frame_at(0.6);
        assert_eq!(g.hands[1].1.trigger, 0.0);
        assert!(g.hands[1].1.pressed(Button::Primary));
        assert!(!g.worn);
        assert_eq!(s.used, 4);
        assert_eq!(s.ignored.get("left_aim"), Some(&2));
        assert_eq!(s.ignored.get("key:Space"), Some(&1));
        assert_eq!(s.ignored.get("xr:left/pinch"), Some(&1));
    }

    #[test]
    fn many_ignored_names_stay_bounded() {
        let ev: Vec<_> = (0..100).map(|i| inp(0, &format!("key:K{i}"), 1.0)).collect();
        let s = Script::from_events(&ev);
        assert_eq!(s.ignored.len(), IGNORED_NAMES);
        assert_eq!(s.ignored_other, 100 - IGNORED_NAMES as u32);
    }
}
