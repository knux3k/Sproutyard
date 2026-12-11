//! Scripted gestures (decision 0609): one `input_script` step that names a gesture ("a clap
//! here at tick 300") becomes the hand steps that make it on the hand's device: moves of a
//! tracked hand, or the chords and cursor moves of [`crate::gestures::SCREEN_TABLE`] for a
//! pointer or a pad. So every gesture is tested headless the way a person would make it, and
//! the recording replays to its hash.
//!
//! Every recipe first puts the hand at its start with the hand open, waits, then takes the
//! gesture's shape, then moves. A pad's cursor moves at its own speed, so screen recipes wait
//! [`SCREEN_SETTLE`] ticks for it to arrive. A gesture's steps fit within [`GESTURE_TICKS`].

use crate::gestures::{GestureTemplates, GripBand, HandShape};
use crate::steps::Step;

/// Ticks a screen recipe waits for the cursor to reach the start.
pub const SCREEN_SETTLE: u64 = 40;
/// Ticks every recipe's steps fit within: leave this much between two gesture steps.
pub const GESTURE_TICKS: u64 = 120;
/// How fast a scripted template is traced: metres per tick for a tracked hand (0.6 m/s at
/// 60 ticks a second), views per tick on a screen (a pad's full stick).
const TRACE_M: f32 = 0.01;
const TRACE_VIEW: f32 = 0.0125;

/// A gesture to perform.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct GestureStep {
    pub tick: u64,
    /// A name of the first set or of a template.
    pub gesture: String,
    /// Where (world): the surface point, or the middle of the hands.
    pub at: [f32; 3],
    /// Which way a stroke, scoop, draw, strike or fan goes, and the line two hands stand on
    /// (world). Default: the viewer's right.
    pub toward: Option<[f32; 3]>,
    /// The surface's outward normal at `at` (world). Default: up.
    pub normal: Option<[f32; 3]>,
    /// A template's size (metres for a tracked hand, views on a screen).
    pub size: Option<f32>,
}

/// The device a gesture is made on.
#[derive(Debug, Clone, PartialEq)]
pub enum Device {
    /// A tracked hand, with the viewer's right, up and back (towards the viewer) in the world.
    Tracked {
        right: [f32; 3],
        up: [f32; 3],
        back: [f32; 3],
    },
    /// A pointer or a pad: where `at` shows (view fractions) and which way `toward` points on
    /// the screen (length 1; zero for none given).
    Screen { at: (f32, f32), toward: (f32, f32) },
}

/// The steps of one gesture: the hand's own, and its pair hand's for a tracked two-hand
/// gesture.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Expanded {
    pub first: Vec<Step>,
    pub second: Vec<Step>,
}

/// The two-hand gestures of the first set.
pub fn two_handed(name: &str) -> bool {
    matches!(name, "clap" | "cup" | "wring" | "pull_apart")
}

fn v_add(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}

fn v_mul(a: [f32; 3], k: f32) -> [f32; 3] {
    [a[0] * k, a[1] * k, a[2] * k]
}

fn v_unit(a: [f32; 3]) -> Option<[f32; 3]> {
    let l = (a[0] * a[0] + a[1] * a[1] + a[2] * a[2]).sqrt();
    (l > 1e-6).then(|| v_mul(a, 1.0 / l))
}

fn aim(tick: u64, p: [f32; 3], over: u64) -> Step {
    Step {
        tick,
        aim: Some(p),
        over,
        ..Default::default()
    }
}

fn cur(tick: u64, c: (f32, f32), over: u64) -> Step {
    Step {
        tick,
        cursor: Some([c.0, c.1]),
        over,
        ..Default::default()
    }
}

fn shape(tick: u64, grip: f32, trigger: f32) -> Step {
    Step {
        tick,
        grip: Some(grip),
        trigger: Some(trigger),
        ..Default::default()
    }
}

/// The grip and trigger that make a shape, at least as hard as `band`.
fn shape_amounts(s: Option<HandShape>, band: Option<GripBand>) -> (f32, f32) {
    let (grip, trigger) = match s {
        None | Some(HandShape::Open) => (0.0, 0.0),
        Some(HandShape::Cup) => (0.3, 0.0),
        Some(HandShape::Point) => (1.0, 0.0),
        Some(HandShape::Pinch) => (0.0, 1.0),
        Some(HandShape::Fist) => (1.0, 1.0),
    };
    let least = match band {
        None | Some(GripBand::Open) => 0.0,
        Some(GripBand::Touch) => 0.3,
        Some(GripBand::Hold) => 0.6,
        Some(GripBand::Squeeze) => 0.8,
        Some(GripBand::Crush) => 1.0,
    };
    (if least > grip { least } else { grip }, trigger)
}

/// The steps that make `g` on `device`.
pub fn expand(
    g: &GestureStep,
    device: &Device,
    templates: Option<&GestureTemplates>,
) -> Result<Expanded, String> {
    match device {
        Device::Tracked { right, up, back } => tracked(g, *right, *up, *back, templates),
        Device::Screen { at, toward } => screen(g, *at, *toward, templates),
    }
}

fn tracked(
    g: &GestureStep,
    right: [f32; 3],
    up: [f32; 3],
    back: [f32; 3],
    templates: Option<&GestureTemplates>,
) -> Result<Expanded, String> {
    let t = g.tick;
    let p = g.at;
    let n = g.normal.and_then(v_unit).unwrap_or([0.0, 1.0, 0.0]);
    let d = g.toward.and_then(v_unit).unwrap_or(right);
    let off = |k: f32| v_add(p, v_mul(n, k));
    let mut first = vec![Step {
        grip: Some(0.0),
        trigger: Some(0.0),
        ..aim(t, p, 0)
    }];
    let mut second = Vec::new();
    match g.gesture.as_str() {
        "press" => {
            first[0].aim = Some(off(0.1));
            first.push(aim(t + 10, off(-0.03), 12));
            first.push(aim(t + 30, off(0.1), 12));
        }
        "poke" => {
            first[0].aim = Some(off(0.1));
            first.push(shape(t + 5, 1.0, 0.0));
            first.push(aim(t + 10, off(-0.02), 3));
            first.push(aim(t + 16, off(0.1), 3));
            first.push(shape(t + 25, 0.0, 0.0));
        }
        "stroke" => {
            first[0].aim = Some(off(0.1));
            let low = off(-0.015);
            let end = v_add(low, v_mul(d, 0.3));
            first.push(aim(t + 10, low, 6));
            first.push(aim(t + 20, end, 30));
            first.push(aim(t + 55, v_add(end, v_mul(n, 0.115)), 6));
        }
        "pinch" => {
            first.push(shape(t + 10, 0.0, 1.0));
            first.push(shape(t + 25, 0.0, 0.0));
        }
        "scoop" => {
            first[0].aim = Some(off(0.1));
            first[0].grip = Some(0.3);
            let low = off(-0.05);
            let end = v_add(low, v_mul(d, 0.3));
            first.push(aim(t + 10, low, 10));
            first.push(aim(t + 25, end, 20));
            first.push(aim(t + 50, v_add(end, v_mul(n, 0.15)), 10));
            first.push(shape(t + 65, 0.0, 0.0));
        }
        "draw" => {
            first.push(shape(t + 5, 1.0, 0.0));
            first.push(aim(t + 10, v_add(p, v_mul(d, 0.4)), 30));
            first.push(shape(t + 48, 0.0, 0.0));
        }
        "strike" => {
            first[0].aim = Some(v_add(p, v_mul(d, -0.4)));
            first.push(shape(t + 5, 1.0, 1.0));
            first.push(aim(t + 10, p, 6));
            first.push(shape(t + 26, 0.0, 0.0));
        }
        "fan" => {
            first[0].aim = Some(v_add(p, v_mul(d, -0.3)));
            first.push(aim(t + 10, v_add(p, v_mul(d, 0.3)), 30));
        }
        "clap" | "cup" | "wring" | "pull_apart" => {
            // The two hands stand either side of `at` along `toward`.
            let side = |k: f32| (v_add(p, v_mul(d, -k)), v_add(p, v_mul(d, k)));
            let (grip, trigger, start, near, until, roll) = match g.gesture.as_str() {
                "clap" => (0.0, 0.0, 0.2, 0.015, 26, 0.0),
                "cup" => (0.3, 0.0, 0.1, 0.02, 45, 0.0),
                // Turned 0.8 rad each way: past the 0.6 a wring needs, short of a second one.
                "wring" => (1.0, 1.0, 0.05, 0.05, 45, 0.8),
                _ => (1.0, 0.0, 0.1, 0.3, 35, 0.0),
            };
            let (a0, b0) = side(start);
            let (a1, b1) = side(near);
            first = vec![aim(t, a0, 0), shape(t + 5, grip, trigger)];
            second = vec![aim(t, b0, 0), shape(t + 5, grip, trigger)];
            match g.gesture.as_str() {
                "clap" => {
                    first.push(aim(t + 10, a1, 6));
                    second.push(aim(t + 10, b1, 6));
                    first.push(aim(t + until, a0, 20));
                    second.push(aim(t + until, b0, 20));
                }
                "cup" => {
                    first.push(aim(t + 10, a1, 10));
                    second.push(aim(t + 10, b1, 10));
                    first.push(aim(t + until, a0, 10));
                    second.push(aim(t + until, b0, 10));
                    first.push(shape(t + until + 15, 0.0, 0.0));
                    second.push(shape(t + until + 15, 0.0, 0.0));
                }
                "wring" => {
                    for (steps, sign) in [(&mut first, 1.0), (&mut second, -1.0)] {
                        steps.push(Step {
                            roll: Some(sign * roll),
                            ..aim(t + 10, if sign > 0.0 { a1 } else { b1 }, 30)
                        });
                        steps.push(shape(t + until, 0.0, 0.0));
                        steps.push(Step {
                            roll: Some(0.0),
                            ..Default::default()
                        });
                        if let Some(last) = steps.last_mut() {
                            last.tick = t + until + 5;
                        }
                    }
                }
                _ => {
                    first.push(aim(t + 10, a1, 20));
                    second.push(aim(t + 10, b1, 20));
                    first.push(shape(t + until, 0.0, 0.0));
                    second.push(shape(t + until, 0.0, 0.0));
                }
            }
        }
        name => {
            let tpl = template(templates, name)?;
            let size = g.size.unwrap_or(0.3);
            let path = scaled_path(&tpl.path, size);
            let (grip, trigger) = shape_amounts(HandShape::parse(&tpl.shape), GripBand::parse(&tpl.band));
            let place = |q: [f32; 3], centre: [f32; 3], mirror: bool| {
                let x = if mirror { -q[0] } else { q[0] };
                v_add(
                    centre,
                    v_add(v_mul(right, x), v_add(v_mul(up, q[1]), v_mul(back, q[2]))),
                )
            };
            let trace = |centre: [f32; 3], mirror: bool| -> Vec<Step> {
                let mut s = vec![
                    Step {
                        grip: Some(0.0),
                        trigger: Some(0.0),
                        ..aim(t, place(path[0], centre, mirror), 0)
                    },
                    shape(t + 5, grip, trigger),
                ];
                let mut at = t + 10;
                for w in path.windows(2) {
                    let ticks = segment_ticks(w[0], w[1], TRACE_M);
                    s.push(aim(at, place(w[1], centre, mirror), ticks));
                    at += ticks;
                }
                s.push(shape(at + 8, 0.0, 0.0));
                s
            };
            if tpl.hands >= 2 {
                first = trace(v_add(p, v_mul(right, -0.25)), false);
                second = trace(v_add(p, v_mul(right, 0.25)), true);
            } else {
                first = trace(p, false);
            }
        }
    }
    Ok(Expanded { first, second })
}

fn template<'a>(
    templates: Option<&'a GestureTemplates>,
    name: &str,
) -> Result<&'a crate::GestureTemplate, String> {
    templates
        .and_then(|t| t.templates.iter().find(|t| t.name == name))
        .filter(|t| t.path.len() >= 2)
        .ok_or_else(|| {
            format!(
                "`{name}` is not a gesture of the first set or a template of the scene's GestureTemplates"
            )
        })
}

/// A template's path moved to start at zero and scaled so its largest extent is `size`.
fn scaled_path(path: &[[f32; 3]], size: f32) -> Vec<[f32; 3]> {
    let lo = [0, 1, 2].map(|j| path.iter().map(|p| p[j]).fold(f32::INFINITY, f32::min));
    let hi = [0, 1, 2].map(|j| path.iter().map(|p| p[j]).fold(f32::NEG_INFINITY, f32::max));
    let extent = (0..3).map(|j| hi[j] - lo[j]).fold(0.0, f32::max);
    let k = if extent > 1e-6 { size / extent } else { 0.0 };
    let first = path.first().copied().unwrap_or_default();
    path.iter()
        .map(|p| {
            [
                (p[0] - first[0]) * k,
                (p[1] - first[1]) * k,
                (p[2] - first[2]) * k,
            ]
        })
        .collect()
}

fn segment_ticks(a: [f32; 3], b: [f32; 3], per_tick: f32) -> u64 {
    let l = ((b[0] - a[0]).powi(2) + (b[1] - a[1]).powi(2) + (b[2] - a[2]).powi(2)).sqrt();
    ((l / per_tick).ceil() as u64).max(2)
}

fn screen(
    g: &GestureStep,
    c: (f32, f32),
    toward: (f32, f32),
    templates: Option<&GestureTemplates>,
) -> Result<Expanded, String> {
    let t = g.tick;
    let s = t + SCREEN_SETTLE;
    let u = if toward.0 * toward.0 + toward.1 * toward.1 > 1e-6 {
        toward
    } else {
        (1.0, 0.0)
    };
    let along = |k: f32| (c.0 + u.0 * k, c.1 + u.1 * k);
    let shift = |dx: f32, dy: f32| (c.0 + dx, c.1 + dy);
    let all_off = |tick: u64| Step {
        tick,
        grip: Some(0.0),
        trigger: Some(0.0),
        push: Some(0.0),
        cup: Some(0.0),
        air: Some(0.0),
        both: Some(0.0),
        ..Default::default()
    };
    let mut first = vec![Step {
        cursor: Some([c.0, c.1]),
        ..all_off(t)
    }];
    let push = |tick: u64, v: f32| Step {
        tick,
        push: Some(v),
        ..Default::default()
    };
    match g.gesture.as_str() {
        "press" => {
            first.push(push(s, 0.2));
            first.push(push(s + 3, 0.4));
            first.push(push(s + 6, 0.6));
            first.push(push(s + 20, 0.0));
        }
        "poke" => {
            first.push(shape(s, 1.0, 0.0));
            first.push(push(s + 5, 1.0));
            first.push(push(s + 7, 0.0));
            first.push(all_off(s + 12));
        }
        "stroke" => {
            first.push(push(s, 0.3));
            first.push(cur(s + 5, along(0.25), 20));
            first.push(push(s + 50, 0.0));
        }
        "pinch" => {
            first.push(shape(s, 0.0, 1.0));
            first.push(shape(s + 15, 0.0, 0.0));
        }
        "scoop" => {
            first.push(Step {
                cup: Some(1.0),
                ..push(s, 0.8)
            });
            first.push(cur(s + 5, along(0.2), 15));
            first.push(push(s + 40, 0.0));
            first.push(all_off(s + 45));
        }
        "draw" => {
            first.push(Step {
                air: Some(1.0),
                ..shape(s, 1.0, 0.0)
            });
            first.push(cur(s + 5, along(0.2), 20));
            first.push(all_off(s + 40));
        }
        "strike" => {
            first[0].cursor = Some({
                let b = along(-0.3);
                [b.0, b.1]
            });
            first.push(Step {
                air: Some(1.0),
                ..shape(s, 1.0, 1.0)
            });
            first.push(cur(s + 5, c, 4));
            first.push(all_off(s + 40));
        }
        "fan" => {
            first[0].cursor = Some({
                let b = along(-0.15);
                [b.0, b.1]
            });
            first.push(Step {
                air: Some(1.0),
                ..Default::default()
            });
            if let Some(l) = first.last_mut() {
                l.tick = s;
            }
            first.push(cur(s + 5, along(0.15), 10));
            first.push(all_off(s + 40));
        }
        // Two hands from one device: `both` held; left brings them together, right pulls them
        // apart, up turns them against each other.
        "clap" => {
            first.push(Step {
                both: Some(1.0),
                tick: s,
                ..Default::default()
            });
            first.push(cur(s + 5, shift(-0.1, 0.0), 3));
            first.push(all_off(s + 30));
        }
        "cup" => {
            first.push(Step {
                both: Some(1.0),
                cup: Some(1.0),
                tick: s,
                ..Default::default()
            });
            first.push(cur(s + 5, shift(-0.095, 0.0), 5));
            first.push(all_off(s + 40));
        }
        "wring" => {
            first.push(Step {
                both: Some(1.0),
                ..shape(s, 1.0, 1.0)
            });
            first.push(cur(s + 5, shift(-0.06, 0.0), 3));
            first.push(cur(s + 15, shift(-0.06, -0.12), 10));
            first.push(all_off(s + 45));
        }
        "pull_apart" => {
            first.push(Step {
                both: Some(1.0),
                ..shape(s, 1.0, 0.0)
            });
            first.push(cur(s + 5, shift(0.1, 0.0), 5));
            first.push(all_off(s + 30));
        }
        name => {
            let tpl = template(templates, name)?;
            if tpl.hands >= 2 {
                return Err(format!(
                    "`{name}` is a two-hand template: perform it with a pair of tracked hands"
                ));
            }
            let size = g.size.unwrap_or(0.15);
            let path = scaled_path(&tpl.path, size);
            let (grip, trigger) = shape_amounts(HandShape::parse(&tpl.shape), GripBand::parse(&tpl.band));
            // Up on the path is up on the screen.
            let on = |q: [f32; 3]| (c.0 + q[0], c.1 - q[1]);
            first[0].cursor = Some({
                let b = on(path[0]);
                [b.0, b.1]
            });
            first.push(Step {
                air: Some(1.0),
                ..shape(s, grip, trigger)
            });
            let mut at = s + 5;
            for w in path.windows(2) {
                let ticks = segment_ticks([w[0][0], w[0][1], 0.0], [w[1][0], w[1][1], 0.0], TRACE_VIEW);
                first.push(cur(at, on(w[1]), ticks));
                at += ticks;
            }
            first.push(all_off(at + 10));
        }
    }
    Ok(Expanded {
        first,
        second: Vec::new(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tracked_device() -> Device {
        Device::Tracked {
            right: [1.0, 0.0, 0.0],
            up: [0.0, 1.0, 0.0],
            back: [0.0, 0.0, 1.0],
        }
    }

    #[test]
    fn every_first_set_gesture_expands_on_both_kinds_of_device_within_its_ticks() {
        for name in crate::gestures::FIRST_SET {
            for device in [
                tracked_device(),
                Device::Screen {
                    at: (0.5, 0.5),
                    toward: (0.0, 0.0),
                },
            ] {
                let g = GestureStep {
                    tick: 100,
                    gesture: name.into(),
                    ..Default::default()
                };
                let e = expand(&g, &device, None).unwrap_or_else(|m| panic!("{name}: {m}"));
                let tracked = matches!(device, Device::Tracked { .. });
                assert_eq!(!e.second.is_empty(), tracked && two_handed(name), "{name}");
                let last = e.first.iter().chain(&e.second).map(|s| s.tick + s.over).max();
                assert!(last.is_some_and(|l| l < 100 + GESTURE_TICKS), "{name}: {last:?}");
            }
        }
    }

    #[test]
    fn an_unknown_gesture_is_refused_and_a_template_is_traced() {
        let g = GestureStep {
            gesture: "loop".into(),
            ..Default::default()
        };
        assert!(expand(&g, &tracked_device(), None).is_err());
        let t = GestureTemplates {
            templates: vec![crate::GestureTemplate {
                name: "loop".into(),
                hands: 1,
                shape: "point".into(),
                path: vec![[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [1.0, 1.0, 0.0]],
                ..Default::default()
            }],
        };
        let e = expand(&g, &tracked_device(), Some(&t)).unwrap_or_else(|m| panic!("{m}"));
        // Start, shape, two segments, release; the far corner is 0.3 m right and up.
        assert_eq!(e.first.len(), 5);
        assert_eq!(e.first[3].aim, Some([0.3, 0.3, 0.0]));
        assert_eq!(e.first[1].grip, Some(1.0));
    }
}
