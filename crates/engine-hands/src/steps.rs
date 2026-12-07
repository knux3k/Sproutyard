//! Scripted hand steps (decision 0518): "at tick 10 aim at this point, at tick 20 close the
//! grip" turned into the recorded input a mouse or a pad would give, so every interaction can
//! be tested headless and replays like a person's run. The `input_script` operation writes the
//! result as an input events file; tracked hands get theirs from the headset module, which
//! knows the play space.

use crate::{Hand, HandSource, PAD_CURSOR_SPEED};
use bevy_ecs::prelude::*;
use engine_core::builtin::{DEFAULT_DT, FixedStep};
use engine_core::pointer::{self, POINTER_INSIDE, POINTER_X, POINTER_Y, camera_frame, world_to_screen};
use engine_input::InputEvent;

/// One step of a hand script. Any part may be left out.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Step {
    pub tick: u64,
    /// A world point to aim the hand at (a pointer or pad hand: the cursor goes over it; a
    /// tracked hand: the hand goes there).
    pub aim: Option<[f32; 3]>,
    /// Ticks to glide from the previous aim to this one (0: at once). A pad always moves at
    /// its cursor speed.
    pub over: u64,
    pub grip: Option<f32>,
    pub trigger: Option<f32>,
    pub depth: Option<f32>,
}

/// One aim per tick: each step's aim, glided to over its `over` ticks from the aim before.
pub fn aims(steps: &[Step]) -> Vec<(u64, [f32; 3])> {
    let mut out = Vec::new();
    let mut last: Option<[f32; 3]> = None;
    let mut sorted: Vec<&Step> = steps.iter().collect();
    sorted.sort_by_key(|s| s.tick);
    for s in sorted {
        let Some(to) = s.aim else {
            continue;
        };
        match last {
            Some(from) if s.over > 0 => {
                for i in 1..=s.over {
                    let k = i as f32 / s.over as f32;
                    let p = [
                        from[0] + (to[0] - from[0]) * k,
                        from[1] + (to[1] - from[1]) * k,
                        from[2] + (to[2] - from[2]) * k,
                    ];
                    out.push((s.tick + i - 1, p));
                }
            }
            _ => out.push((s.tick, to)),
        }
        last = Some(to);
    }
    out
}

fn set(tick: u64, action: &str, value: f32) -> InputEvent {
    InputEvent {
        tick,
        input: None,
        action: Some(action.to_string()),
        value,
    }
}

/// The grip, trigger and depth actions of `hand`'s steps, as directly set actions. A depth
/// is set for its tick and back to 0 on the next (one wheel step, one push of the axis).
pub fn button_events(hand: &Hand, steps: &[Step]) -> Vec<InputEvent> {
    let (grip, trigger, depth) = match &hand.source {
        HandSource::Pointer {
            grip, trigger, depth, ..
        }
        | HandSource::Pad {
            grip, trigger, depth, ..
        } => (grip.as_str(), trigger.as_str(), depth.as_str()),
        HandSource::Tracked { grip, trigger, .. } => (grip.as_str(), trigger.as_str(), ""),
    };
    let mut out = Vec::new();
    for s in steps {
        for (name, v) in [(grip, s.grip), (trigger, s.trigger)] {
            if let (false, Some(v)) = (name.is_empty(), v) {
                out.push(set(s.tick, name, v));
            }
        }
        if let (false, Some(v)) = (depth.is_empty(), s.depth) {
            out.push(set(s.tick, depth, v));
            out.push(set(s.tick + 1, depth, 0.0));
        }
    }
    out
}

/// Where a world point shows for a pointer or pad hand's camera, as pointer fractions.
fn on_screen(world: &World, camera: u64, point: [f32; 3]) -> Result<(f32, f32), String> {
    let aspect = pointer::DEFAULT_ASPECT;
    let cam = (camera != 0).then_some(camera);
    let frame = camera_frame(world, cam, 0.5, 0.5, aspect).ok_or("the scene has no camera to aim through")?;
    let p = world_to_screen(&frame, point);
    if !p.in_front {
        return Err(format!("point {point:?} is behind the camera"));
    }
    Ok((p.x.clamp(0.0, 1.0), p.y.clamp(0.0, 1.0)))
}

/// The pointer actions that put the cursor over each aim (a pointer hand), with
/// `pointer.inside` set at the first.
pub fn pointer_events(
    world: &World,
    camera: u64,
    aims: &[(u64, [f32; 3])],
) -> Result<Vec<InputEvent>, String> {
    let mut out = Vec::new();
    for (i, &(tick, p)) in aims.iter().enumerate() {
        let (x, y) = on_screen(world, camera, p)?;
        if i == 0 {
            out.push(set(tick, POINTER_INSIDE, 1.0));
        }
        out.push(set(tick, POINTER_X, x));
        out.push(set(tick, POINTER_Y, y));
    }
    Ok(out)
}

/// The stick actions (`aim_x`, `aim_y`) that steer a pad hand's cursor from `start` over
/// each aim, computed with the hands module's own cursor arithmetic so the cursor lands where
/// it is meant to. The stick is let go when the cursor arrives or the next aim begins.
pub fn pad_events(
    world: &World,
    hand: &Hand,
    start: (f32, f32),
    aims: &[(u64, [f32; 3])],
) -> Result<Vec<InputEvent>, String> {
    let HandSource::Pad {
        camera, aim_x, aim_y, ..
    } = &hand.source
    else {
        return Err("not a pad hand".into());
    };
    let dt = world.get_resource::<FixedStep>().map_or(DEFAULT_DT, |s| s.dt);
    let step = PAD_CURSOR_SPEED * dt;
    let (mut cx, mut cy) = start;
    let mut out = Vec::new();
    for (i, &(tick, p)) in aims.iter().enumerate() {
        let (tx, ty) = on_screen(world, camera.0, p)?;
        let until = aims.get(i + 1).map_or(u64::MAX, |n| n.0);
        let mut t = tick;
        while t < until {
            let sx = ((tx - cx) / step).clamp(-1.0, 1.0);
            let sy = (-(ty - cy) / step).clamp(-1.0, 1.0);
            if sx.abs() < 1e-4 && sy.abs() < 1e-4 {
                break;
            }
            out.push(set(t, aim_x, sx));
            out.push(set(t, aim_y, sy));
            // The same arithmetic as the hands step.
            cx = (cx + sx * PAD_CURSOR_SPEED * dt).clamp(0.0, 1.0);
            cy = (cy - sy * PAD_CURSOR_SPEED * dt).clamp(0.0, 1.0);
            t += 1;
            if t > tick + 100_000 {
                break;
            }
        }
        out.push(set(t, aim_x, 0.0));
        out.push(set(t, aim_y, 0.0));
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use engine_core::builtin::SceneRef;

    #[test]
    fn aims_glide_over_their_ticks() {
        let steps = [
            Step {
                tick: 10,
                aim: Some([0.0, 0.0, 0.0]),
                ..Default::default()
            },
            Step {
                tick: 20,
                aim: Some([4.0, 0.0, 0.0]),
                over: 4,
                ..Default::default()
            },
        ];
        let a = aims(&steps);
        assert_eq!(a.len(), 5);
        assert_eq!(a[0], (10, [0.0, 0.0, 0.0]));
        assert_eq!(a[1], (20, [1.0, 0.0, 0.0]));
        assert_eq!(a[4], (23, [4.0, 0.0, 0.0]));
    }

    #[test]
    fn a_depth_step_is_one_push() {
        let hand = Hand {
            source: HandSource::Pointer {
                camera: SceneRef(0),
                grip: "grip".into(),
                trigger: String::new(),
                depth: "wheel".into(),
            },
            ..Default::default()
        };
        let steps = [Step {
            tick: 3,
            grip: Some(1.0),
            depth: Some(-1.0),
            ..Default::default()
        }];
        let ev = button_events(&hand, &steps);
        let names: Vec<(u64, &str, f32)> = ev
            .iter()
            .map(|e| (e.tick, e.action.as_deref().unwrap_or(""), e.value))
            .collect();
        assert_eq!(names, [(3, "grip", 1.0), (3, "wheel", -1.0), (4, "wheel", 0.0)]);
    }
}
