//! String tables and translation (decisions 0680 and 0681, roadmap L10N-1).
//!
//! - [`table`]: one language's table file (`<language>.strings.json`, format
//!   `marionette.strings`, version 1): key to text, plural forms, a note for the translator,
//!   a length hint, a machine-draft mark.
//! - [`library`]: a game's tables (folder and base language from `marionette.json`) and the
//!   [`engine_core::strings::Translations`] a player's language draws with: its own texts over
//!   the base's, the key in brackets where neither has one.
//! - [`check`], [`extract`], [`pseudo`], [`translate`]: the table side of the operations
//!   `l10n_check`, `l10n_extract`, `l10n_pseudo` and `l10n_translate`.
//!
//! Language is presentation: a scene or script stores the key (`{t:menu.start}`), the text is
//! put in at draw time, and nothing here enters the state hash or runs during a tick.

#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
#![deny(clippy::clone_on_ref_ptr)]

pub mod check;
pub mod extract;
pub mod library;
pub mod pseudo;
pub mod table;
pub mod translate;

pub use library::{Config, Library};
pub use table::{Entry, FORMAT, Table};

/// Stable error codes (never reused for another meaning).
pub mod codes {
    /// A table file cannot be read or is malformed.
    pub const BAD_FILE: &str = "l10n.bad_file";
    /// The `strings` object of `marionette.json` is malformed.
    pub const BAD_CONFIG: &str = "l10n.bad_config";
}
