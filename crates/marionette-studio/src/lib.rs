//! Marionette Studio (decision 0131): a chat-first window for making games with a coding AI.
//! The person asks for a change in plain words; the AI (Claude Code by default, over the
//! engine's MCP server, so a subscription works) makes it with the engine's operations; the
//! studio shows what values changed, runs the tests, and offers Keep or Undo, with undo done
//! through operations too. The game runs live beside the chat; focus mode shows only the game
//! and one input bar.
//!
//! Optional: the CLI includes it with the `studio` cargo feature; games never link it.
//! [`studio::Studio`] holds every command and is tested without a window; [`window`] and
//! [`shot`] are the two ways to draw it.
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
#![deny(clippy::clone_on_ref_ptr)]

pub mod agent;
pub mod chips;
pub mod diff;
pub mod paint;
pub mod settings;
pub mod shot;
pub mod studio;
pub mod theme;
pub mod ui;
pub mod window;

pub use studio::{Check, Studio, StudioHost};
