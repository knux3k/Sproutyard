//! A player's own bindings (decision 0510): the `marionette.input-bindings` file, laid over
//! the shipped action map, the conflict rules of a rebind, resets and the prompt labels that
//! `{bind:<action>}` draws.
//!
//! Everything here works on plain values (`ActionMap`, `BindingsFile`) and never touches a
//! world, so the window host, a headless run and the operations share it unchanged.

use crate::{ActionDef, ActionMap, Binding, codes};
use engine_core::{Diagnostic, Errors, Result};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::Path;

pub const FORMAT: &str = "marionette.input-bindings";

/// File name of the player's bindings in a packaged game's data folder.
pub const FILE_NAME: &str = "input-bindings.json";

/// The player's file: per action, the binding list that replaces the shipped one.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct BindingsFile {
    pub format: String,
    pub version: u32,
    pub actions: BTreeMap<String, ActionDef>,
}

impl Default for BindingsFile {
    fn default() -> Self {
        Self {
            format: FORMAT.into(),
            version: 1,
            actions: BTreeMap::new(),
        }
    }
}

impl BindingsFile {
    /// Canonical text: one action per line, in name order, so the file diffs well.
    pub fn to_text(&self) -> String {
        let mut out = format!(
            "{{\n  \"format\": \"{}\",\n  \"version\": {},\n  \"actions\": {{\n",
            self.format, self.version
        );
        let n = self.actions.len();
        for (i, (name, def)) in self.actions.iter().enumerate() {
            let key = serde_json::to_string(name).unwrap_or_default();
            let body = serde_json::to_string(def).unwrap_or_default();
            out.push_str(&format!(
                "    {key}: {body}{}\n",
                if i + 1 < n { "," } else { "" }
            ));
        }
        out.push_str("  }\n}\n");
        out
    }
}

fn refuse(file: &str, msg: String, fix: &str) -> Errors {
    Diagnostic::error(codes::BINDINGS, msg)
        .file(file)
        .fix(fix.to_string())
        .into()
}

/// Parses and checks a bindings file (`file` is the name shown in errors).
pub fn parse(text: &str, file: &str) -> Result<BindingsFile> {
    let f: BindingsFile = serde_json::from_str(text).map_err(|e| {
        Errors::from(
            Diagnostic::error(codes::BINDINGS, format!("invalid bindings file: {e}"))
                .file(file)
                .at(Some(e.line()), Some(e.column())),
        )
    })?;
    if f.format != FORMAT || f.version != 1 {
        return Err(refuse(
            file,
            "not a version 1 bindings file".into(),
            "set \"format\": \"marionette.input-bindings\", \"version\": 1",
        ));
    }
    for (name, def) in &f.actions {
        for b in &def.bindings {
            crate::check_input(name, &b.input).map_err(|e| e.with_file(file))?;
            for m in &b.modifiers {
                crate::check_input(name, m).map_err(|e| e.with_file(file))?;
            }
        }
    }
    Ok(f)
}

/// Reads a bindings file; a missing file is an empty one (the player changed nothing).
pub fn read(path: &Path, shown: &str) -> Result<BindingsFile> {
    match std::fs::read_to_string(path) {
        Ok(text) => parse(&text, shown),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(BindingsFile::default()),
        Err(e) => Err(refuse(
            shown,
            format!("cannot read {shown}: {e}"),
            "check the path",
        )),
    }
}

/// Writes the file whole, replacing the old one only once the new one is on disk.
pub fn write(path: &Path, shown: &str, file: &BindingsFile) -> Result<()> {
    if let Some(dir) = path.parent().filter(|d| !d.as_os_str().is_empty()) {
        std::fs::create_dir_all(dir).map_err(|e| {
            refuse(
                shown,
                format!("cannot create the folder of {shown}: {e}"),
                "check the path",
            )
        })?;
    }
    // A file this version cannot read (damaged, or from a newer build) is the player's only
    // copy of their bindings: keep it beside the new one instead of replacing it.
    let keep = read(path, shown).is_err().then(|| {
        let mut name = path.file_name().unwrap_or_default().to_os_string();
        name.push(".damaged");
        path.with_file_name(name)
    });
    engine_host::write_replacing(path, file.to_text().as_bytes(), keep.as_deref())
        .map(|_| ())
        .map_err(|e| {
            refuse(
                shown,
                format!("cannot write {shown}: {e}"),
                "check the folder is writable",
            )
        })
}

/// Lays the player's bindings over `map`: each action the file lists gets the file's list.
/// Returns the names in the file that `map` does not have (kept in the file, ignored here).
pub fn apply(map: &mut ActionMap, file: &BindingsFile) -> Vec<String> {
    let mut unknown = Vec::new();
    for (name, def) in &file.actions {
        match map.actions.get_mut(name) {
            Some(d) => d.bindings.clone_from(&def.bindings),
            None => unknown.push(name.clone()),
        }
    }
    unknown
}

/// What a successful rebind did.
#[derive(Debug, Clone, PartialEq)]
pub struct Assigned {
    /// The other action that gave up the input (swap), if any.
    pub swapped_with: Option<String>,
}

/// Why a rebind did not happen.
#[derive(Debug, Clone, PartialEq)]
pub enum Refused {
    UnknownAction,
    /// The input is bound to this action (the same action when it is another slot of it).
    Conflict {
        with: String,
        slot: usize,
    },
}

impl Refused {
    /// The stable error code of the refusal.
    pub fn code(&self) -> &'static str {
        match self {
            Refused::UnknownAction => codes::BIND_UNKNOWN_ACTION,
            Refused::Conflict { .. } => codes::BIND_CONFLICT,
        }
    }
    /// The answer value of the refusal (`crate::rebind_result`).
    pub fn answer(&self) -> f32 {
        match self {
            Refused::UnknownAction => crate::rebind_result::UNKNOWN_ACTION,
            Refused::Conflict { .. } => crate::rebind_result::CONFLICT,
        }
    }
    pub fn to_errors(&self, action: &str, input: &str) -> Errors {
        let d = match self {
            Refused::UnknownAction => {
                Diagnostic::error(self.code(), format!("the action map has no action `{action}`"))
                    .fix("name an action of the scene's action map")
            }
            Refused::Conflict { with, slot } => Diagnostic::error(
                self.code(),
                format!("`{input}` is already binding {slot} of `{with}` in the same action set"),
            )
            .fix("pass swap: true to give that action this slot's old binding, or pick another input"),
        };
        d.into()
    }
}

/// Two bindings press the same thing: same input, same modifiers, same sign of scale.
fn same_press(a: &Binding, b: &Binding) -> bool {
    a.input == b.input && a.modifiers == b.modifiers && (a.scale >= 0.0) == (b.scale >= 0.0)
}

/// Rebinds slot `slot` of `action` to `input` with `modifiers` and `scale`, keeping the
/// slot's hold and double-tap options. A conflict inside the action's set is refused, or with
/// `swap` the other binding takes this slot's old binding (removed when the slot was new).
/// Returns the actions whose lists changed, for the player's file.
pub fn assign(
    map: &mut ActionMap,
    action: &str,
    slot: usize,
    pressed: Binding,
    swap: bool,
) -> std::result::Result<(Assigned, Vec<String>), Refused> {
    let Some(def) = map.actions.get(action) else {
        return Err(Refused::UnknownAction);
    };
    let set = def.set.as_str();
    // The slot's old binding outlives the change below: a swap hands it to the other action.
    let old = def.bindings.get(slot).cloned();
    let mut new = old.clone().unwrap_or_else(|| Binding::new(&pressed.input));
    new.input = pressed.input;
    new.modifiers = pressed.modifiers;
    new.scale = pressed.scale;
    let clash = map.actions.iter().find_map(|(name, d)| {
        if d.set != set {
            return None;
        }
        d.bindings
            .iter()
            .enumerate()
            .find(|(i, b)| !(name == action && *i == slot) && same_press(b, &new))
            .map(|(i, _)| (name.clone(), i))
    });
    let mut changed = vec![action.to_string()];
    let mut swapped_with = None;
    if let Some((with, i)) = clash {
        if !swap {
            return Err(Refused::Conflict { with, slot: i });
        }
        if let Some(other) = map.actions.get_mut(&with) {
            match &old {
                // The other binding keeps its own options and takes the old input.
                Some(o) => {
                    if let Some(b) = other.bindings.get_mut(i) {
                        b.input.clone_from(&o.input);
                        b.modifiers.clone_from(&o.modifiers);
                        b.scale = o.scale;
                    }
                }
                None => {
                    other.bindings.remove(i);
                }
            }
        }
        if with != action {
            changed.push(with.clone());
        }
        swapped_with = Some(with);
    }
    if let Some(def) = map.actions.get_mut(action) {
        if slot < def.bindings.len() {
            def.bindings[slot] = new;
        } else {
            def.bindings.push(new);
        }
    }
    Ok((Assigned { swapped_with }, changed))
}

/// Copies the current lists of `actions` from `map` into the player's file.
pub fn remember(file: &mut BindingsFile, map: &ActionMap, actions: &[String]) {
    for a in actions {
        if let Some(def) = map.actions.get(a) {
            file.actions.insert(
                a.clone(),
                ActionDef {
                    bindings: def.bindings.clone(),
                    set: String::new(),
                },
            );
        }
    }
}

/// Puts `action` (every action for `*`) back to the shipped bindings in `map` and drops it
/// from the player's file. Unknown actions are refused.
pub fn reset(
    map: &mut ActionMap,
    shipped: &ActionMap,
    file: &mut BindingsFile,
    action: &str,
) -> std::result::Result<(), Refused> {
    if action == "*" {
        for (name, def) in &shipped.actions {
            if let Some(d) = map.actions.get_mut(name) {
                d.bindings.clone_from(&def.bindings);
            }
        }
        file.actions.clear();
        return Ok(());
    }
    let (Some(d), Some(s)) = (map.actions.get_mut(action), shipped.actions.get(action)) else {
        return Err(Refused::UnknownAction);
    };
    d.bindings.clone_from(&s.bindings);
    file.actions.remove(action);
    Ok(())
}

/// Which kind of device a prompt is drawn for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum DeviceKind {
    #[default]
    KeyboardMouse,
    Pad,
}

impl DeviceKind {
    /// The kind an input belongs to; `None` for inputs that do not decide (window, headset).
    pub fn of(input: &str) -> Option<Self> {
        if input.starts_with("pad:") || (input.starts_with("axis:") && !input.starts_with("axis:Mouse")) {
            Some(DeviceKind::Pad)
        } else if input.starts_with("key:") || input.starts_with("mouse:") || input.starts_with("axis:Mouse")
        {
            Some(DeviceKind::KeyboardMouse)
        } else {
            None
        }
    }
}

/// The prompt text of every action: the first binding for `kind`, else its first binding.
pub fn labels(map: &ActionMap, kind: DeviceKind) -> BTreeMap<String, String> {
    labels_with(map, kind, false)
}

/// [`labels`], with pad buttons as their picture characters when `pictures` is set (decision
/// 0757): the text then needs a prompt set in its font list to draw them.
pub fn labels_with(map: &ActionMap, kind: DeviceKind, pictures: bool) -> BTreeMap<String, String> {
    map.actions
        .iter()
        .filter_map(|(name, def)| {
            let b = def
                .bindings
                .iter()
                .find(|b| DeviceKind::of(&b.input) == Some(kind))
                .or(def.bindings.first())?;
            Some((name.clone(), label_with(b, pictures)))
        })
        .collect()
}

/// One binding as prompt text: `SPACE`, `CTRL+S`, `HOLD E`, `DOUBLE-TAP W`, `A`, `LB`.
pub fn label(b: &Binding) -> String {
    label_with(b, false)
}

/// [`label`] with the picture characters of pad inputs when `pictures` is set.
pub fn label_with(b: &Binding, pictures: bool) -> String {
    let mut out = String::new();
    if b.hold_ticks > 0 {
        out.push_str("HOLD ");
    } else if b.double_tap_ticks > 0 {
        out.push_str("DOUBLE-TAP ");
    }
    for m in &b.modifiers {
        out.push_str(&input_label_with(m, pictures));
        out.push('+');
    }
    out.push_str(&input_label_with(&b.input, pictures));
    out
}

/// One input name as prompt text, in capitals (the built-in font has only capitals).
pub fn input_label(input: &str) -> String {
    input_label_with(input, false)
}

/// The pad buttons a prompt set may picture, in character order: the same list as
/// `engine_assets::prompts::PAD_PROMPTS` (`prompt_names_match_the_assets_list` in `engine-agent` holds them equal). The
/// character of the name at index `i` is `U+E000 + i`.
pub const PAD_PROMPT_NAMES: [&str; 18] = [
    "South",
    "East",
    "West",
    "North",
    "LeftTrigger",
    "RightTrigger",
    "LeftTrigger2",
    "RightTrigger2",
    "LeftThumb",
    "RightThumb",
    "Select",
    "Start",
    "DPadUp",
    "DPadDown",
    "DPadLeft",
    "DPadRight",
    "LeftStick",
    "RightStick",
];

/// The picture character of a pad input (`pad:South`, `axis:LeftStickX`), if a set can show it.
fn prompt_char(kind: &str, name: &str) -> Option<char> {
    let name = match (kind, name) {
        ("axis", "LeftStickX" | "LeftStickY") => "LeftStick",
        ("axis", "RightStickX" | "RightStickY") => "RightStick",
        ("axis", "LeftZ") => "LeftTrigger2",
        ("axis", "RightZ") => "RightTrigger2",
        ("pad", n) => n,
        _ => return None,
    };
    let i = PAD_PROMPT_NAMES.iter().position(|n| *n == name)?;
    char::from_u32(0xE000 + i as u32)
}

/// [`input_label`], drawing a pad input as its picture character when `pictures` is set.
pub fn input_label_with(input: &str, pictures: bool) -> String {
    let (kind, name) = input.split_once(':').unwrap_or(("", input));
    if pictures && let Some(c) = prompt_char(kind, name) {
        return c.to_string();
    }
    let text = match kind {
        "key" => key_label(name),
        "mouse" => format!("{name} mouse"),
        "pad" => pad_label(name),
        "axis" => axis_label(name),
        "xr" => name.replace(['/', '_'], " "),
        _ => name.to_string(),
    };
    text.to_uppercase()
}

fn key_label(name: &str) -> String {
    if let Some(c) = name.strip_prefix("Key") {
        return c.to_string();
    }
    if let Some(d) = name.strip_prefix("Digit") {
        return d.to_string();
    }
    if let Some(a) = name.strip_prefix("Arrow") {
        return a.to_string();
    }
    let side = |s: &str| s.trim_end_matches("Left").trim_end_matches("Right").to_string();
    match name {
        "ControlLeft" | "ControlRight" => "Ctrl".into(),
        "ShiftLeft" | "ShiftRight" | "AltLeft" | "AltRight" => side(name),
        "Escape" => "Esc".into(),
        "Backspace" => "Bksp".into(),
        other => other.to_string(),
    }
}

/// Pad buttons by their position, named as on the most common pad layout. Glyph images
/// replace these once the prompt image set exists (roadmap AST-10).
fn pad_label(name: &str) -> String {
    match name {
        "South" => "A",
        "East" => "B",
        "West" => "X",
        "North" => "Y",
        "LeftTrigger" => "LB",
        "RightTrigger" => "RB",
        "LeftTrigger2" => "LT",
        "RightTrigger2" => "RT",
        "LeftThumb" => "LS",
        "RightThumb" => "RS",
        "Select" => "Back",
        "Start" => "Start",
        "DPadUp" => "D-pad up",
        "DPadDown" => "D-pad down",
        "DPadLeft" => "D-pad left",
        "DPadRight" => "D-pad right",
        other => other,
    }
    .to_string()
}

fn axis_label(name: &str) -> String {
    match name {
        "LeftStickX" | "LeftStickY" => "Left stick",
        "RightStickX" | "RightStickY" => "Right stick",
        "MouseX" | "MouseY" => "Mouse",
        "LeftZ" => "LT",
        "RightZ" => "RT",
        other => other,
    }
    .to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn map() -> ActionMap {
        crate::parse_map(
            r#"{"format":"marionette.input-map","version":1,"actions":{
                "jump":{"bindings":[{"input":"key:Space"},{"input":"pad:South"}]},
                "fire":{"bindings":[{"input":"mouse:Left"},{"input":"key:KeyK","hold_ticks":10}]},
                "menu_ok":{"set":"menu","bindings":[{"input":"key:Space"}]}}}"#,
            "t.actions.json",
        )
        .unwrap()
    }

    #[test]
    fn a_free_input_binds_and_keeps_the_slot_options() {
        let mut m = map();
        let (a, changed) = assign(&mut m, "fire", 1, Binding::new("key:KeyL"), false).unwrap();
        assert_eq!(a.swapped_with, None);
        assert_eq!(changed, vec!["fire".to_string()]);
        let b = &m.actions["fire"].bindings[1];
        assert_eq!((b.input.as_str(), b.hold_ticks), ("key:KeyL", 10));
        assert_eq!(label(b), "HOLD L");
    }

    #[test]
    fn a_conflict_is_refused_with_a_stable_code_or_swapped() {
        let mut m = map();
        let e = assign(&mut m, "jump", 0, Binding::new("mouse:Left"), false).unwrap_err();
        assert_eq!(
            e,
            Refused::Conflict {
                with: "fire".into(),
                slot: 0
            }
        );
        assert_eq!(e.code(), "input.bind_conflict");
        assert_eq!(e.answer(), -1.0);
        let (a, changed) = assign(&mut m, "jump", 0, Binding::new("mouse:Left"), true).unwrap();
        assert_eq!(a.swapped_with.as_deref(), Some("fire"));
        assert_eq!(changed, vec!["jump".to_string(), "fire".to_string()]);
        assert_eq!(m.actions["jump"].bindings[0].input, "mouse:Left");
        assert_eq!(m.actions["fire"].bindings[0].input, "key:Space");
    }

    #[test]
    fn other_action_sets_do_not_conflict() {
        let mut m = map();
        // `menu_ok` already has Space, but in the `menu` set.
        assign(&mut m, "fire", 0, Binding::new("key:Enter"), false).unwrap();
        assign(&mut m, "menu_ok", 0, Binding::new("key:Enter"), false).unwrap();
        let mut ctrl_s = Binding::new("key:KeyS");
        ctrl_s.modifiers = vec!["key:ControlLeft".into()];
        assign(&mut m, "jump", 2, ctrl_s, false).unwrap();
        assert_eq!(label(&m.actions["jump"].bindings[2]), "CTRL+S");
        let e = assign(&mut m, "fire", 0, Binding::new("key:Space"), false).unwrap_err();
        assert_eq!(
            e,
            Refused::Conflict {
                with: "jump".into(),
                slot: 0
            }
        );
    }

    #[test]
    fn the_file_round_trips_and_resets() {
        let shipped = map();
        let mut m = map();
        let mut file = BindingsFile::default();
        let (_, changed) = assign(&mut m, "jump", 0, Binding::new("key:KeyJ"), false).unwrap();
        remember(&mut file, &m, &changed);
        let text = file.to_text();
        let back = parse(&text, "b.json").unwrap();
        assert_eq!(back, file);
        let mut fresh = map();
        assert!(apply(&mut fresh, &back).is_empty());
        assert_eq!(fresh, m);
        reset(&mut m, &shipped, &mut file, "jump").unwrap();
        assert_eq!(m, shipped);
        assert!(file.actions.is_empty());
        assert_eq!(
            reset(&mut m, &shipped, &mut file, "nope"),
            Err(Refused::UnknownAction)
        );
        let e = parse(
            r#"{"format":"marionette.input-bindings","version":2,"actions":{}}"#,
            "b.json",
        )
        .unwrap_err();
        assert_eq!(e.0[0].code, codes::BINDINGS);
    }

    /// A bindings file this build cannot read is kept beside the new one, not overwritten.
    #[test]
    fn a_damaged_file_is_kept_when_bindings_are_written() {
        let tmp = engine_host::temp_dir("bindings-damaged").expect("temp dir");
        let path = tmp.path().join("bindings.json");
        let newer = r#"{"format":"marionette.input-bindings","version":2,"actions":{}}"#;
        std::fs::write(&path, newer).expect("write");
        assert!(read(&path, "bindings.json").is_err());
        write(&path, "bindings.json", &BindingsFile::default()).expect("first write");
        write(&path, "bindings.json", &BindingsFile::default()).expect("second write");
        let kept = std::fs::read_to_string(tmp.path().join("bindings.json.damaged")).expect("copy kept");
        assert_eq!(kept, newer);
    }

    #[test]
    fn pad_prompts_become_picture_characters() {
        let m = map();
        assert_eq!(labels_with(&m, DeviceKind::Pad, true)["jump"], "\u{E000}");
        assert_eq!(labels_with(&m, DeviceKind::Pad, false)["jump"], "A");
        assert_eq!(labels_with(&m, DeviceKind::KeyboardMouse, true)["jump"], "SPACE");
        assert_eq!(input_label_with("axis:RightStickY", true), "\u{E011}");
        assert_eq!(input_label_with("pad:DPadLeft", true), "\u{E00E}");
        // No picture for it: the text stays.
        assert_eq!(input_label_with("pad:Mode", true), "MODE");
    }

    #[test]
    fn labels_follow_the_device_used_last() {
        let m = map();
        assert_eq!(labels(&m, DeviceKind::KeyboardMouse)["jump"], "SPACE");
        assert_eq!(labels(&m, DeviceKind::Pad)["jump"], "A");
        // No pad binding: the first one.
        assert_eq!(labels(&m, DeviceKind::Pad)["fire"], "LEFT MOUSE");
        assert_eq!(DeviceKind::of("axis:MouseX"), Some(DeviceKind::KeyboardMouse));
        assert_eq!(DeviceKind::of("axis:LeftStickX"), Some(DeviceKind::Pad));
        assert_eq!(DeviceKind::of("window:Focus"), None);
    }
}
