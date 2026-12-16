//! The window's side of text entry (decisions 0513 and 0514). While the simulation says a
//! text field is edited (`TextEntry`), keys that type are turned into `text` events (the
//! operating system's committed strings, including what a dead key or an input method
//! composed), caret and selection keys into `edit` events, and neither is fed as a device
//! input, so typing a name does not also jump or walk. Paste reads the system clipboard into
//! text events; a `ClipboardRequest` from a field puts its text on the clipboard.
//!
//! Only the window reads or writes the clipboard, and only on a person's key press or a
//! field's request: headless runs and replays never touch it, and what was pasted is in the
//! recording as text.

use engine_core::text_entry::{ClipboardRequest, Edit, MAX_TEXT_BYTES, TextEntry, Typed};
use winit::event::{ElementState, Ime, KeyEvent};
use winit::keyboard::{Key, ModifiersState, NamedKey};
use winit::window::Window;

/// The most text events one paste sends (each at most `MAX_TEXT_BYTES`); the rest is cut.
pub const MAX_PASTE_EVENTS: usize = 16;

/// Text entry state of one window.
#[derive(Default)]
pub struct TextKeys {
    /// What the simulation asked for last frame.
    entry: TextEntry,
    /// The input method is connected: typed text comes as its commits, not with key presses.
    ime: bool,
    /// The last `ClipboardRequest::serial` handled.
    serial: u64,
    #[cfg(all(feature = "clipboard", not(target_os = "android")))]
    clipboard: Option<arboard::Clipboard>,
    /// Clipboard reads and writes that failed (no clipboard on this desktop), for the stats.
    pub clipboard_failures: u32,
}

impl TextKeys {
    /// Once per frame after the ticks: follow `TextEntry` (the input method on while a field
    /// is edited) and carry out a new clipboard request.
    pub fn sync(&mut self, world: &bevy_ecs::world::World, window: &Window) {
        let entry = world.get_resource::<TextEntry>().copied().unwrap_or_default();
        if entry.active != self.entry.active {
            window.set_ime_allowed(entry.active);
            if !entry.active {
                self.ime = false;
            }
        }
        self.entry = entry;
        if let Some(req) = world.get_resource::<ClipboardRequest>()
            && req.serial != self.serial
        {
            self.serial = req.serial;
            let text = req.text.clone();
            self.write(text);
        }
    }

    /// A key while a field is edited: what it types, or None when it is an ordinary key to
    /// feed as a device input (releases, keys that type nothing, or no field edited).
    pub fn key(&mut self, event: &KeyEvent, mods: ModifiersState) -> Option<Vec<Typed>> {
        if !self.entry.active || event.state != ElementState::Pressed {
            return None;
        }
        // Ctrl with Alt is AltGr on Windows keyboards: it types (`@`, `€`), it is no shortcut.
        let altgr = mods.control_key() && mods.alt_key();
        let shortcut = (mods.control_key() || mods.super_key()) && !altgr;
        if shortcut && is_letter(&event.logical_key, "v") {
            return Some(self.paste());
        }
        let plain = if altgr { ModifiersState::empty() } else { mods };
        if let Some(e) = edit_for(&event.logical_key, plain) {
            return Some(vec![Typed::Edit(e)]);
        }
        if shortcut {
            return None;
        }
        let text = event
            .text
            .as_deref()
            .filter(|t| t.chars().any(|c| !c.is_control()))?;
        if self.ime {
            // The input method sends this text as a commit; feeding it here too would type it
            // twice. The key is still held back from the game.
            return Some(Vec::new());
        }
        Some(vec![Typed::Text(text.to_string())])
    }

    /// An input method event: a commit is typed text.
    pub fn ime(&mut self, ime: &Ime) -> Option<Typed> {
        match ime {
            Ime::Enabled => self.ime = true,
            Ime::Disabled => self.ime = false,
            Ime::Commit(text) if self.entry.active && !text.is_empty() => {
                return Some(Typed::Text(text.clone()));
            }
            _ => {}
        }
        None
    }

    /// The clipboard's text as text events (nothing when it is empty or unreadable).
    fn paste(&mut self) -> Vec<Typed> {
        self.read().map_or_else(Vec::new, |t| chunks(&t))
    }

    #[cfg(all(feature = "clipboard", not(target_os = "android")))]
    fn board(&mut self) -> Option<&mut arboard::Clipboard> {
        if self.clipboard.is_none() {
            match arboard::Clipboard::new() {
                Ok(c) => self.clipboard = Some(c),
                Err(_) => self.clipboard_failures = self.clipboard_failures.saturating_add(1),
            }
        }
        self.clipboard.as_mut()
    }

    #[cfg(all(feature = "clipboard", not(target_os = "android")))]
    fn read(&mut self) -> Option<String> {
        let got = self.board()?.get_text();
        got.map_err(|_| self.clipboard_failures = self.clipboard_failures.saturating_add(1))
            .ok()
    }

    #[cfg(all(feature = "clipboard", not(target_os = "android")))]
    fn write(&mut self, text: String) {
        let failed = self.board().is_none_or(|b| b.set_text(text).is_err());
        if failed {
            self.clipboard_failures = self.clipboard_failures.saturating_add(1);
        }
    }

    #[cfg(not(all(feature = "clipboard", not(target_os = "android"))))]
    fn read(&mut self) -> Option<String> {
        None
    }

    #[cfg(not(all(feature = "clipboard", not(target_os = "android"))))]
    fn write(&mut self, _text: String) {}
}

fn is_letter(key: &Key, letter: &str) -> bool {
    matches!(key, Key::Character(c) if c.eq_ignore_ascii_case(letter))
}

/// The edit a key gives in a text field: caret keys, with Shift to select, Backspace,
/// Delete, Enter, and Ctrl (Cmd on macOS) with A, C or X.
pub fn edit_for(key: &Key, mods: ModifiersState) -> Option<Edit> {
    let shift = mods.shift_key();
    if mods.control_key() || mods.super_key() {
        return [("a", Edit::SelectAll), ("c", Edit::Copy), ("x", Edit::Cut)]
            .into_iter()
            .find(|(l, _)| is_letter(key, l))
            .map(|(_, e)| e);
    }
    let Key::Named(named) = key else {
        return None;
    };
    Some(match (named, shift) {
        (NamedKey::Backspace, _) => Edit::Backspace,
        (NamedKey::Delete, _) => Edit::Delete,
        (NamedKey::Enter, _) => Edit::Enter,
        (NamedKey::ArrowLeft, false) => Edit::Left,
        (NamedKey::ArrowLeft, true) => Edit::SelectLeft,
        (NamedKey::ArrowRight, false) => Edit::Right,
        (NamedKey::ArrowRight, true) => Edit::SelectRight,
        (NamedKey::Home, false) => Edit::Home,
        (NamedKey::Home, true) => Edit::SelectHome,
        (NamedKey::End, false) => Edit::End,
        (NamedKey::End, true) => Edit::SelectEnd,
        _ => return None,
    })
}

/// `text` as text events of at most `MAX_TEXT_BYTES` each, cut at character boundaries, at
/// most [`MAX_PASTE_EVENTS`] of them.
pub fn chunks(text: &str) -> Vec<Typed> {
    let mut out = Vec::new();
    let mut rest = text;
    while !rest.is_empty() && out.len() < MAX_PASTE_EVENTS {
        let mut end = rest.len().min(MAX_TEXT_BYTES);
        while !rest.is_char_boundary(end) {
            end -= 1;
        }
        out.push(Typed::Text(rest[..end].to_string()));
        rest = &rest[end..];
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn caret_keys_and_shortcuts_become_edits() {
        let none = ModifiersState::empty();
        let named = |k| Key::Named(k);
        assert_eq!(edit_for(&named(NamedKey::ArrowLeft), none), Some(Edit::Left));
        assert_eq!(
            edit_for(&named(NamedKey::End), ModifiersState::SHIFT),
            Some(Edit::SelectEnd)
        );
        assert_eq!(edit_for(&named(NamedKey::Backspace), none), Some(Edit::Backspace));
        assert_eq!(
            edit_for(&Key::Character("C".into()), ModifiersState::CONTROL),
            Some(Edit::Copy)
        );
        assert_eq!(
            edit_for(&Key::Character("a".into()), ModifiersState::SUPER),
            Some(Edit::SelectAll)
        );
        assert_eq!(
            edit_for(&Key::Character("a".into()), none),
            None,
            "a letter types"
        );
        assert_eq!(
            edit_for(&named(NamedKey::ArrowUp), none),
            None,
            "up and down move focus"
        );
        assert_eq!(edit_for(&named(NamedKey::Tab), none), None);
    }

    #[test]
    fn a_long_paste_is_cut_into_bounded_events_at_character_boundaries() {
        let text = "é".repeat(MAX_TEXT_BYTES);
        let parts = chunks(&text);
        assert_eq!(parts.len(), 2);
        let joined: String = parts
            .iter()
            .map(|p| match p {
                Typed::Text(t) => {
                    assert!(t.len() <= MAX_TEXT_BYTES);
                    t.as_str()
                }
                Typed::Edit(_) => "",
            })
            .collect();
        assert_eq!(joined, text);
        let huge = "x".repeat(MAX_TEXT_BYTES * (MAX_PASTE_EVENTS + 3));
        assert_eq!(chunks(&huge).len(), MAX_PASTE_EVENTS);
        assert!(chunks("").is_empty());
    }
}
