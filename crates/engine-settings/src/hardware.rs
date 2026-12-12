//! First-run hardware check (decision 0622, roadmap SHP-9).
//!
//! On a player's first start the host draws a fixed offscreen test per quality preset, from
//! the highest down, and keeps the first preset whose frame times hold the target. The
//! drawing lives in the CLI; this module is the decision and the "only once" marker, so it
//! is testable with supplied timings.

use crate::host::HostSettings;
use engine_core::quality::PRESETS;
use serde_json::{Value, json};

/// The key that says the check has run. The player can set it false to run it again.
pub const CHECKED_KEY: &str = "hardware.checked";
/// Frame time a preset must hold: 60 frames a second.
pub const TARGET_MS: f32 = 1000.0 / 60.0;
/// Share of frames that must be at or under the target (the 95th percentile frame time).
pub const PERCENTILE: f32 = 0.95;

/// The frame time at `PERCENTILE` of `ms`; `None` for no frames or a time that is not a number.
pub fn percentile_ms(ms: &[f32]) -> Option<f32> {
    if ms.is_empty() || ms.iter().any(|t| !t.is_finite()) {
        return None;
    }
    let mut sorted = ms.to_vec(); // sorted copy: the caller keeps the draw order
    sorted.sort_by(f32::total_cmp);
    let at = ((sorted.len() - 1) as f32 * PERCENTILE).ceil() as usize;
    sorted.get(at).copied()
}

/// Tries the presets from the highest down; `measure(name)` draws the test at that preset and
/// returns its frame times in milliseconds (`None`: it could not draw). Returns the first
/// preset that holds `target_ms`; if none does, `low`. `None` when nothing could be drawn,
/// so the check is tried again at the next start.
pub fn pick_preset(
    target_ms: f32,
    mut measure: impl FnMut(&str) -> Option<Vec<f32>>,
) -> Option<&'static str> {
    let mut drew = false;
    for name in PRESETS.iter().rev() {
        let Some(p) = measure(name).as_deref().and_then(percentile_ms) else {
            continue;
        };
        drew = true;
        if p <= target_ms {
            return Some(name);
        }
    }
    drew.then_some(PRESETS[0])
}

impl HostSettings {
    /// True when this run has a settings file and the check has not run for it yet.
    /// A headless run (no file) never checks.
    pub fn needs_hardware_check(&self) -> bool {
        self.has_file() && self.settings.get(CHECKED_KEY).and_then(|v| v.as_bool()) != Some(true)
    }

    /// Runs the check once: picks a preset with [`pick_preset`], stores it with the marker in
    /// one write and returns it. `None` when no check was needed or nothing could be drawn.
    pub fn first_run_check(&mut self, measure: impl FnMut(&str) -> Option<Vec<f32>>) -> Option<&'static str> {
        if !self.needs_hardware_check() {
            return None;
        }
        let preset = pick_preset(TARGET_MS, measure)?;
        let mut values = serde_json::Map::new();
        values.insert("quality".to_string(), json!(preset));
        values.insert(CHECKED_KEY.to_string(), Value::Bool(true));
        match self.set_values(&values) {
            Ok(()) => Some(preset),
            Err(e) => {
                self.problems.push(e.to_string());
                None
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn timings(name: &str) -> Option<Vec<f32>> {
        // A machine that draws high at 30 ms, medium at 20 ms and low at 10 ms.
        let ms = match name {
            "high" => 30.0,
            "medium" => 20.0,
            _ => 10.0,
        };
        Some(vec![ms; 40])
    }

    #[test]
    fn the_highest_preset_that_holds_the_target_is_picked() {
        assert_eq!(pick_preset(TARGET_MS, timings), Some("low"));
        let fast = |n: &str| Some(vec![if n == "high" { 8.0 } else { 4.0 }; 40]);
        assert_eq!(pick_preset(TARGET_MS, fast), Some("high"));
        let mid = |n: &str| {
            Some(vec![
                if n == "low" {
                    5.0
                } else if n == "medium" {
                    15.0
                } else {
                    25.0
                };
                40
            ])
        };
        assert_eq!(pick_preset(TARGET_MS, mid), Some("medium"));
    }

    #[test]
    fn a_machine_that_misses_every_preset_gets_low_and_no_drawing_gets_nothing() {
        assert_eq!(pick_preset(TARGET_MS, |_| Some(vec![50.0; 10])), Some("low"));
        assert_eq!(pick_preset(TARGET_MS, |_| None), None);
        assert_eq!(pick_preset(TARGET_MS, |_| Some(vec![f32::NAN])), None);
    }

    #[test]
    fn one_hitch_does_not_lower_the_preset_but_many_do() {
        let mut ms = vec![10.0; 100];
        ms[3] = 80.0;
        assert_eq!(percentile_ms(&ms), Some(10.0));
        for slot in ms.iter_mut().take(10) {
            *slot = 80.0;
        }
        assert_eq!(percentile_ms(&ms), Some(80.0));
    }

    #[test]
    fn the_check_runs_once_and_not_without_a_file() -> std::io::Result<()> {
        let dir = engine_host::temp_dir("hardware-check")?;
        let file = dir.path().join(crate::FILE_NAME);
        let mut host = HostSettings::open(Some(file.clone()), Vec::new());
        assert!(host.needs_hardware_check());
        assert_eq!(host.first_run_check(timings), Some("low"));
        assert_eq!(host.settings.text("quality"), "low");
        assert!(!host.needs_hardware_check());
        assert_eq!(host.first_run_check(timings), None, "not twice");
        let again = HostSettings::open(Some(file), Vec::new());
        assert_eq!(again.settings.text("quality"), "low");
        assert!(!again.needs_hardware_check(), "kept in the file");
        let mut headless = HostSettings::open(None, Vec::new());
        assert_eq!(headless.first_run_check(timings), None);
        assert_eq!(headless.settings.text("quality"), "high");
        Ok(())
    }

    #[test]
    fn nothing_drawn_leaves_the_check_for_the_next_start() -> std::io::Result<()> {
        let dir = engine_host::temp_dir("hardware-check-none")?;
        let mut host = HostSettings::open(Some(dir.path().join(crate::FILE_NAME)), Vec::new());
        assert_eq!(host.first_run_check(|_| None), None);
        assert!(host.needs_hardware_check());
        Ok(())
    }
}
