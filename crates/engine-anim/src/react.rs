//! Reacting bodies (decision 0467): additive layers that lean a character into acceleration,
//! flinch it away from a point, turn it toward a point of interest and let it breathe.
//!
//! An [`AnimReact`] lists layers. Each turns its bones a little on top of the blended pose
//! (after overlays, before IK, so a reach still lands), and each is driven by parameters of the
//! entity's [`AnimParams`] named after its `param`, so a graph or a script sets them:
//!
//! | Kind | Parameters | Turn |
//! | --- | --- | --- |
//! | `Lean` | `P_x`, `P_z`: acceleration, m/s², world axes | top toward it, `amount` degrees per m/s², at most `limit` |
//! | `Flinch` | `P` > 0 starts one at that strength (and is put back to 0); `P_x`, `P_y`, `P_z`: the point | away from the point, `amount` degrees at strength 1, decaying to 0 over `time` seconds |
//! | `Look` | `P`: weight 0 to 1; `P_x`, `P_y`, `P_z`: the point | the last bone's `axis` toward the point, at most `amount` degrees |
//! | `Breathe` | `P`: depth 0 to 1 (an empty `param`: 1) | `amount` degrees about `axis` (each bone's own axes), one breath per `time` seconds |
//!
//! Bones share each turn evenly. A flinch in progress is kept in [`AnimReactState`] (hashed,
//! saved), so a save restores it mid-decay; the rest is stateless. Plain `+ - * /`, `sqrt` and
//! `libm` (area rules), so a pose at a tick is the same everywhere.
//!
//! Ownership, for a C reader: [`apply`] borrows the world read-only and writes into the
//! caller's [`LocalPose`]; the IK scratch it may build (two heap `Vec`s, one entry per node) is
//! freed at return. Nothing here runs for an entity without an `AnimReact`.

use crate::graph::AnimParams;
use crate::ik::{Globals, Root, look, nlerp, v3};
use crate::sample::LocalPose;
use bevy_ecs::prelude::*;
use bevy_reflect::Reflect;
use engine_assets::rig::Rig;
use engine_core::spatial::Vec3;
use engine_core::vmath::{cross, dot, norm, qmul, qnorm, scale, sub};

/// What a [`ReactLayer`] does.
#[derive(Reflect, Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ReactKind {
    /// Lean into acceleration.
    #[default]
    Lean,
    /// Flinch away from a point, then recover.
    Flinch,
    /// Turn toward a point of interest.
    Look,
    /// Breathe.
    Breathe,
}

/// One layer of an [`AnimReact`]. See the module text for what each kind reads.
#[derive(Reflect, Debug, Clone, PartialEq, Default)]
pub struct ReactLayer {
    pub kind: ReactKind,
    /// Bones that share the turn, root first (spine and chest; neck and head).
    pub bones: Vec<String>,
    /// Base name of the parameters it reads (`lean` reads `lean_x` and `lean_z`).
    pub param: String,
    /// Degrees: per m/s² (`Lean`), at strength 1 (`Flinch`), the most turn (`Look`), per
    /// breath (`Breathe`).
    pub amount: f32,
    /// `Lean`: the most degrees.
    pub limit: f32,
    /// Seconds: a flinch's decay (`Flinch`), one breath (`Breathe`).
    pub time: f32,
    /// `Look`: the last bone's forward in its own axes. `Breathe`: the axis each bone turns
    /// about, in its own axes.
    pub axis: Vec3,
}

/// Additive reacting layers on an animated character (decision 0467). A model without it
/// animates as before.
#[derive(Component, Reflect, Debug, Clone, PartialEq, Default)]
pub struct AnimReact {
    pub layers: Vec<ReactLayer>,
}

/// A flinch in progress.
#[derive(Reflect, Debug, Clone, Copy, PartialEq, Default)]
pub struct ReactFlinch {
    /// Index of its layer in the `AnimReact`.
    pub layer: u32,
    /// Tick it started.
    pub tick: u64,
    pub strength: f32,
    /// Direction away from the point, in the model's axes, horizontal, length 1.
    pub away: Vec3,
}

/// Flinches in progress: written by the engine.
#[derive(Component, Reflect, Debug, Clone, PartialEq, Default)]
pub struct AnimReactState {
    pub flinches: Vec<ReactFlinch>,
}

/// Why a layer is refused at load: the text, and the field it is about.
pub fn layer_problem(rig: &Rig, layer: &ReactLayer) -> Option<(String, &'static str)> {
    if layer.bones.is_empty() {
        return Some(("needs 1 bone or more".into(), "bones"));
    }
    if let Some(b) = layer.bones.iter().find(|b| rig.node(b).is_none()) {
        return Some((format!("no bone `{b}`"), "bones"));
    }
    if layer.param.is_empty() && layer.kind != ReactKind::Breathe {
        return Some((format!("{:?} needs a `param`", layer.kind), "param"));
    }
    let timed = matches!(layer.kind, ReactKind::Flinch | ReactKind::Breathe);
    if timed && !(layer.time.is_finite() && layer.time > 0.0) {
        return Some((format!("{:?} needs `time` above 0", layer.kind), "time"));
    }
    let axis_used = matches!(layer.kind, ReactKind::Look | ReactKind::Breathe);
    if axis_used && norm(v3(layer.axis)).is_none() {
        return Some(("axis must not be zero".into(), "axis"));
    }
    if !(layer.amount.is_finite() && layer.limit.is_finite()) {
        return Some(("amount and limit must be finite".into(), "amount"));
    }
    None
}

/// A rotation of `deg` degrees about unit `axis`.
fn axis_angle(axis: [f32; 3], deg: f32) -> [f32; 4] {
    let h = deg * (core::f32::consts::PI / 360.0);
    let s = libm::sinf(h);
    [axis[0] * s, axis[1] * s, axis[2] * s, libm::cosf(h)]
}

fn param(p: Option<&AnimParams>, name: &str) -> f32 {
    p.and_then(|p| p.get(name)).unwrap_or(0.0)
}

fn point(p: Option<&AnimParams>, base: &str) -> [f32; 3] {
    [
        param(p, &format!("{base}_x")),
        param(p, &format!("{base}_y")),
        param(p, &format!("{base}_z")),
    ]
}

/// Starts the flinches whose parameter is set this tick: returns the new state (when it
/// changed) and the parameters to put back to 0.
pub fn start_flinches(
    world: &World,
    e: Entity,
    rig: &Rig,
    react: &AnimReact,
    local: &LocalPose,
    tick: u64,
) -> (Option<AnimReactState>, Vec<String>) {
    let params = world.get::<AnimParams>(e);
    let mut state: Option<AnimReactState> = None;
    let mut reset = Vec::new();
    for (i, layer) in react.layers.iter().enumerate() {
        if layer.kind != ReactKind::Flinch || layer_problem(rig, layer).is_some() {
            continue;
        }
        let strength = param(params, &layer.param);
        if strength <= 0.0 {
            continue;
        }
        reset.push(layer.param.clone());
        let root = Root::of(world, e);
        let model = local.model_space(rig);
        let Some(b) = rig.node(&layer.bones[0]).filter(|&b| b < model.len()) else {
            continue;
        };
        let at = root.to_model(point(params, &layer.param));
        let bone = [model[b][12], model[b][13], model[b][14]];
        let up = norm(root.dir_to_model(root.up())).unwrap_or([0.0, 1.0, 0.0]);
        let d = sub(bone, at);
        let away = norm(sub(d, scale(up, dot(d, up)))).unwrap_or([0.0, 0.0, -1.0]);
        let s = state.get_or_insert_with(|| world.get::<AnimReactState>(e).cloned().unwrap_or_default());
        s.flinches.retain(|f| f.layer != i as u32);
        s.flinches.push(ReactFlinch {
            layer: i as u32,
            tick,
            strength,
            away: Vec3::new(away[0], away[1], away[2]),
        });
    }
    (state, reset)
}

/// How far a flinch of `layer` started at `start` turns at `tick`, in degrees: the full
/// strength at the start, easing to 0 at `time` seconds (`(1 - t / time)²`).
pub fn flinch_degrees(layer: &ReactLayer, f: &ReactFlinch, tick: u64, dt: f32) -> f32 {
    let t = tick.saturating_sub(f.tick) as f32 * dt;
    if t >= layer.time {
        return 0.0;
    }
    let s = 1.0 - t / layer.time;
    layer.amount * f.strength * s * s
}

/// Turns the bones of `idx` in model space by `deg` degrees about `axis`, shared evenly.
fn share(g: &mut Globals, local: &mut LocalPose, idx: &[usize], axis: [f32; 3], deg: f32) {
    if deg == 0.0 || idx.is_empty() {
        return;
    }
    let q = axis_angle(axis, deg / idx.len() as f32);
    for &i in idx {
        g.turn(local, i, q);
    }
}

/// Bends `local` (the blended pose of entity `e`) by its reacting layers at `tick`.
pub fn apply(
    world: &World,
    e: Entity,
    rig: &Rig,
    react: &AnimReact,
    local: &mut LocalPose,
    tick: u64,
    dt: f32,
) {
    let params = world.get::<AnimParams>(e);
    let state = world.get::<AnimReactState>(e);
    // Breathing turns bones in their own axes: no model-space scratch needed.
    for layer in &react.layers {
        if layer.kind != ReactKind::Breathe || layer_problem(rig, layer).is_some() {
            continue;
        }
        let depth = if layer.param.is_empty() {
            1.0
        } else {
            param(params, &layer.param)
        };
        let phase = (tick as f64 * dt as f64 / layer.time as f64).fract() as f32;
        let deg = layer.amount * depth * libm::sinf(phase * 2.0 * core::f32::consts::PI);
        let Some(axis) = norm(v3(layer.axis)) else {
            continue;
        };
        let q = axis_angle(axis, deg / layer.bones.len() as f32);
        for b in layer.bones.iter().filter_map(|b| rig.node(b)) {
            if b < local.rotation.len() {
                local.rotation[b] = qnorm(qmul(local.rotation[b], q));
            }
        }
    }
    let needs_globals = react.layers.iter().any(|l| l.kind != ReactKind::Breathe);
    if !needs_globals {
        return;
    }
    let mut g = Globals::new(rig, local);
    let root = Root::of(world, e);
    let up = norm(root.dir_to_model(root.up())).unwrap_or([0.0, 1.0, 0.0]);
    for (i, layer) in react.layers.iter().enumerate() {
        if layer.kind == ReactKind::Breathe || layer_problem(rig, layer).is_some() {
            continue;
        }
        let idx: Vec<usize> = layer
            .bones
            .iter()
            .filter_map(|b| rig.node(b))
            .filter(|&b| b < local.rotation.len())
            .collect();
        match layer.kind {
            ReactKind::Lean => {
                let a = [
                    param(params, &format!("{}_x", layer.param)),
                    0.0,
                    param(params, &format!("{}_z", layer.param)),
                ];
                let a = root.dir_to_model(a);
                let a = sub(a, scale(up, dot(a, up)));
                let mag = dot(a, a).sqrt();
                let Some(axis) = norm(cross(up, a)) else { continue };
                let deg = (layer.amount * mag).min(layer.limit.max(0.0));
                share(&mut g, local, &idx, axis, deg);
            }
            ReactKind::Flinch => {
                let Some(f) = state.and_then(|s| s.flinches.iter().find(|f| f.layer == i as u32)) else {
                    continue;
                };
                let deg = flinch_degrees(layer, f, tick, dt);
                let Some(axis) = norm(cross(up, v3(f.away))) else {
                    continue;
                };
                share(&mut g, local, &idx, axis, deg);
            }
            ReactKind::Look => {
                let w = param(params, &layer.param).clamp(0.0, 1.0);
                if w <= 0.0 || idx.is_empty() {
                    continue;
                }
                let target = root.to_model(point(params, &layer.param));
                let before: Vec<[f32; 4]> = idx.iter().map(|&b| local.rotation[b]).collect();
                let max = if layer.amount > 0.0 { layer.amount } else { 180.0 };
                look(&mut g, local, &idx, target, v3(layer.axis), max);
                if w < 1.0 {
                    for (k, &b) in idx.iter().enumerate() {
                        local.rotation[b] = nlerp(before[k], local.rotation[b], w);
                    }
                    let mut fresh = Globals::new(rig, local);
                    std::mem::swap(&mut g, &mut fresh);
                }
            }
            ReactKind::Breathe => {}
        }
    }
}

/// Flinches that have ended, dropped: the state to write when it changed.
pub fn ended(react: &AnimReact, state: &AnimReactState, tick: u64, dt: f32) -> Option<AnimReactState> {
    let keep: Vec<ReactFlinch> = state
        .flinches
        .iter()
        .filter(|f| {
            react
                .layers
                .get(f.layer as usize)
                .is_some_and(|l| flinch_degrees(l, f, tick, dt) > 0.0)
        })
        .copied()
        .collect();
    (keep.len() != state.flinches.len()).then_some(AnimReactState { flinches: keep })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn flinch_layer() -> ReactLayer {
        ReactLayer {
            kind: ReactKind::Flinch,
            bones: vec!["spine".into()],
            param: "hit".into(),
            amount: 20.0,
            limit: 0.0,
            time: 0.5,
            axis: Vec3::new(0.0, 0.0, 0.0),
        }
    }

    #[test]
    fn a_flinch_decays_to_nothing_in_its_time() {
        let l = flinch_layer();
        let f = ReactFlinch {
            layer: 0,
            tick: 10,
            strength: 1.0,
            away: Vec3::new(0.0, 0.0, -1.0),
        };
        let dt = 1.0 / 60.0;
        assert_eq!(flinch_degrees(&l, &f, 10, dt), 20.0);
        // Half way: a quarter of the turn.
        assert!((flinch_degrees(&l, &f, 25, dt) - 5.0).abs() < 1e-3);
        assert_eq!(flinch_degrees(&l, &f, 40, dt), 0.0);
        assert_eq!(flinch_degrees(&l, &f, 400, dt), 0.0);
    }
}
