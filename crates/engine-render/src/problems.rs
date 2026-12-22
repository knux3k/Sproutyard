//! What a running game does with the renderer's diagnostics (decision 0773).
//!
//! [`Renderer::prepare`](crate::Renderer::prepare) returns a diagnostic for everything a frame
//! asked for that cannot be drawn. Before the first drawn frame an error ends the run, so a
//! scene with a wrong path fails where its author sees it. Once a game is on screen the same
//! diagnostic is told once and the frame is drawn without the broken part: a missing sprite
//! must not cost a player the game.
//!
//! Ownership: [`Problems`] owns copies of the messages it has told, at most [`MOST_TOLD`].

use crate::extract::CameraData;
use engine_core::{Diagnostic, Errors, Severity};
use std::collections::BTreeSet;

/// Different problems told in one run; later ones are left out, so neither the set nor a log
/// grows without end when a message names something new every frame.
pub const MOST_TOLD: usize = 64;

/// The diagnostics a run has told so far. The host's loop holds one for the whole run: a new
/// GPU device (decision 0613) does not make it forget that the game is running.
#[derive(Debug, Default)]
pub struct Problems {
    drawn: bool,
    told: BTreeSet<String>,
    /// The camera last drawn from.
    camera: Option<CameraData>,
}

impl Problems {
    /// Sorts one frame's diagnostics: `Err` when the run must stop (an error before anything
    /// was drawn), else the ones not told before, for the host to log. The frame is then drawn.
    pub fn sift(&mut self, found: Vec<Diagnostic>) -> Result<Vec<Diagnostic>, Errors> {
        if !self.drawn && found.iter().any(is_error) {
            return Err(Errors(found));
        }
        self.drawn = true;
        Ok(self.new_ones(found))
    }

    /// The camera to draw from: the one found, or, once a frame was drawn, the last one, held
    /// where it was. A script that destroys the camera costs the player the view, not the
    /// game. The second value is what to log.
    pub fn camera(
        &mut self,
        found: Result<CameraData, Errors>,
    ) -> Result<(CameraData, Vec<Diagnostic>), Errors> {
        match (found, self.camera) {
            (Ok(camera), _) => {
                self.camera = Some(camera);
                Ok((camera, Vec::new()))
            }
            (Err(e), Some(last)) if self.drawn => Ok((last, self.new_ones(e.0))),
            (Err(e), _) => Err(e),
        }
    }

    /// For a picture made on request: every error is returned, whenever it comes; warnings
    /// not told before are for the host to log.
    pub fn strict(&mut self, found: Vec<Diagnostic>) -> Result<Vec<Diagnostic>, Errors> {
        if found.iter().any(is_error) {
            return Err(Errors(found));
        }
        Ok(self.new_ones(found))
    }

    fn new_ones(&mut self, mut found: Vec<Diagnostic>) -> Vec<Diagnostic> {
        // By message, not by entity: a hundred entities with one missing image are one problem.
        found.retain(|d| {
            self.told.len() < MOST_TOLD && !self.told.contains(&d.message) && {
                // The set outlives the frame's diagnostics, so it keeps its own copy.
                self.told.insert(d.message.clone())
            }
        });
        found
    }
}

fn is_error(d: &Diagnostic) -> bool {
    d.severity == Severity::Error
}

/// Writes diagnostics to standard error, for hosts with no log of their own.
pub(crate) fn print(problems: &[Diagnostic]) {
    for d in problems {
        eprintln!("render: {d}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn error(m: &str) -> Diagnostic {
        Diagnostic::error("render.asset", m)
    }

    #[test]
    fn an_error_stops_only_before_the_first_frame() {
        let mut p = Problems::default();
        assert!(p.sift(vec![error("gone.png")]).is_err());
        let warned = p.sift(vec![Diagnostic::warning("render.crowd_cards", "no cards")]);
        assert_eq!(
            warned.map(|w| w.len()).ok(),
            Some(1),
            "a warning never stops a run"
        );
        assert_eq!(p.sift(vec![error("gone.png")]).map(|w| w.len()).ok(), Some(1));
        let again = p.sift(vec![error("gone.png"), error("gone.png")]);
        assert_eq!(again.map(|w| w.len()).ok(), Some(0), "told once");
    }

    #[test]
    fn a_lost_camera_leaves_the_last_view() {
        let mut p = Problems::default();
        let frame = |json: &str| {
            let modules = Default::default();
            let sim = engine_core::Sim::with_modules(json, None, 1, modules, ".".into()).unwrap();
            crate::gpu::pick_camera(&crate::extract::extract(&sim.world), None)
        };
        let seen = r#"{"format":"marionette.scene","version":1,"entities":[{"id":7,"components":{"Camera":{"projection":{"Perspective":{"fov_y_degrees":60,"near":0.1,"far":100}},"clear_color":{"r":0,"g":0,"b":0,"a":1}},"Transform":{"translation":{"x":0,"y":0,"z":0},"rotation":{"x":0,"y":0,"z":0,"w":1},"scale":{"x":1,"y":1,"z":1}}}}]}"#;
        let blind = r#"{"format":"marionette.scene","version":1,"entities":[]}"#;
        assert!(p.camera(frame(blind)).is_err(), "nothing drawn yet");
        assert_eq!(p.camera(frame(seen)).unwrap().0.entity, 7);
        p.sift(Vec::new()).unwrap();
        let (camera, told) = p.camera(frame(blind)).unwrap();
        assert_eq!((camera.entity, told.len()), (7, 1));
        assert_eq!(p.camera(frame(blind)).unwrap().1.len(), 0, "told once");
    }

    #[test]
    fn a_picture_on_request_fails_on_any_error() {
        let mut p = Problems::default();
        assert!(p.strict(Vec::new()).is_ok());
        assert!(p.strict(vec![error("gone.png")]).is_err());
        assert!(p.strict(vec![Diagnostic::warning("c", "w")]).is_ok());
    }

    #[test]
    fn what_is_remembered_is_bounded() {
        let mut p = Problems::default();
        let told: usize = (0..1000)
            .map(|i| {
                p.sift(vec![Diagnostic::warning("c", format!("w{i}"))])
                    .map_or(0, |w| w.len())
            })
            .sum();
        assert_eq!((told, p.told.len()), (MOST_TOLD, MOST_TOLD));
    }
}
