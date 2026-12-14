//! The genre templates a game starts from (decision 0663).
//!
//! A template is one folder `src/templates/<name>/` holding its game script (`game.ts`) and
//! a `mod.rs` with one static [`TemplateDef`]: plain data (slots, actions, words, the kits it
//! uses, the goal its proof checks) plus four short functions (level generator, CONFIG
//! numbers, camera and lights, proof budget). The interview, the asset lookup, the files and
//! the tests are shared and read only this table. Adding a template is its folder and one
//! name in the `templates!` line below.
//!
//! The table is a static array of structs with function pointers, the shape a C program
//! would use for a fixed set of handlers: no allocation, no trait objects, checked at
//! compile time, nothing parsed at run time that could fail.

use crate::template::Slot;
use crate::{Brief, Difficulty, Size, View};
use serde_json::Value;

/// Win rule every template script follows, read by the proof and the written tests: on a win
/// the script records the event `won` and sets `result` to `"won"` and `wonTick` to the tick
/// in the game entity's `ScriptState`; on a loss `result` is `"lost"`.
pub const WIN_EVENT: &str = "won";

/// Default pickup and enemy counts for a size and difficulty.
pub type Counts = fn(Size, Difficulty) -> (usize, usize);

/// One action of a template's input map: name, then (input, scale) bindings.
pub type Action = (&'static str, &'static [(&'static str, f64)]);

/// Everything the shared starter code needs to know about one template.
pub struct TemplateDef {
    /// Brief and interview name (`"maze"`).
    pub name: &'static str,
    /// One line for the brief's schema: what a game of this template is.
    pub describe: &'static str,
    /// The interview's genre choice: what picking it means for the controls and the loop.
    pub means: &'static str,
    /// The pitch's verb phrase, lower case ("collect all the").
    pub verb: &'static str,
    /// Words in a prompt that pick this template. Templates are tried in table order; the
    /// first one is the fallback when no word matches.
    pub keywords: &'static [&'static str],
    /// Views it supports; the first is the default.
    pub views: &'static [View],
    /// Kits the game uses (`kits/<name>/`); empty when the script carries all its logic.
    pub kits: &'static [&'static str],
    /// What the proof checks, in one line (the autopilot or a later playtest).
    pub goal: &'static str,
    /// Script events that cost the player a life: where they happen is what a playtest
    /// reports as deaths (decision 0639).
    pub deaths: &'static [&'static str],
    /// The README's controls line.
    pub controls: &'static str,
    /// A README section of the template's own (with its heading), or empty.
    pub readme: &'static str,
    /// The map mark of an enemy, for the counts in the README and STATE.md; `'\0'` when
    /// enemies are not on the map (they come in waves, and the template's README says how).
    pub enemy_mark: char,
    /// Default pickup and enemy counts by size and difficulty, when the brief may set
    /// `pickup_count` and `enemy_count` exactly; `None` when it may not.
    pub counts: Option<Counts>,
    /// Sound effects: (script event, recipe of `sfx_make`). `game_make` makes the files and
    /// lists them in CONFIG as `sfx`; the script plays the sound where it emits the event.
    pub sfx: &'static [(&'static str, &'static str)],
    /// The game script, with its CONFIG markers.
    pub script: &'static str,
    /// Asset slots in a view, in a stable order.
    pub slots: fn(View) -> &'static [Slot],
    /// Actions beside the shared ones (`move_x` first; `restart`, `autoplay` last).
    pub actions: &'static [Action],
    /// The level for a brief and seed: text rows the script reads. Integer only.
    pub level: fn(&Brief, u64) -> Vec<String>,
    /// The template's own CONFIG keys (after the shared title, map, words, colors and art).
    pub config: fn(&Brief, &[String]) -> Value,
    /// Camera, lights and floor: the scene operations between the input map and the game
    /// entity (entity ids 1, 2 and 6; 3 to 5 are the shared game, HUD and banner).
    pub scene: fn(&Brief, &[String], &mut Vec<Value>),
    /// The proof: ticks the autopilot may play this level before it counts as unwinnable.
    pub proof_ticks: fn(&Brief, &[String]) -> u64,
}

macro_rules! templates {
    ($($name:ident),+ $(,)?) => {
        $(mod $name;)+
        /// Every template, in table order (the keyword reader tries them in this order).
        pub static ALL: &[&TemplateDef] = &[$(&$name::DEF),+];
    };
}

// The registration line: one name per template folder.
templates![
    maze, runner, platformer, physics, tower, puzzle, cards, arena, rooms, adventure, village, story, racing
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::template::{CONFIG_BEGIN, CONFIG_END, Guess};
    use std::path::Path;

    /// One folder per template, each registered under its folder's name, and back.
    #[test]
    fn every_template_folder_is_registered() {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/templates");
        let mut folders: Vec<String> = std::fs::read_dir(&dir)
            .unwrap()
            .flatten()
            .filter(|e| e.path().is_dir())
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .collect();
        folders.sort();
        let mut names: Vec<&str> = ALL.iter().map(|d| d.name).collect();
        names.sort();
        assert_eq!(folders, names);
        for name in names {
            assert!(dir.join(name).join("game.ts").is_file(), "{name}: no game.ts");
        }
    }

    /// What the shared code relies on holds for every entry.
    #[test]
    fn every_template_keeps_the_contract() {
        for d in ALL {
            let n = d.name;
            assert!(!d.views.is_empty(), "{n}: no view");
            assert!(
                d.script.contains(CONFIG_BEGIN) && d.script.contains(CONFIG_END),
                "{n}: CONFIG markers"
            );
            assert!(
                d.script.contains("\"won\""),
                "{n}: the script never records `won`"
            );
            assert!(
                !d.goal.is_empty() && !d.means.is_empty() && !d.verb.is_empty(),
                "{n}: words"
            );
            for &view in d.views {
                let slots = (d.slots)(view);
                for (i, s) in slots.iter().enumerate() {
                    assert!(
                        slots[..i].iter().all(|o| o.name != s.name),
                        "{n}: slot {} twice",
                        s.name
                    );
                    match s.guess {
                        Guess::Reader => assert!(
                            ["player", "enemy", "pickup", "goal"].contains(&s.name),
                            "{n}: the reader does not fill `{}`",
                            s.name
                        ),
                        Guess::Theme(i) | Guess::BlockOf(i) => assert!(i < 8, "{n}: theme index {i}"),
                        Guess::Text(t) => assert!(!t.is_empty()),
                    }
                }
            }
        }
    }

    /// Adding a template touches only its folder and the registration line: the shared
    /// files never name one (their tests may).
    #[test]
    fn shared_code_names_no_template() {
        let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        for file in [
            "lib.rs",
            "level.rs",
            "interview.rs",
            "prompt.rs",
            "template.rs",
            "templates.rs",
        ] {
            let text = std::fs::read_to_string(src.join(file)).unwrap();
            let code = text.split("#[cfg(test)]").next().unwrap();
            // Comments may give an example; code may not.
            for line in code.lines().filter(|l| !l.trim_start().starts_with("//")) {
                for d in ALL {
                    let quoted = format!("\"{}\"", d.name);
                    assert!(
                        !line.contains(&quoted),
                        "{file} names the template {quoted}: {line}"
                    );
                }
            }
        }
    }
}
