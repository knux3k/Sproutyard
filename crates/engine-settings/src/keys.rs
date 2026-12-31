//! The keys a settings file may hold (decision 0610): the engine's built-in keys and the keys a
//! game declares in its `marionette.json` under `"settings"`. Each key has a kind, a default
//! and, for numbers, a range; a value outside them is never used.

use crate::codes;
use engine_core::{Diagnostic, Errors};
use serde_json::Value;

/// Longest text value (a language tag, a window size).
pub const MAX_TEXT: usize = 64;
/// Most keys a game may declare.
pub const MAX_GAME_KEYS: usize = 64;
/// Game keys start with this, so a later built-in key never takes a game's name.
pub const GAME_PREFIX: &str = "game.";
/// Volume keys: `volume.<bus>` for any bus of the game's `AudioMix` (0 to 1).
pub const VOLUME_PREFIX: &str = "volume.";

/// What values a key takes.
#[derive(Debug, Clone, PartialEq)]
pub enum Kind {
    Bool,
    /// A number from `min` to `max`.
    Number {
        min: f64,
        max: f64,
    },
    /// One of these words.
    Choice(Vec<String>),
    /// Text up to [`MAX_TEXT`] bytes.
    Text,
    /// `WIDTHxHEIGHT` (each 1 to 8192) or empty for the game's own size.
    Size,
    /// A list of up to [`MAX_NAMES`] different names (letters, digits, `_`, `-`, `.`), order
    /// kept: the enabled mods (decision 0619).
    Names,
}

/// Most names a [`Kind::Names`] value holds.
pub const MAX_NAMES: usize = 32;

/// True for a name a [`Kind::Names`] list may hold.
fn list_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= MAX_TEXT
        && !name.starts_with('.')
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "_-.".contains(c))
}

/// One key: name, kind and default.
#[derive(Debug, Clone, PartialEq)]
pub struct Key {
    pub name: String,
    pub kind: Kind,
    pub default: Value,
}

impl Key {
    fn new(name: &str, kind: Kind, default: Value) -> Self {
        Self {
            name: name.to_string(),
            kind,
            default,
        }
    }

    /// `value` if this key takes it (a number is clamped to nothing: out of range is refused).
    pub fn check(&self, value: &Value) -> Result<Value, String> {
        match (&self.kind, value) {
            (Kind::Bool, Value::Bool(_)) => Ok(value.clone()),
            (Kind::Number { min, max }, Value::Number(n)) => match n.as_f64() {
                Some(x) if x >= *min && x <= *max => Ok(value.clone()),
                _ => Err(format!("{n} is outside {min} to {max}")),
            },
            (Kind::Choice(words), Value::String(s)) if words.contains(s) => Ok(value.clone()),
            (Kind::Choice(words), _) => Err(format!("{value} is not one of {}", words.join(", "))),
            (Kind::Text, Value::String(s)) if s.len() <= MAX_TEXT => Ok(value.clone()),
            (Kind::Size, Value::String(s)) if s.is_empty() || size(s).is_some() => Ok(value.clone()),
            (Kind::Size, _) => Err(format!("{value} is not WIDTHxHEIGHT (1 to 8192 each) or empty")),
            (Kind::Names, Value::Array(list)) => {
                if list.len() > MAX_NAMES {
                    return Err(format!("{} names; at most {MAX_NAMES}", list.len()));
                }
                for (i, v) in list.iter().enumerate() {
                    match v.as_str() {
                        Some(n) if list_name(n) => {
                            if list[..i].contains(v) {
                                return Err(format!("`{n}` is listed twice"));
                            }
                        }
                        _ => return Err(format!("{v} is not a name (letters, digits, `_`, `-`, `.`)")),
                    }
                }
                Ok(value.clone())
            }
            _ => Err(format!("{value} is not a {}", self.kind_name())),
        }
    }

    /// Reads a request's text as this key's kind (`0.5`, `true`, `low`).
    pub fn parse(&self, text: &str) -> Result<Value, String> {
        let text = text.trim();
        let v = match &self.kind {
            Kind::Bool => match text {
                "true" | "on" | "1" => Value::Bool(true),
                "false" | "off" | "0" => Value::Bool(false),
                _ => return Err(format!("`{text}` is not true or false")),
            },
            Kind::Number { .. } => text
                .parse::<f64>()
                .ok()
                .and_then(serde_json::Number::from_f64)
                .map(Value::Number)
                .ok_or_else(|| format!("`{text}` is not a number"))?,
            Kind::Choice(_) | Kind::Text | Kind::Size => Value::String(text.to_string()),
            // `a, b`: names separated by commas; empty: none.
            Kind::Names => Value::Array(
                text.split(',')
                    .map(str::trim)
                    .filter(|n| !n.is_empty())
                    .map(|n| Value::String(n.to_string()))
                    .collect(),
            ),
        };
        self.check(&v)
    }

    /// The value as one number, as the answer event carries it: a number itself, a switch 0 or
    /// 1, a choice its place in the list, a list of names its length, text 0.
    pub fn number(&self, value: &Value) -> f32 {
        match (&self.kind, value) {
            (Kind::Bool, Value::Bool(b)) => f32::from(u8::from(*b)),
            (Kind::Number { .. }, Value::Number(n)) => n.as_f64().unwrap_or(0.0) as f32,
            (Kind::Choice(words), Value::String(s)) => words.iter().position(|w| w == s).unwrap_or(0) as f32,
            (Kind::Names, Value::Array(list)) => list.len() as f32,
            _ => 0.0,
        }
    }

    /// The value as `{setting:<key>}` draws it.
    pub fn label(value: &Value) -> String {
        match value {
            Value::String(s) => s.clone(),
            Value::Bool(true) => "on".into(),
            Value::Bool(false) => "off".into(),
            Value::Array(list) => list
                .iter()
                .map(|v| v.as_str().map_or_else(|| v.to_string(), str::to_string))
                .collect::<Vec<_>>()
                .join(", "),
            Value::Number(n) => match n.as_f64() {
                // Two decimals at most, without trailing zeros: 0.5, 90, 1.25.
                Some(x) => {
                    let t = format!("{x:.2}");
                    t.trim_end_matches('0').trim_end_matches('.').to_string()
                }
                None => n.to_string(),
            },
            other => other.to_string(),
        }
    }

    fn kind_name(&self) -> &'static str {
        match self.kind {
            Kind::Bool => "true or false",
            Kind::Number { .. } => "number",
            Kind::Choice(_) => "choice",
            Kind::Text => "text",
            Kind::Size => "size",
            Kind::Names => "list of names",
        }
    }
}

/// `WIDTHxHEIGHT` with each side 1 to 8192.
pub fn size(text: &str) -> Option<(u32, u32)> {
    let (w, h) = text.split_once(['x', 'X'])?;
    let (w, h) = (w.trim().parse::<u32>().ok()?, h.trim().parse::<u32>().ok()?);
    ((1..=8192).contains(&w) && (1..=8192).contains(&h)).then_some((w, h))
}

fn words(list: &[&str]) -> Kind {
    Kind::Choice(list.iter().map(|w| (*w).to_string()).collect())
}

/// The engine's own keys, in a fixed order. `volume.<bus>` keys other than these four are
/// made on demand for the game's own buses.
pub fn builtin() -> Vec<Key> {
    let num = |min, max| Kind::Number { min, max };
    let s = |t: &str| Value::String(t.to_string());
    let one = || Value::from(1.0);
    let mut keys = vec![
        Key::new("window.mode", words(&["windowed", "fullscreen"]), s("windowed")),
        Key::new("window.size", Kind::Size, s("")),
        Key::new("sync", words(&["vsync", "mailbox", "immediate"]), s("vsync")),
        Key::new("frame_cap", num(0.0, 1000.0), Value::from(0)),
        // Automatic render scale (decision 0421): between `min` and `max` times the scale the
        // game and `render_scale` give, to hold `fps` (0: the frame cap, else the display).
        Key::new("auto_scale", Kind::Bool, Value::Bool(false)),
        Key::new("auto_scale.min", num(0.5, 1.0), Value::from(0.6)),
        Key::new("auto_scale.max", num(1.0, 2.0), one()),
        Key::new("auto_scale.fps", num(0.0, 1000.0), Value::from(0)),
        Key::new("quality", words(&engine_core::quality::PRESETS), s("high")),
        // Set once the first-run hardware check has picked `quality` (decision 0622).
        Key::new("hardware.checked", Kind::Bool, Value::Bool(false)),
        Key::new("render_scale", num(0.5, 2.0), one()),
        Key::new("brightness", num(0.5, 2.0), one()),
        Key::new(
            "ui_scale",
            num(
                f64::from(engine_core::ui::UiPlayerScale::MIN),
                f64::from(engine_core::ui::UiPlayerScale::MAX),
            ),
            one(),
        ),
        Key::new("language", Kind::Text, s("")),
        Key::new("a11y.subtitles", Kind::Bool, Value::Bool(false)),
        Key::new("a11y.reduce_motion", Kind::Bool, Value::Bool(false)),
        // Captions for sounds (decision 0687): on or off, the text scale and the opacity of
        // the panel behind the text.
        Key::new("a11y.captions", Kind::Bool, Value::Bool(false)),
        Key::new(
            "a11y.caption_size",
            num(
                f64::from(engine_core::captions::SIZE.0),
                f64::from(engine_core::captions::SIZE.1),
            ),
            one(),
        ),
        Key::new("a11y.caption_background", num(0.0, 1.0), Value::from(0.6)),
        // Colour filter, high-contrast widgets and shares of shake and flashes (decision 0688).
        Key::new(
            "a11y.color_filter",
            words(&engine_core::access::FILTER_NAMES),
            s("off"),
        ),
        Key::new("a11y.high_contrast", Kind::Bool, Value::Bool(false)),
        Key::new("a11y.shake", num(0.0, 1.0), one()),
        Key::new("a11y.flashes", num(0.0, 1.0), one()),
        // Input options (decision 0689): how devices become actions on this machine. Game
        // speed reaches the game only when it allows it (`GameSpeedSetting`).
        Key::new("input.toggle", Kind::Text, s("")),
        Key::new("input.press_for_hold", Kind::Bool, Value::Bool(false)),
        Key::new("input.dead_zone", num(0.0, 0.9), Value::from(0)),
        Key::new("input.sensitivity", num(0.25, 4.0), one()),
        Key::new("input.swap_sticks", Kind::Bool, Value::Bool(false)),
        Key::new(
            "input.one_hand",
            words(&engine_input::options::OneHand::NAMES),
            s("off"),
        ),
        Key::new("game_speed", num(0.25, 2.0), one()),
        // Panning, or sound round the head (decision 0508): auto = round the head in a headset.
        Key::new("audio.direction", words(&["auto", "pan", "head"]), s("auto")),
        // The sound device's buffer in frames (decision 0502): small answers sooner, large
        // survives a busy machine; read when the sound player opens.
        Key::new(
            "audio.buffer",
            words(&["auto", "64", "128", "256", "512", "1024", "2048"]),
            s("auto"),
        ),
        // Whether the player lets the game know where they look (decision 0990); off until they
        // say so. Read every headset frame, so switching it off ends it at once.
        Key::new("xr.eye_gaze", Kind::Bool, Value::Bool(false)),
        // The enabled mods in load order, last on top (decision 0619); read when the game
        // starts.
        Key::new("mods", Kind::Names, Value::Array(Vec::new())),
    ];
    for bus in ["master", "music", "effects", "voice"] {
        keys.push(volume(bus));
    }
    keys
}

/// The key `volume.<bus>`.
pub fn volume(bus: &str) -> Key {
    Key::new(
        &format!("{VOLUME_PREFIX}{bus}"),
        Kind::Number { min: 0.0, max: 1.0 },
        Value::from(1.0),
    )
}

/// True for a bus name a `volume.` key may carry.
fn bus_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 32
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
}

/// Finds `name` among `keys`, or makes the volume key of a game bus.
pub fn find(keys: &[Key], name: &str) -> Option<Key> {
    if let Some(k) = keys.iter().find(|k| k.name == name) {
        return Some(k.clone());
    }
    name.strip_prefix(VOLUME_PREFIX)
        .filter(|b| bus_name(b))
        .map(volume)
}

fn game_error(name: &str, message: String) -> Errors {
    Diagnostic::error(codes::GAME_KEY, format!("game setting `{name}`: {message}"))
        .file("marionette.json")
        .fix(
            "declare it under \"settings\" as {\"type\": \"number\", \"default\": 1, \"min\": 0, \"max\": 2} \
             (types number, bool, choice with \"choices\", text); names start with `game.`",
        )
        .into()
}

/// The keys a game declares: `marionette.json`'s `"settings"` object (absent: none).
pub fn game_keys(project: &Value) -> Result<Vec<Key>, Errors> {
    let Some(decl) = project.get("settings") else {
        return Ok(Vec::new());
    };
    let Some(decl) = decl.as_object() else {
        return Err(game_error("settings", "must be an object of keys".into()));
    };
    if decl.len() > MAX_GAME_KEYS {
        return Err(game_error(
            "settings",
            format!("{} keys; at most {MAX_GAME_KEYS}", decl.len()),
        ));
    }
    let mut keys = Vec::with_capacity(decl.len());
    for (name, d) in decl {
        let rest = name.strip_prefix(GAME_PREFIX).unwrap_or_default();
        if rest.is_empty()
            || !rest
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || "_-.".contains(c))
        {
            return Err(game_error(
                name,
                "the name must be `game.` and letters, digits, `_`, `-` or `.`".into(),
            ));
        }
        let kind = match d["type"].as_str() {
            Some("bool") => Kind::Bool,
            Some("number") => match (d["min"].as_f64(), d["max"].as_f64()) {
                (Some(min), Some(max)) if min <= max => Kind::Number { min, max },
                _ => return Err(game_error(name, "a number needs `min` and `max`".into())),
            },
            Some("choice") => {
                let list: Vec<String> = d["choices"]
                    .as_array()
                    .map(|a| a.iter().filter_map(|w| w.as_str().map(str::to_string)).collect())
                    .unwrap_or_default();
                if list.is_empty() {
                    return Err(game_error(
                        name,
                        "a choice needs a `choices` list of words".into(),
                    ));
                }
                Kind::Choice(list)
            }
            Some("text") => Kind::Text,
            _ => {
                return Err(game_error(
                    name,
                    "`type` must be number, bool, choice or text".into(),
                ));
            }
        };
        let key = Key::new(name, kind, Value::Null);
        let default = key
            .check(&d["default"])
            .map_err(|m| game_error(name, format!("default: {m}")))?;
        keys.push(Key { default, ..key });
    }
    Ok(keys)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn values_are_checked_and_parsed_by_kind() {
        let keys = builtin();
        let q = find(&keys, "quality").unwrap();
        assert_eq!(q.parse("low").unwrap(), json!("low"));
        assert!(q.parse("ultra").is_err());
        assert_eq!(q.number(&json!("medium")), 1.0);
        let v = find(&keys, "volume.music").unwrap();
        assert_eq!(v.parse("0.5").unwrap(), json!(0.5));
        assert!(v.parse("1.5").is_err());
        assert!(find(&keys, "volume.ambience").is_some(), "a game bus");
        assert!(find(&keys, "volume.").is_none());
        assert!(find(&keys, "nope").is_none());
        let size = find(&keys, "window.size").unwrap();
        assert!(size.check(&json!("1920x1080")).is_ok() && size.check(&json!("")).is_ok());
        assert!(size.check(&json!("0x5")).is_err());
        assert_eq!(Key::label(&json!(0.5)), "0.5");
        assert_eq!(Key::label(&json!(90.0)), "90");
        assert_eq!(Key::label(&json!(true)), "on");
        let mods = find(&keys, "mods").unwrap();
        assert_eq!(
            mods.parse("night-garden, b").unwrap(),
            json!(["night-garden", "b"])
        );
        assert_eq!(mods.parse("").unwrap(), json!([]));
        assert!(mods.check(&json!(["a", "a"])).is_err());
        assert!(mods.check(&json!(["../x"])).is_err());
        assert!(mods.check(&json!("a")).is_err());
        assert_eq!(mods.number(&json!(["a", "b"])), 2.0);
        assert_eq!(Key::label(&json!(["a", "b"])), "a, b");
    }

    #[test]
    fn games_declare_their_own_keys() {
        let keys = game_keys(&json!({ "settings": {
            "game.fov": { "type": "number", "default": 90, "min": 60, "max": 110 },
            "game.hud": { "type": "choice", "choices": ["full", "small"], "default": "full" }
        }}))
        .unwrap();
        assert_eq!(keys.len(), 2);
        assert_eq!(keys[0].default, json!(90));
        for bad in [
            json!({ "settings": { "fov": { "type": "bool", "default": true } } }),
            json!({ "settings": { "game.fov": { "type": "number", "default": 200, "min": 60, "max": 110 } } }),
            json!({ "settings": { "game.x": { "type": "color" } } }),
        ] {
            let e = game_keys(&bad).unwrap_err();
            assert_eq!(e.0[0].code, codes::GAME_KEY, "{bad}");
        }
        assert!(game_keys(&json!({})).unwrap().is_empty());
    }
}
