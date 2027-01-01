//! The player's seat in a session while a game runs in a window or a headset (decision 0817):
//! the [`Session`], the game's function that drives it, and the clock the session is given.
//!
//! The live hooks own one `Seat` by value and call it around every tick. The labels it writes
//! (`{setting:session.status}` and its kin) are presentation, as the settings' are: the shared
//! world never holds them.

use engine_core::Sim;
use engine_core::tokens::SettingLabels;
use engine_core::ui::CLOSE_ACTION;
use engine_net::{MakeSessionFn, Micros, Session, SessionFn, SessionPhase};
use serde_json::{Value, json};
use std::time::{Duration, Instant};

pub(crate) struct Seat {
    pub(crate) session: Session,
    game: SessionFn,
    clock: Instant,
    shared_ticks: u64,
}

impl Seat {
    pub(crate) fn new(make: MakeSessionFn) -> Self {
        Self {
            session: Session::new(),
            game: make(),
            clock: Instant::now(),
            shared_ticks: 0,
        }
    }

    fn now(&self) -> Micros {
        self.clock.elapsed().as_micros() as Micros
    }

    pub(crate) fn run_tick(&mut self, sim: &mut Sim, due: bool) -> bool {
        let now = self.now();
        self.session.run_tick(sim, due, now)
    }

    /// After a tick: the session takes what it needs from the world, then the game's function
    /// sees the tick's presses.
    pub(crate) fn tick(&mut self, sim: &mut Sim) {
        let now = self.now();
        self.session.ticked(sim, now);
        self.shared_ticks += u64::from(self.session.phase() == SessionPhase::Playing);
        // The player closes the game: that is this machine's alone. It leaves, and the close
        // reaches the world, now its own, which may still save or ask.
        if self.session.phase() == SessionPhase::Playing
            && self
                .session
                .actions(&sim.world)
                .is_some_and(|a| a.just_pressed(CLOSE_ACTION))
        {
            self.session.leave();
        }
        (self.game)(&sim.world, &mut self.session);
    }

    pub(crate) fn frame(&mut self, sim: &mut Sim) {
        let now = self.now();
        self.session.frame(sim, now);
        let Some(mut shown) = sim.world.get_resource_mut::<SettingLabels>() else {
            return;
        };
        for (key, text) in self.labels() {
            if shown.labels.get(key) != Some(&text) {
                shown.labels.insert(key.into(), text);
            }
        }
    }

    fn status(&self) -> &'static str {
        match self.session.phase() {
            SessionPhase::Off => "off",
            SessionPhase::Opening => "opening",
            SessionPhase::Joining => "joining",
            SessionPhase::Playing if self.session.hosts() => "hosting",
            SessionPhase::Playing => "playing",
        }
    }

    fn labels(&self) -> [(&'static str, String); 4] {
        let names: Vec<String> = self
            .session
            .players()
            .into_iter()
            .map(|p| match p.name.is_empty() {
                true => format!("{}", p.slot + 1),
                false => p.name,
            })
            .collect();
        [
            ("session.status", self.status().into()),
            ("session.code", self.session.code().unwrap_or_default().into()),
            ("session.players", names.join(", ")),
            (
                "session.problem",
                self.session.problem().unwrap_or_default().into(),
            ),
        ]
    }

    /// Ends the session with the game: the others hear of it, and the run's report says how
    /// it went.
    pub(crate) fn finish(mut self) -> Value {
        let (compared, differed) = self.session.compared();
        let report = json!({
            "status": self.status(),
            "slot": self.session.slot(),
            "players": self.session.players().len(),
            "shared_ticks": self.shared_ticks,
            "hashes_compared": compared,
            "hashes_differed": differed,
            "problem": self.session.problem(),
        });
        while self.session.quit(self.now()) {
            std::thread::sleep(Duration::from_millis(1));
        }
        report
    }
}
