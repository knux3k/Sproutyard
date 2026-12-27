//! Player settings (decisions 0610 and 0611, roadmap SHP-1).
//!
//! - [`file`]: the per-player settings file (`marionette.settings`, version 1) with built-in
//!   keys (window, sync, frame cap, quality preset, render scale, brightness, UI scale,
//!   language, accessibility, a volume per bus) and the keys a game declares in
//!   `marionette.json` ([`keys`]).
//! - [`host`]: what a window, a headless run with `settings` or an operation does between
//!   ticks: apply a game's [`SettingsRequest`], write the file, answer with recorded input.
//! - [`hardware`]: the first-run check that picks a quality preset (decision 0622).
//! - [`SettingsModule`]: the simulation side. A game asks through [`SettingsRequest`] or a
//!   button bound with [`SettingButton`]; the answer arrives as the direct actions
//!   [`ANSWER_ACTION`] and [`VALUE_ACTION`] for one tick, so recordings replay without a host.
//!
//! Settings are presentation: what they change (quality, volumes, window, UI scale, labels)
//! lives in unregistered resources the host fills, never in the state hash, and no system
//! reads it. Only the request and its recorded answer are simulation.

#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
#![deny(clippy::clone_on_ref_ptr)]

pub mod file;
pub mod hardware;
pub mod host;
pub mod keys;

use bevy_ecs::prelude::*;
use bevy_reflect::Reflect;
use engine_core::actions::ActionState;
use engine_core::active::Off;
use engine_core::module::Module;
use engine_core::registry::Registry;
use engine_core::scene::SceneId;
use engine_core::sets::InputSet;
use engine_core::ui::UiButton;

pub use file::{FILE_NAME, FORMAT, Settings};
pub use host::HostSettings;

/// Stable error codes (never reused for another meaning).
pub mod codes {
    /// A settings file cannot be written.
    pub const FILE: &str = "settings.file";
    /// No built-in or game key has this name.
    pub const UNKNOWN_KEY: &str = "settings.unknown_key";
    /// The value does not fit the key (type, range, choice).
    pub const BAD_VALUE: &str = "settings.bad_value";
    /// A key a game declares in `marionette.json` is malformed.
    pub const GAME_KEY: &str = "settings.game_key";
}

/// The direct action that answers a [`SettingsRequest`] for one tick.
pub const ANSWER_ACTION: &str = "settings.set";
/// The direct action that carries the new value as a number on the answer's tick: a number
/// itself, a switch 0 or 1, a choice its place in the key's list.
pub const VALUE_ACTION: &str = "settings.value";

/// Values of [`ANSWER_ACTION`]: stable, never reused for another meaning.
pub mod answer {
    pub const APPLIED: f32 = 1.0;
    pub const UNKNOWN_KEY: f32 = -1.0;
    pub const BAD_VALUE: f32 = -2.0;
    /// Applied for this run, but the file could not be written.
    pub const NOT_SAVED: f32 = -3.0;
}

/// A game asks the host to change one setting for the local player (decision 0611). The host
/// applies it, writes the player's file and answers with [`ANSWER_ACTION`]; the input stage
/// then empties `key`. Headless runs without a host never answer.
#[derive(Resource, Reflect, Debug, Clone, PartialEq, Default)]
pub struct SettingsRequest {
    /// The key (`quality`, `volume.music`, `game.fov`); empty means no request.
    pub key: String,
    /// The new value as text: `low`, `0.5`, `true`.
    pub value: String,
}

/// Makes this entity's `UiButton` ask for `key` = `value` when its action is pressed.
#[derive(Component, Reflect, Debug, Clone, PartialEq, Default)]
pub struct SettingButton {
    pub key: String,
    pub value: String,
}

pub struct SettingsModule;

impl Module for SettingsModule {
    fn name(&self) -> &'static str {
        "settings"
    }

    fn register(&self, r: &mut Registry) {
        r.register_resource::<SettingsRequest>();
        r.register_component::<SettingButton>();
    }

    fn add_systems(&self, schedule: &mut Schedule) {
        schedule.add_systems(
            clear_answered
                .in_set(AnswerCleared)
                .in_set(InputSet::Settings)
                .after(engine_input::InputApplied),
        );
        schedule.add_systems(requests.in_set(InputSet::Settings).after(AnswerCleared));
    }
}

/// The step that empties an answered [`SettingsRequest`]. A system that writes a request in
/// `Stage::Input` runs after it, or its new request would be emptied with the answered one.
#[derive(SystemSet, Debug, Clone, PartialEq, Eq, Hash)]
pub struct AnswerCleared;

/// Empties the request on its answer's tick.
fn clear_answered(state: Option<Res<ActionState>>, request: Option<ResMut<SettingsRequest>>) {
    if state.is_some_and(|s| s.value(ANSWER_ACTION) != 0.0)
        && let Some(mut r) = request
        && !r.key.is_empty()
    {
        r.key.clear();
        r.value.clear();
    }
}

/// Turns a pressed setting button into a new request (the highest scene id wins when two are
/// pressed on one tick).
fn requests(
    mut commands: Commands,
    state: Option<Res<ActionState>>,
    request: Option<ResMut<SettingsRequest>>,
    buttons: Query<(&SceneId, &UiButton, &SettingButton), Without<Off>>,
) {
    let Some(state) = state else { return };
    let pressed = buttons
        .iter()
        .filter(|(_, b, s)| !s.key.is_empty() && state.just_pressed(&b.action))
        .max_by_key(|(id, ..)| id.0);
    let Some((_, _, s)) = pressed else { return };
    // Copied out of the button: the request outlives this tick's borrow of it.
    let new = SettingsRequest {
        key: s.key.clone(),
        value: s.value.clone(),
    };
    match request {
        Some(mut r) => *r = new,
        None => commands.insert_resource(new),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_pressed_button_asks_and_the_answer_empties_the_request() {
        let mut w = World::new();
        let mut schedule = Schedule::default();
        schedule.add_systems((clear_answered, requests).chain());
        let mut state = ActionState::default();
        state.values.insert("btn_low".into(), 1.0);
        w.insert_resource(state);
        w.spawn((
            SceneId(4),
            UiButton {
                action: "btn_low".into(),
            },
            SettingButton {
                key: "quality".into(),
                value: "low".into(),
            },
        ));
        schedule.run(&mut w);
        assert_eq!(w.resource::<SettingsRequest>().key, "quality");
        let mut state = ActionState::default();
        state.values.insert(ANSWER_ACTION.into(), answer::APPLIED);
        state.previous.insert("btn_low".into(), 1.0);
        state.values.insert("btn_low".into(), 1.0);
        w.insert_resource(state);
        schedule.run(&mut w);
        assert!(
            w.resource::<SettingsRequest>().key.is_empty(),
            "held, not pressed again"
        );
    }
}
