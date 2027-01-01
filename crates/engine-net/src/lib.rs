//! Sproutyard co-op networking (decisions 0210 to 0213).
//!
//! Layers, each replaceable:
//! - [`Transport`]: messages between peers, reliable or not. Backends: [`Endpoint`] over any
//!   [`Datagram`] source ([`LoopbackNet`] with simulated latency and loss, [`UdpDatagram`]),
//!   or a backend with its own reliability (the optional `engine-steam` crate).
//! - [`lockstep`]: host-stamped lockstep sessions with state hash checks, late join by
//!   snapshot and resync.
//! - [`rollback`]: rollback sessions for fast action (decision 0566): local input runs at
//!   once, remote input is guessed and corrected; [`RollbackSim`] runs one on a sim with
//!   snapshots, [`EffectFeed`] presents its events once.
//! - [`hosted`]: host-owned sessions (the host runs the world and streams it; guests send
//!   their pose and requests): handshake, keep-alives, time-outs, who is connected.
//! - [`fields`]: component and resource values as compact bytes against a baseline, for
//!   replication (decision 0583).
//! - [`lan`]: finding games on the local network (a beacon and a browser).
//! - [`sim`]: frames onto a [`engine_core::Sim`] (per-player actions `p<slot>.<action>`,
//!   the `NetPlayers` resource, snapshots as bytes).
//! - [`desync`]: desync reports: what a peer keeps, bundles, and the comparison of two.
//! - [`HostPace`]: when the host's next tick is due, at the speed the game asks;
//!   [`SessionRecording`]: the frames a peer ran, to run again (decision 0819).
//! - `session` (feature `join-code`): all of it behind one type a game's menus talk to
//!   (decision 0817); `link` is the UDP socket or room it runs over.
//! - [`Lobbies`]: gathering players; [`LocalLobbies`] in process.
//! - [`meet`], [`code_link`] (feature `join-code`), [`nat`]: connecting by join code
//!   through a relay, direct where the home routers allow it, encrypted end to end
//!   (decisions 0570 and 0571); [`nat`] simulates the routers for one-process proofs.
//! - [`simulate()`]: a whole session in one process for tests and the `net_simulate`
//!   operation.
//!
//! Nothing here reads the clock: callers pass `now` in microseconds.
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
#![deny(clippy::clone_on_ref_ptr)]

#[cfg(feature = "join-code")]
pub mod code_link;
pub mod desync;
pub mod fields;
pub mod hosted;
pub mod lan;
#[cfg(feature = "join-code")]
pub mod link;
pub mod lobby;
pub mod lockstep;
pub mod loopback;
pub mod meet;
pub mod nat;
#[cfg(feature = "join-code")]
pub mod noise;
pub mod pace;
pub mod packer;
pub mod recording;
pub mod reliable;
pub mod rollback;
pub mod rollback_sim;
#[cfg(feature = "join-code")]
pub mod session;
pub mod sim;
pub mod simulate;
pub mod stream;
pub mod transport;
pub mod udp;
pub mod wire;

pub use desync::{DesyncBundle, DesyncRecorder, DesyncReport};
pub use fields::{FieldCodec, FieldError, ReplicatedType, ReplicationList};
pub use hosted::{HostedConfig, HostedEvent, HostedGuest, HostedHost, LeaveReason};
pub use lan::{LanBeacon, LanBrowser, LanGame};
pub use lobby::{Lobbies, LobbyEvent, LobbyId, LobbyInfo, LocalLobbies, Visibility};
pub use lockstep::{Client, Frame, Host, Lag, LockstepConfig, RosterEvent, SessionEvent};
pub use loopback::{LinkConditions, LoopbackNet, LoopbackSocket};
pub use pace::HostPace;
pub use recording::SessionRecording;
pub use reliable::{DEFAULT_MAX_MESSAGE, Endpoint};
pub use rollback::{RollbackConfig, RollbackEvent, RollbackSession, RollbackStats, Step};
pub use rollback_sim::{EffectFeed, Effects, RollbackSim};
#[cfg(feature = "join-code")]
pub use session::{
    HostAt, JoinAt, MakeSessionFn, Session, SessionFn, SessionNews, SessionOptions, SessionPhase,
    SessionPlayer,
};
pub use sim::{
    NetModule, NetPlayers, apply_frame, decode_snapshot, encode_snapshot, module_names, player_action,
    restore_snapshot, resume_from, resume_session,
};
pub use simulate::{
    NetMode, PeerReport, RollbackReport, SimulateOptions, SimulateReport, simulate, simulate_each,
};
pub use transport::{
    Datagram, Delivery, MAX_UNRELIABLE, Micros, NetError, Packet, PeerId, Transport, TransportStats, codes,
};
pub use udp::{Conditioned, UdpDatagram};
