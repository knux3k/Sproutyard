//! `sproutyard standin`: plays a script into the SteamVR stand-in driver (decision 0910).

use engine_core::{Diagnostic, Errors};
use engine_standin::play::{self, PlayOptions};
use engine_standin::script::Script;
use serde_json::{Value, json};
use std::path::Path;

pub fn run(script: &str, port: u16, hz: f64, hold: f64, wait: Option<f64>) -> Result<Value, Errors> {
    let events = engine_input::load_events(Path::new(script), script)?;
    let s = Script::from_events(&events);
    let marker = play::marker_path().ok_or_else(|| {
        Errors::from(
            Diagnostic::error(play::codes::SETUP, "no folder for the stand-in's marker file")
                .fix("set SPROUTYARD_STANDIN_MARKER to a file path"),
        )
    })?;
    let o = PlayOptions {
        port,
        hz,
        hold_seconds: hold,
        wait_for_driver: wait,
        marker,
    };
    let played = play::play(&s, &o)?;
    let mut report = played.to_json(&s);
    if let Some(m) = report.as_object_mut() {
        m.insert("ok".into(), json!(true));
        m.insert("command".into(), json!("standin"));
    }
    Ok(report)
}
