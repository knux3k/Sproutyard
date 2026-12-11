//! Text entry (decision 0513): what a person types reaches the simulation as recorded input
//! events, never as key states. The operating system's committed strings (a typed letter, a
//! character composed with a dead key or an input method, a paste) are `text` events; caret
//! and selection keys are `edit` events with a name from [`Edit`]. Both are queued, applied in
//! `Stage::Input` into [`TypedText`] for that tick only, and written into the recording, so a
//! replay and a lockstep peer type the same thing.
//!
//! The other direction goes through resources the host reads, which are never hashed (the
//! pattern of `WindowControl`, decision 0174): [`TextEntry`] says a text field is being edited
//! (the window then sends text and edit events, turns on the input method and holds back the
//! keys it turned into text), and [`ClipboardRequest`] asks the host to put a string on the
//! system clipboard (copy, decision 0514).

use bevy_ecs::prelude::*;

/// The longest `text` of one event, in bytes. A longer paste is cut at a character boundary
/// by the host before it is queued.
pub const MAX_TEXT_BYTES: usize = 1024;

/// The most text and edit events one tick applies; the rest of that tick's are dropped (a
/// bounded per-tick list).
pub const MAX_TYPED_PER_TICK: usize = 64;

/// A caret or selection key while a text field is edited. The names are stable: they are
/// written into recordings and event files.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Edit {
    /// Delete the selection, or the character cluster before the caret.
    Backspace,
    /// Delete the selection, or the character cluster after the caret.
    Delete,
    Left,
    Right,
    Home,
    End,
    /// Move the caret and keep the other end of the selection where it was.
    SelectLeft,
    SelectRight,
    SelectHome,
    SelectEnd,
    SelectAll,
    /// Put the selection on the clipboard (a [`ClipboardRequest`]).
    Copy,
    /// Copy, then delete the selection.
    Cut,
    /// Submit a one-line field; a new line in a field of several lines.
    Enter,
}

impl Edit {
    pub const ALL: [Edit; 14] = [
        Edit::Backspace,
        Edit::Delete,
        Edit::Left,
        Edit::Right,
        Edit::Home,
        Edit::End,
        Edit::SelectLeft,
        Edit::SelectRight,
        Edit::SelectHome,
        Edit::SelectEnd,
        Edit::SelectAll,
        Edit::Copy,
        Edit::Cut,
        Edit::Enter,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Edit::Backspace => "backspace",
            Edit::Delete => "delete",
            Edit::Left => "left",
            Edit::Right => "right",
            Edit::Home => "home",
            Edit::End => "end",
            Edit::SelectLeft => "select_left",
            Edit::SelectRight => "select_right",
            Edit::SelectHome => "select_home",
            Edit::SelectEnd => "select_end",
            Edit::SelectAll => "select_all",
            Edit::Copy => "copy",
            Edit::Cut => "cut",
            Edit::Enter => "enter",
        }
    }

    pub fn parse(name: &str) -> Option<Edit> {
        Edit::ALL.into_iter().find(|e| e.name() == name)
    }
}

/// One typed thing of this tick, in the order it arrived.
#[derive(Debug, Clone, PartialEq)]
pub enum Typed {
    Text(String),
    Edit(Edit),
}

/// What was typed this tick (at most [`MAX_TYPED_PER_TICK`]), filled by the input stage from
/// the queued events and emptied at the start of the next tick. Not hashed and not saved: it
/// is rebuilt from the queue, and what a text field made of it is in the field.
#[derive(Resource, Debug, Clone, Default, PartialEq)]
pub struct TypedText(pub Vec<Typed>);

/// For the host: a text field is being edited (decision 0513). Written by the widget module
/// only when it changes; never hashed, saved or read by a system.
#[derive(Resource, Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct TextEntry {
    /// Send `text` and `edit` events, turn on the input method, and do not feed the keys that
    /// became text or edits as device inputs.
    pub active: bool,
    /// The field takes new lines (Enter is a line break, not a submit).
    pub multiline: bool,
}

/// For the host: put `text` on the system clipboard (decision 0514). Each new `serial` is one
/// request. Written by a text field on copy or cut; headless runs leave it alone.
#[derive(Resource, Debug, Clone, PartialEq, Eq, Default)]
pub struct ClipboardRequest {
    pub serial: u64,
    pub text: String,
}

#[cfg(test)]
mod tests {
    use super::Edit;

    #[test]
    fn edit_names_round_trip_and_are_unique() {
        for e in Edit::ALL {
            assert_eq!(Edit::parse(e.name()), Some(e));
        }
        let mut names: Vec<&str> = Edit::ALL.iter().map(|e| e.name()).collect();
        names.sort_unstable();
        names.dedup();
        assert_eq!(names.len(), Edit::ALL.len());
        assert_eq!(Edit::parse("paste"), None, "paste is a text event, never an edit");
    }
}
