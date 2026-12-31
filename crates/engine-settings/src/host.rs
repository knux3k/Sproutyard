//! The host side of player settings (decision 0611): what a window, a headless run asked with
//! `settings`, or an operation does between ticks. [`HostSettings`] owns the player's
//! [`Settings`] and the file they live in. It writes only unregistered resources
//! ([`QualityOverrides`], `AccessOptions`, `UiPlayerScale`, [`SettingLabels`], the player's language's
//! `Translations`); everything the simulation sees
//! goes back as queued input events, so recordings replay without it.

use crate::file::Settings;
use crate::keys::{self, Key};
use crate::{ANSWER_ACTION, SettingsRequest, VALUE_ACTION, answer};
use bevy_ecs::change_detection::Tick;
use bevy_ecs::world::World;
use engine_core::Errors;
use engine_core::access::{AccessOptions, ColorFilter};
use engine_core::captions::CaptionOptions;
use engine_core::quality::QualityOverrides;
use engine_core::tokens::SettingLabels;
use engine_core::ui::UiPlayerScale;
use engine_core::variant::BuildVariant;
use engine_input::options::OneHand;
use engine_input::{GAME_SPEED_ACTION, GameSpeedSetting, InputEvent, InputOptions};
use serde_json::Value;
use std::path::{Path, PathBuf};

/// Most problems kept for the host's report.
const MAX_PROBLEMS: usize = 20;

/// The last change a game asked for, for a host's report.
#[derive(Debug, Clone, PartialEq)]
pub struct Change {
    pub key: String,
    /// The value as asked (request text).
    pub value: String,
    /// The answer value ([`answer`]).
    pub answer: f32,
}

/// The automatic render scale the settings ask for (decision 0421).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AutoScaleChoice {
    /// Lowest and highest factor on the frame's render scale.
    pub min: f32,
    pub max: f32,
    /// Frame rate to hold; 0 takes the frame cap, else the display's refresh rate.
    pub fps: f64,
}

/// How a window opens from the settings (read once, at start).
#[derive(Debug, Clone, PartialEq)]
pub struct WindowChoice {
    pub fullscreen: bool,
    /// `None` keeps the game's own size.
    pub size: Option<(u32, u32)>,
    /// `vsync`, `mailbox` or `immediate`.
    pub present: String,
    /// Most frames per second (`None`: no cap).
    pub fps_cap: Option<f64>,
    /// The automatic render scale (`None`: off).
    pub auto_scale: Option<AutoScaleChoice>,
    /// Multisampling of the quality preset.
    pub msaa: u32,
}

pub struct HostSettings {
    /// The player's file; `None` keeps changes for this run only.
    path: Option<PathBuf>,
    shown: String,
    pub settings: Settings,
    /// The answered request: the answer's tick and when the request was written. A request
    /// written later, once that tick has run, is a new one.
    answered: Option<(u64, Tick)>,
    /// Bumped on every applied change, for hosts that follow values (the sound player).
    pub generation: u64,
    /// The game speed last sent to a game that allows it (decision 0689); 1 sends nothing.
    speed_sent: f32,
    pub problems: Vec<String>,
    pub last: Option<Change>,
    /// The variant a packaged game was built as (SHP-6); `None` outside a package.
    variant: Option<BuildVariant>,
    /// The game's string tables (L10N-1); empty for a game without any, which then draws
    /// `{t:..}` as written.
    strings: engine_l10n::Library,
    /// The game folder, for its images and sounds per language (decision 0683).
    project: Option<PathBuf>,
}

/// The variant named in the `game.package.json` in `dir`, if there is one (decision 0618).
pub fn variant_in(dir: &Path) -> Option<BuildVariant> {
    let text = std::fs::read_to_string(dir.join("game.package.json")).ok()?;
    let v: Value = serde_json::from_str(&text).ok()?;
    let v = v.get("variant")?;
    Some(BuildVariant {
        name: v.get("name")?.as_str()?.to_string(),
        constant: v.get("constant").and_then(Value::as_f64).unwrap_or(0.0),
    })
}

/// The keys a game declares in the `marionette.json` in `dir` (none when it has no such file).
pub fn game_keys_in(dir: &Path) -> Result<Vec<Key>, Errors> {
    let path = dir.join("marionette.json");
    let Ok(text) = std::fs::read_to_string(&path) else {
        return Ok(Vec::new());
    };
    match serde_json::from_str::<Value>(&text) {
        Ok(v) => keys::game_keys(&v),
        // A broken project file is reported where it is read for the game itself.
        Err(_) => Ok(Vec::new()),
    }
}

impl HostSettings {
    /// Settings from the file at `path` (`None`: defaults, changes last for this run) with the
    /// game's own keys. What the file had wrong is in `problems`.
    pub fn open(path: Option<PathBuf>, game: Vec<Key>) -> Self {
        let shown = path
            .as_ref()
            .and_then(|p| p.file_name())
            .map_or_else(|| "settings".to_string(), |n| n.to_string_lossy().into_owned());
        let (settings, problems) = match &path {
            Some(p) => Settings::read(game, p, &shown),
            None => (Settings::new(game), Vec::new()),
        };
        Self {
            path,
            shown,
            settings,
            answered: None,
            generation: 0,
            speed_sent: 1.0,
            problems,
            last: None,
            variant: None,
            strings: engine_l10n::Library::default(),
            project: None,
        }
    }

    /// [`HostSettings::open`] with the keys of the game in `project` (its `marionette.json`).
    /// A malformed game key is reported and the game's keys are left out.
    pub fn for_project(path: Option<PathBuf>, project: &Path) -> Self {
        let mut host = match game_keys_in(project) {
            Ok(game) => Self::open(path, game),
            Err(e) => {
                let mut host = Self::open(path, Vec::new());
                host.note(e.to_string());
                host
            }
        };
        host.variant = variant_in(project);
        host.project = Some(project.to_path_buf());
        match engine_l10n::Library::open(project) {
            Ok(lib) => host.strings = lib,
            Err(e) => host.note(e.to_string()),
        }
        host
    }

    /// The game's string tables, read once when the host opened.
    pub fn strings(&self) -> &engine_l10n::Library {
        &self.strings
    }

    fn note(&mut self, m: String) {
        if self.problems.len() < MAX_PROBLEMS {
            self.problems.push(m);
        }
    }

    /// True when changes are kept in a settings file (a headless run has none).
    pub fn has_file(&self) -> bool {
        self.path.is_some()
    }

    /// The preset with the player's render scale and brightness.
    pub fn quality(&self) -> QualityOverrides {
        let s = &self.settings;
        let mut q = QualityOverrides::preset(s.text("quality")).unwrap_or(QualityOverrides::NONE);
        q.render_scale *= s.number("render_scale", 1.0) as f32;
        q.brightness = s.number("brightness", 1.0) as f32;
        q
    }

    /// Every bus volume: the four built-in buses and each game bus set so far.
    pub fn volumes(&self) -> Vec<(String, f32)> {
        self.settings
            .values()
            .iter()
            .filter_map(|(k, v)| {
                let bus = k.strip_prefix(keys::VOLUME_PREFIX)?;
                Some((bus.to_string(), v.as_f64()? as f32))
            })
            .collect()
    }

    /// The player's caption choices (`a11y.captions` and its two looks, decision 0687).
    pub fn caption_options(&self) -> CaptionOptions {
        let s = &self.settings;
        CaptionOptions {
            on: s.get("a11y.captions") == Some(Value::Bool(true)),
            size: s.number("a11y.caption_size", 1.0) as f32,
            background: s.number("a11y.caption_background", 0.6) as f32,
            volumes: self.volumes().into_iter().collect(),
        }
    }

    /// The player's input options (`input.*`, decision 0689).
    pub fn input_options(&self) -> InputOptions {
        let s = &self.settings;
        let on = |k: &str| s.get(k) == Some(Value::Bool(true));
        InputOptions {
            toggle: s
                .text("input.toggle")
                .split(',')
                .map(str::trim)
                .filter(|a| !a.is_empty())
                .map(str::to_string)
                .collect(),
            press_for_hold: on("input.press_for_hold"),
            dead_zone: s.number("input.dead_zone", 0.0) as f32,
            sensitivity: s.number("input.sensitivity", 1.0) as f32,
            swap_sticks: on("input.swap_sticks"),
            one_hand: OneHand::parse(s.text("input.one_hand")),
        }
    }

    /// The player's accessibility options (`a11y.*`, decision 0688).
    pub fn access_options(&self) -> AccessOptions {
        let s = &self.settings;
        AccessOptions {
            filter: ColorFilter::from_name(s.text("a11y.color_filter")).unwrap_or_default(),
            simulate: false,
            high_contrast: s.get("a11y.high_contrast") == Some(Value::Bool(true)),
            shake: s.number("a11y.shake", 1.0) as f32,
            flashes: s.number("a11y.flashes", 1.0) as f32,
            reduce_motion: s.get("a11y.reduce_motion") == Some(Value::Bool(true)),
        }
    }

    /// How sound is placed (`audio.direction`: `auto`, `pan` or `head`; decision 0508).
    pub fn sound_direction(&self) -> &str {
        self.settings.text("audio.direction")
    }

    /// Whether the player lets the game use eye gaze (`xr.eye_gaze`, decision 0990).
    pub fn eye_gaze(&self) -> bool {
        self.settings.get("xr.eye_gaze") == Some(Value::Bool(true))
    }

    /// The sound device buffer in frames (`audio.buffer`; `None` for `auto`, decision 0502).
    pub fn sound_buffer(&self) -> Option<u32> {
        self.settings.text("audio.buffer").parse().ok()
    }

    /// The window the settings ask for.
    pub fn window(&self) -> WindowChoice {
        let s = &self.settings;
        let cap = s.number("frame_cap", 0.0);
        WindowChoice {
            fullscreen: s.text("window.mode") == "fullscreen",
            size: keys::size(s.text("window.size")),
            present: s.text("sync").to_string(),
            fps_cap: (cap > 0.0).then_some(cap),
            auto_scale: (s.get("auto_scale") == Some(Value::Bool(true))).then(|| AutoScaleChoice {
                min: s.number("auto_scale.min", 0.6) as f32,
                max: s.number("auto_scale.max", 1.0) as f32,
                fps: s.number("auto_scale.fps", 0.0),
            }),
            msaa: self.quality().msaa,
        }
    }

    /// Puts what the settings change into `world`, all unregistered: the quality overrides and
    /// the player's UI scale (each only when it changes something) and the labels of
    /// `{setting:<key>}`.
    pub fn attach(&self, world: &mut World) {
        let q = self.quality();
        if q.is_none() {
            world.remove_resource::<QualityOverrides>();
        } else {
            world.insert_resource(q);
        }
        let ui = self.settings.number("ui_scale", 1.0) as f32;
        if ui == 1.0 {
            world.remove_resource::<UiPlayerScale>();
        } else {
            world.insert_resource(UiPlayerScale { scale: ui });
        }
        let input = self.input_options();
        if input.is_default() {
            world.remove_resource::<InputOptions>();
        } else {
            world.insert_resource(input);
        }
        let access = self.access_options();
        if access.is_default() {
            world.remove_resource::<AccessOptions>();
        } else {
            world.insert_resource(access);
        }
        let mut labels = self.settings.labels();
        // The laid packs' report (decision 0625): `{setting:mods.active}`, `mods.conflicts`,
        // `mods.refused` on the settings screen. Empty without mods.
        labels.extend(engine_host::packs::labels());
        world.insert_resource(SettingLabels { labels });
        // The player's language (decision 0680): built again on each change, so a switch
        // shows at the next frame without a restart. Nothing for a game without tables.
        if !self.strings.is_empty() {
            let t = self.strings.translations(self.settings.text("language"));
            // Images and sounds of that language (`name.<language>.png`, decision 0683).
            if let Some(p) = &self.project {
                engine_host::files::set_language(p, &t.language);
            }
            world.insert_resource(t);
        }
        // A packaged variant: its name and constant, before the first tick (SHP-6).
        if let Some(v) = &self.variant {
            world.insert_resource(v.clone());
        }
    }

    /// The player's game speed as the direct action `time.speed` at `tick`, when the game
    /// allows it and the speed differs from the one sent last (decision 0689). Recorded like
    /// any input, so a replay needs no settings.
    fn game_speed(&mut self, world: &World, tick: u64) -> Option<InputEvent> {
        if !world.contains_resource::<GameSpeedSetting>() {
            return None;
        }
        let want = self.settings.number("game_speed", 1.0) as f32;
        if want == self.speed_sent {
            return None;
        }
        self.speed_sent = want;
        Some(event(tick, GAME_SPEED_ACTION, want))
    }

    /// Before a tick: lays the settings over a newly loaded scene (a scene change drops the
    /// resources), then answers the game's request if it made one. Returns the events to
    /// queue: the answer at `tick` and its end at `tick + 1`.
    pub fn poll(&mut self, world: &mut World, tick: u64) -> Vec<InputEvent> {
        if !world.contains_resource::<SettingLabels>() {
            self.attach(world);
            self.answered = None;
        }
        let mut events: Vec<InputEvent> = self.game_speed(world, tick).into_iter().collect();
        engine_core::captions::update(world, tick, &self.caption_options());
        // A copy of the (small) request, so the world can be changed while acting on it.
        let request = world
            .get_resource::<SettingsRequest>()
            .filter(|r| !r.key.is_empty())
            .cloned();
        let Some(request) = request else {
            self.answered = None;
            return events;
        };
        let written = world
            .get_resource_change_ticks::<SettingsRequest>()
            .map_or(Tick::new(0), |t| t.changed);
        // The game empties a request on its answer's tick and may ask again in that same tick
        // (a dragged slider), so the host need not ever see it empty.
        if self.answered.is_some_and(|(at, w)| tick <= at || w == written) {
            return events;
        }
        self.answered = Some((tick, written));
        let (code, number) = self.change(&request.key, &request.value);
        if code == answer::APPLIED || code == answer::NOT_SAVED {
            self.attach(world);
        }
        events.push(event(tick, ANSWER_ACTION, code));
        events.push(event(tick + 1, ANSWER_ACTION, 0.0));
        if let Some(n) = number {
            events.push(event(tick, VALUE_ACTION, n));
        }
        events
    }

    /// Applies `key` = `text` and writes the file: the answer value and, when applied, the
    /// value as a number.
    pub fn change(&mut self, key: &str, text: &str) -> (f32, Option<f32>) {
        let result = self.settings.set_text(key, text);
        let (code, number) = match result {
            Ok(k) => {
                self.generation += 1;
                let v = self.settings.get(&k.name).unwrap_or(Value::Null);
                let saved = self.save();
                (
                    if saved { answer::APPLIED } else { answer::NOT_SAVED },
                    Some(k.number(&v)),
                )
            }
            Err(e) => {
                let code = if e.0.first().is_some_and(|d| d.code == crate::codes::UNKNOWN_KEY) {
                    answer::UNKNOWN_KEY
                } else {
                    answer::BAD_VALUE
                };
                self.note(e.to_string());
                (code, None)
            }
        };
        self.last = Some(Change {
            key: key.to_string(),
            value: text.to_string(),
            answer: code,
        });
        (code, number)
    }

    /// Writes the file (nothing without one); false, with a problem noted, when it fails.
    fn save(&mut self) -> bool {
        let Some(path) = &self.path else { return true };
        match self.settings.write(path, &self.shown) {
            Ok(()) => true,
            Err(e) => {
                self.note(e.to_string());
                false
            }
        }
    }

    /// Sets values for an operation: all are checked first, then the file is written once.
    pub fn set_values(&mut self, values: &serde_json::Map<String, Value>) -> Result<(), Errors> {
        let mut next = self.settings.clone();
        for (k, v) in values {
            next.set(k, v)?;
        }
        self.settings = next;
        self.generation += 1;
        match &self.path {
            Some(p) => self.settings.write(p, &self.shown),
            None => Ok(()),
        }
    }
}

fn event(tick: u64, action: &str, value: f32) -> InputEvent {
    InputEvent {
        tick,
        input: None,
        action: Some(action.to_string()),
        value,
        ..InputEvent::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_packaged_variant_is_put_in_the_world_and_a_game_folder_has_none() {
        let dir = std::env::temp_dir().join(format!("sproutyard-variant-host-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        // A folder run: no manifest, no variant, nothing added to the world.
        let mut w = World::new();
        HostSettings::for_project(None, &dir).attach(&mut w);
        assert!(w.get_resource::<BuildVariant>().is_none());
        std::fs::write(
            dir.join("game.package.json"),
            r#"{"format":"marionette.package","variant":{"name":"demo","constant":3}}"#,
        )
        .unwrap();
        HostSettings::for_project(None, &dir).attach(&mut w);
        let v = w.resource::<BuildVariant>();
        assert_eq!((v.name.as_str(), v.constant), ("demo", 3.0));
        // A manifest of a game without variants adds none.
        std::fs::write(
            dir.join("game.package.json"),
            r#"{"format":"marionette.package"}"#,
        )
        .unwrap();
        assert!(variant_in(&dir).is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }

    fn ask(w: &mut World, key: &str, value: &str) {
        w.increment_change_tick(); // as every system run does
        w.insert_resource(SettingsRequest {
            key: key.into(),
            value: value.into(),
        });
    }

    #[test]
    fn a_request_is_applied_once_and_answered() {
        let dir = std::env::temp_dir().join(format!("sproutyard-settings-host-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let path = dir.join("settings.json");
        let mut host = HostSettings::open(Some(path.clone()), Vec::new());
        let mut w = World::new();
        assert!(host.poll(&mut w, 0).is_empty());
        assert!(
            w.get_resource::<QualityOverrides>().is_none(),
            "defaults change nothing"
        );
        assert_eq!(w.resource::<SettingLabels>().labels["quality"], "high");

        ask(&mut w, "quality", "low");
        let e = host.poll(&mut w, 5);
        assert_eq!(e.len(), 3);
        assert_eq!((e[0].tick, e[0].value), (5, answer::APPLIED));
        assert_eq!((e[1].tick, e[1].value), (6, 0.0));
        assert_eq!(e[2].action.as_deref(), Some(VALUE_ACTION));
        assert_eq!(e[2].value, 0.0, "low is the first preset");
        assert_eq!(w.resource::<QualityOverrides>().msaa, 1);
        assert_eq!(w.resource::<SettingLabels>().labels["quality"], "low");
        assert!(
            host.poll(&mut w, 6).is_empty(),
            "answered until the game empties it"
        );

        w.resource_mut::<SettingsRequest>().key.clear();
        assert!(host.poll(&mut w, 7).is_empty());
        ask(&mut w, "volume.music", "2");
        let e = host.poll(&mut w, 8);
        assert_eq!(e[0].value, answer::BAD_VALUE);
        w.resource_mut::<SettingsRequest>().key.clear();
        host.poll(&mut w, 9);
        ask(&mut w, "volume.music", "0.5");
        assert_eq!(host.poll(&mut w, 10)[2].value, 0.5);
        assert!(host.volumes().contains(&("music".to_string(), 0.5)));

        // Asked again on the answer's own tick (10): never seen empty, still a new request.
        ask(&mut w, "volume.music", "0.25");
        assert!(host.poll(&mut w, 10).is_empty(), "the answer has not run yet");
        assert_eq!(host.poll(&mut w, 11)[2].value, 0.25);
        ask(&mut w, "volume.music", "0.5");
        assert_eq!(host.poll(&mut w, 12)[2].value, 0.5);

        // The file kept both; a new host (a restart) starts from it.
        let again = HostSettings::open(Some(path), Vec::new());
        assert_eq!(again.settings.text("quality"), "low");
        assert_eq!(again.settings.number("volume.music", 1.0), 0.5);
        assert_eq!(again.window().msaa, 1);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn access_options_reach_the_world_and_defaults_leave_it_alone() {
        let mut host = HostSettings::open(None, Vec::new());
        let mut w = World::new();
        host.poll(&mut w, 0);
        assert!(w.get_resource::<AccessOptions>().is_none());
        ask(&mut w, "a11y.color_filter", "deuteranopia");
        host.poll(&mut w, 1);
        assert_eq!(w.resource::<AccessOptions>().filter, ColorFilter::Deuteranopia);
        w.resource_mut::<SettingsRequest>().key.clear();
        host.poll(&mut w, 2);
        ask(&mut w, "a11y.shake", "0.25");
        host.poll(&mut w, 3);
        assert_eq!(w.resource::<AccessOptions>().shake, 0.25);
        w.resource_mut::<SettingsRequest>().key.clear();
        host.poll(&mut w, 4);
        ask(&mut w, "a11y.color_filter", "sepia");
        assert_eq!(host.poll(&mut w, 5)[0].value, answer::BAD_VALUE);
    }

    #[test]
    fn pacing_settings_survive_a_restart() {
        let dir = std::env::temp_dir().join(format!("sproutyard-settings-pacing-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let path = dir.join("settings.json");
        let mut host = HostSettings::open(Some(path.clone()), Vec::new());
        let w = host.window();
        assert_eq!(
            (w.present.as_str(), w.fps_cap, w.auto_scale),
            ("vsync", None, None)
        );
        for (key, value) in [
            ("sync", "immediate"),
            ("frame_cap", "120"),
            ("auto_scale", "true"),
            ("auto_scale.min", "0.7"),
            ("auto_scale.fps", "90"),
        ] {
            assert_eq!(host.change(key, value).0, answer::APPLIED, "{key}");
        }
        assert_eq!(host.change("auto_scale.min", "0.2").0, answer::BAD_VALUE);
        assert_eq!(host.change("auto_scale.max", "2.5").0, answer::BAD_VALUE);

        // A new host on the same file: the next start of the game.
        let again = HostSettings::open(Some(path), Vec::new()).window();
        assert_eq!(
            (again.present.as_str(), again.fps_cap),
            ("immediate", Some(120.0))
        );
        let auto = again.auto_scale.expect("the automatic scale stayed on");
        assert_eq!((auto.min, auto.max, auto.fps), (0.7, 1.0, 90.0));

        // None of it is put into the world: the simulation cannot see it.
        let mut world = World::new();
        host.attach(&mut world);
        assert!(world.get_resource::<QualityOverrides>().is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
