//! Streamed values with stated rounding (decision 0812, package NET-18).
//!
//! Some inputs change on every tick and only their latest value matters: a tracked pose, how
//! far a trigger is pulled. Sent as action changes they cost 7 bytes each in every frame and
//! repeat until acknowledged; with eight players that no longer fits (decision 0810). A
//! stream instead names a group of actions, rounds them on the sender to a few integers, and
//! sends only the latest value: the host stamps whatever it has into the frame, and the frame
//! is what every peer runs, so a value lost on the way costs nothing but freshness.
//!
//! Rounding is stated here and is the same on every machine: the sender rounds (its own
//! floats may differ in the last bit between machines, and that does not matter), every peer
//! decodes the same integers with the same IEEE operations (integer to float, one division
//! by a power of two or a fixed constant, one square root), which have one correctly rounded
//! result everywhere. So the sim reads the same bits on every peer.
//!
//! Kinds:
//! - `pose`: actions `<name>.px py pz qx qy qz qw`. Position in steps of 1/8192 m within
//!   plus or minus `range_m` (at most 4 m) of the play space's origin, as `i16`. Rotation as
//!   the three components other than the largest, in steps of 1/46340 (so plus or minus
//!   1/sqrt(2) fits an `i16`), the index of the largest, which is made positive and decoded
//!   as the square root of what is left. 13 bytes.
//! - `amount`: action `<name>`, 0 to 1 in steps of 1/255. 1 byte.
//!
//! Ownership: a [`StreamSpec`] list lives in the session settings; values are small `Copy`
//! enums, so frames hold them inline with no heap per value.

use crate::wire::{Reader, Writer};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// Position steps per metre.
pub const POSE_STEPS_PER_M: f32 = 8192.0;
/// Largest `range_m` a pose may have: 4 m is 32,768 steps, the edge of an `i16`.
pub const MAX_POSE_RANGE_M: f32 = 4.0;
/// Rotation steps per unit: 1/sqrt(2) times this is 32,767.4, inside an `i16`.
pub const ROT_STEPS: f32 = 46_340.0;
/// Most streams a session may name (each is one byte of index on the wire).
pub const MAX_STREAMS: usize = 32;
/// The seven actions of a pose, after its name and a dot.
pub const POSE_FIELDS: [&str; 7] = ["px", "py", "pz", "qx", "qy", "qz", "qw"];

/// What a stream carries and how it is rounded.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum StreamKind {
    /// A position and a rotation (seven actions). `range_m`: how far from the origin a
    /// position may be, at most [`MAX_POSE_RANGE_M`]; positions beyond it are clamped.
    Pose { range_m: f32 },
    /// One value from 0 to 1, clamped.
    Amount,
}

/// One stream of a session: its kind and the name its actions start with. In settings it
/// is one flat object, `{"name": "hand_l", "kind": "pose", "range_m": 2.0}` or
/// `{"name": "grip_l", "kind": "amount"}` ([`StreamFile`]).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(try_from = "StreamFile", into = "StreamFile")]
#[schemars(with = "StreamFile")]
pub struct StreamSpec {
    /// `xr.left_grip` gives the actions `xr.left_grip.px` ... `xr.left_grip.qw` for a pose;
    /// for an amount the name is the action itself.
    pub name: String,
    pub kind: StreamKind,
}

/// The names of [`StreamKind`] in settings.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum StreamKindName {
    Pose,
    Amount,
}

/// A [`StreamSpec`] as settings write it: flat, unknown fields refused.
#[derive(Clone, Debug, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct StreamFile {
    /// The name the stream's actions start with (`xr.left_grip`), or the action of an amount.
    pub name: String,
    /// `pose` (seven actions: `.px` ... `.qw`) or `amount` (one action, 0 to 1).
    pub kind: StreamKindName,
    /// A pose only: how far from the origin a position may be, above 0 and at most 4 metres.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub range_m: Option<f32>,
}

impl TryFrom<StreamFile> for StreamSpec {
    type Error = String;
    fn try_from(f: StreamFile) -> Result<Self, String> {
        let kind = match (f.kind, f.range_m) {
            (StreamKindName::Pose, Some(range_m)) => StreamKind::Pose { range_m },
            (StreamKindName::Pose, None) => return Err(format!("stream `{}`: a pose needs range_m", f.name)),
            (StreamKindName::Amount, None) => StreamKind::Amount,
            (StreamKindName::Amount, Some(_)) => {
                return Err(format!("stream `{}`: an amount has no range_m", f.name));
            }
        };
        Ok(Self { name: f.name, kind })
    }
}

impl From<StreamSpec> for StreamFile {
    fn from(s: StreamSpec) -> Self {
        let (kind, range_m) = match s.kind {
            StreamKind::Pose { range_m } => (StreamKindName::Pose, Some(range_m)),
            StreamKind::Amount => (StreamKindName::Amount, None),
        };
        Self {
            name: s.name,
            kind,
            range_m,
        }
    }
}

impl StreamSpec {
    /// The action names the stream reads and writes, in wire order.
    pub fn actions(&self) -> Vec<String> {
        match self.kind {
            StreamKind::Pose { .. } => POSE_FIELDS.iter().map(|f| format!("{}.{f}", self.name)).collect(),
            StreamKind::Amount => vec![self.name.clone()],
        }
    }

    /// Checks a list: at most [`MAX_STREAMS`], names not empty and not repeated, ranges in
    /// bounds. The message says what is wrong.
    pub fn check_all(streams: &[StreamSpec]) -> Result<(), String> {
        if streams.len() > MAX_STREAMS {
            return Err(format!("at most {MAX_STREAMS} streams"));
        }
        for (i, s) in streams.iter().enumerate() {
            if s.name.is_empty() || s.name.len() > 64 {
                return Err("a stream name is 1 to 64 bytes".into());
            }
            if streams[..i].iter().any(|o| o.name == s.name) {
                return Err(format!("stream `{}` is named twice", s.name));
            }
            if let StreamKind::Pose { range_m } = s.kind
                && !(range_m > 0.0 && range_m <= MAX_POSE_RANGE_M)
            {
                return Err(format!(
                    "stream `{}`: range_m is above 0 and at most {MAX_POSE_RANGE_M}",
                    s.name
                ));
            }
        }
        Ok(())
    }

    /// Rounds the stream's current action values (absent actions read 0, and a rotation of
    /// all zeros reads as no rotation).
    pub fn round(&self, get: &dyn Fn(&str) -> f32) -> StreamValue {
        match self.kind {
            StreamKind::Amount => {
                let v = finite(get(&self.name)).clamp(0.0, 1.0);
                StreamValue::Amount((v * 255.0).round() as u8)
            }
            StreamKind::Pose { range_m } => {
                let names = self.actions();
                let mut f = [0.0f32; 7];
                for (slot, n) in f.iter_mut().zip(&names) {
                    *slot = finite(get(n));
                }
                let mut pos = [0i16; 3];
                for (p, v) in pos.iter_mut().zip(&f[..3]) {
                    *p = (v.clamp(-range_m, range_m) * POSE_STEPS_PER_M)
                        .round()
                        .clamp(-32_767.0, 32_767.0) as i16;
                }
                let (rot, largest) = round_rotation([f[3], f[4], f[5], f[6]]);
                StreamValue::Pose { pos, rot, largest }
            }
        }
    }
}

/// NaN and infinities read as 0, as action values do elsewhere (decision 0775).
fn finite(v: f32) -> f32 {
    if v.is_finite() { v } else { 0.0 }
}

/// Smallest three of a quaternion `[x, y, z, w]`: normalised, the largest component made
/// positive (q and -q are one rotation), the other three rounded.
fn round_rotation(q: [f32; 4]) -> ([i16; 3], u8) {
    let len = (q[0] * q[0] + q[1] * q[1] + q[2] * q[2] + q[3] * q[3]).sqrt();
    if len.is_nan() || len < 1e-6 {
        return ([0; 3], 3); // no rotation: w = 1
    }
    let n = q.map(|c| c / len);
    let mut largest = 0usize;
    for i in 1..4 {
        if n[i].abs() > n[largest].abs() {
            largest = i;
        }
    }
    let sign = if n[largest] < 0.0 { -1.0 } else { 1.0 };
    let mut out = [0i16; 3];
    let mut k = 0;
    for (i, c) in n.iter().enumerate() {
        if i != largest {
            out[k] = (c * sign * ROT_STEPS).round().clamp(-32_767.0, 32_767.0) as i16;
            k += 1;
        }
    }
    (out, largest as u8)
}

/// A rounded stream value: what travels and what every peer decodes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StreamValue {
    Pose {
        pos: [i16; 3],
        rot: [i16; 3],
        largest: u8,
    },
    Amount(u8),
}

impl StreamValue {
    /// Wire bytes after the stream index.
    pub fn encode(&self, w: &mut Writer) {
        match *self {
            StreamValue::Pose { pos, rot, largest } => {
                for v in pos.iter().chain(&rot) {
                    w.u16(*v as u16);
                }
                w.u8(largest);
            }
            StreamValue::Amount(v) => {
                w.u8(v);
            }
        }
    }

    /// Reads a value of `kind`; `None` when the bytes are short or out of range.
    pub fn decode(r: &mut Reader, kind: StreamKind) -> Option<StreamValue> {
        match kind {
            StreamKind::Pose { .. } => {
                let mut v = [0i16; 6];
                for x in &mut v {
                    *x = r.u16()? as i16;
                }
                let largest = r.u8()?;
                if largest > 3 {
                    return None;
                }
                Some(StreamValue::Pose {
                    pos: [v[0], v[1], v[2]],
                    rot: [v[3], v[4], v[5]],
                    largest,
                })
            }
            StreamKind::Amount => Some(StreamValue::Amount(r.u8()?)),
        }
    }

    /// Whether this value is of `kind` (a host stamps only values that match the settings).
    pub fn is(&self, kind: StreamKind) -> bool {
        matches!(
            (self, kind),
            (StreamValue::Pose { .. }, StreamKind::Pose { .. })
                | (StreamValue::Amount(_), StreamKind::Amount)
        )
    }

    /// The action values every peer reads, in the order of [`StreamSpec::actions`]. Integer
    /// to float, a division and one square root: the same bits on every machine.
    pub fn decoded(&self) -> Vec<f32> {
        match *self {
            StreamValue::Amount(v) => vec![f32::from(v) / 255.0],
            StreamValue::Pose { pos, rot, largest } => {
                let mut out: Vec<f32> = pos.iter().map(|p| f32::from(*p) / POSE_STEPS_PER_M).collect();
                let small = rot.map(|r| f32::from(r) / ROT_STEPS);
                // Fixed order of operations: no fused multiply-add is formed by Rust.
                let rest = 1.0 - (small[0] * small[0] + small[1] * small[1] + small[2] * small[2]);
                let big = rest.max(0.0).sqrt();
                let mut q = [0.0f32; 4];
                let mut k = 0;
                for (i, c) in q.iter_mut().enumerate() {
                    if i == usize::from(largest) {
                        *c = big;
                    } else {
                        *c = small[k];
                        k += 1;
                    }
                }
                out.extend_from_slice(&q);
                out
            }
        }
    }
}

/// Milliseconds of sample time that [`test_stream_values`] puts in `hand_l.px` before it
/// wraps: within its 2 m range at 8,192 steps a metre.
pub const TEST_AGE_WRAP_MS: u64 = 16_000;

/// The streams of the test input (`net_simulate` and `netplay --streams`): two hand poses
/// within 2 m and two grips.
pub fn test_streams() -> Vec<StreamSpec> {
    let pose = |name: &str| StreamSpec {
        name: name.into(),
        kind: StreamKind::Pose { range_m: 2.0 },
    };
    let amount = |name: &str| StreamSpec {
        name: name.into(),
        kind: StreamKind::Amount,
    };
    vec![pose("hand_l"), pose("hand_r"), amount("grip_l"), amount("grip_r")]
}

/// One tick of test input for [`test_streams`], from the random state `rng` (SplitMix64):
/// hands that move a little, grips anywhere. `hand_l.px` is the sample time `now`
/// (microseconds) in whole milliseconds, one rounding step each, so a host can tell how old
/// a stamped value is.
pub fn test_stream_values(rng: &mut u64, now: u64, values: &mut BTreeMap<String, f32>) {
    let mut unit = || {
        *rng = rng.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = *rng;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        ((z ^ (z >> 31)) >> 40) as f32 / (1u32 << 24) as f32
    };
    let ms = (now / 1000) % TEST_AGE_WRAP_MS;
    values.insert("hand_l.px".into(), ms as f32 / POSE_STEPS_PER_M);
    for hand in ["hand_l", "hand_r"] {
        for (i, f) in POSE_FIELDS.iter().enumerate() {
            if hand == "hand_l" && i == 0 {
                continue;
            }
            let key = format!("{hand}.{f}");
            let old = values
                .get(&key)
                .copied()
                .unwrap_or(if i == 6 { 1.0 } else { 0.0 });
            let step = (unit() - 0.5) * 0.02;
            values.insert(key, (old + step).clamp(-1.0, 1.0));
        }
    }
    for grip in ["grip_l", "grip_r"] {
        values.insert(grip.into(), unit());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pose(range_m: f32) -> StreamSpec {
        StreamSpec {
            name: "hand".into(),
            kind: StreamKind::Pose { range_m },
        }
    }

    fn values(v: [f32; 7]) -> impl Fn(&str) -> f32 {
        move |n: &str| {
            POSE_FIELDS
                .iter()
                .position(|f| n == format!("hand.{f}"))
                .map_or(0.0, |i| v[i])
        }
    }

    #[test]
    fn pinned_poses_decode_to_pinned_bits() {
        // A table of inputs and the exact bits every machine must decode them to.
        let s = pose(2.0);
        let h = std::f32::consts::FRAC_1_SQRT_2;
        let cases: [([f32; 7], [u32; 7]); 3] = [
            (
                [0.25, 1.5, -0.125, 0.0, 0.0, 0.0, 1.0],
                [0x3e80_0000, 0x3fc0_0000, 0xbe00_0000, 0, 0, 0, 0x3f80_0000],
            ),
            (
                [0.1, -0.3, 3.0, 0.0, h, 0.0, h],
                [
                    0x3dcc_c000,
                    0xbe99_a000,
                    0x4000_0000,
                    0,
                    0x3f35_056a,
                    0,
                    0x3f35_047c,
                ],
            ),
            (
                [0.0, 0.0, 0.0, -0.5, -0.5, -0.5, -0.5],
                [0, 0, 0, 0x3f00_0000, 0x3f00_0000, 0x3f00_0000, 0x3f00_0000],
            ),
        ];
        for (input, bits) in cases {
            let v = s.round(&values(input));
            let got: Vec<u32> = v.decoded().iter().map(|f| f.to_bits()).collect();
            assert_eq!(got, bits.to_vec(), "{input:?} -> {v:?}");
        }
    }

    #[test]
    fn rounding_stays_within_its_step() {
        let s = pose(4.0);
        let mut x = 0x1234_5678u32;
        let mut next = || {
            x ^= x << 13;
            x ^= x >> 17;
            x ^= x << 5;
            (x as f32 / u32::MAX as f32) * 2.0 - 1.0
        };
        for _ in 0..10_000 {
            let p = [next() * 3.9, next() * 3.9, next() * 3.9];
            let mut q = [next(), next(), next(), next()];
            let len = (q.iter().map(|c| c * c).sum::<f32>()).sqrt();
            q = q.map(|c| c / len);
            let v = s.round(&values([p[0], p[1], p[2], q[0], q[1], q[2], q[3]]));
            let d = v.decoded();
            for i in 0..3 {
                assert!((d[i] - p[i]).abs() <= 0.5 / POSE_STEPS_PER_M + 1e-6);
            }
            let dot: f32 = (0..4).map(|i| d[3 + i] * q[i]).sum();
            assert!(dot.abs() > 0.999_99, "same rotation: {dot}");
        }
    }

    #[test]
    fn bad_values_are_clamped_or_zero() {
        let s = pose(1.0);
        let v = s.round(&values([f32::NAN, 9.0, f32::INFINITY, 0.0, 0.0, 0.0, 0.0]));
        let d = v.decoded();
        assert_eq!((d[0], d[1], d[2]), (0.0, 1.0, 0.0));
        assert_eq!(&d[3..], &[0.0, 0.0, 0.0, 1.0]);
        let a = StreamSpec {
            name: "grip".into(),
            kind: StreamKind::Amount,
        };
        assert_eq!(a.round(&|_| 2.0), StreamValue::Amount(255));
        assert_eq!(a.round(&|_| f32::NAN), StreamValue::Amount(0));
        assert_eq!(StreamValue::Amount(128).decoded(), vec![128.0 / 255.0]);
    }

    #[test]
    fn wire_round_trip_and_short_bytes() {
        let v = pose(2.0).round(&values([0.5, -0.5, 1.0, 0.1, 0.2, 0.3, 0.9]));
        let mut w = Writer::new();
        v.encode(&mut w);
        assert_eq!(w.len(), 13);
        let kind = StreamKind::Pose { range_m: 2.0 };
        assert_eq!(StreamValue::decode(&mut Reader::new(&w.buf), kind), Some(v));
        assert_eq!(StreamValue::decode(&mut Reader::new(&w.buf[..12]), kind), None);
        let mut bad = w.buf.clone();
        bad[12] = 4;
        assert_eq!(StreamValue::decode(&mut Reader::new(&bad), kind), None);
    }

    #[test]
    fn lists_are_checked() {
        assert!(StreamSpec::check_all(&[pose(4.0), pose(1.0)]).is_err(), "twice");
        assert!(StreamSpec::check_all(&[pose(4.5)]).is_err());
        assert!(StreamSpec::check_all(&[pose(0.0)]).is_err());
        assert!(StreamSpec::check_all(&[pose(4.0)]).is_ok());
    }

    #[test]
    fn settings_read_from_json() {
        let text = r#"[{"name": "hand_l", "kind": "pose", "range_m": 2.0},
                       {"name": "hand_r", "kind": "pose", "range_m": 2.0},
                       {"name": "grip_l", "kind": "amount"}, {"name": "grip_r", "kind": "amount"}]"#;
        let list: Vec<StreamSpec> = serde_json::from_str(text).unwrap();
        assert_eq!(list, test_streams());
        let back = serde_json::to_string(&list).unwrap();
        assert_eq!(serde_json::from_str::<Vec<StreamSpec>>(&back).unwrap(), list);
        assert!(serde_json::from_str::<StreamSpec>(r#"{"name": "a", "kind": "amount", "x": 1}"#).is_err());
        assert!(serde_json::from_str::<StreamSpec>(r#"{"name": "a", "kind": "spin"}"#).is_err());
    }
}
