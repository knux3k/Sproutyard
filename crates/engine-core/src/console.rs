//! What the development console shares with scripts and the window (decision 0638). Both
//! resources are runtime state: not registered, never saved or hashed, so a build without the
//! console (a release package) has neither and nothing here changes its results.

use bevy_ecs::prelude::*;

/// The event kind a console command of a game is sent as: `{"name": ..., "args": ...}` in the
/// [`crate::EventLog`], heard by scripts that `engine.listen` to it (`engine.command` does).
pub const COMMAND_EVENT: &str = "console_command";

/// Most commands a game may add, and the longest name, help and argument text.
pub const MAX_COMMANDS: usize = 64;
pub const MAX_NAME: usize = 32;
pub const MAX_HELP: usize = 120;
pub const MAX_ARGS: usize = 240;

/// A command a game's script added with `engine.command` (decision 0638).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GameCommand {
    pub name: String,
    pub help: String,
}

/// The commands scripts added, by name. Filled by the script module while a scene starts.
#[derive(Resource, Debug, Clone, Default, PartialEq, Eq)]
pub struct ConsoleCommands(pub Vec<GameCommand>);

impl ConsoleCommands {
    /// Adds or replaces a command. The error is the script's message.
    pub fn add(&mut self, name: &str, help: &str) -> Result<(), String> {
        let ok = !name.is_empty()
            && name.len() <= MAX_NAME
            && name
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'.' || b == b'-');
        if !ok {
            return Err(format!(
                "command name `{name}` must be 1 to {MAX_NAME} letters, digits, `_`, `.` or `-`"
            ));
        }
        let help: String = help.chars().take(MAX_HELP).collect();
        if let Some(c) = self.0.iter_mut().find(|c| c.name == name) {
            c.help = help;
            return Ok(());
        }
        if self.0.len() >= MAX_COMMANDS {
            return Err(format!("at most {MAX_COMMANDS} commands"));
        }
        self.0.push(GameCommand {
            name: name.to_string(),
            help,
        });
        self.0.sort_by(|a, b| a.name.cmp(&b.name));
        Ok(())
    }
}

/// Debug layers the console asked the window to draw (`layer`, decision 0638). The window
/// draws them on a copy of each frame with the same code as `observe_screenshot`; the
/// simulation never reads it.
#[derive(Resource, Debug, Clone, Default, PartialEq, Eq)]
pub struct ConsoleLayers {
    pub layers: Vec<String>,
    /// Write the scene id at each visible entity.
    pub labels: bool,
}

impl ConsoleLayers {
    pub fn is_empty(&self) -> bool {
        self.layers.is_empty() && !self.labels
    }
}
