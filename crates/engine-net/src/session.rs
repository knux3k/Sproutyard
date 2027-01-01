//! A lockstep session run from inside a game (package NET-21, decision 0817).
//!
//! [`Session`] is what a game's menus talk to: host, join, watch, leave, who is here, what
//! happened. It owns everything a session needs (the link, the [`Host`] or [`Client`], this
//! player's input) and decides which ticks the game runs: a loop asks [`Session::run_tick`]
//! before each tick and calls [`Session::ticked`] after it. With no session it answers what
//! the loop would have done anyway.
//!
//! For C readers: `Session` is one struct with a tagged union inside (`State`), no generics
//! and no callbacks. The link, the host or client and the snapshot packer are owned by value
//! and freed with it. The simulation is never kept: each call borrows it (`&mut Sim`) for its
//! duration. Two short threads exist at times: one opens a link (looking a relay's name up can
//! take seconds), one packs join snapshots; both hand their result over by value.
//!
//! It reads no clock: callers pass `now` in microseconds, any start, never backwards.

use crate::link::{self, Open, Wire};
use crate::lockstep::{OTHER_CONTENT, WATCHER_SLOT};
use crate::packer::Packer;
use crate::sim::{forget_players, module_names, resume_session};
use crate::stream::StreamSpec;
use crate::{
    Client, Datagram, Endpoint, Host, HostPace, LinkConditions, LockstepConfig, Micros, PeerId, RosterEvent,
    SessionEvent, Transport, apply_frame, decode_snapshot, udp,
};
use bevy_ecs::world::World;
use engine_core::actions::ActionState;
use engine_core::builtin::{DEFAULT_DT, FixedStep};
use engine_core::module::SharedPlay;
use engine_core::{Diagnostic, Errors, Sim};
use engine_input::{InputEvent, LocalInput};
use std::collections::{BTreeMap, VecDeque};
use std::net::SocketAddr;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, TryRecvError};

/// Events kept for a game that does not read them; older ones go first.
const MAX_EVENTS: usize = 64;
/// Frames a client holds before it runs more than its loop's pace asks.
const SMOOTH: usize = 4;
/// Real time a frame may spend on ticks its pace did not ask for, in microseconds.
const CATCH_UP: Micros = 8_000;
/// Most such ticks in one frame, whatever they cost.
const CATCH_UP_TICKS: u32 = 64;
/// How long a goodbye may take to arrive before the link is dropped.
const GOODBYE: Micros = 2_000_000;

fn err(message: impl Into<String>) -> Errors {
    Diagnostic::error(link::CODE, message).into()
}

/// A game's session function (`EngineBuilder::sessions`): called after every tick with the
/// world, to read only, and the session. The tick's presses are in [`Session::actions`].
pub type SessionFn = Box<dyn FnMut(&World, &mut Session)>;
/// Makes the function for one run; what it remembers it owns.
pub type MakeSessionFn = fn() -> SessionFn;

/// Where a session is opened.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HostAt {
    /// A UDP address of this machine, such as `0.0.0.0:7777` (port 0: any free one).
    Address(String),
    /// A room on the relay at `host:port`; players join by [`Session::code`].
    Relay(String),
}

/// Where a session is joined.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum JoinAt {
    /// The host's `ip:port`.
    Address(String),
    /// The room with this join code on the relay at `relay` (`host:port`).
    Code {
        /// The relay's `host:port`.
        relay: String,
        /// The code the host shows.
        code: String,
    },
}

/// How this player takes part. Every player of a session uses the same `actions` and
/// `streams`, which the default takes from the scene's action map.
#[derive(Debug, Clone)]
pub struct SessionOptions {
    /// What the others see this player called, at most 48 bytes. Nobody checks it.
    pub name: String,
    /// Host: how many may play, the host included.
    pub max_players: u8,
    /// Host: a player who drops keeps its slot this many seconds.
    pub rejoin_seconds: f32,
    /// Seconds of silence after which a player, or the host, is gone.
    pub timeout_seconds: f32,
    /// When the host goes, the player in the lowest slot hosts on.
    pub migrate: bool,
    /// The actions that travel. Empty: every action of the scene's action map.
    pub actions: Vec<String>,
    /// Values sent as a stream, such as hand poses (decision 0812).
    pub streams: Vec<StreamSpec>,
    /// Never use a direct path to another player, only the relay.
    pub relay_only: bool,
}

impl Default for SessionOptions {
    fn default() -> Self {
        Self {
            name: String::new(),
            max_players: 8,
            rejoin_seconds: 120.0,
            timeout_seconds: 10.0,
            migrate: true,
            actions: Vec::new(),
            streams: Vec::new(),
            relay_only: false,
        }
    }
}

/// Where a [`Session`] is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SessionPhase {
    /// No session: the game runs on its own.
    Off,
    /// The link is being opened; the game still runs on its own.
    Opening,
    /// The host was asked; the game still runs on its own.
    Joining,
    /// The shared world runs.
    Playing,
}

/// What happened in a session.
#[derive(Debug, Clone, PartialEq)]
pub enum SessionNews {
    /// This machine hosts now; with a relay, [`Session::code`] is there (and a relay that
    /// restarts gives another, told again).
    Hosting,
    /// This player is in: the shared world is in place, and `slot` is its slot (`None`: it
    /// watches).
    Joined {
        /// This player's slot.
        slot: Option<u8>,
    },
    /// The world is on its way: bytes so far of all.
    Progress {
        /// Bytes that came.
        done: u64,
        /// Bytes in all.
        total: u64,
    },
    /// Another player came.
    PlayerJoined {
        /// The player's slot.
        slot: u8,
    },
    /// Another player went.
    PlayerLeft {
        /// The slot that is free now, or kept for the player to come back.
        slot: u8,
    },
    /// The host went and the player in `slot` hosts on ([`Session::hosts`]: this one).
    HostChanged {
        /// The new host's slot.
        slot: u8,
    },
    /// A player's machine does not keep up; for a client, this one.
    Behind {
        /// The player's slot.
        slot: u8,
        /// Ticks it has not run.
        ticks: u64,
    },
    /// That player is back in step.
    CaughtUp {
        /// The player's slot.
        slot: u8,
    },
    /// The world of the player in `slot` differs from the host's at `tick`: an engine or game
    /// bug. The host may give it the world again with [`Session::resync`].
    OutOfStep {
        /// The player's slot.
        slot: u8,
        /// The tick compared.
        tick: u64,
    },
    /// Host: someone was not let in, and why.
    TurnedAway {
        /// The reason.
        reason: String,
    },
    /// The session is over for this machine, which was not asked for with
    /// [`Session::leave`]. The world stays as it is, and the game runs on its own.
    Ended {
        /// Why, in words for the player.
        reason: String,
    },
}

/// One player of a session.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionPlayer {
    /// The slot: the player's actions are `p<slot>.<action>` in the shared world.
    pub slot: u8,
    /// Its address in the link.
    pub peer: u64,
    /// The name it gave, perhaps empty. Not checked: two players may say the same.
    pub name: String,
    /// The player at this machine.
    pub here: bool,
}

/// What the game asked for, done at the next [`Session::poll`].
enum Wish {
    Host(HostAt),
    Join { at: JoinAt, watch: bool, token: u64 },
    Leave,
}

/// What a link is opened for.
enum Role {
    Host,
    Client { host: PeerId, watch: bool, token: u64 },
}

type Opened = Result<(Wire, SocketAddr), Errors>;

enum State {
    Off,
    /// A thread looks names up and binds the socket.
    Dialing(Receiver<Opened>, Role),
    /// The relay is asked for the room.
    Opening(Wire, Role),
    Hosting(Box<Host>),
    Client(Box<Client>),
}

/// A session of this game with other machines; see the module documentation.
pub struct Session {
    options: SessionOptions,
    cfg: LockstepConfig,
    state: State,
    wish: Option<Wish>,
    net: Option<Endpoint<Wire>>,
    /// A link whose goodbye is on its way, with the peers it goes to, until this time.
    closing: Option<(Endpoint<Wire>, Vec<PeerId>, Micros)>,
    address: Option<SocketAddr>,
    /// The code last told.
    code: Option<String>,
    local: Option<LocalInput>,
    packer: Option<Packer>,
    /// Client: the shared world is in place. Host: always while it hosts.
    playing: bool,
    /// The host's world is being put in place: the slot, and the tick it will be at.
    arriving: Option<(u8, u64)>,
    /// A tick ran whose hash and snapshots are still to be taken.
    unsettled: bool,
    /// The input to give back to a world the session left, once no world is being built.
    untidy: Option<LocalInput>,
    /// Where and how this player last joined, for [`Session::rejoin`].
    last: Option<(JoinAt, SessionOptions)>,
    token: u64,
    events: VecDeque<SessionNews>,
    problem: Option<String>,
    pace: Option<HostPace>,
    frame_start: Micros,
    tick_start: Micros,
    polled: Option<Micros>,
    next_flush: Micros,
    ran: u32,
    catching: u32,
}

impl Default for Session {
    fn default() -> Self {
        Self::new()
    }
}

impl Session {
    /// No session yet.
    pub fn new() -> Self {
        Self {
            options: SessionOptions::default(),
            cfg: LockstepConfig::default(),
            state: State::Off,
            wish: None,
            net: None,
            closing: None,
            address: None,
            code: None,
            local: None,
            packer: None,
            playing: false,
            arriving: None,
            unsettled: false,
            untidy: None,
            last: None,
            token: 0,
            events: VecDeque::new(),
            problem: None,
            pace: None,
            frame_start: 0,
            tick_start: 0,
            polled: None,
            next_flush: 0,
            ran: 0,
            catching: 0,
        }
    }

    // What the game asks for.

    /// Opens the world this game runs now to others. [`SessionNews::Hosting`] follows. A
    /// session under way is left first.
    pub fn host(&mut self, at: HostAt, options: SessionOptions) {
        self.options = options;
        self.wish = Some(Wish::Host(at));
    }

    /// Joins a session as a player. The world this game runs goes on until the host's takes
    /// its place ([`SessionNews::Joined`]); [`SessionNews::Ended`] follows when it cannot.
    pub fn join(&mut self, at: JoinAt, options: SessionOptions) {
        self.ask(at, options, false, 0);
    }

    /// Joins a session to watch: no slot, no input.
    pub fn watch(&mut self, at: JoinAt, options: SessionOptions) {
        self.ask(at, options, true, 0);
    }

    /// Joins the session this player was last in, in its old slot while the host keeps it.
    /// False when it was in none.
    pub fn rejoin(&mut self) -> bool {
        let Some((at, options)) = self.last.take() else {
            return false;
        };
        let token = self.token;
        self.ask(at, options, false, token);
        true
    }

    fn ask(&mut self, at: JoinAt, options: SessionOptions, watch: bool, token: u64) {
        self.options = options;
        self.wish = Some(Wish::Join { at, watch, token });
    }

    /// Leaves the session. The world stays as it is and belongs to this game alone; for the
    /// others the session goes on, with another host if this one hosted.
    pub fn leave(&mut self) {
        self.wish = Some(Wish::Leave);
    }

    /// Host: gives the player in `slot` the world again ([`SessionNews::OutOfStep`]).
    pub fn resync(&mut self, slot: u8) {
        if let State::Hosting(h) = &mut self.state {
            h.resync_later(slot);
        }
    }

    // What the game reads.

    /// Where the session is.
    pub fn phase(&self) -> SessionPhase {
        match &self.state {
            State::Off => SessionPhase::Off,
            State::Dialing(..) | State::Opening(..) => SessionPhase::Opening,
            _ if self.playing => SessionPhase::Playing,
            _ => SessionPhase::Joining,
        }
    }

    /// Whether this machine is the host.
    pub fn hosts(&self) -> bool {
        matches!(self.state, State::Hosting(_))
    }

    /// The next thing that happened.
    pub fn news(&mut self) -> Option<SessionNews> {
        self.events.pop_front()
    }

    /// The join code of the room this machine opened, or joined.
    pub fn code(&self) -> Option<&str> {
        self.code.as_deref()
    }

    /// The address of this machine's socket while a session is open.
    pub fn address(&self) -> Option<SocketAddr> {
        self.address
    }

    /// Why the last session ended, or the last join did not work, in words; `None` once the
    /// game asks for another.
    pub fn problem(&self) -> Option<&str> {
        self.problem.as_deref()
    }

    /// Host: how many times a player's world was compared with this one, and how many of them
    /// differed.
    pub fn compared(&self) -> (u64, u64) {
        match &self.state {
            State::Hosting(h) => h.hashes_compared(),
            _ => (0, 0),
        }
    }

    /// This player's slot; `None` without a session and for a watcher.
    pub fn slot(&self) -> Option<u8> {
        let slot = match &self.state {
            State::Hosting(h) => Some(h.local_slot()),
            State::Client(c) if self.playing => c.slot(),
            _ => None,
        };
        slot.filter(|&s| s != WATCHER_SLOT)
    }

    /// Who plays, by slot. It is not part of the simulation: the shared world knows the slots
    /// ([`crate::NetPlayers`]), and no machine's own.
    pub fn players(&self) -> Vec<SessionPlayer> {
        let (slots, names) = match &self.state {
            State::Hosting(h) => (h.slots(), h.names()),
            State::Client(c) if self.playing => (c.roster(), c.names()),
            _ => return Vec::new(),
        };
        let here = self.slot();
        slots
            .iter()
            .map(|(&slot, &peer)| SessionPlayer {
                slot,
                peer: peer.0,
                name: names.get(&slot).cloned().unwrap_or_default(), // the list outlives this borrow
                here: Some(slot) == here,
            })
            .collect()
    }

    /// The actions of the player at this machine, by their plain names, whether there is a
    /// session or not: what a menu reads, since in a session they are not in the world.
    pub fn actions<'a>(&'a self, world: &'a World) -> Option<&'a ActionState> {
        match &self.local {
            Some(l) => Some(l.actions()),
            None => world.get_resource::<ActionState>(),
        }
    }

    // What the game's loop calls.

    /// Gives this player's input to the session. False, with nothing taken, without a shared
    /// world: it goes into the simulation as always.
    pub fn feed(&mut self, sim: &Sim, events: &[InputEvent]) -> Result<bool, Errors> {
        match self.local.as_mut() {
            Some(l) => l.feed(events, sim.tick()).map(|()| true),
            None => Ok(false),
        }
    }

    /// Sets this player's actions directly (a bot, a test). Does nothing without a session.
    pub fn set_local(&mut self, sim: &Sim, values: &BTreeMap<String, f32>) -> Result<(), Errors> {
        let now = sim.tick();
        let events: Vec<InputEvent> = values
            .iter()
            .map(|(name, &value)| InputEvent {
                tick: now,
                action: Some(name.clone()), // the queue owns its events
                value,
                ..InputEvent::default()
            })
            .collect();
        self.feed(sim, &events).map(|_| ())
    }

    /// Once per frame, after its ticks (and in frames that ran none): does what the game
    /// asked for, reads the network and sends.
    pub fn frame(&mut self, sim: &mut Sim, now: Micros) {
        self.poll(sim, now);
        self.flush(now);
        self.frame_start = now;
        self.ran = 0;
    }

    /// Whether the next tick runs now. `due` is whether the loop's own clock says so. True:
    /// the tick's input is in the simulation; run `Sim::step` once, then call
    /// [`Session::ticked`]. Ask only when the simulation may step (no scene change held, no
    /// world being built).
    pub fn run_tick(&mut self, sim: &mut Sim, due: bool, now: Micros) -> bool {
        if !self.playing && self.wish.is_none() && matches!(self.state, State::Off) {
            return due;
        }
        self.settle(sim);
        if self.polled != Some(now) {
            self.poll(sim, now); // what came since the frame began counts for this tick
        }
        if sim.building() || self.arriving.is_some() {
            return false;
        }
        if !self.playing {
            return due;
        }
        let early = !due && !self.catch_up(now);
        let empty = BTreeMap::new();
        let frame = match &mut self.state {
            State::Hosting(h) => {
                if !due {
                    return false; // the host's clock is the session's clock
                }
                if sim.tick() != h.next_tick() {
                    // A save was loaded, or the game went back: everyone follows (0819).
                    LocalInput::clear(&mut sim.world);
                    resume_session(h, sim);
                    take_snapshot(h, sim, &mut self.packer);
                }
                h.set_local(self.local.as_ref().map_or(&empty, |l| &l.actions().values));
                Some(h.next_frame())
            }
            State::Client(c) => {
                if c.buffered() > 0 && sim.tick() != c.next_tick() {
                    self.end(sim, "this game loaded another world on its own");
                    return due;
                }
                if early {
                    return false;
                }
                c.set_local(self.local.as_ref().map_or(&empty, |l| &l.actions().values));
                c.next_frame()
            }
            _ => None,
        };
        let Some(frame) = frame else {
            return false;
        };
        let here = self.slot();
        for r in &frame.roster {
            match *r {
                RosterEvent::Join { slot, .. } if Some(slot) != here => {
                    self.tell(SessionNews::PlayerJoined { slot });
                }
                RosterEvent::Leave { slot } if Some(slot) != here => {
                    self.tell(SessionNews::PlayerLeft { slot });
                }
                _ => {}
            }
        }
        if let Err(e) = apply_frame(sim, &self.cfg, &frame) {
            self.end(sim, &e.to_string());
            return due;
        }
        self.tick_start = now;
        true
    }

    /// Whether a client runs a tick its loop's clock did not ask for: it holds more frames
    /// than it takes to play smoothly. Bounded, so a frame of a late joiner stays short.
    fn catch_up(&mut self, now: Micros) -> bool {
        let State::Client(c) = &self.state else {
            return false;
        };
        let held = c.buffered();
        if self.catching == 0 && held > SMOOTH {
            self.catching = (held - SMOOTH / 2) as u32;
        }
        let more = self.catching > 0
            && self.ran < CATCH_UP_TICKS
            && (self.ran == 0 || now.saturating_sub(self.frame_start) < CATCH_UP);
        if more {
            self.catching -= 1;
        }
        more
    }

    /// After each tick [`Session::run_tick`] allowed, before anything else touches the world.
    pub fn ticked(&mut self, sim: &mut Sim, now: Micros) {
        if !self.playing {
            return;
        }
        if let State::Client(c) = &mut self.state {
            c.note_tick(now.saturating_sub(self.tick_start));
        }
        // An hour of play must not grow in memory, or in the world a joiner gets.
        engine_input::keep_recording(&mut sim.world, false);
        if let Some(l) = self.local.as_mut() {
            l.tick(&sim.world);
        }
        self.ran += 1;
        self.unsettled = true;
        self.settle(sim);
    }

    /// One turn of a loop with no window: what a headless game, a bot or a test calls with
    /// the time, as often as it likes. Runs the ticks that are due and returns how many.
    /// `each_tick` runs after every one of them, as the game's [`SessionFn`] does in a window:
    /// a press lasts one tick, so looking once per call would miss some.
    pub fn advance(
        &mut self,
        sim: &mut Sim,
        now: Micros,
        each_tick: &mut dyn FnMut(&World, &mut Session),
    ) -> u32 {
        let dt = sim.world.get_resource::<FixedStep>().map_or(DEFAULT_DT, |s| s.dt);
        let tick_us = (f64::from(dt) * 1e6).round() as Micros;
        let mut pace = self.pace.take().unwrap_or_else(|| HostPace::new(tick_us, now));
        pace.turn(now);
        self.frame_start = now;
        let mut ran = 0;
        loop {
            sim.finish_scene_change(None);
            if sim.building() && sim.poll_build().is_none() {
                pace.hold(now); // the time a world takes to build is not owed
                break;
            }
            let due = pace.due(now, &sim.world);
            if !self.run_tick(sim, due, now) {
                if due {
                    pace.hold(now);
                }
                break;
            }
            sim.step();
            self.ticked(sim, now);
            each_tick(&sim.world, self);
            if due {
                pace.stepped(&sim.world);
            }
            ran += 1;
        }
        self.pace = Some(pace);
        self.frame(sim, now);
        ran
    }

    // Inside.

    fn tell(&mut self, news: SessionNews) {
        if self.events.len() >= MAX_EVENTS {
            self.events.pop_front();
        }
        self.events.push_back(news);
    }

    /// Takes the hash and the snapshots of the tick that ran. A tick that asked for another
    /// scene ends once that scene is in place, so this waits for it.
    fn settle(&mut self, sim: &mut Sim) {
        if !self.unsettled || sim.building() || sim.held_scene_change().is_some() {
            return;
        }
        self.unsettled = false;
        match &mut self.state {
            State::Hosting(h) => {
                if h.should_hash(sim.tick()) {
                    h.record_hash(sim.tick(), sim.state_hash().as_bytes());
                }
                take_snapshot(h, sim, &mut self.packer);
            }
            State::Client(c) if c.should_hash(sim.tick()) => {
                c.record_hash(sim.tick(), sim.state_hash().as_bytes());
            }
            _ => {}
        }
    }

    fn poll(&mut self, sim: &mut Sim, now: Micros) {
        self.polled = Some(now);
        self.say_goodbye(now);
        self.tidy(sim);
        let wish = self.wish.take();
        if wish.is_some() {
            self.stop(sim, now);
            self.problem = None;
        }
        match wish {
            // The goodbye goes first: a host may ask for the address the old link still has.
            Some(w) if self.closing.is_some() && !matches!(w, Wish::Leave) => self.wish = Some(w),
            Some(Wish::Host(at)) => {
                let (bind, relay) = match at {
                    HostAt::Address(a) => (a, None),
                    HostAt::Relay(r) => (ANY.to_string(), Some(r)),
                };
                self.dial(bind, relay, None, Role::Host);
            }
            Some(Wish::Join { at, watch, token }) => {
                // Kept for a rejoin; the thread below needs its own.
                self.last = Some((at.clone(), self.options.clone()));
                self.token = token;
                let (relay, code, host) = match at {
                    JoinAt::Address(a) => match a.trim().parse::<SocketAddr>() {
                        Ok(a) => (None, None, udp::peer_of(a)),
                        Err(e) => {
                            return self.end(sim, &format!("`{a}` is not an address ({e})"));
                        }
                    },
                    // The host of a room is its first member.
                    JoinAt::Code { relay, code } => (Some(relay), Some(code), PeerId(1)),
                };
                self.dial(ANY.to_string(), relay, code, Role::Client { host, watch, token });
            }
            Some(Wish::Leave) | None => {}
        }
        match std::mem::replace(&mut self.state, State::Off) {
            State::Dialing(answer, role) => match answer.try_recv() {
                Ok(Ok((wire, address))) => {
                    self.address = Some(address);
                    self.state = State::Opening(wire, role);
                }
                Ok(Err(e)) => self.end(sim, &words(&e)),
                Err(TryRecvError::Empty) => self.state = State::Dialing(answer, role),
                Err(TryRecvError::Disconnected) => self.end(sim, "the link could not be opened"),
            },
            State::Opening(mut wire, role) => {
                wire.tick(now);
                match wire.ready() {
                    // A scene change under way first: the session starts from a world in place.
                    Ok(true) if !sim.building() && sim.held_scene_change().is_none() => {
                        self.start(sim, now, wire, role);
                    }
                    Ok(_) => self.state = State::Opening(wire, role),
                    Err(e) => self.end(sim, &words(&e)),
                }
            }
            s => self.state = s,
        }
        self.arrive(sim);
        match &mut self.state {
            State::Hosting(_) => self.poll_host(now),
            State::Client(_) => self.poll_client(sim, now),
            _ => {}
        }
        let code = self.net.as_ref().and_then(|n| n.socket().code());
        if code != self.code {
            self.code = code;
            if self.code.is_some() && self.hosts() {
                self.tell(SessionNews::Hosting);
            }
        }
    }

    /// Opens the link on a thread: a name lookup may take seconds.
    fn dial(&mut self, bind: String, relay: Option<String>, code: Option<String>, role: Role) {
        let (to, from) = std::sync::mpsc::channel();
        let relay_only = self.options.relay_only;
        let started = std::thread::Builder::new()
            .name("session-dial".into())
            .spawn(move || {
                let opened = link::open(&Open {
                    bind: &bind,
                    link: LinkConditions::default(),
                    seed: 0,
                    relay: relay.as_deref(),
                    code: code.as_deref(),
                    relay_only,
                });
                let _ = to.send(opened); // the session may have been left meanwhile
            });
        // A thread that could not start dropped its sender: the next poll says so.
        drop(started);
        self.state = State::Dialing(from, role);
    }

    /// The link is open: a host or a client on it.
    fn start(&mut self, sim: &mut Sim, now: Micros, wire: Wire, role: Role) {
        let net = Endpoint::new(wire);
        self.cfg = settings(&self.options, &sim.world);
        // The session object owns its settings; frames are applied with these.
        let cfg = self.cfg.clone();
        match role {
            Role::Host => {
                forget_players(&mut sim.world);
                self.local = Some(LocalInput::take(&mut sim.world));
                let mut h = Host::new(cfg, net.local(), sim.tick(), &[]);
                h.set_name(&self.options.name);
                self.packer = Some(Packer::start(Arc::new(engine_core::module::registry_with(
                    sim.modules(),
                ))));
                self.state = State::Hosting(Box::new(h));
                self.playing = true;
                if net.socket().code().is_none() {
                    self.tell(SessionNews::Hosting);
                }
            }
            Role::Client { host, watch, token } => {
                let c = match (watch, token) {
                    (true, _) => Client::watching(cfg, host),
                    (false, 0) => Client::new(cfg, host),
                    (false, t) => Client::rejoin(cfg, host, t),
                };
                self.state = State::Client(Box::new(c.named(&self.options.name)));
            }
        }
        self.net = Some(net);
        self.next_flush = now;
    }

    fn poll_host(&mut self, now: Micros) {
        let (State::Hosting(h), Some(net)) = (&mut self.state, self.net.as_mut()) else {
            return;
        };
        h.poll(net, now);
        if let Some(p) = self.packer.as_mut() {
            for (tick, bytes) in p.take() {
                h.finish_snapshot(tick, &bytes);
            }
        }
        let mut news = Vec::new();
        while let Some(e) = h.event() {
            news.push(match e {
                SessionEvent::Desync { slot, tick } => SessionNews::OutOfStep { slot, tick },
                SessionEvent::Behind { slot, ticks } => SessionNews::Behind { slot, ticks },
                SessionEvent::Caught { slot } => SessionNews::CaughtUp { slot },
                SessionEvent::Refused { theirs, reason, .. } => SessionNews::TurnedAway {
                    reason: refusal(&theirs, reason),
                },
                _ => continue, // joins and leaves are told from the frames
            });
        }
        news.into_iter().for_each(|n| self.tell(n));
    }

    fn poll_client(&mut self, sim: &mut Sim, now: Micros) {
        let (State::Client(c), Some(net)) = (&mut self.state, self.net.as_mut()) else {
            return;
        };
        c.poll(net, now);
        if !self.playing
            && let Err(e) = net.socket().ready()
        {
            return self.end(sim, &words(&e));
        }
        while let State::Client(c) = &mut self.state
            && let Some(e) = c.event()
        {
            match e {
                SessionEvent::Welcomed {
                    slot,
                    start_tick,
                    snapshot,
                } => {
                    self.token = c.rejoin_token().unwrap_or(0);
                    let Some(bytes) = snapshot else {
                        // Only a host that gathered its players before the first tick does this.
                        self.end(sim, "the host expects players who have started the same scene");
                        return;
                    };
                    if self.local.is_none() {
                        self.local = Some(LocalInput::take(&mut sim.world));
                    }
                    // Unpacked and built on the simulation's build thread, as a save load is.
                    let names = module_names(sim);
                    sim.begin_restore_read(Box::new(move || {
                        decode_snapshot(&bytes, &names).ok_or_else(|| err("the host's world cannot be read"))
                    }));
                    self.arriving = Some((slot, start_tick));
                    self.unsettled = false;
                    self.catching = 0;
                }
                SessionEvent::Desynced { tick } => {
                    let slot = self.slot().unwrap_or(WATCHER_SLOT);
                    self.tell(SessionNews::OutOfStep { slot, tick });
                }
                SessionEvent::JoinProgress { done, total, .. } => {
                    self.tell(SessionNews::Progress { done, total });
                }
                SessionEvent::Behind { slot, ticks } => self.tell(SessionNews::Behind { slot, ticks }),
                SessionEvent::Caught { slot } => self.tell(SessionNews::CaughtUp { slot }),
                SessionEvent::HostMigrated { slot, .. } => self.tell(SessionNews::HostChanged { slot }),
                SessionEvent::Promoted { .. } => return self.take_over(sim, now),
                SessionEvent::Refused { theirs, reason, .. } => {
                    self.end(sim, &refusal(&theirs, reason));
                }
                SessionEvent::HostLost => self.end(sim, "the host does not answer"),
                _ => {}
            }
        }
    }

    /// The host is gone and this player hosts on (decision 0576).
    fn take_over(&mut self, sim: &mut Sim, now: Micros) {
        let State::Client(c) = std::mem::replace(&mut self.state, State::Off) else {
            return;
        };
        // While the world is still on its way there is nothing to host.
        let host = if self.playing && self.arriving.is_none() {
            c.into_host(now)
        } else {
            None
        };
        let Some(h) = host else {
            return self.end(sim, "the host is gone");
        };
        let slot = h.local_slot();
        self.packer = Some(Packer::start(Arc::new(engine_core::module::registry_with(
            sim.modules(),
        ))));
        self.state = State::Hosting(Box::new(h));
        self.cfg.host_plays = true;
        self.tell(SessionNews::HostChanged { slot });
    }

    /// The host's world, once it is in place.
    fn arrive(&mut self, sim: &mut Sim) {
        let Some((slot, tick)) = self.arriving else {
            return;
        };
        if sim.building() {
            return;
        }
        self.arriving = None;
        if sim.tick() != tick || matches!(sim.take_restore_result(), Some(Err(_))) {
            return self.end(
                sim,
                "the host's world cannot be used here (another version of the game?)",
            );
        }
        // What the restored world holds of the others' input stays: it is shared state, and this
        // player's own left with `LocalInput::take` before the world was built.
        let first = !self.playing;
        self.playing = true;
        if first {
            self.tell(SessionNews::Joined {
                slot: (slot != WATCHER_SLOT).then_some(slot),
            });
        }
    }

    fn flush(&mut self, now: Micros) {
        if self.ran == 0 && now < self.next_flush {
            return; // nothing new: once a tick is enough for resends and signs of life
        }
        self.next_flush = now + HostPace::normal();
        let Some(net) = self.net.as_mut() else { return };
        match &mut self.state {
            State::Hosting(h) => h.flush(net),
            State::Client(c) => c.flush(net),
            _ => {}
        }
    }

    /// Ends the session and tells the game why.
    fn end(&mut self, sim: &mut Sim, reason: &str) {
        let now = self.polled.unwrap_or(0);
        self.stop(sim, now);
        self.problem = Some(reason.to_string());
        self.tell(SessionNews::Ended {
            reason: reason.to_string(),
        });
    }

    /// Leaves whatever there is, quietly: says goodbye and gives the world back to the game.
    fn stop(&mut self, sim: &mut Sim, now: Micros) {
        self.hang_up(now);
        if self.arriving.take().is_some() {
            sim.drop_build(); // the world stays the one it was
        }
        if let Some(local) = self.local.take() {
            self.untidy = Some(local);
            self.tidy(sim);
        }
    }

    /// The game ends: says goodbye at once. Call it again with the time, a millisecond apart,
    /// while it returns true (two seconds at most), or the others wait for the time-out.
    pub fn quit(&mut self, now: Micros) -> bool {
        self.wish = None;
        self.hang_up(now);
        self.say_goodbye(now);
        self.closing.is_some()
    }

    fn hang_up(&mut self, now: Micros) {
        let to = match std::mem::replace(&mut self.state, State::Off) {
            State::Hosting(mut h) => {
                h.leave();
                let to = h.slots().values().copied().collect();
                if let Some(net) = self.net.as_mut() {
                    h.flush(net);
                }
                to
            }
            State::Client(mut c) => {
                c.leave();
                if let Some(net) = self.net.as_mut() {
                    c.flush(net);
                }
                vec![c.host()]
            }
            _ => Vec::new(),
        };
        if let Some(net) = self.net.take() {
            self.closing = Some((net, to, now + GOODBYE));
        }
        self.packer = None;
        self.playing = false;
        self.unsettled = false;
        self.catching = 0;
        self.address = None;
        self.code = None;
    }

    /// The world after a session is this game's own again, with its keys.
    fn tidy(&mut self, sim: &mut Sim) {
        // A scene change under way carries the players along: it ends first.
        if sim.building() || sim.held_scene_change().is_some() {
            return;
        }
        if let Some(local) = self.untidy.take() {
            local.give_back(&mut sim.world);
            forget_players(&mut sim.world);
            sim.world.remove_resource::<SharedPlay>();
        }
    }

    /// Keeps a link that was left until its goodbye has arrived, or two seconds.
    fn say_goodbye(&mut self, now: Micros) {
        let Some((net, to, until)) = self.closing.as_mut() else {
            return;
        };
        net.poll(now);
        while net.receive().is_some() {}
        if now >= *until || to.iter().all(|&p| net.pending_reliable(p) == 0) {
            net.socket_mut().leave();
            self.closing = None;
        }
    }

    /// Whether something the game asked for is still to be done, or a goodbye on its way.
    pub fn leaving(&self) -> bool {
        self.closing.is_some() || self.wish.is_some()
    }
}

/// Any address, any port.
const ANY: &str = "0.0.0.0:0";

/// Copies the state for the players who wait for it; the packer makes the bytes.
fn take_snapshot(h: &mut Host, sim: &mut Sim, packer: &mut Option<Packer>) {
    if let Some(tick) = h.begin_snapshot() {
        let capture = sim.capture_state();
        if let Some(bytes) = packer.as_mut().and_then(|p| p.submit(tick, capture)) {
            h.finish_snapshot(tick, &bytes); // no thread: made here
        }
    }
}

/// The session's settings from the game's options and the world it is in.
fn settings(o: &SessionOptions, world: &World) -> LockstepConfig {
    let actions = if o.actions.is_empty() {
        world
            .get_resource::<engine_input::ActionMap>()
            .map(|m| m.actions.keys().cloned().collect()) // the session owns its list
            .unwrap_or_default()
    } else {
        o.actions.clone() // as above
    };
    let seconds = |s: f32| (f64::from(s.max(0.0)) * 1e6) as Micros;
    LockstepConfig {
        actions,
        streams: o.streams.clone(), // as above
        max_players: o.max_players,
        host_migration: o.migrate,
        rejoin_grace_us: seconds(o.rejoin_seconds),
        timeout_us: seconds(o.timeout_seconds).max(1_000_000),
        build: world
            .get_resource::<engine_core::variant::BuildVariant>()
            .map(|v| v.name.clone()) // as above
            .unwrap_or_default(),
        ..LockstepConfig::default()
    }
}

fn refusal(theirs: &str, reason: String) -> String {
    match reason.as_str() {
        "" => format!("another build of the game (`{theirs}`)"),
        OTHER_CONTENT => "another set of mods".into(),
        _ => reason,
    }
}

fn words(e: &Errors) -> String {
    e.0.iter()
        .map(|d| d.message.as_str())
        .collect::<Vec<_>>()
        .join("; ")
}
