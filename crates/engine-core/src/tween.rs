//! Curves and tweens (decision 0352): easing a number over time without hand-written timers.
//!
//! - [`Easing`] and [`ease`]: named easing functions, `0 -> 0` and `1 -> 1`, pure `f32` math
//!   (`libm` for the two transcendental ones, so every machine gets the same bits).
//! - [`Curve`]: keys of time and value with step, linear or cubic segments; sampling is a
//!   pure function.
//! - [`Tweens`]: an opt-in component. Each entry names a field of a component on the same
//!   entity (`"Transform.translation.y"`), start and end values, a start tick, a length in
//!   ticks, an easing, repeat and yoyo. The system in `Stage::Logic` computes the value from
//!   the entry's start values every tick (nothing accumulates, so a restored world continues
//!   exactly), writes it, and removes finished entries after a `tween_done` event.
//!
//! Time is game time ([`crate::time::game_tick`]): a paused game freezes its tweens. A world
//! without `Tweens` runs one empty query per tick and computes exactly what it did before.

use crate::active::Off;
use crate::builtin::SimClock;
use crate::module::EventLog;
use crate::scene::SceneId;
use bevy_ecs::prelude::*;
use bevy_reflect::{GetPath, Reflect};
use serde_json::json;

/// Most keys in one [`Curve`].
pub const MAX_CURVE_KEYS: usize = 256;

/// The named easing functions (easings.net). `In` starts slow, `Out` ends slow, `InOut` does
/// both. Written in scenes and scripts by variant name, e.g. `"QuadInOut"`.
#[derive(Reflect, Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Easing {
    #[default]
    Linear,
    QuadIn,
    QuadOut,
    QuadInOut,
    CubicIn,
    CubicOut,
    CubicInOut,
    BackIn,
    BackOut,
    BackInOut,
    BounceIn,
    BounceOut,
    BounceInOut,
    ElasticIn,
    ElasticOut,
    ElasticInOut,
}

impl Easing {
    /// Every easing, in declaration order.
    pub const ALL: [Easing; 16] = [
        Easing::Linear,
        Easing::QuadIn,
        Easing::QuadOut,
        Easing::QuadInOut,
        Easing::CubicIn,
        Easing::CubicOut,
        Easing::CubicInOut,
        Easing::BackIn,
        Easing::BackOut,
        Easing::BackInOut,
        Easing::BounceIn,
        Easing::BounceOut,
        Easing::BounceInOut,
        Easing::ElasticIn,
        Easing::ElasticOut,
        Easing::ElasticInOut,
    ];

    /// The variant for `name` (as written in scenes), or `None`.
    pub fn from_name(name: &str) -> Option<Easing> {
        Self::ALL.iter().copied().find(|e| e.name() == name)
    }

    /// The variant's name.
    pub fn name(self) -> &'static str {
        match self {
            Easing::Linear => "Linear",
            Easing::QuadIn => "QuadIn",
            Easing::QuadOut => "QuadOut",
            Easing::QuadInOut => "QuadInOut",
            Easing::CubicIn => "CubicIn",
            Easing::CubicOut => "CubicOut",
            Easing::CubicInOut => "CubicInOut",
            Easing::BackIn => "BackIn",
            Easing::BackOut => "BackOut",
            Easing::BackInOut => "BackInOut",
            Easing::BounceIn => "BounceIn",
            Easing::BounceOut => "BounceOut",
            Easing::BounceInOut => "BounceInOut",
            Easing::ElasticIn => "ElasticIn",
            Easing::ElasticOut => "ElasticOut",
            Easing::ElasticInOut => "ElasticInOut",
        }
    }
}

const BACK_C1: f32 = 1.70158;
const BACK_C2: f32 = BACK_C1 * 1.525;
const BACK_C3: f32 = BACK_C1 + 1.0;
const ELASTIC_C4: f32 = core::f32::consts::TAU / 3.0;
const ELASTIC_C5: f32 = core::f32::consts::TAU / 4.5;

fn bounce_out(t: f32) -> f32 {
    const N1: f32 = 7.5625;
    const D1: f32 = 2.75;
    if t < 1.0 / D1 {
        N1 * t * t
    } else if t < 2.0 / D1 {
        let t = t - 1.5 / D1;
        N1 * t * t + 0.75
    } else if t < 2.5 / D1 {
        let t = t - 2.25 / D1;
        N1 * t * t + 0.9375
    } else {
        let t = t - 2.625 / D1;
        N1 * t * t + 0.984375
    }
}

fn pow2(x: f32) -> f32 {
    libm::powf(2.0, x)
}

/// The eased progress for `t` (clamped to 0..=1): exactly 0 at 0 and 1 at 1. Back and
/// elastic overshoot between.
pub fn ease(easing: Easing, t: f32) -> f32 {
    // NaN becomes the start.
    if t.is_nan() || t <= 0.0 {
        return 0.0;
    }
    if t >= 1.0 {
        return 1.0;
    }
    match easing {
        Easing::Linear => t,
        Easing::QuadIn => t * t,
        Easing::QuadOut => 1.0 - (1.0 - t) * (1.0 - t),
        Easing::QuadInOut => {
            if t < 0.5 {
                2.0 * t * t
            } else {
                let u = -2.0 * t + 2.0;
                1.0 - u * u / 2.0
            }
        }
        Easing::CubicIn => t * t * t,
        Easing::CubicOut => {
            let u = 1.0 - t;
            1.0 - u * u * u
        }
        Easing::CubicInOut => {
            if t < 0.5 {
                4.0 * t * t * t
            } else {
                let u = -2.0 * t + 2.0;
                1.0 - u * u * u / 2.0
            }
        }
        Easing::BackIn => BACK_C3 * t * t * t - BACK_C1 * t * t,
        Easing::BackOut => {
            let u = t - 1.0;
            1.0 + BACK_C3 * u * u * u + BACK_C1 * u * u
        }
        Easing::BackInOut => {
            if t < 0.5 {
                let u = 2.0 * t;
                u * u * ((BACK_C2 + 1.0) * u - BACK_C2) / 2.0
            } else {
                let u = 2.0 * t - 2.0;
                (u * u * ((BACK_C2 + 1.0) * u + BACK_C2) + 2.0) / 2.0
            }
        }
        Easing::BounceIn => 1.0 - bounce_out(1.0 - t),
        Easing::BounceOut => bounce_out(t),
        Easing::BounceInOut => {
            if t < 0.5 {
                (1.0 - bounce_out(1.0 - 2.0 * t)) / 2.0
            } else {
                (1.0 + bounce_out(2.0 * t - 1.0)) / 2.0
            }
        }
        Easing::ElasticIn => -pow2(10.0 * t - 10.0) * libm::sinf((10.0 * t - 10.75) * ELASTIC_C4),
        Easing::ElasticOut => pow2(-10.0 * t) * libm::sinf((10.0 * t - 0.75) * ELASTIC_C4) + 1.0,
        Easing::ElasticInOut => {
            if t < 0.5 {
                -(pow2(20.0 * t - 10.0) * libm::sinf((20.0 * t - 11.125) * ELASTIC_C5)) / 2.0
            } else {
                pow2(-20.0 * t + 10.0) * libm::sinf((20.0 * t - 11.125) * ELASTIC_C5) / 2.0 + 1.0
            }
        }
    }
}

/// How a [`Curve`] runs from a key to the next one.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum CurveMode {
    /// Holds this key's value until the next key.
    Step,
    /// Straight line to the next key.
    #[default]
    Linear,
    /// Smooth (cubic Hermite) to the next key; slopes come from the neighbouring keys.
    Cubic,
}

impl CurveMode {
    /// The mode for `name` (`"step"`, `"linear"`, `"cubic"`), or `None`.
    pub fn from_name(name: &str) -> Option<CurveMode> {
        match name {
            "step" => Some(CurveMode::Step),
            "linear" => Some(CurveMode::Linear),
            "cubic" => Some(CurveMode::Cubic),
            _ => None,
        }
    }
}

/// One key of a [`Curve`]: the value at time `t`, and how to reach the next key.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CurveKey {
    pub t: f32,
    pub v: f32,
    pub mode: CurveMode,
}

/// A value over time: keys sorted by time, sampled with [`Curve::at`]. Before the first key
/// and after the last it holds that key's value.
#[derive(Debug, Clone, PartialEq)]
pub struct Curve {
    keys: Vec<CurveKey>,
}

impl Curve {
    /// Checks `keys` (1 to [`MAX_CURVE_KEYS`], finite, times strictly increasing) and keeps
    /// them. The error names the first problem.
    pub fn new(keys: Vec<CurveKey>) -> Result<Curve, String> {
        if keys.is_empty() || keys.len() > MAX_CURVE_KEYS {
            return Err(format!(
                "a curve takes 1 to {MAX_CURVE_KEYS} keys, got {}",
                keys.len()
            ));
        }
        for (i, k) in keys.iter().enumerate() {
            if !k.t.is_finite() || !k.v.is_finite() {
                return Err(format!("key {i} has a time or value that is not a finite number"));
            }
            if i > 0 && k.t <= keys[i - 1].t {
                return Err(format!(
                    "key {i} is at time {}, not after key {} at {}; list keys in increasing time",
                    k.t,
                    i - 1,
                    keys[i - 1].t
                ));
            }
        }
        Ok(Curve { keys })
    }

    /// The value at time `t`.
    pub fn at(&self, t: f32) -> f32 {
        let keys = &self.keys;
        let (first, last) = (keys[0], keys[keys.len() - 1]);
        if t.is_nan() || t <= first.t {
            return first.v;
        }
        if t >= last.t {
            return last.v;
        }
        // First key after `t`; the segment is `i - 1 .. i`. Both exist: `t` is inside.
        let i = keys.partition_point(|k| k.t <= t);
        let (a, b) = (keys[i - 1], keys[i]);
        let h = b.t - a.t;
        let s = (t - a.t) / h;
        match a.mode {
            CurveMode::Step => a.v,
            CurveMode::Linear => a.v + (b.v - a.v) * s,
            CurveMode::Cubic => {
                let ma = self.slope(i - 1);
                let mb = self.slope(i);
                let (s2, s3) = (s * s, s * s * s);
                (2.0 * s3 - 3.0 * s2 + 1.0) * a.v
                    + (s3 - 2.0 * s2 + s) * h * ma
                    + (-2.0 * s3 + 3.0 * s2) * b.v
                    + (s3 - s2) * h * mb
            }
        }
    }

    /// Slope at key `i`: the line through its neighbours (one side at the ends).
    fn slope(&self, i: usize) -> f32 {
        let k = &self.keys;
        let lo = i.saturating_sub(1);
        let hi = (i + 1).min(k.len() - 1);
        if lo == hi {
            return 0.0;
        }
        (k[hi].v - k[lo].v) / (k[hi].t - k[lo].t)
    }
}

/// One easing of one number on this entity (see the module docs).
#[derive(Reflect, Debug, Clone, PartialEq)]
pub struct Tween {
    /// Where to write: a component name, then a field path to a number, e.g.
    /// `"Transform.translation.y"` or `"Tint.a"`. The field is an `f32`.
    pub path: String,
    /// The value at progress 0.
    pub from: f32,
    /// The value at progress 1.
    pub to: f32,
    /// Game tick the tween starts at. Before it, nothing is written.
    pub start: u64,
    /// Length of one play in ticks, at least 1.
    pub length: u64,
    pub ease: Easing,
    /// Extra plays after the first (0 plays once). Ignored when `forever`.
    pub repeat: u32,
    /// Plays without end.
    pub forever: bool,
    /// Every second play runs backwards (back and forth instead of jumping to the start).
    pub yoyo: bool,
}

/// Opt-in component: the tweens running on this entity (decision 0352). Finished entries are
/// removed after a `tween_done` event (`entity` the entity, detail `{ "path": ... }`); an
/// entry that cannot write (no such component or field, not an `f32`) is removed after a
/// `tween_failed` event with `code` and `path`. Scripts add entries with `engine.tween`.
#[derive(Component, Reflect, Debug, Clone, PartialEq, Default)]
pub struct Tweens {
    pub list: Vec<Tween>,
}

impl Tween {
    /// Where this tween stands at game tick `now`: `None` before its start, else the value
    /// to write and whether this is its last tick. Computed from the entry alone.
    pub fn sample(&self, now: u64) -> Option<(f32, bool)> {
        let elapsed = now.checked_sub(self.start)?;
        let length = self.length.max(1);
        let plays = if self.forever {
            u64::MAX
        } else {
            u64::from(self.repeat) + 1
        };
        let total = length.saturating_mul(plays);
        let (play, within, done) = if !self.forever && elapsed >= total {
            (plays - 1, length, true)
        } else {
            (elapsed / length, elapsed % length, false)
        };
        let mut t = within as f32 / length as f32;
        if self.yoyo && play % 2 == 1 {
            t = 1.0 - t;
        }
        Some((self.from + (self.to - self.from) * ease(self.ease, t), done))
    }
}

/// The value rule for `Tweens` (see [`crate::registry::CheckFn`]): a path of component and
/// field, a length of at least one tick, finite values.
pub fn check(value: &mut dyn Reflect) -> Result<(), String> {
    let Some(tweens) = value.downcast_mut::<Tweens>() else {
        return Err("a value of another type was given for `Tweens`".to_string());
    };
    for (i, t) in tweens.list.iter().enumerate() {
        match t.path.split_once('.') {
            Some((c, f)) if !c.is_empty() && !f.is_empty() => {}
            _ => {
                return Err(format!(
                    "`Tweens` entry {i}: path `{}` must be a component name, a dot and a field, like `Tint.a`",
                    t.path
                ));
            }
        }
        if t.length == 0 {
            return Err(format!("`Tweens` entry {i}: `length` is 0; give at least 1 tick"));
        }
        if !t.from.is_finite() || !t.to.is_finite() {
            return Err(format!(
                "`Tweens` entry {i}: `from` and `to` must be finite numbers"
            ));
        }
    }
    Ok(())
}

/// Gets a component of an entity for writing, by registered name (see
/// [`crate::registry::Registry::component_access`]). A plain function pointer per type.
pub type GetMutFn = for<'w> fn(&'w mut World, Entity) -> Option<&'w mut dyn Reflect>;

/// Per-world table from component name to its [`GetMutFn`]. Filled when the world is set up
/// from the registry; never registered, saved or hashed.
#[derive(Resource, Clone, Default)]
pub struct ComponentAccess(pub std::collections::BTreeMap<&'static str, GetMutFn>);

/// Writes `value` to the `f32` at `path` (component, then field path) on `e`. The error is a
/// stable code. Also used by timelines (decision 0463).
pub fn write(
    world: &mut World,
    access: &ComponentAccess,
    e: Entity,
    path: &str,
    value: f32,
) -> Result<(), &'static str> {
    let (component, field) = path.split_once('.').ok_or("tween.bad_path")?;
    let get_mut = access.0.get(component).ok_or("tween.unknown_component")?;
    let c = get_mut(world, e).ok_or("tween.no_component")?;
    let f = c.reflect_path_mut(field).map_err(|_| "tween.no_field")?;
    let f = f.try_downcast_mut::<f32>().ok_or("tween.not_a_number")?;
    *f = value;
    Ok(())
}

/// The entities with tweens that are on, with their scene ids.
type TweenQuery = QueryState<(Entity, &'static SceneId), (With<Tweens>, Without<Off>)>;

/// Runs every entry of every `Tweens` (entities in scene-id order; skips entities that are
/// off). Exclusive: it writes components chosen by name.
pub(crate) fn run(
    world: &mut World,
    mut found: Local<Option<TweenQuery>>,
    mut order: Local<Vec<(u64, Entity)>>,
) {
    let query = found.get_or_insert_with(|| world.query_filtered());
    order.clear();
    order.extend(query.iter(world).map(|(e, id)| (id.0, e)));
    if order.is_empty() {
        return;
    }
    // Cloned only once there is something to tween (decision 0416): the copy allocates, and
    // most ticks of most scenes have no tweens.
    let Some(access) = world.get_resource::<ComponentAccess>().cloned() else {
        return;
    };
    let now = crate::time::game_tick(world);
    let tick = world.get_resource::<SimClock>().map_or(0, |c| c.tick);
    order.sort_unstable_by_key(|(id, _)| *id);
    for &(id, e) in order.iter() {
        let Some(mut tweens) = world.get_mut::<Tweens>(e) else {
            continue;
        };
        // Taken out so the entry list and the target component are never borrowed together;
        // put back (keeping its allocation) below.
        let mut list = std::mem::take(&mut tweens.list);
        list.retain(|t| {
            let Some((value, done)) = t.sample(now) else {
                return true;
            };
            let outcome = write(world, &access, e, &t.path, value);
            let (kind, detail) = match (outcome, done) {
                (Err(code), _) => ("tween_failed", json!({ "code": code, "path": t.path })),
                (Ok(()), true) => ("tween_done", json!({ "path": t.path })),
                (Ok(()), false) => return true,
            };
            if let Some(mut log) = world.get_resource_mut::<EventLog>() {
                log.push(tick, kind, Some(id), None, detail);
            }
            false
        });
        if let Some(mut tweens) = world.get_mut::<Tweens>(e) {
            tweens.list = list;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Sim;
    use serde_json::{Value, json};

    /// Every easing at t = 0, 0.1 .. 1 (pinned to the bit; checked against an f64 evaluation
    /// of the same formulas, worst difference 1.6e-7).
    #[allow(clippy::approx_constant)]
    const TABLE: [(Easing, [f32; 11]); 16] = [
        (
            Easing::Linear,
            [0.0, 0.1, 0.2, 0.3, 0.4, 0.5, 0.6, 0.7, 0.8, 0.9, 1.0],
        ),
        (
            Easing::QuadIn,
            [
                0.0,
                0.010000001,
                0.040000003,
                0.09,
                0.16000001,
                0.25,
                0.36,
                0.48999998,
                0.64000005,
                0.80999994,
                1.0,
            ],
        ),
        (
            Easing::QuadOut,
            [
                0.0, 0.19000006, 0.35999995, 0.51, 0.64, 0.75, 0.84000003, 0.90999997, 0.96, 0.99, 1.0,
            ],
        ),
        (
            Easing::QuadInOut,
            [
                0.0,
                0.020000001,
                0.080000006,
                0.18,
                0.32000002,
                0.5,
                0.68000007,
                0.82,
                0.92,
                0.98,
                1.0,
            ],
        ),
        (
            Easing::CubicIn,
            [
                0.0,
                0.001,
                0.008,
                0.027000003,
                0.064,
                0.125,
                0.21600002,
                0.343,
                0.512,
                0.7289999,
                1.0,
            ],
        ),
        (
            Easing::CubicOut,
            [
                0.0, 0.2710001, 0.48799998, 0.657, 0.784, 0.875, 0.936, 0.973, 0.992, 0.999, 1.0,
            ],
        ),
        (
            Easing::CubicInOut,
            [
                0.0, 0.004, 0.032, 0.10800001, 0.256, 0.5, 0.7440001, 0.89199996, 0.968, 0.996, 1.0,
            ],
        ),
        (
            Easing::BackIn,
            [
                0.0,
                -0.014314221,
                -0.046450563,
                -0.08019955,
                -0.09935169,
                -0.087697506,
                -0.029027522,
                0.09286779,
                0.2941978,
                0.59117186,
                1.0,
            ],
        ),
        (
            Easing::BackOut,
            [
                0.0, 0.40882814, 0.7058022, 0.9071322, 1.0290275, 1.0876975, 1.0993516, 1.0801995, 1.0464505,
                1.0143142, 1.0,
            ],
        ),
        (
            Easing::BackInOut,
            [
                0.0,
                -0.037518553,
                -0.09255566,
                -0.078833476,
                0.08992585,
                0.5,
                0.91007423,
                1.0788335,
                1.0925556,
                1.0375186,
                1.0,
            ],
        ),
        (
            Easing::BounceIn,
            [
                0.0,
                0.011875033,
                0.060000002,
                0.06937504,
                0.22750002,
                0.234375,
                0.089999914,
                0.31937492,
                0.6975,
                0.92437494,
                1.0,
            ],
        ),
        (
            Easing::BounceOut,
            [
                0.0, 0.075625, 0.3025, 0.6806251, 0.91, 0.765625, 0.7725, 0.93062496, 0.94, 0.98812497, 1.0,
            ],
        ),
        (
            Easing::BounceInOut,
            [
                0.0,
                0.030000001,
                0.11375001,
                0.044999957,
                0.34875,
                0.5,
                0.65125006,
                0.95500004,
                0.88625,
                0.97,
                1.0,
            ],
        ),
        (
            Easing::ElasticIn,
            [
                0.0,
                0.001953125,
                -0.0019531213,
                -0.0039062474,
                0.015625,
                -0.015624988,
                -0.031249996,
                0.125,
                -0.12499994,
                -0.2500001,
                1.0,
            ],
        ),
        (
            Easing::ElasticOut,
            [
                0.0, 1.25, 1.125, 0.875, 1.03125, 1.015625, 0.984375, 1.0039063, 1.0019531, 0.9980469, 1.0,
            ],
        ),
        (
            Easing::ElasticInOut,
            [
                0.0,
                0.0003391572,
                -0.003906256,
                0.023938898,
                -0.117461585,
                0.5,
                1.1174616,
                0.9760611,
                1.0039063,
                0.99966085,
                1.0,
            ],
        ),
    ];

    #[test]
    fn every_easing_is_pinned_at_eleven_points() {
        assert_eq!(TABLE.len(), Easing::ALL.len());
        for (easing, row) in TABLE {
            for (i, want) in row.iter().enumerate() {
                let got = ease(easing, i as f32 / 10.0);
                assert_eq!(
                    got.to_bits(),
                    want.to_bits(),
                    "{} at {i}/10: {got:?} != {want:?}",
                    easing.name()
                );
            }
        }
    }

    #[test]
    fn easings_start_at_zero_end_at_one_and_clamp() {
        for e in Easing::ALL {
            assert_eq!(ease(e, 0.0), 0.0, "{e:?}");
            assert_eq!(ease(e, 1.0), 1.0, "{e:?}");
            assert_eq!(ease(e, -3.0), 0.0, "{e:?}");
            assert_eq!(ease(e, 7.0), 1.0, "{e:?}");
            assert_eq!(ease(e, f32::NAN), 0.0, "{e:?}");
            assert_eq!(Easing::from_name(e.name()), Some(e));
        }
        assert_eq!(Easing::from_name("quad"), None);
    }

    fn key(t: f32, v: f32, mode: CurveMode) -> CurveKey {
        CurveKey { t, v, mode }
    }

    #[test]
    fn curves_step_line_and_smooth() {
        let c = Curve::new(vec![
            key(0.0, 0.0, CurveMode::Step),
            key(1.0, 10.0, CurveMode::Linear),
            key(2.0, 20.0, CurveMode::Cubic),
            key(3.0, 20.0, CurveMode::Linear),
        ])
        .unwrap();
        assert_eq!(c.at(-1.0), 0.0);
        assert_eq!(c.at(0.99), 0.0, "a step holds");
        assert_eq!(c.at(1.0), 10.0);
        assert_eq!(c.at(1.5), 15.0);
        assert_eq!(c.at(2.0), 20.0, "keys are hit exactly");
        let mid = c.at(2.5);
        assert!(
            mid > 20.0 && mid < 21.0,
            "{mid}: leans into the next slope, then flattens"
        );
        assert_eq!(c.at(3.0), 20.0);
        assert_eq!(c.at(9.0), 20.0);
        assert_eq!(
            Curve::new(vec![key(5.0, 2.0, CurveMode::Cubic)]).unwrap().at(1.0),
            2.0
        );
    }

    #[test]
    fn a_cubic_curve_through_a_line_is_that_line() {
        let k = |t, v| key(t, v, CurveMode::Cubic);
        let c = Curve::new(vec![k(0.0, 0.0), k(1.0, 2.0), k(3.0, 6.0), k(4.0, 8.0)]).unwrap();
        for i in 0..=40 {
            let t = i as f32 / 10.0;
            assert!((c.at(t) - 2.0 * t).abs() < 1e-5, "{t}");
        }
    }

    #[test]
    fn bad_curves_are_refused() {
        assert!(Curve::new(vec![]).is_err());
        assert!(
            Curve::new(vec![
                key(1.0, 0.0, CurveMode::Linear),
                key(1.0, 1.0, CurveMode::Linear)
            ])
            .is_err()
        );
        assert!(Curve::new(vec![key(0.0, f32::NAN, CurveMode::Linear)]).is_err());
        assert!(Curve::new(vec![key(0.0, 0.0, CurveMode::Linear); MAX_CURVE_KEYS + 1]).is_err());
    }

    fn tween(from: f32, to: f32) -> Tween {
        Tween {
            path: "Position.x".into(),
            from,
            to,
            start: 10,
            length: 4,
            ease: Easing::Linear,
            repeat: 0,
            forever: false,
            yoyo: false,
        }
    }

    #[test]
    fn a_tween_samples_from_its_own_numbers() {
        let t = tween(0.0, 8.0);
        assert_eq!(t.sample(9), None, "before the start nothing is written");
        assert_eq!(t.sample(10), Some((0.0, false)));
        assert_eq!(t.sample(12), Some((4.0, false)));
        assert_eq!(t.sample(14), Some((8.0, true)));
        assert_eq!(t.sample(99), Some((8.0, true)));
        let again = Tween {
            repeat: 1,
            ..t.clone()
        };
        assert_eq!(
            again.sample(14),
            Some((0.0, false)),
            "the second play starts over"
        );
        assert_eq!(again.sample(18), Some((8.0, true)));
        let yo = Tween {
            repeat: 1,
            yoyo: true,
            ..t.clone()
        };
        assert_eq!(yo.sample(16), Some((4.0, false)), "the second play runs back");
        assert_eq!(yo.sample(18), Some((0.0, true)), "and ends where it began");
        let ever = Tween {
            forever: true,
            yoyo: true,
            ..t
        };
        assert_eq!(ever.sample(10 + 4 * 1_000_000 + 2), Some((4.0, false)));
    }

    #[test]
    fn a_path_without_a_field_is_refused() {
        let r = crate::default_registry();
        let entry = r.get("Tweens").unwrap();
        let mut good = json!({ "list": [{ "path": "Position.x", "from": 0.0, "to": 1.0, "start": 0, "length": 5,
            "ease": "QuadOut", "repeat": 0, "forever": false, "yoyo": false }] });
        assert!(r.from_json(entry, &good).is_ok());
        good["list"][0]["path"] = json!("Position");
        assert!(r.from_json(entry, &good).unwrap_err().contains("component name"));
        good["list"][0]["path"] = json!("Position.x");
        good["list"][0]["length"] = json!(0);
        assert!(r.from_json(entry, &good).unwrap_err().contains("length"));
    }

    fn scene(tweens: Value) -> String {
        json!({
            "format": "marionette.scene", "version": 1,
            "entities": [
                { "id": 1, "components": {
                    "Position": { "x": 0.0, "y": 0.0, "z": 0.0 },
                    "Tweens": tweens } }
            ]
        })
        .to_string()
    }

    fn entry(path: &str, to: f32, start: u64, length: u64) -> Value {
        json!({ "path": path, "from": 0.0, "to": to, "start": start, "length": length,
            "ease": "QuadInOut", "repeat": 0, "forever": false, "yoyo": false })
    }

    fn x(sim: &Sim) -> f32 {
        let mut q = sim.world.try_query::<&crate::builtin::Position>().unwrap();
        q.iter(&sim.world).next().unwrap().x
    }

    #[test]
    fn the_system_writes_each_tick_then_finishes_with_an_event() {
        let text = scene(json!({ "list": [entry("Position.x", 8.0, 2, 4)] }));
        let mut sim = Sim::from_text(&text, None, crate::default_registry(), 1).unwrap();
        sim.run(2);
        assert_eq!(x(&sim), 0.0);
        sim.run(1); // tick 2 runs: progress 0
        assert_eq!(x(&sim), 0.0);
        sim.run(1); // tick 3: 1/4 -> QuadInOut 2 * (1/4)^2 = 1/8 of 8
        assert_eq!(x(&sim), 1.0);
        sim.run(10);
        assert_eq!(x(&sim), 8.0);
        let done: Vec<_> = sim.events().since(0).filter(|e| e.kind == "tween_done").collect();
        assert_eq!(done.len(), 1);
        assert_eq!((done[0].tick, done[0].entity), (6, Some(1)));
        assert_eq!(done[0].detail, json!({ "path": "Position.x" }));
        let left = sim.snapshot();
        assert!(
            left.to_text().contains("\"list\": []"),
            "finished entries are removed"
        );
    }

    #[test]
    fn a_bad_target_is_dropped_with_a_coded_event() {
        for (path, code) in [
            ("Nothing.x", "tween.unknown_component"),
            ("Velocity.x", "tween.no_component"),
            ("Position.w", "tween.no_field"),
            ("Position", "tween.bad_path"),
        ] {
            // The entry is put in directly: the value rule would refuse a bad path in a file.
            let text = scene(json!({ "list": [entry("Position.x", 8.0, 0, 3)] }));
            let mut sim = Sim::from_text(&text, None, crate::default_registry(), 1).unwrap();
            let ent = sim
                .world
                .query::<(Entity, &Tweens)>()
                .iter(&sim.world)
                .next()
                .unwrap()
                .0;
            let bad = Tween {
                path: path.into(),
                start: 0,
                ..tween(0.0, 1.0)
            };
            sim.world.get_mut::<Tweens>(ent).unwrap().list = vec![bad];
            sim.run(1);
            let ev: Vec<_> = sim
                .events()
                .since(0)
                .filter(|e| e.kind == "tween_failed")
                .collect();
            assert_eq!(ev.len(), 1, "{path}");
            assert_eq!(ev[0].detail["code"], code, "{path}");
            assert!(sim.world.get::<Tweens>(ent).unwrap().list.is_empty());
        }
    }

    #[test]
    fn a_tween_is_identical_after_save_and_restore_midway() {
        let text = scene(json!({ "list": [entry("Position.x", 8.0, 1, 40), {
            "path": "Position.y", "from": 0.0, "to": 3.0, "start": 5, "length": 7, "ease": "ElasticOut",
            "repeat": 2, "forever": false, "yoyo": true }] }));
        let mut straight = Sim::from_text(&text, None, crate::default_registry(), 1).unwrap();
        straight.run(60);
        let mut sim = Sim::from_text(&text, None, crate::default_registry(), 1).unwrap();
        sim.run(17);
        let snap = sim.save_state();
        let mut other = Sim::from_text(&text, None, crate::default_registry(), 1).unwrap();
        other.restore(&snap).unwrap();
        other.run(43);
        assert_eq!(other.state_hash(), straight.state_hash());
        sim.run(43);
        assert_eq!(sim.state_hash(), straight.state_hash());
    }

    #[test]
    fn a_paused_game_freezes_its_tweens() {
        let mut v: Value =
            serde_json::from_str(&scene(json!({ "list": [entry("Position.x", 8.0, 0, 10)] }))).unwrap();
        v["resources"] = json!({ "TimeControl": { "paused": true, "scale": 1.0, "paused_ticks": 0 } });
        let mut sim = Sim::from_text(&v.to_string(), None, crate::default_registry(), 1).unwrap();
        sim.run(30);
        assert_eq!(x(&sim), 0.0);
    }
}
