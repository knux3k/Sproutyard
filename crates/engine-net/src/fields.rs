//! Field codec for replication (decision 0583, design in decision 0569 section 3): any
//! registered component or resource value as compact bytes, whole or against a baseline value
//! the receiver already holds, and back.
//!
//! The codec walks the type's reflection data (`bevy_reflect::TypeInfo`) from the registry, so
//! a game type needs no code to be sent. Per value kind:
//!
//! - structs, tuple structs and tuples: against a baseline, a change mask with one bit per
//!   field (a `var`, so an unchanged value is one byte), then the changed fields; whole, every
//!   field in order;
//! - integers: the zig-zag variable-length difference from the baseline (wrapping in the
//!   type's width), or from 0 when whole;
//! - floats: the XOR of their bits with the baseline's as a `var` (exact; close values share
//!   their high bits), or the four or eight raw bytes when whole; a float field that has a step
//!   in the [`ReplicationList`] travels as the integer difference of its step counts instead;
//! - `bool` one byte, `char` a `var`, text its length then UTF-8 bytes (at most [`MAX_TEXT`]);
//! - lists and arrays: the length (lists only, at most [`MAX_ITEMS`]) then each item against
//!   the baseline's item at the same place; maps and sets whole (keys must be plain values);
//! - enums (and `Option`): the variant index, then the fields against the baseline's when the
//!   variant is the same, whole otherwise;
//! - `Transform`: quantised as decision 0569 says (translation in steps of 1/1024 m, rotation
//!   as "smallest three" in 48 bits, scale only when it changed).
//!
//! Decoding builds the value from the bytes, the type data and the baseline (for what did not
//! change), then the concrete type through the registry. Every decoder is bounded by the limits
//! below and returns an error, never panics: the bytes come from the network.
//!
//! Quantised values: the sender always encodes the *canonical* step count of a value,
//! `round(f32(round(x / step) * step) / step)`, for the value and for the baseline. The
//! receiver holds `f32(count * step)`, whose canonical count is the same number, so both sides
//! agree on the baseline without the sender keeping quantised copies. Far from the origin,
//! where an `f32` is coarser than the step, the count still agrees; the value is then as exact
//! as the float allows.
//!
//! C comparison: a [`FieldCodec`] is a table built once (like a `static const` descriptor array
//! per type), and encoding is a recursive walk over a value through borrowed `&dyn` pointers
//! with no allocation except the output buffer. Decoding allocates the new value on the heap
//! (`Box`), owned by the caller.

use crate::wire::{Reader, Writer};
use bevy_reflect::array::DynamicArray;
use bevy_reflect::enums::{DynamicEnum, DynamicVariant, VariantInfo};
use bevy_reflect::list::DynamicList;
use bevy_reflect::map::{DynamicMap, Map};
use bevy_reflect::set::{DynamicSet, Set};
use bevy_reflect::structs::DynamicStruct;
use bevy_reflect::tuple::DynamicTuple;
use bevy_reflect::tuple_struct::DynamicTupleStruct;
use bevy_reflect::{FromReflect, PartialReflect, Reflect, ReflectRef, TypeInfo};
use engine_core::shared_text::SharedText;
use engine_core::spatial::{Quat, Transform, Vec3};
use engine_core::{Diagnostic, Errors, Kind, Registry};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::any::TypeId;
use std::collections::BTreeMap;
use std::fmt;

/// The codec's wire version. A session that carries these bytes puts it in its handshake, so
/// two builds with different codecs refuse each other with a message.
pub const VERSION: u8 = 1;
/// Types in one replication list (the type index travels as one byte or two).
pub const MAX_TYPES: usize = 64;
/// Fields of one struct, tuple struct, tuple or enum variant (the change mask is 64 bits).
pub const MAX_FIELDS: usize = 64;
/// Items of one list, map or set.
pub const MAX_ITEMS: usize = 4096;
/// Bytes of one text value. Large: some components keep packed state as text (a fluid grid's
/// chunks run to about 18 KB in the examples). Such a value fits only a reliable message; the
/// decoder still allocates no more than the bytes it was given.
pub const MAX_TEXT: usize = 65_536;
/// Nesting of values inside one value.
pub const MAX_DEPTH: usize = 16;
/// Values (fields, items, leaves) inside one encoded value, all levels together. With
/// [`MAX_ITEMS`] this bounds the memory one decoded value can take.
pub const MAX_NODES: usize = 65_536;
/// `Transform.translation` step: 1/1024 m, about 1 mm (decision 0569 section 3).
pub const TRANSLATION_STEP: f64 = 1.0 / 1024.0;

/// Stable error codes of the replication list.
pub mod codes {
    /// The list could not be read (JSON shape).
    pub const PARSE: &str = "net.fields.parse";
    /// A listed type is not registered.
    pub const UNKNOWN_TYPE: &str = "net.fields.unknown_type";
    /// A type is listed twice.
    pub const DUPLICATE_TYPE: &str = "net.fields.duplicate_type";
    /// More than [`super::MAX_TYPES`] types.
    pub const TOO_MANY_TYPES: &str = "net.fields.too_many_types";
    /// A listed type has a shape the codec cannot send (a field without type data, an
    /// opaque type that is not a number, `bool`, `char` or text, map keys that are not plain
    /// values, too many fields, too deep).
    pub const UNSUPPORTED: &str = "net.fields.unsupported";
    /// A step is not a finite number above 0.
    pub const BAD_STEP: &str = "net.fields.bad_step";
    /// A step names a field that does not exist, holds no float, or is on `Transform`
    /// (quantised by its own rule).
    pub const STEP_FIELD: &str = "net.fields.step_field";
}

/// The types a game replicates, with optional steps for their float fields (decision 0569
/// section 2). A type not on the list never leaves the server. Plain data, read from the
/// session config:
///
/// ```json
/// { "types": [ { "name": "Transform" }, { "name": "Health", "steps": { "value": 0.5 } } ] }
/// ```
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ReplicationList {
    /// The replicated component and resource types, in the order their indices go on the wire.
    pub types: Vec<ReplicatedType>,
}

/// One entry of a [`ReplicationList`].
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ReplicatedType {
    /// The registered type name (as in scene files).
    pub name: String,
    /// Quantisation steps by field path (`aim`, `aim.x`, `0` for a tuple field): every float at
    /// or under the path is sent as a whole number of steps. The receiver's value is then within
    /// half a step of the sender's.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub steps: BTreeMap<String, f32>,
}

impl ReplicationList {
    /// Reads a list from JSON text.
    pub fn from_json(text: &str) -> Result<Self, Errors> {
        serde_json::from_str(text).map_err(|e| {
            Diagnostic::error(codes::PARSE, format!("the replication list cannot be read: {e}"))
                .at(Some(e.line()), Some(e.column()))
                .fix("write `{\"types\": [{\"name\": \"Transform\"}]}`")
                .into()
        })
    }

    /// Checks the list against `registry` and builds the codec. Every problem is reported, not
    /// only the first.
    pub fn compile(&self, registry: &Registry) -> Result<FieldCodec, Errors> {
        let mut problems = Vec::new();
        let mut types = Vec::with_capacity(self.types.len());
        if self.types.len() > MAX_TYPES {
            problems.push(
                Diagnostic::error(
                    codes::TOO_MANY_TYPES,
                    format!("{} types are listed; at most {MAX_TYPES}", self.types.len()),
                )
                .fix("list only the types guests draw or read"),
            );
        }
        for (i, t) in self.types.iter().enumerate() {
            if self.types[..i].iter().any(|o| o.name == t.name) {
                problems.push(
                    Diagnostic::error(codes::DUPLICATE_TYPE, format!("`{}` is listed twice", t.name))
                        .component(&t.name)
                        .fix("keep one entry and merge its steps"),
                );
                continue;
            }
            let Some(entry) = registry.get(&t.name) else {
                problems.push(
                    Diagnostic::error(codes::UNKNOWN_TYPE, format!("`{}` is not a registered type", t.name))
                        .component(&t.name)
                        .fix("check the name against the schema (`sproutyard schema`) and the modules the game adds"),
                );
                continue;
            };
            let transform = entry.type_id == TypeId::of::<Transform>();
            if let Err(path) = check_shape(entry.info, 0) {
                problems.push(
                    Diagnostic::error(
                        codes::UNSUPPORTED,
                        format!("`{}` cannot be replicated: `{path}` has no encoding", t.name),
                    )
                    .component(&t.name)
                    .fix("replicate a smaller type that holds the values guests need"),
                );
                continue;
            }
            let mut steps = Vec::new();
            for (field, &step) in &t.steps {
                if !step.is_finite() || step <= 0.0 {
                    problems.push(
                        Diagnostic::error(codes::BAD_STEP, format!("the step of `{field}` is {step}"))
                            .component(&t.name)
                            .field(field)
                            .fix("use a finite step above 0, such as 0.01"),
                    );
                    continue;
                }
                if transform {
                    problems.push(
                        Diagnostic::error(codes::STEP_FIELD, "`Transform` is quantised by its own rule")
                            .component(&t.name)
                            .field(field)
                            .fix("remove the steps of `Transform`"),
                    );
                    continue;
                }
                match resolve_path(entry.info, field) {
                    Some(path) => steps.push(Step {
                        path,
                        step: f64::from(step),
                    }),
                    None => problems.push(
                        Diagnostic::error(
                            codes::STEP_FIELD,
                            format!("`{}` has no field `{field}` with a float in it", t.name),
                        )
                        .component(&t.name)
                        .field(field)
                        .fix("name a field path such as `aim` or `aim.x`"),
                    ),
                }
            }
            types.push(CodecType {
                name: entry.name,
                kind: entry.kind,
                info: entry.info,
                transform,
                steps,
            });
        }
        if problems.is_empty() {
            Ok(FieldCodec { types })
        } else {
            Err(Errors(problems))
        }
    }
}

/// Why bytes could not be encoded or decoded. Decoding errors mean the sender is broken or
/// hostile; the caller drops the message.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FieldError {
    /// The bytes ended early.
    Short,
    /// A limit was passed; the name of the limit.
    Limit(&'static str),
    /// A value is not valid for its type (a bad `bool`, `char`, text, variant or difference).
    Bad(&'static str),
    /// The value or baseline is not of the type the codec expects.
    WrongType,
    /// No type with this index in the codec.
    UnknownIndex(usize),
}

impl fmt::Display for FieldError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Short => write!(f, "the bytes end early"),
            Self::Limit(l) => write!(f, "over the limit {l}"),
            Self::Bad(what) => write!(f, "invalid {what}"),
            Self::WrongType => write!(f, "a value of another type"),
            Self::UnknownIndex(i) => write!(f, "no replicated type {i}"),
        }
    }
}

impl std::error::Error for FieldError {}

/// One float step, by the field indices of its path from the type's root.
#[derive(Debug, Clone)]
struct Step {
    path: Vec<u16>,
    step: f64,
}

/// One replicated type: its reflection data (static, from the registry) and its steps.
#[derive(Debug, Clone)]
struct CodecType {
    name: &'static str,
    kind: Kind,
    info: &'static TypeInfo,
    transform: bool,
    steps: Vec<Step>,
}

/// A compiled [`ReplicationList`]: encodes and decodes values of its types by index (the
/// type's place in the list). Built once per session; it holds only static type data, so it
/// is cheap to keep and share.
#[derive(Debug, Clone)]
pub struct FieldCodec {
    types: Vec<CodecType>,
}

impl FieldCodec {
    /// How many types are replicated.
    pub fn len(&self) -> usize {
        self.types.len()
    }

    /// True when no type is replicated.
    pub fn is_empty(&self) -> bool {
        self.types.is_empty()
    }

    /// The index of type `name`, if it is replicated.
    pub fn index_of(&self, name: &str) -> Option<usize> {
        self.types.iter().position(|t| t.name == name)
    }

    /// The name of type `index`.
    pub fn name(&self, index: usize) -> Option<&'static str> {
        self.types.get(index).map(|t| t.name)
    }

    /// Whether type `index` is a component or a resource.
    pub fn kind(&self, index: usize) -> Option<Kind> {
        self.types.get(index).map(|t| t.kind)
    }

    fn ty(&self, index: usize) -> Result<&CodecType, FieldError> {
        self.types.get(index).ok_or(FieldError::UnknownIndex(index))
    }

    /// Appends `value` (of type `index`) to `out`: against `baseline` when the receiver holds
    /// it, whole otherwise. A value equal to its baseline (after quantisation) takes one byte.
    pub fn encode(
        &self,
        index: usize,
        value: &dyn PartialReflect,
        baseline: Option<&dyn PartialReflect>,
        out: &mut Writer,
    ) -> Result<(), FieldError> {
        let t = self.ty(index)?;
        if t.transform {
            let v = as_transform(value)?;
            let b = baseline.map(as_transform).transpose()?;
            encode_transform(&v, b.as_ref(), out);
            return Ok(());
        }
        let mut cx = Cx::new(&t.steps);
        match baseline {
            Some(b) if !masked(t.info) => {
                // Kinds without their own change mask get a one-byte flag at the top.
                if cx.same(t.info, value, b)? {
                    out.u8(0);
                } else {
                    out.u8(1);
                    cx.enc(t.info, value, Some(b), out)?;
                }
                Ok(())
            }
            _ => cx.enc(t.info, value, baseline, out),
        }
    }

    /// Reads a value of type `index` from `bytes`, against the same `baseline` the sender used
    /// (`None` for a whole value), and builds the concrete type through `registry`.
    pub fn decode(
        &self,
        registry: &Registry,
        index: usize,
        baseline: Option<&dyn PartialReflect>,
        bytes: &mut Reader,
    ) -> Result<Box<dyn Reflect>, FieldError> {
        let t = self.ty(index)?;
        if t.transform {
            let b = baseline.map(as_transform).transpose()?;
            return Ok(Box::new(decode_transform(b.as_ref(), bytes)?));
        }
        let mut cx = Cx::new(&t.steps);
        let dynamic = match baseline {
            Some(b) if !masked(t.info) => match bytes.u8().ok_or(FieldError::Short)? {
                0 => b.to_dynamic().map_err(|_| FieldError::WrongType)?,
                1 => cx.dec(t.info, Some(b), bytes)?,
                _ => return Err(FieldError::Bad("change flag")),
            },
            _ => cx.dec(t.info, baseline, bytes)?,
        };
        let entry = registry.get(t.name).ok_or(FieldError::WrongType)?;
        entry.from_reflect(dynamic.as_ref()).ok_or(FieldError::WrongType)
    }

    /// True when `value` would travel as "unchanged" against `baseline` (equal after
    /// quantisation): the sender can leave it out.
    pub fn same(
        &self,
        index: usize,
        value: &dyn PartialReflect,
        baseline: &dyn PartialReflect,
    ) -> Result<bool, FieldError> {
        let t = self.ty(index)?;
        if t.transform {
            let (v, b) = (as_transform(value)?, as_transform(baseline)?);
            return Ok(transform_mask(&v, &b) == 0);
        }
        Cx::new(&t.steps).same(t.info, value, baseline)
    }
}

// ---------------------------------------------------------------------------------------------
// Transform (decision 0569 section 3)

fn as_transform(v: &dyn PartialReflect) -> Result<Transform, FieldError> {
    match v.try_downcast_ref::<Transform>() {
        Some(t) => Ok(*t),
        None => Transform::from_reflect(v).ok_or(FieldError::WrongType),
    }
}

/// The canonical step count of `x` (see the module notes): the same number for a value and for
/// the receiver's copy of it. Non-finite values count as 0; counts are kept within 2^53.
fn count(x: f32, step: f64) -> i64 {
    let first = steps_of(f64::from(x), step);
    steps_of(f64::from(from_steps(first, step)), step)
}

fn steps_of(x: f64, step: f64) -> i64 {
    const LIMIT: i64 = 1 << 53;
    round_half_away(x / step).clamp(-LIMIT, LIMIT)
}

/// `y` to the nearest whole number, halves away from zero. Not `f64::round`: without SSE4.1
/// (the baseline x86-64 target) that is a library call, and the `Transform` path makes about
/// thirty of these per value. The cast saturates and maps NaN to 0. The result can differ
/// from `round` within a few ulps of a half; both sides use this one function, so they agree.
fn round_half_away(y: f64) -> i64 {
    (y + 0.5f64.copysign(y)) as i64
}

fn from_steps(n: i64, step: f64) -> f32 {
    (n as f64 * step) as f32
}

const T_MOVE: u8 = 1;
const T_TURN: u8 = 2;
const T_SCALE: u8 = 4;

fn counts3(v: Vec3) -> [i64; 3] {
    [move_count(v.x), move_count(v.y), move_count(v.z)]
}

/// [`count`] for the translation step. The step is a power of two, so below 2^24 steps (16 km)
/// `f32(n * step)` is exact and the first count is already the canonical one: the common
/// case costs one multiply and one cast.
fn move_count(x: f32) -> i64 {
    let first = round_half_away(f64::from(x) * 1024.0);
    if first.abs() < 1 << 24 {
        first
    } else {
        count(x, TRANSLATION_STEP)
    }
}

fn bits3(v: Vec3) -> [u32; 3] {
    [v.x.to_bits(), v.y.to_bits(), v.z.to_bits()]
}

/// What of `v` differs from `b` after quantisation, with the numbers already worked out so
/// the encoder does each once: the mask, the translation counts of both, `v`'s rotation code.
fn transform_diff(v: &Transform, b: &Transform) -> (u8, [i64; 3], [i64; 3], u64) {
    let mut m = 0;
    // Bit-equal parts skip the arithmetic: most entities hold still most of the time.
    let at = counts3(v.translation);
    let from = if bits3(v.translation) == bits3(b.translation) {
        at
    } else {
        counts3(b.translation)
    };
    if at != from {
        m |= T_MOVE;
    }
    let mut code = 0;
    if quat_bits(v.rotation) != quat_bits(b.rotation) {
        code = rotation_code(v.rotation);
        if code != rotation_code(b.rotation) {
            m |= T_TURN;
        }
    }
    if bits3(v.scale) != bits3(b.scale) {
        m |= T_SCALE;
    }
    (m, at, from, code)
}

fn transform_mask(v: &Transform, b: &Transform) -> u8 {
    transform_diff(v, b).0
}

fn encode_transform(v: &Transform, b: Option<&Transform>, out: &mut Writer) {
    match b {
        None => {
            let at = counts3(v.translation);
            let unit = bits3(v.scale) == bits3(Vec3::new(1.0, 1.0, 1.0));
            out.u8(if unit {
                T_MOVE | T_TURN
            } else {
                T_MOVE | T_TURN | T_SCALE
            });
            for c in at {
                out.zigzag(c);
            }
            write_rotation(out, rotation_code(v.rotation));
            if !unit {
                for s in bits3(v.scale) {
                    out.u32(s);
                }
            }
        }
        Some(b) => {
            let (m, at, from, code) = transform_diff(v, b);
            out.u8(m);
            if m & T_MOVE != 0 {
                for i in 0..3 {
                    out.zigzag(at[i].wrapping_sub(from[i]));
                }
            }
            if m & T_TURN != 0 {
                write_rotation(out, code);
            }
            if m & T_SCALE != 0 {
                let (s, f) = (bits3(v.scale), bits3(b.scale));
                for i in 0..3 {
                    out.var(u64::from(s[i] ^ f[i]));
                }
            }
        }
    }
}

fn decode_transform(b: Option<&Transform>, r: &mut Reader) -> Result<Transform, FieldError> {
    let m = r.u8().ok_or(FieldError::Short)?;
    if m & !(T_MOVE | T_TURN | T_SCALE) != 0 {
        return Err(FieldError::Bad("transform mask"));
    }
    let mut t = match b {
        Some(b) => *b,
        None => {
            if m & (T_MOVE | T_TURN) != T_MOVE | T_TURN {
                return Err(FieldError::Bad("transform mask"));
            }
            Transform::default()
        }
    };
    if m & T_MOVE != 0 {
        let from = match b {
            Some(b) => counts3(b.translation),
            None => [0; 3],
        };
        let mut n = [0i64; 3];
        for i in 0..3 {
            let d = r.zigzag().ok_or(FieldError::Short)?;
            n[i] = from[i].checked_add(d).ok_or(FieldError::Bad("translation"))?;
        }
        t.translation = Vec3::new(
            from_steps(n[0], TRANSLATION_STEP),
            from_steps(n[1], TRANSLATION_STEP),
            from_steps(n[2], TRANSLATION_STEP),
        );
    }
    if m & T_TURN != 0 {
        t.rotation = unpack_rotation(read_rotation(r)?);
    }
    if m & T_SCALE != 0 {
        let mut s = [0u32; 3];
        for (i, v) in s.iter_mut().enumerate() {
            *v = match b {
                None => r.u32().ok_or(FieldError::Short)?,
                Some(b) => read_u32_var(r)? ^ bits3(b.scale)[i],
            };
        }
        let [x, y, z] = s;
        t.scale = Vec3::new(f32::from_bits(x), f32::from_bits(y), f32::from_bits(z));
    }
    Ok(t)
}

/// A `var` that must fit 32 bits (the XOR of two `f32`s).
fn read_u32_var(r: &mut Reader) -> Result<u32, FieldError> {
    let v = r.var().ok_or(FieldError::Short)?;
    u32::try_from(v).map_err(|_| FieldError::Bad("float bits"))
}

/// The largest code of one rotation component (15 bits). Even, so 0 has a code of its own
/// (16,383) and an unturned axis comes back exactly 0.
const ROT_MAX: f64 = 32_766.0;

fn quat_bits(q: Quat) -> [u32; 4] {
    [q.x.to_bits(), q.y.to_bits(), q.z.to_bits(), q.w.to_bits()]
}

/// The canonical code of a rotation, so a rotation and the receiver's decoded copy of it have
/// the same code (as [`count`] does for steps). Decoding a code and packing it again gives the
/// same code unless the two largest components are almost equal (the largest is rebuilt from
/// the others and may come out second); only then is the rotation packed, unpacked and packed
/// again.
fn rotation_code(q: Quat) -> u64 {
    let code = pack_rotation(q);
    if near_tie(q) {
        pack_rotation(unpack_rotation(code))
    } else {
        code
    }
}

/// True when the two largest components of `q` (by size) are within 1/1000 of each other
/// relative to its length: far wider than a quantisation step (about 4e-5), so every rotation
/// whose largest component could change place on the way through a code is caught.
fn near_tie(q: Quat) -> bool {
    let mut a = [q.x.abs(), q.y.abs(), q.z.abs(), q.w.abs()];
    a.sort_unstable_by(f32::total_cmp);
    let n = a.iter().map(|v| v * v).sum::<f32>().sqrt();
    a[3] - a[2] <= 1e-3 * n || !n.is_finite()
}

/// "Smallest three": the index of the largest component (2 bits) and the other three in 15
/// bits each, the largest made positive (q and -q are the same turn). 47 of 48 bits used.
fn pack_rotation(q: Quat) -> u64 {
    let mut c = [f64::from(q.x), f64::from(q.y), f64::from(q.z), f64::from(q.w)];
    let n = c.iter().map(|v| v * v).sum::<f64>().sqrt();
    if !(n.is_finite() && n > 1e-12) {
        c = [0.0, 0.0, 0.0, 1.0];
    } else {
        let inv = 1.0 / n;
        for v in &mut c {
            *v *= inv;
        }
    }
    let mut big = 0;
    for i in 1..4 {
        if c[i].abs() > c[big].abs() {
            big = i;
        }
    }
    let sign = if c[big] < 0.0 { -1.0 } else { 1.0 };
    let mut bits = big as u64;
    let mut shift = 2;
    for (i, v) in c.iter().enumerate() {
        if i == big {
            continue;
        }
        let s = round_half_away((v * sign * std::f64::consts::SQRT_2 + 1.0) * 0.5 * ROT_MAX)
            .clamp(0, ROT_MAX as i64) as u64;
        bits |= s << shift;
        shift += 15;
    }
    bits
}

fn unpack_rotation(bits: u64) -> Quat {
    let big = (bits & 3) as usize;
    let mut c = [0.0f64; 4];
    let mut shift = 2;
    let mut sum = 0.0;
    for (i, v) in c.iter_mut().enumerate() {
        if i == big {
            continue;
        }
        let s = (((bits >> shift) & 0x7fff) as f64).min(ROT_MAX);
        *v = (s / ROT_MAX * 2.0 - 1.0) / std::f64::consts::SQRT_2;
        sum += *v * *v;
        shift += 15;
    }
    c[big] = (1.0 - sum).max(0.0).sqrt();
    Quat {
        x: c[0] as f32,
        y: c[1] as f32,
        z: c[2] as f32,
        w: c[3] as f32,
    }
}

fn write_rotation(out: &mut Writer, bits: u64) {
    out.raw(&bits.to_le_bytes()[..6]);
}

fn read_rotation(r: &mut Reader) -> Result<u64, FieldError> {
    let s = r.fixed(6).ok_or(FieldError::Short)?;
    let mut b = [0u8; 8];
    b[..6].copy_from_slice(s);
    let bits = u64::from_le_bytes(b);
    if bits >> 47 != 0 {
        return Err(FieldError::Bad("rotation"));
    }
    Ok(bits)
}

// ---------------------------------------------------------------------------------------------
// Plain values (leaves)

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Leaf {
    I8,
    I16,
    I32,
    I64,
    Isize,
    U8,
    U16,
    U32,
    U64,
    Usize,
    F32,
    F64,
    Bool,
    Char,
    Text,
    SharedText,
}

fn leaf_of(id: TypeId) -> Option<Leaf> {
    // A table, not a `match`: `TypeId` values are not patterns.
    let table: [(TypeId, Leaf); 16] = [
        (TypeId::of::<i8>(), Leaf::I8),
        (TypeId::of::<i16>(), Leaf::I16),
        (TypeId::of::<i32>(), Leaf::I32),
        (TypeId::of::<i64>(), Leaf::I64),
        (TypeId::of::<isize>(), Leaf::Isize),
        (TypeId::of::<u8>(), Leaf::U8),
        (TypeId::of::<u16>(), Leaf::U16),
        (TypeId::of::<u32>(), Leaf::U32),
        (TypeId::of::<u64>(), Leaf::U64),
        (TypeId::of::<usize>(), Leaf::Usize),
        (TypeId::of::<f32>(), Leaf::F32),
        (TypeId::of::<f64>(), Leaf::F64),
        (TypeId::of::<bool>(), Leaf::Bool),
        (TypeId::of::<char>(), Leaf::Char),
        (TypeId::of::<String>(), Leaf::Text),
        (TypeId::of::<SharedText>(), Leaf::SharedText),
    ];
    table.iter().find(|(t, _)| *t == id).map(|(_, l)| *l)
}

impl Leaf {
    /// Width in bits of an integer leaf; `None` for the others.
    fn int_bits(self) -> Option<u32> {
        match self {
            Self::I8 | Self::U8 => Some(8),
            Self::I16 | Self::U16 => Some(16),
            Self::I32 | Self::U32 => Some(32),
            Self::I64 | Self::U64 => Some(64),
            Self::Isize => Some(isize::BITS),
            Self::Usize => Some(usize::BITS),
            _ => None,
        }
    }
}

/// The bits of an integer leaf, sign-extended for signed types (only the low `int_bits` count).
fn int_raw(leaf: Leaf, v: &dyn PartialReflect) -> Option<u64> {
    Some(match leaf {
        Leaf::I8 => *v.try_downcast_ref::<i8>()? as u64,
        Leaf::I16 => *v.try_downcast_ref::<i16>()? as u64,
        Leaf::I32 => *v.try_downcast_ref::<i32>()? as u64,
        Leaf::I64 => *v.try_downcast_ref::<i64>()? as u64,
        Leaf::Isize => *v.try_downcast_ref::<isize>()? as u64,
        Leaf::U8 => u64::from(*v.try_downcast_ref::<u8>()?),
        Leaf::U16 => u64::from(*v.try_downcast_ref::<u16>()?),
        Leaf::U32 => u64::from(*v.try_downcast_ref::<u32>()?),
        Leaf::U64 => *v.try_downcast_ref::<u64>()?,
        Leaf::Usize => *v.try_downcast_ref::<usize>()? as u64,
        _ => return None,
    })
}

fn int_value(leaf: Leaf, raw: u64) -> Box<dyn PartialReflect> {
    // `raw` is already masked to the type's width, so each `as` keeps every bit.
    match leaf {
        Leaf::I8 => Box::new(raw as u8 as i8),
        Leaf::I16 => Box::new(raw as u16 as i16),
        Leaf::I32 => Box::new(raw as u32 as i32),
        Leaf::I64 => Box::new(raw as i64),
        Leaf::Isize => Box::new(raw as isize),
        Leaf::U8 => Box::new(raw as u8),
        Leaf::U16 => Box::new(raw as u16),
        Leaf::U32 => Box::new(raw as u32),
        Leaf::Usize => Box::new(raw as usize),
        _ => Box::new(raw),
    }
}

fn width_mask(bits: u32) -> u64 {
    if bits >= 64 { u64::MAX } else { (1u64 << bits) - 1 }
}

/// `v - b` in a `bits`-wide integer, as a signed number.
fn int_delta(bits: u32, v: u64, b: u64) -> i64 {
    let d = v.wrapping_sub(b) & width_mask(bits);
    let shift = 64 - bits;
    ((d << shift) as i64) >> shift
}

/// `b + d` in a `bits`-wide integer; `None` when `d` does not fit that width.
fn int_apply(bits: u32, b: u64, d: i64) -> Option<u64> {
    if bits < 64 {
        let lim = 1i64 << (bits - 1);
        if d < -lim || d >= lim {
            return None;
        }
    }
    Some(b.wrapping_add(d as u64) & width_mask(bits))
}

// ---------------------------------------------------------------------------------------------
// The walk over reflected values

/// Whether a kind writes its own change mask against a baseline (and so needs no flag byte
/// at the top).
fn masked(info: &TypeInfo) -> bool {
    matches!(
        info,
        TypeInfo::Struct(_) | TypeInfo::TupleStruct(_) | TypeInfo::Tuple(_)
    )
}

/// The child type data of a struct-like or variant field list, by index.
fn field_infos(info: &'static TypeInfo) -> Option<Vec<Option<&'static TypeInfo>>> {
    Some(match info {
        TypeInfo::Struct(s) => s.iter().map(|f| f.type_info()).collect(),
        TypeInfo::TupleStruct(s) => s.iter().map(|f| f.type_info()).collect(),
        TypeInfo::Tuple(s) => s.iter().map(|f| f.type_info()).collect(),
        _ => return None,
    })
}

fn variant_infos(v: &'static VariantInfo) -> Vec<Option<&'static TypeInfo>> {
    match v {
        VariantInfo::Struct(s) => s.iter().map(|f| f.type_info()).collect(),
        VariantInfo::Tuple(s) => s.iter().map(|f| f.type_info()).collect(),
        VariantInfo::Unit(_) => Vec::new(),
    }
}

/// Checks that every part of a type can be encoded; `Err` names the part that cannot.
fn check_shape(info: &'static TypeInfo, depth: usize) -> Result<(), &'static str> {
    if depth > MAX_DEPTH {
        return Err(info.type_path());
    }
    let all = |list: &[Option<&'static TypeInfo>]| -> Result<(), &'static str> {
        if list.len() > MAX_FIELDS {
            return Err(info.type_path());
        }
        for f in list {
            check_shape(f.ok_or(info.type_path())?, depth + 1)?;
        }
        Ok(())
    };
    match info {
        TypeInfo::Struct(_) | TypeInfo::TupleStruct(_) | TypeInfo::Tuple(_) => {
            all(&field_infos(info).unwrap_or_default())
        }
        TypeInfo::List(l) => check_shape(l.item_info().ok_or(info.type_path())?, depth + 1),
        TypeInfo::Array(a) => {
            if a.capacity() > MAX_ITEMS {
                return Err(info.type_path());
            }
            check_shape(a.item_info().ok_or(info.type_path())?, depth + 1)
        }
        TypeInfo::Map(m) => {
            if leaf_of(m.key_ty().id()).is_none() {
                return Err(info.type_path());
            }
            check_shape(m.value_info().ok_or(info.type_path())?, depth + 1)
        }
        TypeInfo::Set(s) => leaf_of(s.value_ty().id()).map(|_| ()).ok_or(info.type_path()),
        TypeInfo::Enum(e) => {
            for v in e.iter() {
                all(&variant_infos(v))?;
            }
            Ok(())
        }
        TypeInfo::Opaque(o) => leaf_of(o.type_id()).map(|_| ()).ok_or(info.type_path()),
        #[allow(unreachable_patterns)]
        _ => Err(info.type_path()),
    }
}

/// Resolves a dotted field path (`aim.x`, `0`) to field indices; `None` when a part is
/// missing or no float sits at or under it. Lists and arrays are passed through: a path into
/// their item type names every item's field.
fn resolve_path(mut info: &'static TypeInfo, path: &str) -> Option<Vec<u16>> {
    let mut out = Vec::new();
    for part in path.split('.') {
        loop {
            match info {
                TypeInfo::List(l) => info = l.item_info()?,
                TypeInfo::Array(a) => info = a.item_info()?,
                _ => break,
            }
        }
        let (i, next) = match info {
            TypeInfo::Struct(s) => {
                let i = s.index_of(part)?;
                (i, s.field_at(i)?.type_info()?)
            }
            TypeInfo::TupleStruct(s) => {
                let i: usize = part.parse().ok()?;
                (i, s.field_at(i)?.type_info()?)
            }
            TypeInfo::Tuple(s) => {
                let i: usize = part.parse().ok()?;
                (i, s.field_at(i)?.type_info()?)
            }
            _ => return None,
        };
        out.push(u16::try_from(i).ok()?);
        info = next;
    }
    has_float(info, 0).then_some(out)
}

fn has_float(info: &'static TypeInfo, depth: usize) -> bool {
    if depth > MAX_DEPTH {
        return false;
    }
    let any =
        |list: Vec<Option<&'static TypeInfo>>| list.into_iter().flatten().any(|f| has_float(f, depth + 1));
    match info {
        TypeInfo::Opaque(o) => matches!(leaf_of(o.type_id()), Some(Leaf::F32 | Leaf::F64)),
        TypeInfo::List(l) => l.item_info().is_some_and(|i| has_float(i, depth + 1)),
        TypeInfo::Array(a) => a.item_info().is_some_and(|i| has_float(i, depth + 1)),
        TypeInfo::Map(m) => m.value_info().is_some_and(|i| has_float(i, depth + 1)),
        TypeInfo::Enum(e) => e.iter().any(|v| any(variant_infos(v))),
        _ => field_infos(info).is_some_and(any),
    }
}

/// The state of one walk: the steps of the type, where in it we are (field indices) and how
/// much of the limits is used.
struct Cx<'s> {
    steps: &'s [Step],
    path: Vec<u16>,
    nodes: usize,
}

/// Children of a struct-like value or an enum variant, by index.
fn child(v: &dyn PartialReflect, i: usize) -> Option<&dyn PartialReflect> {
    match v.reflect_ref() {
        ReflectRef::Struct(s) => s.field_at(i),
        ReflectRef::TupleStruct(s) => s.field(i),
        ReflectRef::Tuple(s) => s.field(i),
        ReflectRef::Enum(e) => e.field_at(i),
        _ => None,
    }
}

impl<'s> Cx<'s> {
    fn new(steps: &'s [Step]) -> Self {
        Self {
            steps,
            path: Vec::new(),
            nodes: 0,
        }
    }

    /// Counts one value against the limits.
    fn enter(&mut self) -> Result<(), FieldError> {
        self.nodes += 1;
        if self.nodes > MAX_NODES {
            return Err(FieldError::Limit("MAX_NODES"));
        }
        if self.path.len() > MAX_DEPTH {
            return Err(FieldError::Limit("MAX_DEPTH"));
        }
        Ok(())
    }

    /// The step of the float at the current path, if one is set at or above it.
    fn step(&self) -> Option<f64> {
        self.steps
            .iter()
            .find(|s| self.path.starts_with(&s.path))
            .map(|s| s.step)
    }

    // -- equality as the encoding sees it -------------------------------------------------

    fn same(
        &mut self,
        info: &'static TypeInfo,
        v: &dyn PartialReflect,
        b: &dyn PartialReflect,
    ) -> Result<bool, FieldError> {
        self.enter()?;
        match info {
            TypeInfo::Opaque(o) => self.same_leaf(leaf_of(o.type_id()).ok_or(FieldError::WrongType)?, v, b),
            TypeInfo::Struct(_) | TypeInfo::TupleStruct(_) | TypeInfo::Tuple(_) => {
                let kids = field_infos(info).unwrap_or_default();
                self.same_fields(&kids, v, b)
            }
            TypeInfo::Enum(e) => {
                let (ReflectRef::Enum(ve), ReflectRef::Enum(be)) = (v.reflect_ref(), b.reflect_ref()) else {
                    return Err(FieldError::WrongType);
                };
                if ve.variant_index() != be.variant_index() {
                    return Ok(false);
                }
                let var = e.variant_at(ve.variant_index()).ok_or(FieldError::WrongType)?;
                self.same_fields(&variant_infos(var), v, b)
            }
            TypeInfo::List(l) => {
                let (ReflectRef::List(vl), ReflectRef::List(bl)) = (v.reflect_ref(), b.reflect_ref()) else {
                    return Err(FieldError::WrongType);
                };
                if vl.len() != bl.len() {
                    return Ok(false);
                }
                let item = l.item_info().ok_or(FieldError::WrongType)?;
                for i in 0..vl.len() {
                    let (Some(x), Some(y)) = (vl.get(i), bl.get(i)) else {
                        return Err(FieldError::WrongType);
                    };
                    if !self.same(item, x, y)? {
                        return Ok(false);
                    }
                }
                Ok(true)
            }
            TypeInfo::Array(a) => {
                let (ReflectRef::Array(va), ReflectRef::Array(ba)) = (v.reflect_ref(), b.reflect_ref())
                else {
                    return Err(FieldError::WrongType);
                };
                let item = a.item_info().ok_or(FieldError::WrongType)?;
                for i in 0..va.len() {
                    let (Some(x), Some(y)) = (va.get(i), ba.get(i)) else {
                        return Err(FieldError::WrongType);
                    };
                    if !self.same(item, x, y)? {
                        return Ok(false);
                    }
                }
                Ok(true)
            }
            TypeInfo::Map(m) => {
                let (ReflectRef::Map(vm), ReflectRef::Map(bm)) = (v.reflect_ref(), b.reflect_ref()) else {
                    return Err(FieldError::WrongType);
                };
                if vm.len() != bm.len() {
                    return Ok(false);
                }
                let value = m.value_info().ok_or(FieldError::WrongType)?;
                for (k, x) in vm.iter() {
                    // Keys are plain values, so the lookup by hash is exact.
                    let Some(y) = bm.get(k) else {
                        return Ok(false);
                    };
                    if !self.same(value, x, y)? {
                        return Ok(false);
                    }
                }
                Ok(true)
            }
            // Sets hold plain values only (no floats: they do not hash), so equality is exact.
            _ => Ok(v.reflect_partial_eq(b).unwrap_or(false)),
        }
    }

    fn same_fields(
        &mut self,
        kids: &[Option<&'static TypeInfo>],
        v: &dyn PartialReflect,
        b: &dyn PartialReflect,
    ) -> Result<bool, FieldError> {
        for (i, k) in kids.iter().enumerate() {
            let k = k.ok_or(FieldError::WrongType)?;
            let (Some(x), Some(y)) = (child(v, i), child(b, i)) else {
                return Err(FieldError::WrongType);
            };
            self.path.push(i as u16);
            let same = self.same(k, x, y);
            self.path.pop();
            if !same? {
                return Ok(false);
            }
        }
        Ok(true)
    }

    fn same_leaf(
        &self,
        leaf: Leaf,
        v: &dyn PartialReflect,
        b: &dyn PartialReflect,
    ) -> Result<bool, FieldError> {
        Ok(match leaf {
            Leaf::F32 => {
                let (x, y) = (f32_of(v)?, f32_of(b)?);
                match self.step() {
                    Some(s) => count(x, s) == count(y, s),
                    None => x.to_bits() == y.to_bits(),
                }
            }
            Leaf::F64 => {
                let (x, y) = (f64_of(v)?, f64_of(b)?);
                match self.step() {
                    Some(s) => steps_of(x, s) == steps_of(y, s),
                    None => x.to_bits() == y.to_bits(),
                }
            }
            Leaf::Bool => v.try_downcast_ref::<bool>() == b.try_downcast_ref::<bool>(),
            Leaf::Char => v.try_downcast_ref::<char>() == b.try_downcast_ref::<char>(),
            Leaf::Text => v.try_downcast_ref::<String>() == b.try_downcast_ref::<String>(),
            Leaf::SharedText => v.try_downcast_ref::<SharedText>() == b.try_downcast_ref::<SharedText>(),
            _ => {
                int_raw(leaf, v).ok_or(FieldError::WrongType)?
                    == int_raw(leaf, b).ok_or(FieldError::WrongType)?
            }
        })
    }

    // -- encoding -----------------------------------------------------------------------------

    fn enc(
        &mut self,
        info: &'static TypeInfo,
        v: &dyn PartialReflect,
        b: Option<&dyn PartialReflect>,
        w: &mut Writer,
    ) -> Result<(), FieldError> {
        self.enter()?;
        match info {
            TypeInfo::Opaque(o) => self.enc_leaf(leaf_of(o.type_id()).ok_or(FieldError::WrongType)?, v, b, w),
            TypeInfo::Struct(_) | TypeInfo::TupleStruct(_) | TypeInfo::Tuple(_) => {
                let kids = field_infos(info).unwrap_or_default();
                self.enc_fields(&kids, v, b, w)
            }
            TypeInfo::Enum(e) => {
                let ReflectRef::Enum(ve) = v.reflect_ref() else {
                    return Err(FieldError::WrongType);
                };
                let index = ve.variant_index();
                let var = e.variant_at(index).ok_or(FieldError::WrongType)?;
                w.var(index as u64);
                let base = b.filter(|b| same_variant(*b, index));
                self.enc_fields(&variant_infos(var), v, base, w)
            }
            TypeInfo::List(l) => {
                let ReflectRef::List(vl) = v.reflect_ref() else {
                    return Err(FieldError::WrongType);
                };
                if vl.len() > MAX_ITEMS {
                    return Err(FieldError::Limit("MAX_ITEMS"));
                }
                let bl = match b.map(|b| b.reflect_ref()) {
                    Some(ReflectRef::List(bl)) => Some(bl),
                    _ => None,
                };
                let item = l.item_info().ok_or(FieldError::WrongType)?;
                w.var(vl.len() as u64);
                for i in 0..vl.len() {
                    let x = vl.get(i).ok_or(FieldError::WrongType)?;
                    self.enc(item, x, bl.and_then(|bl| bl.get(i)), w)?;
                }
                Ok(())
            }
            TypeInfo::Array(a) => {
                let ReflectRef::Array(va) = v.reflect_ref() else {
                    return Err(FieldError::WrongType);
                };
                if va.len() != a.capacity() {
                    return Err(FieldError::WrongType);
                }
                let ba = match b.map(|b| b.reflect_ref()) {
                    Some(ReflectRef::Array(ba)) => Some(ba),
                    _ => None,
                };
                let item = a.item_info().ok_or(FieldError::WrongType)?;
                for i in 0..va.len() {
                    let x = va.get(i).ok_or(FieldError::WrongType)?;
                    self.enc(item, x, ba.and_then(|ba| ba.get(i)), w)?;
                }
                Ok(())
            }
            TypeInfo::Map(m) => {
                let ReflectRef::Map(vm) = v.reflect_ref() else {
                    return Err(FieldError::WrongType);
                };
                if vm.len() > MAX_ITEMS {
                    return Err(FieldError::Limit("MAX_ITEMS"));
                }
                let key = leaf_of(m.key_ty().id()).ok_or(FieldError::WrongType)?;
                let value = m.value_info().ok_or(FieldError::WrongType)?;
                w.var(vm.len() as u64);
                for (k, x) in vm.iter() {
                    self.enter()?;
                    self.enc_leaf(key, k, None, w)?;
                    self.enc(value, x, None, w)?;
                }
                Ok(())
            }
            TypeInfo::Set(s) => {
                let ReflectRef::Set(vs) = v.reflect_ref() else {
                    return Err(FieldError::WrongType);
                };
                if vs.len() > MAX_ITEMS {
                    return Err(FieldError::Limit("MAX_ITEMS"));
                }
                let leaf = leaf_of(s.value_ty().id()).ok_or(FieldError::WrongType)?;
                w.var(vs.len() as u64);
                for x in vs.iter() {
                    self.enter()?;
                    self.enc_leaf(leaf, x, None, w)?;
                }
                Ok(())
            }
            #[allow(unreachable_patterns)]
            _ => Err(FieldError::WrongType),
        }
    }

    /// Fields in order: whole when there is no baseline, else a change mask and the changed
    /// ones against the baseline's.
    fn enc_fields(
        &mut self,
        kids: &[Option<&'static TypeInfo>],
        v: &dyn PartialReflect,
        b: Option<&dyn PartialReflect>,
        w: &mut Writer,
    ) -> Result<(), FieldError> {
        if kids.len() > MAX_FIELDS {
            return Err(FieldError::Limit("MAX_FIELDS"));
        }
        let mut mask: u64 = 0;
        if let Some(b) = b {
            for (i, k) in kids.iter().enumerate() {
                let k = k.ok_or(FieldError::WrongType)?;
                let (Some(x), Some(y)) = (child(v, i), child(b, i)) else {
                    return Err(FieldError::WrongType);
                };
                self.path.push(i as u16);
                let same = self.same(k, x, y);
                self.path.pop();
                if !same? {
                    mask |= 1 << i;
                }
            }
            w.var(mask);
        }
        for (i, k) in kids.iter().enumerate() {
            if b.is_some() && mask & (1 << i) == 0 {
                continue;
            }
            let k = k.ok_or(FieldError::WrongType)?;
            let x = child(v, i).ok_or(FieldError::WrongType)?;
            let y = b.and_then(|b| child(b, i));
            self.path.push(i as u16);
            let r = self.enc(k, x, y, w);
            self.path.pop();
            r?;
        }
        Ok(())
    }

    fn enc_leaf(
        &self,
        leaf: Leaf,
        v: &dyn PartialReflect,
        b: Option<&dyn PartialReflect>,
        w: &mut Writer,
    ) -> Result<(), FieldError> {
        match leaf {
            Leaf::F32 => {
                let x = f32_of(v)?;
                let y = b.map(f32_of).transpose()?;
                match (self.step(), y) {
                    (Some(s), y) => {
                        let from = y.map_or(0, |y| count(y, s));
                        w.zigzag(count(x, s).wrapping_sub(from));
                    }
                    (None, Some(y)) => {
                        w.var(u64::from(x.to_bits() ^ y.to_bits()));
                    }
                    (None, None) => {
                        w.u32(x.to_bits());
                    }
                }
            }
            Leaf::F64 => {
                let x = f64_of(v)?;
                let y = b.map(f64_of).transpose()?;
                match (self.step(), y) {
                    (Some(s), y) => {
                        let from = y.map_or(0, |y| steps_of(y, s));
                        w.zigzag(steps_of(x, s).wrapping_sub(from));
                    }
                    (None, Some(y)) => {
                        w.var(x.to_bits() ^ y.to_bits());
                    }
                    (None, None) => {
                        w.u64(x.to_bits());
                    }
                }
            }
            Leaf::Bool => {
                let x = v.try_downcast_ref::<bool>().ok_or(FieldError::WrongType)?;
                w.u8(u8::from(*x));
            }
            Leaf::Char => {
                let x = v.try_downcast_ref::<char>().ok_or(FieldError::WrongType)?;
                w.var(u64::from(*x as u32));
            }
            // The same bytes on the wire for both.
            Leaf::Text | Leaf::SharedText => {
                let x: &str = match v.try_downcast_ref::<String>() {
                    Some(s) => s,
                    None => v.try_downcast_ref::<SharedText>().ok_or(FieldError::WrongType)?,
                };
                if x.len() > MAX_TEXT {
                    return Err(FieldError::Limit("MAX_TEXT"));
                }
                w.var(x.len() as u64).raw(x.as_bytes());
            }
            _ => {
                let bits = leaf.int_bits().ok_or(FieldError::WrongType)?;
                let x = int_raw(leaf, v).ok_or(FieldError::WrongType)?;
                let y = match b {
                    Some(b) => int_raw(leaf, b).ok_or(FieldError::WrongType)?,
                    None => 0,
                };
                w.zigzag(int_delta(bits, x, y));
            }
        }
        Ok(())
    }

    // -- decoding -----------------------------------------------------------------------------

    fn dec(
        &mut self,
        info: &'static TypeInfo,
        b: Option<&dyn PartialReflect>,
        r: &mut Reader,
    ) -> Result<Box<dyn PartialReflect>, FieldError> {
        self.enter()?;
        match info {
            TypeInfo::Opaque(o) => self.dec_leaf(leaf_of(o.type_id()).ok_or(FieldError::WrongType)?, b, r),
            TypeInfo::Struct(s) => {
                let kids = field_infos(info).unwrap_or_default();
                let vals = self.dec_fields(&kids, b, r)?;
                let mut out = DynamicStruct::default();
                for (i, v) in vals.into_iter().enumerate() {
                    let f = s.field_at(i).ok_or(FieldError::WrongType)?;
                    out.insert_boxed(f.name(), v);
                }
                Ok(Box::new(out))
            }
            TypeInfo::TupleStruct(_) => {
                let kids = field_infos(info).unwrap_or_default();
                let mut out = DynamicTupleStruct::default();
                for v in self.dec_fields(&kids, b, r)? {
                    out.insert_boxed(v);
                }
                Ok(Box::new(out))
            }
            TypeInfo::Tuple(_) => {
                let kids = field_infos(info).unwrap_or_default();
                let mut out = DynamicTuple::default();
                for v in self.dec_fields(&kids, b, r)? {
                    out.insert_boxed(v);
                }
                Ok(Box::new(out))
            }
            TypeInfo::Enum(e) => {
                let index = usize::try_from(r.var().ok_or(FieldError::Short)?)
                    .map_err(|_| FieldError::Bad("variant"))?;
                let var = e.variant_at(index).ok_or(FieldError::Bad("variant"))?;
                let base = b.filter(|b| same_variant(*b, index));
                let vals = self.dec_fields(&variant_infos(var), base, r)?;
                let dv = match var {
                    VariantInfo::Unit(_) => DynamicVariant::Unit,
                    VariantInfo::Tuple(_) => {
                        let mut t = DynamicTuple::default();
                        for v in vals {
                            t.insert_boxed(v);
                        }
                        DynamicVariant::Tuple(t)
                    }
                    VariantInfo::Struct(sv) => {
                        let mut s = DynamicStruct::default();
                        for (i, v) in vals.into_iter().enumerate() {
                            let f = sv.field_at(i).ok_or(FieldError::WrongType)?;
                            s.insert_boxed(f.name(), v);
                        }
                        DynamicVariant::Struct(s)
                    }
                };
                Ok(Box::new(DynamicEnum::new_with_index(index, var.name(), dv)))
            }
            TypeInfo::List(l) => {
                let n = self.count(r)?;
                let bl = match b.map(|b| b.reflect_ref()) {
                    Some(ReflectRef::List(bl)) => Some(bl),
                    _ => None,
                };
                let item = l.item_info().ok_or(FieldError::WrongType)?;
                let mut out = DynamicList::default();
                for i in 0..n {
                    out.push_box(self.dec(item, bl.and_then(|bl| bl.get(i)), r)?);
                }
                Ok(Box::new(out))
            }
            TypeInfo::Array(a) => {
                let ba = match b.map(|b| b.reflect_ref()) {
                    Some(ReflectRef::Array(ba)) => Some(ba),
                    _ => None,
                };
                let item = a.item_info().ok_or(FieldError::WrongType)?;
                let mut vals = Vec::with_capacity(a.capacity().min(MAX_ITEMS));
                for i in 0..a.capacity() {
                    vals.push(self.dec(item, ba.and_then(|ba| ba.get(i)), r)?);
                }
                Ok(Box::new(DynamicArray::new(vals.into_boxed_slice())))
            }
            TypeInfo::Map(m) => {
                let n = self.count(r)?;
                let key = leaf_of(m.key_ty().id()).ok_or(FieldError::WrongType)?;
                let value = m.value_info().ok_or(FieldError::WrongType)?;
                let mut out = DynamicMap::default();
                for _ in 0..n {
                    self.enter()?;
                    let k = self.dec_leaf(key, None, r)?;
                    let v = self.dec(value, None, r)?;
                    // Keys are plain values (checked when the list was built), which hash.
                    out.insert_boxed(k, v);
                }
                Ok(Box::new(out))
            }
            TypeInfo::Set(s) => {
                let n = self.count(r)?;
                let leaf = leaf_of(s.value_ty().id()).ok_or(FieldError::WrongType)?;
                let mut out = DynamicSet::default();
                for _ in 0..n {
                    self.enter()?;
                    out.insert_boxed(self.dec_leaf(leaf, None, r)?);
                }
                Ok(Box::new(out))
            }
            #[allow(unreachable_patterns)]
            _ => Err(FieldError::WrongType),
        }
    }

    /// A list, map or set length, refused over [`MAX_ITEMS`].
    fn count(&mut self, r: &mut Reader) -> Result<usize, FieldError> {
        let n = r.var().ok_or(FieldError::Short)?;
        if n > MAX_ITEMS as u64 {
            return Err(FieldError::Limit("MAX_ITEMS"));
        }
        Ok(n as usize)
    }

    fn dec_fields(
        &mut self,
        kids: &[Option<&'static TypeInfo>],
        b: Option<&dyn PartialReflect>,
        r: &mut Reader,
    ) -> Result<Vec<Box<dyn PartialReflect>>, FieldError> {
        if kids.len() > MAX_FIELDS {
            return Err(FieldError::Limit("MAX_FIELDS"));
        }
        let mask = match b {
            Some(_) => {
                let m = r.var().ok_or(FieldError::Short)?;
                if kids.len() < 64 && m >> kids.len() != 0 {
                    return Err(FieldError::Bad("change mask"));
                }
                m
            }
            None => u64::MAX,
        };
        let mut out = Vec::with_capacity(kids.len());
        for (i, k) in kids.iter().enumerate() {
            let k = k.ok_or(FieldError::WrongType)?;
            let y = b.and_then(|b| child(b, i));
            if mask & (1 << i) == 0 {
                let y = y.ok_or(FieldError::WrongType)?;
                out.push(y.to_dynamic().map_err(|_| FieldError::WrongType)?);
                continue;
            }
            self.path.push(i as u16);
            let v = self.dec(k, y, r);
            self.path.pop();
            out.push(v?);
        }
        Ok(out)
    }

    fn dec_leaf(
        &self,
        leaf: Leaf,
        b: Option<&dyn PartialReflect>,
        r: &mut Reader,
    ) -> Result<Box<dyn PartialReflect>, FieldError> {
        Ok(match leaf {
            Leaf::F32 => {
                let y = b.map(f32_of).transpose()?;
                let x = match (self.step(), y) {
                    (Some(s), y) => {
                        let from = y.map_or(0, |y| count(y, s));
                        let d = r.zigzag().ok_or(FieldError::Short)?;
                        from_steps(from.checked_add(d).ok_or(FieldError::Bad("step count"))?, s)
                    }
                    (None, Some(y)) => f32::from_bits(y.to_bits() ^ read_u32_var(r)?),
                    (None, None) => r.f32().ok_or(FieldError::Short)?,
                };
                Box::new(x)
            }
            Leaf::F64 => {
                let y = b.map(f64_of).transpose()?;
                let x = match (self.step(), y) {
                    (Some(s), y) => {
                        let from = y.map_or(0, |y| steps_of(y, s));
                        let d = r.zigzag().ok_or(FieldError::Short)?;
                        from.checked_add(d).ok_or(FieldError::Bad("step count"))? as f64 * s
                    }
                    (None, Some(y)) => f64::from_bits(y.to_bits() ^ r.var().ok_or(FieldError::Short)?),
                    (None, None) => f64::from_bits(r.u64().ok_or(FieldError::Short)?),
                };
                Box::new(x)
            }
            Leaf::Bool => match r.u8().ok_or(FieldError::Short)? {
                0 => Box::new(false),
                1 => Box::new(true),
                _ => return Err(FieldError::Bad("bool")),
            },
            Leaf::Char => {
                let c =
                    u32::try_from(r.var().ok_or(FieldError::Short)?).map_err(|_| FieldError::Bad("char"))?;
                Box::new(char::from_u32(c).ok_or(FieldError::Bad("char"))?)
            }
            Leaf::Text | Leaf::SharedText => {
                let n = r.var().ok_or(FieldError::Short)?;
                if n > MAX_TEXT as u64 {
                    return Err(FieldError::Limit("MAX_TEXT"));
                }
                let bytes = r.fixed(n as usize).ok_or(FieldError::Short)?;
                let s = std::str::from_utf8(bytes).map_err(|_| FieldError::Bad("text"))?;
                if leaf == Leaf::SharedText {
                    Box::new(SharedText::from(s))
                } else {
                    Box::new(s.to_string())
                }
            }
            _ => {
                let bits = leaf.int_bits().ok_or(FieldError::WrongType)?;
                let y = match b {
                    Some(b) => int_raw(leaf, b).ok_or(FieldError::WrongType)?,
                    None => 0,
                };
                let d = r.zigzag().ok_or(FieldError::Short)?;
                int_value(
                    leaf,
                    int_apply(bits, y, d).ok_or(FieldError::Bad("integer difference"))?,
                )
            }
        })
    }
}

/// True when `b` is an enum value of variant `index`.
fn same_variant(b: &dyn PartialReflect, index: usize) -> bool {
    matches!(b.reflect_ref(), ReflectRef::Enum(e) if e.variant_index() == index)
}

fn f32_of(v: &dyn PartialReflect) -> Result<f32, FieldError> {
    v.try_downcast_ref::<f32>().copied().ok_or(FieldError::WrongType)
}

fn f64_of(v: &dyn PartialReflect) -> Result<f64, FieldError> {
    v.try_downcast_ref::<f64>().copied().ok_or(FieldError::WrongType)
}

#[cfg(test)]
mod tests {
    use super::*;
    use bevy_ecs::prelude::*;
    use std::collections::{HashMap, HashSet};

    #[derive(Component, Reflect, Debug, Clone, PartialEq, Default)]
    struct Health {
        value: f32,
        max: f32,
        regen: Option<f64>,
    }

    #[derive(Reflect, Debug, Clone, PartialEq, Default)]
    enum Mood {
        #[default]
        Calm,
        Angry(u8),
        Chasing {
            target: u64,
            speed: f32,
        },
    }

    #[derive(Component, Reflect, Debug, Clone, PartialEq, Default)]
    struct Everything {
        a: i8,
        b: i16,
        c: i32,
        d: i64,
        e: isize,
        f: u8,
        g: u16,
        h: u32,
        i: u64,
        j: usize,
        k: f32,
        l: f64,
        m: bool,
        n: char,
        o: String,
        p: Vec<Vec3>,
        q: [u16; 3],
        r: (i32, String),
        s: Mood,
        t: HashMap<String, f32>,
        u: HashSet<u32>,
        v: Pair,
    }

    #[derive(Reflect, Debug, Clone, PartialEq, Default)]
    struct Pair(i32, f32);

    #[derive(Resource, Reflect, Debug, Clone, PartialEq, Default)]
    struct Score(u32);

    #[derive(Component, Reflect, Debug, Clone, PartialEq, Default)]
    struct Names(Vec<String>);

    /// Seventeen levels of `Option`, one past `MAX_DEPTH`.
    type O4<T> = Option<Option<Option<Option<T>>>>;
    #[derive(Component, Reflect, Debug, Clone, PartialEq, Default)]
    struct Deep(O4<O4<O4<O4<Option<u8>>>>>);

    #[derive(Component, Reflect, Debug, Clone, PartialEq, Default)]
    struct Grid(Vec<Vec<u8>>);

    macro_rules! wide {
        ($($f:ident)*) => {
            #[derive(Component, Reflect, Debug, Clone, PartialEq, Default)]
            struct Wide { $($f: u8,)* }
        };
    }
    wide!(f0 f1 f2 f3 f4 f5 f6 f7 f8 f9 f10 f11 f12 f13 f14 f15 f16 f17 f18 f19 f20 f21 f22 f23 f24
        f25 f26 f27 f28 f29 f30 f31 f32 f33 f34 f35 f36 f37 f38 f39 f40 f41 f42 f43 f44 f45 f46 f47
        f48 f49 f50 f51 f52 f53 f54 f55 f56 f57 f58 f59 f60 f61 f62 f63 f64);

    fn registry() -> Registry {
        let mut r = engine_core::default_registry();
        r.register_component::<Health>();
        r.register_component::<Everything>();
        r.register_component::<Names>();
        r.register_component::<Deep>();
        r.register_component::<Grid>();
        r.register_component::<Wide>();
        r.register_resource::<Score>();
        r
    }

    fn codec(r: &Registry, json: &str) -> FieldCodec {
        ReplicationList::from_json(json).unwrap().compile(r).unwrap()
    }

    fn all(r: &Registry) -> FieldCodec {
        codec(
            r,
            r#"{"types":[{"name":"Transform"},{"name":"Health","steps":{"value":0.5}},{"name":"Everything"},
                {"name":"Score"},{"name":"Names"},{"name":"Grid"}]}"#,
        )
    }

    fn enc(c: &FieldCodec, i: usize, v: &dyn PartialReflect, b: Option<&dyn PartialReflect>) -> Vec<u8> {
        let mut w = Writer::new();
        c.encode(i, v, b, &mut w).unwrap();
        w.buf
    }

    fn dec<T: FromReflect>(
        c: &FieldCodec,
        r: &Registry,
        i: usize,
        b: Option<&dyn PartialReflect>,
        bytes: &[u8],
    ) -> T {
        let mut rd = Reader::new(bytes);
        let v = c.decode(r, i, b, &mut rd).unwrap();
        assert!(rd.is_done(), "bytes left");
        T::from_reflect(v.as_partial_reflect()).unwrap()
    }

    fn sample() -> Everything {
        Everything {
            a: -5,
            b: i16::MIN,
            c: 70_000,
            d: i64::MAX,
            e: -1,
            f: 255,
            g: 3,
            h: u32::MAX,
            i: u64::MAX,
            j: 12,
            k: -0.0,
            l: 1e300,
            m: true,
            n: 'ж',
            o: "héllo".into(),
            p: vec![Vec3::new(1.0, 2.0, 3.0), Vec3::new(-1.5, 0.0, 9.0)],
            q: [1, 2, 3],
            r: (-7, "x".into()),
            s: Mood::Chasing {
                target: 99,
                speed: 2.5,
            },
            t: HashMap::from([("a".into(), 1.0), ("b".into(), f32::NAN)]),
            u: HashSet::from([1, 5, 9]),
            v: Pair(4, 0.25),
        }
    }

    fn same_bits(a: &Everything, b: &Everything) -> bool {
        // NaN != NaN, so compare the map's floats by bits.
        let mut x = a.clone();
        let mut y = b.clone();
        let bits = |m: &HashMap<String, f32>| -> BTreeMap<String, u32> {
            m.iter().map(|(k, v)| (k.clone(), v.to_bits())).collect()
        };
        let eq = bits(&x.t) == bits(&y.t) && x.k.to_bits() == y.k.to_bits();
        x.t.clear();
        y.t.clear();
        eq && x == y
    }

    /// Shared text (decision 1006) is the same bytes on the wire as a string.
    #[test]
    fn shared_text_is_sent_as_a_string() {
        #[derive(Component, Reflect, Debug, Clone, PartialEq, Default)]
        struct Lines(Vec<SharedText>);
        let mut r = registry();
        r.register_component::<Lines>();
        let c = codec(&r, r#"{"types":[{"name":"Names"},{"name":"Lines"}]}"#);
        let names = Names(vec!["a".into(), "héllo".into()]);
        let lines = Lines(names.0.iter().map(|s| s.as_str().into()).collect());
        let whole = enc(&c, 1, &lines, None);
        assert_eq!(whole, enc(&c, 0, &names, None));
        assert_eq!(dec::<Lines>(&c, &r, 1, None, &whole), lines);
        assert_eq!(enc(&c, 1, &lines, Some(&lines)), vec![0]);
    }

    #[test]
    fn every_kind_round_trips_whole_and_against_a_baseline() {
        let r = registry();
        let c = all(&r);
        let v = sample();
        let whole = enc(&c, 2, &v, None);
        let back: Everything = dec(&c, &r, 2, None, &whole);
        assert!(same_bits(&back, &v));

        let unchanged = enc(&c, 2, &v, Some(&v));
        assert_eq!(unchanged, vec![0], "an unchanged value is one byte");
        let back: Everything = dec(&c, &r, 2, Some(&v), &unchanged);
        assert!(same_bits(&back, &v));

        // Every field changed, including the enum's variant, list lengths and wrapping integers.
        let mut w = v.clone();
        w.a = i8::MAX;
        w.b = i16::MAX;
        w.d = i64::MIN;
        w.f = 0;
        w.i = 0;
        w.k = 1.0;
        w.m = false;
        w.n = 'a';
        w.o = String::new();
        w.p.push(Vec3::new(5.0, 5.0, 5.0));
        w.q[2] = 9;
        w.r.1 = "yz".into();
        w.s = Mood::Angry(3);
        w.t.remove("b");
        w.u.insert(2);
        w.v.1 = 0.5;
        let delta = enc(&c, 2, &w, Some(&v));
        let back: Everything = dec(&c, &r, 2, Some(&v), &delta);
        assert!(same_bits(&back, &w));
        // The other way: a shorter list, another variant.
        let delta = enc(&c, 2, &v, Some(&w));
        let back: Everything = dec(&c, &r, 2, Some(&w), &delta);
        assert!(same_bits(&back, &v));
        // Same variant, one field changed.
        let mut x = v.clone();
        x.s = Mood::Chasing {
            target: 100,
            speed: 2.5,
        };
        let delta = enc(&c, 2, &x, Some(&v));
        // Mask of field 18 (three bytes), variant, the variant's own mask, +1.
        assert_eq!(delta.len(), 6, "{delta:?}");
        let back: Everything = dec(&c, &r, 2, Some(&v), &delta);
        assert!(same_bits(&back, &x));
    }

    #[test]
    fn resources_tuple_structs_and_text_lists_round_trip() {
        let r = registry();
        let c = all(&r);
        assert_eq!(c.kind(3), Some(Kind::Resource));
        let s = Score(41);
        let b = enc(&c, 3, &Score(40), Some(&s));
        assert_eq!(b, vec![1, 1], "mask, then -1 as zig-zag");
        assert_eq!(dec::<Score>(&c, &r, 3, Some(&s), &b), Score(40));
        let n = Names(vec!["a".into(), "bb".into()]);
        let m = Names(vec!["a".into(), "cc".into(), "d".into()]);
        assert_eq!(dec::<Names>(&c, &r, 4, Some(&n), &enc(&c, 4, &m, Some(&n))), m);
        assert_eq!(dec::<Names>(&c, &r, 4, None, &enc(&c, 4, &m, None)), m);
    }

    #[test]
    fn small_changes_are_small() {
        let r = registry();
        let c = all(&r);
        let mut v = sample();
        let base = v.clone();
        v.c += 1;
        // Mask (field 2 of 22 fits one `var` byte) and a one-byte difference.
        assert_eq!(enc(&c, 2, &v, Some(&base)).len(), 2);
        let mut v = base.clone();
        v.k = f32::from_bits(base.k.to_bits() ^ 1);
        assert_eq!(
            enc(&c, 2, &v, Some(&base)).len(),
            3,
            "mask of field 10 is two bytes, xor one"
        );
    }

    #[test]
    fn steps_quantise_float_fields_and_agree_on_the_baseline() {
        let r = registry();
        let c = all(&r);
        let h = Health {
            value: 10.2,
            max: 100.0,
            regen: Some(0.1),
        };
        let back: Health = dec(&c, &r, 1, None, &enc(&c, 1, &h, None));
        assert_eq!(back.value, 10.0, "10.2 in steps of 0.5");
        assert_eq!(back.max, 100.0);
        assert_eq!(back.regen, Some(0.1));
        // A change below half a step is no change.
        let mut g = h.clone();
        g.value = 10.1;
        assert!(c.same(1, &g, &h).unwrap());
        assert_eq!(enc(&c, 1, &g, Some(&h)), vec![0]);
        // Sender holds the exact value, receiver the quantised one: they agree on the count.
        g.value = 12.9;
        let bytes = enc(&c, 1, &g, Some(&h));
        let next: Health = dec(&c, &r, 1, Some(&back), &bytes);
        assert_eq!(next.value, 13.0);
        // Far from zero the count still agrees.
        let far = Health {
            value: 3.0e9,
            ..h.clone()
        };
        let held: Health = dec(&c, &r, 1, None, &enc(&c, 1, &far, None));
        let mut moved = far.clone();
        moved.value += 1024.0;
        let next: Health = dec(&c, &r, 1, Some(&held), &enc(&c, 1, &moved, Some(&far)));
        let direct: Health = dec(&c, &r, 1, None, &enc(&c, 1, &moved, None));
        assert_eq!(next.value.to_bits(), direct.value.to_bits());
    }

    fn turn(x: f32, y: f32, z: f32, w: f32) -> Quat {
        let n = (x * x + y * y + z * z + w * w).sqrt();
        Quat {
            x: x / n,
            y: y / n,
            z: z / n,
            w: w / n,
        }
    }

    #[test]
    fn transforms_are_quantised_and_small() {
        let r = registry();
        let c = all(&r);
        let t = Transform {
            translation: Vec3::new(12.3456, -0.001, 5000.0),
            rotation: turn(0.1, -0.7, 0.2, -0.6),
            scale: Vec3::new(1.0, 1.0, 1.0),
        };
        let whole = enc(&c, 0, &t, None);
        assert!(whole.len() <= 1 + 3 * 4 + 6, "{}", whole.len());
        let held: Transform = dec(&c, &r, 0, None, &whole);
        for (a, b) in [
            (held.translation.x, t.translation.x),
            (held.translation.y, t.translation.y),
            (held.translation.z, t.translation.z),
        ] {
            assert!((a - b).abs() <= 1.0 / 2048.0, "{a} vs {b}");
        }
        let (p, q) = (held.rotation, t.rotation);
        let dot = p.x * q.x + p.y * q.y + p.z * q.z + p.w * q.w;
        assert!(dot.abs() > 0.999_999, "{dot}");
        assert_eq!(enc(&c, 0, &t, Some(&t)), vec![0]);
        // A step of 5 cm: a mask and three small differences.
        let mut m = t;
        m.translation.x += 0.05;
        let d = enc(&c, 0, &m, Some(&t));
        assert_eq!(d, vec![T_MOVE, 102, 0, 0], "51 steps of 1/1024 m, zig-zag 102");
        let next: Transform = dec(&c, &r, 0, Some(&held), &d);
        assert!((next.translation.x - m.translation.x).abs() <= 1.0 / 2048.0);
        assert_eq!(
            next.rotation, held.rotation,
            "an unchanged rotation is kept exactly"
        );
        // Scale travels only when it changed, exactly.
        m.scale = Vec3::new(2.0, 1.0, 0.5);
        let next: Transform = dec(&c, &r, 0, Some(&held), &enc(&c, 0, &m, Some(&t)));
        assert_eq!(next.scale, m.scale);
        let whole: Transform = dec(&c, &r, 0, None, &enc(&c, 0, &m, None));
        assert_eq!(whole.scale, m.scale);
        // A zero or broken rotation is sent as no turn.
        let mut z = t;
        z.rotation = Quat {
            x: 0.0,
            y: 0.0,
            z: 0.0,
            w: 0.0,
        };
        let back: Transform = dec(&c, &r, 0, None, &enc(&c, 0, &z, None));
        assert_eq!(back.rotation, Quat::default());
    }

    #[test]
    fn rotations_survive_every_largest_component() {
        let mut rng = 0x1234_5678_9abc_def0u64;
        let mut next = || {
            rng ^= rng << 13;
            rng ^= rng >> 7;
            rng ^= rng << 17;
            (rng >> 11) as f32 / (1u64 << 53) as f32 * 2.0 - 1.0
        };
        for i in 0..200_000 {
            // Every fourth one near a tie between the two largest components.
            let (a, b) = (next(), next());
            let q = if i % 4 == 0 {
                turn(a, a + b * 1e-4, b * 0.1, next() * 0.1)
            } else {
                turn(a, b, next(), next())
            };
            let p = unpack_rotation(pack_rotation(q));
            let dot = p.x * q.x + p.y * q.y + p.z * q.z + p.w * q.w;
            assert!(dot.abs() > 0.999_99, "{q:?} -> {p:?}");
            assert!(pack_rotation(q) >> 47 == 0);
            let c = rotation_code(q);
            assert_eq!(rotation_code(unpack_rotation(c)), c, "{q:?}: the code is stable");
        }
    }

    #[test]
    fn integer_differences_wrap_in_their_width() {
        for (bits, v, b) in [
            (8, 0x80u64, 0x7f),
            (8, 0, 0xff),
            (16, 1, 0xffff),
            (64, 0, u64::MAX),
            (64, 1 << 63, 0),
        ] {
            let d = int_delta(bits, v, b);
            assert_eq!(int_apply(bits, b, d), Some(v & width_mask(bits)));
        }
        assert_eq!(
            int_apply(8, 0, 128),
            None,
            "a difference wider than the type is refused"
        );
        assert_eq!(int_apply(8, 0, -129), None);
    }

    #[test]
    fn the_list_is_checked_with_stable_codes() {
        let r = registry();
        let codes_of = |json: &str| -> Vec<&'static str> {
            match ReplicationList::from_json(json).unwrap().compile(&r) {
                Ok(_) => vec![],
                Err(p) => p.0.iter().map(|d| d.code).collect(),
            }
        };
        assert_eq!(
            codes_of(r#"{"types":[{"name":"Nope"}]}"#),
            vec![codes::UNKNOWN_TYPE]
        );
        assert_eq!(
            codes_of(r#"{"types":[{"name":"Health"},{"name":"Health"}]}"#),
            vec![codes::DUPLICATE_TYPE]
        );
        assert_eq!(
            codes_of(r#"{"types":[{"name":"Health","steps":{"value":0}}]}"#),
            vec![codes::BAD_STEP]
        );
        assert_eq!(
            codes_of(r#"{"types":[{"name":"Health","steps":{"value":-1}}]}"#),
            vec![codes::BAD_STEP]
        );
        assert_eq!(
            codes_of(r#"{"types":[{"name":"Health","steps":{"nope":1}}]}"#),
            vec![codes::STEP_FIELD]
        );
        assert_eq!(
            codes_of(r#"{"types":[{"name":"Everything","steps":{"o":1}}]}"#),
            vec![codes::STEP_FIELD],
            "text holds no float"
        );
        assert_eq!(
            codes_of(r#"{"types":[{"name":"Transform","steps":{"translation":1}}]}"#),
            vec![codes::STEP_FIELD]
        );
        assert_eq!(
            codes_of(r#"{"types":[{"name":"Wide"}]}"#),
            vec![codes::UNSUPPORTED],
            "65 fields"
        );
        assert_eq!(
            codes_of(r#"{"types":[{"name":"Deep"}]}"#),
            vec![codes::UNSUPPORTED],
            "17 levels"
        );
        let many: Vec<String> = (0..=MAX_TYPES).map(|i| format!(r#"{{"name":"T{i}"}}"#)).collect();
        let c = codes_of(&format!(r#"{{"types":[{}]}}"#, many.join(",")));
        assert_eq!(c[0], codes::TOO_MANY_TYPES);
        // Paths through lists, tuples and nested structs.
        assert_eq!(
            codes_of(r#"{"types":[{"name":"Everything","steps":{"r.0":1,"t":0.1}}]}"#),
            vec![codes::STEP_FIELD],
            "an integer field (a map's float values may have a step)"
        );
        assert!(codes_of(r#"{"types":[{"name":"Everything","steps":{"p.x":0.1,"v.1":0.1}}]}"#).is_empty());
        let e = ReplicationList::from_json(r#"{"types":[{"name":"A","extra":1}]}"#).unwrap_err();
        assert_eq!(e.0[0].code, codes::PARSE);
    }

    #[test]
    fn steps_inside_lists_and_tuple_fields() {
        let r = registry();
        let c = codec(
            &r,
            r#"{"types":[{"name":"Everything","steps":{"p.x":0.25,"v.1":0.5}}]}"#,
        );
        let v = sample();
        let back: Everything = dec(&c, &r, 0, None, &enc(&c, 0, &v, None));
        assert_eq!(back.p[1].x, -1.5);
        assert_eq!(back.p[0].y, 2.0, "y has no step");
        assert_eq!(back.v.1, 0.5, "0.25 rounds away from zero to one step of 0.5");
    }

    #[test]
    fn every_limit_is_enforced_on_both_sides() {
        let r = registry();
        let c = all(&r);
        // MAX_TEXT
        let mut v = sample();
        v.o = "x".repeat(MAX_TEXT + 1);
        let mut w = Writer::new();
        assert_eq!(c.encode(2, &v, None, &mut w), Err(FieldError::Limit("MAX_TEXT")));
        let mut bytes = Writer::new();
        bytes.var(MAX_TEXT as u64 + 1);
        let names = codec(&r, r#"{"types":[{"name":"Names"}]}"#);
        let mut w = Writer::new();
        w.var(1).var(MAX_TEXT as u64 + 1).raw(&vec![b'x'; MAX_TEXT + 1]);
        assert_eq!(
            names.decode(&r, 0, None, &mut Reader::new(&w.buf)).err(),
            Some(FieldError::Limit("MAX_TEXT"))
        );
        // MAX_ITEMS
        let big = Names(vec![String::new(); MAX_ITEMS + 1]);
        assert_eq!(
            names.encode(0, &big, None, &mut Writer::new()),
            Err(FieldError::Limit("MAX_ITEMS"))
        );
        let mut w = Writer::new();
        w.var(MAX_ITEMS as u64 + 1);
        assert_eq!(
            names.decode(&r, 0, None, &mut Reader::new(&w.buf)).err(),
            Some(FieldError::Limit("MAX_ITEMS"))
        );
        // MAX_NODES: 4096 lists of 4096 bytes are within MAX_ITEMS each, not together.
        let grid = codec(&r, r#"{"types":[{"name":"Grid"}]}"#);
        let g = Grid(vec![vec![0; 64]; MAX_NODES / 64]);
        assert_eq!(
            grid.encode(0, &g, None, &mut Writer::new()),
            Err(FieldError::Limit("MAX_NODES"))
        );
        let mut w = Writer::new();
        w.var(MAX_ITEMS as u64);
        for _ in 0..MAX_ITEMS {
            w.var(MAX_ITEMS as u64).raw(&vec![0; MAX_ITEMS]);
        }
        assert_eq!(
            grid.decode(&r, 0, None, &mut Reader::new(&w.buf)).err(),
            Some(FieldError::Limit("MAX_NODES"))
        );
        // MAX_FIELDS and MAX_DEPTH are refused when the list is built (see the codes test);
        // the walk checks them again.
        let mut cx = Cx::new(&[]);
        let kids = vec![None; MAX_FIELDS + 1];
        assert_eq!(
            cx.dec_fields(&kids, None, &mut Reader::new(&[])).err(),
            Some(FieldError::Limit("MAX_FIELDS"))
        );
        cx.path = vec![0; MAX_DEPTH + 1];
        assert_eq!(cx.enter(), Err(FieldError::Limit("MAX_DEPTH")));
        // Short input, a bad bool, char, text, mask, variant, flag and transform.
        let s = sample();
        let whole = enc(&c, 2, &s, None);
        for cut in 0..whole.len() {
            assert!(c.decode(&r, 2, None, &mut Reader::new(&whole[..cut])).is_err());
        }
        let mut bad = Writer::new();
        bad.var(1 << 40); // a change mask naming field 40 of 22
        assert_eq!(
            c.decode(&r, 2, Some(&s), &mut Reader::new(&bad.buf)).err(),
            Some(FieldError::Bad("change mask"))
        );
        assert_eq!(
            c.decode(&r, 0, None, &mut Reader::new(&[0x08])).err(),
            Some(FieldError::Bad("transform mask"))
        );
        assert_eq!(
            c.decode(&r, 0, None, &mut Reader::new(&[0x01])).err(),
            Some(FieldError::Bad("transform mask"))
        );
        let mut rot = vec![T_TURN];
        rot.extend_from_slice(&[0xff; 6]);
        let t = Transform::default();
        assert_eq!(
            c.decode(&r, 0, Some(&t), &mut Reader::new(&rot)).err(),
            Some(FieldError::Bad("rotation"))
        );
        assert_eq!(
            c.decode(&r, 9, None, &mut Reader::new(&[])).err(),
            Some(FieldError::UnknownIndex(9))
        );
        assert_eq!(
            c.encode(1, &s, None, &mut Writer::new()),
            Err(FieldError::WrongType)
        );
    }

    #[test]
    fn non_struct_top_levels_take_a_flag_byte() {
        let mut r = registry();
        #[derive(Component, Reflect, Debug, Clone, PartialEq, Default)]
        enum Stance {
            #[default]
            Up,
            Down(f32),
        }
        r.register_component::<Stance>();
        let c = codec(&r, r#"{"types":[{"name":"Stance"}]}"#);
        let a = Stance::Down(1.0);
        assert_eq!(enc(&c, 0, &a, Some(&a)), vec![0]);
        let b = Stance::Down(2.0);
        let d = enc(&c, 0, &b, Some(&a));
        assert_eq!(dec::<Stance>(&c, &r, 0, Some(&a), &d), b);
        assert_eq!(
            dec::<Stance>(&c, &r, 0, None, &enc(&c, 0, &Stance::Up, None)),
            Stance::Up
        );
        assert_eq!(
            c.decode(&r, 0, Some(&a), &mut Reader::new(&[2])).err(),
            Some(FieldError::Bad("change flag"))
        );
    }
}
