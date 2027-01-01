//! Example game that plays with others, written against the supported surface (`engine-sdk`)
//! and nothing else of the engine (decision 0817): every player walks one marker of a shared
//! world, and a menu hosts, joins by code, leaves and comes back.
//!
//! - [`WalkModule`] moves each [`Walker`] with the actions of the player in its slot.
//! - [`menu`] is the session function: the engine calls it after each tick, in a window and
//!   in a headset alike.
//! - [`engine`] puts both on top of the built-in engine.
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
#![deny(clippy::clone_on_ref_ptr)]

use bevy_ecs::prelude::*;
use bevy_reflect::Reflect;
use engine_sdk::{
    ActionState, Engine, Errors, FixedStep, HostAt, JoinAt, Module, Registry, SessionFn, SessionNews,
    SessionOptions, Stage, Transform,
};

/// The marker of the player in `slot`. Needs `Transform`.
#[derive(Component, Reflect, Debug, Clone, Copy, PartialEq)]
pub struct Walker {
    /// The player's slot, from 0.
    pub slot: u32,
    /// Meters per second at full stick.
    pub speed: f32,
}

/// What the menu needs to meet the others. A text field of a panel writes `code` and `name`
/// (`"to": "c:<entity>.Lobby.code"`).
#[derive(Component, Reflect, Debug, Clone, PartialEq, Default)]
pub struct Lobby {
    /// `host:port` of the relay the players meet at.
    pub relay: String,
    /// The code another player's screen shows.
    pub code: String,
    /// What the others see this player called.
    pub name: String,
}

/// The game's module.
pub struct WalkModule;

impl Module for WalkModule {
    fn name(&self) -> &'static str {
        "walk"
    }

    fn register(&self, r: &mut Registry) {
        r.register_component::<Walker>();
        r.register_component::<Lobby>();
    }

    fn add_systems(&self, schedule: &mut Schedule) {
        schedule.add_systems(walk.in_set(Stage::Logic));
    }
}

/// Alone, the player walks the first marker; in a session each walks its own.
fn walk(
    step: Option<Res<FixedStep>>,
    actions: Option<Res<ActionState>>,
    mut q: Query<(&Walker, &mut Transform)>,
) {
    let (Some(step), Some(actions)) = (step, actions) else {
        return;
    };
    for (w, mut t) in &mut q {
        let mut way = actions.value(&format!("p{}.walk", w.slot));
        if w.slot == 0 {
            way += actions.value("walk"); // zero while a session plays
        }
        if way != 0.0 {
            t.translation.x += way * w.speed * step.dt;
        }
    }
}

/// The session menu. What it remembers it owns: the engine makes one for each run.
pub fn menu() -> SessionFn {
    Box::new(|world, session| {
        while let Some(news) = session.news() {
            // A world that went out of step is a bug; the host gives it the right one again.
            if let SessionNews::OutOfStep { slot, .. } = news
                && session.hosts()
            {
                session.resync(slot);
            }
        }
        // This player's own presses, in a session and alone.
        let Some(actions) = session.actions(world) else {
            return;
        };
        let pressed = ["host", "join", "leave", "rejoin"].map(|a| actions.just_pressed(a));
        if !pressed.contains(&true) {
            return;
        }
        let Some(mut lobbies) = world.try_query::<&Lobby>() else {
            return;
        };
        let Some(lobby) = lobbies.iter(world).next() else {
            return;
        };
        let options = SessionOptions {
            name: lobby.name.clone(), // the session keeps it past this tick
            actions: vec!["walk".into()],
            ..SessionOptions::default()
        };
        let relay = lobby.relay.clone(); // kept for a later rejoin, like the code
        match pressed {
            [true, ..] => session.host(HostAt::Relay(relay), options),
            [_, true, ..] => {
                let code = lobby.code.clone();
                session.join(JoinAt::Code { relay, code }, options);
            }
            [_, _, true, _] => session.leave(),
            // False when it was in no session: nothing to come back to.
            _ => {
                session.rejoin();
            }
        }
    })
}

/// The built-in engine with this game's module and menu.
///
/// # Errors
///
/// When two modules share a name.
pub fn engine() -> Result<Engine, Errors> {
    Engine::builder().module(WalkModule).sessions(menu).build()
}
