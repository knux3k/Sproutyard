//! The timeline file (`*.timeline.json`, decision 0463): reading and checking it.
//!
//! A file is read whole into owned raw structs (serde), checked, and turned into a
//! [`Sequence`]: plain vectors of keys per track, sorted by time, that nothing changes after
//! load. The module shares one `Arc<Sequence>` per file between every `Timeline` naming it.
//! Entity names stay strings here; [`crate::bind`] turns them into entities for one world.

use crate::codes;
use engine_core::Diagnostic;
use engine_core::tween::Easing;
use serde::Deserialize;
use serde_json::Value;
use std::path::Path;

/// The `format` value of a timeline file.
pub const FORMAT: &str = "sproutyard.timeline";
/// The file name ending `project_validate` looks for.
pub const EXT: &str = ".timeline.json";
/// Largest file read, in bytes: a long cutscene is tens of KB.
const MAX_BYTES: u64 = 512 * 1024;
/// Longest timeline, in seconds (an hour).
pub const MAX_LENGTH: f32 = 3600.0;
/// Most tracks in one file.
pub const MAX_TRACKS: usize = 256;
/// Most keys in one track.
pub const MAX_KEYS: usize = 4096;

/// A checked timeline: its length and tracks in file order.
#[derive(Debug, Clone, PartialEq)]
pub struct Sequence {
    /// Seconds.
    pub length: f32,
    pub tracks: Vec<Track>,
}

/// One track: the entity it works on (by scene name; empty where the kind has none) and what
/// it does.
#[derive(Debug, Clone, PartialEq)]
pub struct Track {
    pub target: String,
    pub what: What,
}

/// What a track does. Keyed kinds hold keys sorted by `at` (seconds from the start).
#[derive(Debug, Clone, PartialEq)]
pub enum What {
    /// Plays clips on the target's `Animator`, cross-fading from the key before.
    Clip(Vec<ClipKey>),
    /// Moves the target along a path entity's `Path` from `start` to `end`.
    Path(PathMove),
    /// Eases one number field of a component on the target.
    Tween(FieldTween),
    /// Switches the target on and off (`Inactive`).
    Active(Vec<ActiveKey>),
    /// Places the target camera at shot entities, cutting or blending between them.
    Camera(Vec<CameraKey>),
    /// Starts one-shot sounds.
    Sound(Vec<SoundKey>),
    /// Logs `timeline_event` events that scripts listen for.
    Event(Vec<EventKey>),
    /// Shows text in the target's `UiText`.
    Caption(Vec<CaptionKey>),
}

#[derive(Debug, Clone, PartialEq)]
pub struct ClipKey {
    pub at: f32,
    pub clip: String,
    /// Seconds the cross-fade from the clip before takes (0: a cut).
    pub fade: f32,
    pub speed: f32,
    pub looping: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct PathMove {
    /// The entity with the `Path`.
    pub path: String,
    pub start: f32,
    pub end: f32,
    /// Path units from the path's start at `start` and at `end`.
    pub from: f32,
    pub to: f32,
    pub ease: Easing,
    /// Turn the target to face along the path.
    pub face: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct FieldTween {
    /// Component name, a dot, then a field path to an `f32` (as `Tweens` writes them).
    pub field: String,
    pub start: f32,
    pub end: f32,
    pub from: f32,
    pub to: f32,
    pub ease: Easing,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ActiveKey {
    pub at: f32,
    pub on: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct CameraKey {
    pub at: f32,
    /// The entity whose place (and `Camera` lens, if it has one) the camera takes.
    pub shot: String,
    /// Seconds the move from the shot before takes (0: a cut).
    pub blend: f32,
    pub ease: Easing,
}

#[derive(Debug, Clone, PartialEq)]
pub struct SoundKey {
    pub at: f32,
    /// A file, `builtin:` or `bank:` name.
    pub sound: String,
    /// The entity the sound plays from and follows; empty: at the listener.
    pub target: String,
    pub volume: f32,
}

#[derive(Debug, Clone, PartialEq)]
pub struct EventKey {
    pub at: f32,
    pub name: String,
    /// Any JSON, passed on as the event's `data`.
    pub data: Value,
}

#[derive(Debug, Clone, PartialEq)]
pub struct CaptionKey {
    pub at: f32,
    pub text: String,
    /// Seconds the text stays (`for` in the file).
    pub seconds: f32,
}

impl What {
    /// The kind name as written in the file.
    pub fn kind(&self) -> &'static str {
        match self {
            What::Clip(_) => "clip",
            What::Path(_) => "path",
            What::Tween(_) => "tween",
            What::Active(_) => "active",
            What::Camera(_) => "camera",
            What::Sound(_) => "sound",
            What::Event(_) => "event",
            What::Caption(_) => "caption",
        }
    }

    /// Kinds that fire once when play passes a key, rather than set a state from the time.
    pub fn one_shot(&self) -> bool {
        matches!(self, What::Sound(_) | What::Event(_))
    }

    /// Seconds during which a state track writes: from its first key (or `start`) to the end
    /// of the timeline (or `end`). `None` for one-shot kinds and empty tracks.
    pub fn span(&self, length: f32) -> Option<(f32, f32)> {
        let first = |at: Option<f32>| at.map(|a| (a, length));
        match self {
            What::Clip(k) => first(k.first().map(|k| k.at)),
            What::Active(k) => first(k.first().map(|k| k.at)),
            What::Camera(k) => first(k.first().map(|k| k.at)),
            What::Caption(k) => first(k.first().map(|k| k.at)),
            What::Path(p) => Some((p.start, p.end)),
            What::Tween(t) => Some((t.start, t.end)),
            What::Sound(_) | What::Event(_) => None,
        }
    }

    /// Number of keys (1 for a ranged kind).
    pub fn keys(&self) -> usize {
        match self {
            What::Clip(k) => k.len(),
            What::Active(k) => k.len(),
            What::Camera(k) => k.len(),
            What::Caption(k) => k.len(),
            What::Sound(k) => k.len(),
            What::Event(k) => k.len(),
            What::Path(_) | What::Tween(_) => 1,
        }
    }
}

// ---- Raw file shapes ----

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct FileTimeline {
    format: String,
    version: u32,
    length: f32,
    #[serde(default)]
    tracks: Vec<Value>,
}

fn one() -> f32 {
    1.0
}
fn yes() -> bool {
    true
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawKeyed<K> {
    #[serde(default)]
    target: String,
    keys: Vec<K>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawClipKey {
    at: f32,
    clip: String,
    #[serde(default)]
    fade: f32,
    #[serde(default = "one")]
    speed: f32,
    #[serde(default = "yes", rename = "loop")]
    looping: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawPath {
    target: String,
    path: String,
    start: f32,
    end: f32,
    #[serde(default)]
    from: f32,
    to: f32,
    #[serde(default)]
    ease: Option<String>,
    #[serde(default)]
    face: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawTween {
    target: String,
    field: String,
    start: f32,
    end: f32,
    from: f32,
    to: f32,
    #[serde(default)]
    ease: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawActiveKey {
    at: f32,
    on: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawCameraKey {
    at: f32,
    shot: String,
    #[serde(default)]
    blend: f32,
    #[serde(default)]
    ease: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawSoundKey {
    at: f32,
    sound: String,
    #[serde(default)]
    target: String,
    #[serde(default = "one")]
    volume: f32,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawEventKey {
    at: f32,
    name: String,
    #[serde(default)]
    data: Value,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawCaptionKey {
    at: f32,
    text: String,
    #[serde(rename = "for")]
    seconds: f32,
}

// ---- Reading and checking ----

/// Reads and checks the timeline file `file` (relative to `dir`). Problems name `file`.
pub fn load(file: &str, dir: &Path) -> Result<Sequence, Vec<Diagnostic>> {
    let path = dir.join(file);
    let file_err = |msg: String| {
        vec![
            Diagnostic::error(codes::FILE, msg)
                .file(file)
                .fix("a timeline is JSON with \"format\": \"sproutyard.timeline\", \"version\": 1, \"length\" and \"tracks\""),
        ]
    };
    let size = engine_host::files::size(&path)
        .map_err(|e| file_err(format!("cannot read timeline `{file}`: {e}")))?;
    if size > MAX_BYTES {
        return Err(file_err(format!(
            "timeline `{file}` is {size} bytes, over the {MAX_BYTES} byte limit"
        )));
    }
    let text = engine_host::files::read_to_string(&path)
        .map_err(|e| file_err(format!("cannot read timeline `{file}`: {e}")))?;
    parse(&text).map_err(|errs| errs.into_iter().map(|d| d.file(file)).collect())
}

/// Parses and checks timeline text. Diagnostics carry a JSON pointer to the bad value.
pub fn parse(text: &str) -> Result<Sequence, Vec<Diagnostic>> {
    let raw: FileTimeline = serde_json::from_str(text).map_err(|e| {
        vec![
            Diagnostic::error(codes::FILE, format!("not a valid timeline: {e}"))
                .at(Some(e.line()), Some(e.column())),
        ]
    })?;
    if raw.format != FORMAT || raw.version != 1 {
        return Err(vec![
            Diagnostic::error(
                codes::FILE,
                format!(
                    "format `{}` version {} is not `{FORMAT}` version 1",
                    raw.format, raw.version
                ),
            )
            .pointer("/format"),
        ]);
    }
    let mut errors = Vec::new();
    if !(raw.length > 0.0 && raw.length <= MAX_LENGTH) {
        errors.push(bad(
            "/length".into(),
            format!(
                "`length` {} must be more than 0 and at most {MAX_LENGTH} seconds",
                raw.length
            ),
        ));
    }
    if raw.tracks.len() > MAX_TRACKS {
        errors.push(bad(
            "/tracks".into(),
            format!("{} tracks, more than the {MAX_TRACKS} allowed", raw.tracks.len()),
        ));
    }
    let length = raw.length;
    let mut tracks = Vec::new();
    for (i, value) in raw.tracks.into_iter().enumerate().take(MAX_TRACKS) {
        match track(i, value, length) {
            Ok(t) => tracks.push(t),
            Err(mut e) => errors.append(&mut e),
        }
    }
    if errors.is_empty() {
        Ok(Sequence { length, tracks })
    } else {
        Err(errors)
    }
}

fn bad(pointer: String, msg: String) -> Diagnostic {
    Diagnostic::error(codes::TRACK, msg).pointer(pointer)
}

/// Reads one raw value as `T`, naming the track on failure.
fn shape<T: for<'de> Deserialize<'de>>(i: usize, kind: &str, value: Value) -> Result<T, Vec<Diagnostic>> {
    serde_json::from_value(value).map_err(|e| {
        vec![
            bad(format!("/tracks/{i}"), format!("{kind} track: {e}"))
                .fix("page timeline.md of skill sproutyard-animate-model lists each kind's fields"),
        ]
    })
}

fn track(i: usize, value: Value, length: f32) -> Result<Track, Vec<Diagnostic>> {
    let Value::Object(mut obj) = value else {
        return Err(vec![bad(
            format!("/tracks/{i}"),
            "a track is an object with `kind`".into(),
        )]);
    };
    let kind = match obj.remove("kind") {
        Some(Value::String(k)) => k,
        _ => {
            return Err(vec![
                bad(
                    format!("/tracks/{i}/kind"),
                    "`kind` is missing or not a string".into(),
                )
                .fix("one of clip, path, tween, active, camera, sound, event, caption"),
            ]);
        }
    };
    let value = Value::Object(obj);
    let mut errors = Vec::new();
    let mut check = Checks {
        i,
        length,
        errors: &mut errors,
    };
    let (target, what) = match kind.as_str() {
        "clip" => {
            let raw: RawKeyed<RawClipKey> = shape(i, &kind, value)?;
            check.keys(raw.keys.iter().map(|k| k.at), raw.keys.len());
            let mut keys = Vec::with_capacity(raw.keys.len());
            for (j, k) in raw.keys.into_iter().enumerate() {
                check.text(&format!("keys/{j}/clip"), &k.clip);
                check.at_least(&format!("keys/{j}/fade"), k.fade, 0.0);
                check.finite(&format!("keys/{j}/speed"), k.speed);
                keys.push(ClipKey {
                    at: k.at,
                    clip: k.clip,
                    fade: k.fade,
                    speed: k.speed,
                    looping: k.looping,
                });
            }
            check.text("target", &raw.target);
            (raw.target, What::Clip(keys))
        }
        "path" => {
            let raw: RawPath = shape(i, &kind, value)?;
            check.text("target", &raw.target);
            check.text("path", &raw.path);
            check.range(raw.start, raw.end);
            check.finite("from", raw.from);
            check.finite("to", raw.to);
            let ease = check.ease("ease", raw.ease.as_deref());
            (
                raw.target,
                What::Path(PathMove {
                    path: raw.path,
                    start: raw.start,
                    end: raw.end,
                    from: raw.from,
                    to: raw.to,
                    ease,
                    face: raw.face,
                }),
            )
        }
        "tween" => {
            let raw: RawTween = shape(i, &kind, value)?;
            check.text("target", &raw.target);
            if !matches!(raw.field.split_once('.'), Some((c, f)) if !c.is_empty() && !f.is_empty()) {
                check.fail(
                    "field",
                    format!(
                        "`field` `{}` must be a component name, a dot and a field, like `Tint.a`",
                        raw.field
                    ),
                );
            }
            check.range(raw.start, raw.end);
            check.finite("from", raw.from);
            check.finite("to", raw.to);
            let ease = check.ease("ease", raw.ease.as_deref());
            (
                raw.target,
                What::Tween(FieldTween {
                    field: raw.field,
                    start: raw.start,
                    end: raw.end,
                    from: raw.from,
                    to: raw.to,
                    ease,
                }),
            )
        }
        "active" => {
            let raw: RawKeyed<RawActiveKey> = shape(i, &kind, value)?;
            check.text("target", &raw.target);
            check.keys(raw.keys.iter().map(|k| k.at), raw.keys.len());
            let keys = raw
                .keys
                .into_iter()
                .map(|k| ActiveKey { at: k.at, on: k.on })
                .collect();
            (raw.target, What::Active(keys))
        }
        "camera" => {
            let raw: RawKeyed<RawCameraKey> = shape(i, &kind, value)?;
            check.text("target", &raw.target);
            check.keys(raw.keys.iter().map(|k| k.at), raw.keys.len());
            let mut keys = Vec::with_capacity(raw.keys.len());
            for (j, k) in raw.keys.into_iter().enumerate() {
                check.text(&format!("keys/{j}/shot"), &k.shot);
                check.at_least(&format!("keys/{j}/blend"), k.blend, 0.0);
                let ease = check.ease(&format!("keys/{j}/ease"), k.ease.as_deref());
                keys.push(CameraKey {
                    at: k.at,
                    shot: k.shot,
                    blend: k.blend,
                    ease,
                });
            }
            (raw.target, What::Camera(keys))
        }
        "sound" => {
            let raw: RawKeyed<RawSoundKey> = shape(i, &kind, value)?;
            if !raw.target.is_empty() {
                check.fail(
                    "target",
                    "a sound track has no `target`; give each key its own".into(),
                );
            }
            check.keys(raw.keys.iter().map(|k| k.at), raw.keys.len());
            let mut keys = Vec::with_capacity(raw.keys.len());
            for (j, k) in raw.keys.into_iter().enumerate() {
                check.text(&format!("keys/{j}/sound"), &k.sound);
                check.at_least(&format!("keys/{j}/volume"), k.volume, 0.0);
                keys.push(SoundKey {
                    at: k.at,
                    sound: k.sound,
                    target: k.target,
                    volume: k.volume,
                });
            }
            (String::new(), What::Sound(keys))
        }
        "event" => {
            let raw: RawKeyed<RawEventKey> = shape(i, &kind, value)?;
            if !raw.target.is_empty() {
                check.fail("target", "an event track has no `target`".into());
            }
            check.keys(raw.keys.iter().map(|k| k.at), raw.keys.len());
            let mut keys = Vec::with_capacity(raw.keys.len());
            for (j, k) in raw.keys.into_iter().enumerate() {
                check.text(&format!("keys/{j}/name"), &k.name);
                keys.push(EventKey {
                    at: k.at,
                    name: k.name,
                    data: k.data,
                });
            }
            (String::new(), What::Event(keys))
        }
        "caption" => {
            let raw: RawKeyed<RawCaptionKey> = shape(i, &kind, value)?;
            check.text("target", &raw.target);
            check.keys(raw.keys.iter().map(|k| k.at), raw.keys.len());
            for (j, k) in raw.keys.iter().enumerate() {
                if !(k.seconds > 0.0 && k.seconds.is_finite()) {
                    check.fail(
                        &format!("keys/{j}/for"),
                        format!("`for` {} must be more than 0 seconds", k.seconds),
                    );
                }
            }
            let keys = raw
                .keys
                .into_iter()
                .map(|k| CaptionKey {
                    at: k.at,
                    text: k.text,
                    seconds: k.seconds,
                })
                .collect();
            (raw.target, What::Caption(keys))
        }
        other => {
            return Err(vec![
                bad(
                    format!("/tracks/{i}/kind"),
                    format!("unknown track kind `{other}`"),
                )
                .fix("one of clip, path, tween, active, camera, sound, event, caption"),
            ]);
        }
    };
    if errors.is_empty() {
        Ok(Track { target, what })
    } else {
        Err(errors)
    }
}

/// The checks of one track, collecting diagnostics that point into it.
struct Checks<'a> {
    i: usize,
    length: f32,
    errors: &'a mut Vec<Diagnostic>,
}

impl Checks<'_> {
    fn fail(&mut self, rel: &str, msg: String) {
        self.errors.push(bad(format!("/tracks/{}/{rel}", self.i), msg));
    }

    fn text(&mut self, rel: &str, s: &str) {
        if s.is_empty() {
            self.fail(
                rel,
                format!("`{}` is empty", rel.rsplit('/').next().unwrap_or(rel)),
            );
        }
    }

    fn finite(&mut self, rel: &str, v: f32) {
        if !v.is_finite() {
            self.fail(rel, format!("`{rel}` must be a finite number"));
        }
    }

    fn at_least(&mut self, rel: &str, v: f32, min: f32) {
        if !(v.is_finite() && v >= min) {
            self.fail(
                rel,
                format!(
                    "`{}` {v} must be at least {min}",
                    rel.rsplit('/').next().unwrap_or(rel)
                ),
            );
        }
    }

    /// Key times: within the timeline, in order, at most [`MAX_KEYS`], at least one.
    fn keys(&mut self, times: impl Iterator<Item = f32>, count: usize) {
        if count == 0 {
            self.fail("keys", "`keys` is empty".into());
        }
        if count > MAX_KEYS {
            self.fail("keys", format!("{count} keys, more than the {MAX_KEYS} allowed"));
            return;
        }
        let mut last = 0.0_f32;
        for (j, at) in times.enumerate() {
            if !(at >= 0.0 && at <= self.length) {
                self.fail(
                    &format!("keys/{j}/at"),
                    format!("`at` {at} is outside the timeline (0 to {} s)", self.length),
                );
            } else if at < last {
                self.fail(
                    &format!("keys/{j}/at"),
                    format!("`at` {at} comes before the key above it ({last}); list keys in time order"),
                );
            }
            last = last.max(at);
        }
    }

    /// `start` and `end` of a ranged track.
    fn range(&mut self, start: f32, end: f32) {
        if !(start >= 0.0 && end >= start && end <= self.length) {
            self.fail(
                "start",
                format!(
                    "`start` {start} and `end` {end} must satisfy 0 <= start <= end <= length ({})",
                    self.length
                ),
            );
        }
    }

    fn ease(&mut self, rel: &str, name: Option<&str>) -> Easing {
        match name {
            None => Easing::Linear,
            Some(n) => Easing::from_name(n).unwrap_or_else(|| {
                let names: Vec<&str> = Easing::ALL.iter().map(|e| e.name()).collect();
                self.errors.push(
                    bad(
                        format!("/tracks/{}/{rel}", self.i),
                        format!("unknown easing `{n}`"),
                    )
                    .fix(format!("one of {}", names.join(", "))),
                );
                Easing::Linear
            }),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const GOOD: &str = r#"{
        "format": "sproutyard.timeline", "version": 1, "length": 10,
        "tracks": [
            {"kind": "clip", "target": "hero", "keys": [{"at": 0, "clip": "idle"}, {"at": 2, "clip": "walk", "fade": 0.5}]},
            {"kind": "path", "target": "hero", "path": "road", "start": 2, "end": 6, "to": 12, "ease": "QuadInOut", "face": true},
            {"kind": "tween", "target": "door", "field": "Transform.translation.y", "start": 6, "end": 7, "from": 0, "to": 3},
            {"kind": "active", "target": "boss", "keys": [{"at": 0, "on": false}, {"at": 8, "on": true}]},
            {"kind": "camera", "target": "cam", "keys": [{"at": 0, "shot": "wide"}, {"at": 5, "shot": "close", "blend": 1, "ease": "CubicInOut"}]},
            {"kind": "sound", "keys": [{"at": 6, "sound": "builtin:beep", "target": "door"}]},
            {"kind": "event", "keys": [{"at": 7, "name": "door_open", "data": {"door": 1}}]},
            {"kind": "caption", "target": "subs", "keys": [{"at": 1, "text": "Hello", "for": 2}]}
        ]
    }"#;

    #[test]
    fn a_full_file_parses_with_defaults() {
        let s = parse(GOOD).unwrap();
        assert_eq!(s.length, 10.0);
        assert_eq!(s.tracks.len(), 8);
        let What::Clip(k) = &s.tracks[0].what else {
            panic!()
        };
        assert_eq!((k[0].speed, k[0].looping, k[0].fade), (1.0, true, 0.0));
        let What::Path(p) = &s.tracks[1].what else {
            panic!()
        };
        assert_eq!((p.from, p.ease), (0.0, Easing::QuadInOut));
        assert_eq!(s.tracks[3].what.span(10.0), Some((0.0, 10.0)));
        assert_eq!(s.tracks[1].what.span(10.0), Some((2.0, 6.0)));
        assert!(s.tracks[5].what.one_shot());
        let What::Sound(k) = &s.tracks[5].what else {
            panic!()
        };
        assert_eq!(k[0].volume, 1.0);
    }

    #[test]
    fn bad_values_are_refused_with_pointers() {
        let text = r#"{
            "format": "sproutyard.timeline", "version": 1, "length": 5,
            "tracks": [
                {"kind": "clip", "target": "a", "keys": [{"at": 3, "clip": "x"}, {"at": 1, "clip": ""}]},
                {"kind": "path", "target": "a", "path": "p", "start": 4, "end": 9, "to": 1},
                {"kind": "camera", "target": "c", "keys": [{"at": 0, "shot": "s", "ease": "Wobbly"}]},
                {"kind": "dance", "target": "a"},
                {"kind": "caption", "target": "t", "keys": [{"at": 0, "text": "", "for": 0}]},
                {"kind": "clip", "target": "a", "keys": [{"at": 0, "clip": "x", "spead": 2}]}
            ]
        }"#;
        let errs = parse(text).unwrap_err();
        let pointers: Vec<&str> = errs.iter().filter_map(|d| d.pointer.as_deref()).collect();
        assert_eq!(
            pointers,
            [
                "/tracks/0/keys/1/at",
                "/tracks/0/keys/1/clip",
                "/tracks/1/start",
                "/tracks/2/keys/0/ease",
                "/tracks/3/kind",
                "/tracks/4/keys/0/for",
                "/tracks/5",
            ]
        );
        assert!(errs.iter().all(|d| d.code == codes::TRACK));
    }

    #[test]
    fn wrong_format_and_length_are_refused() {
        let e = parse(r#"{"format": "x", "version": 1, "length": 1}"#).unwrap_err();
        assert_eq!(e[0].code, codes::FILE);
        let e = parse(r#"{"format": "sproutyard.timeline", "version": 1, "length": 0}"#).unwrap_err();
        assert_eq!(e[0].pointer.as_deref(), Some("/length"));
    }
}
