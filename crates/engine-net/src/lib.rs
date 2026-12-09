//! Sproutyard co-op networking (decisions 0210 to 0213).
//!
//! Layers, each replaceable:
//! - [`Transport`]: messages between peers, reliable or not. Backends: [`Endpoint`] over any
//!   [`Datagram`] source ([`LoopbackNet`] with simulated latency and loss, [`UdpDatagram`]),
//!   or a backend with its own reliability (the optional `engine-steam` crate).
//! - [`lockstep`]: host-stamped lockstep sessions with state hash checks, late join by
//!   snapshot and resync.
//! - [`hosted`]: host-owned sessions (the host runs the world and streams it; guests send
//!   their pose and requests): handshake, keep-alives, time-outs, who is connected.
//! - [`lan`]: finding games on the local network (a beacon and a browser).
//! - [`sim`]: frames onto a [`engine_core::Sim`] (per-player actions `p<slot>.<action>`,
//!   the `NetPlayers` resource, snapshots as bytes).
//! - [`desync`]: desync reports: what a peer keeps, bundles, and the comparison of two.
//! - [`Lobbies`]: gathering players; [`LocalLobbies`] in process.
//! - [`simulate()`]: a whole session in one process for tests and the `net_simulate`
//!   operation.
//!
//! Nothing here reads the clock: callers pass `now` in microseconds.
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
#![deny(clippy::clone_on_ref_ptr)]

pub mod desync;
pub mod hosted;
pub mod lan;
pub mod lobby;
pub mod lockstep;
pub mod loopback;
pub mod reliable;
pub mod sim;
pub mod simulate;
pub mod transport;
pub mod udp;
pub mod wire;

pub use desync::{DesyncBundle, DesyncRecorder, DesyncReport};
pub use hosted::{HostedConfig, HostedEvent, HostedGuest, HostedHost, LeaveReason};
pub use lan::{LanBeacon, LanBrowser, LanGame};
pub use lobby::{Lobbies, LobbyEvent, LobbyId, LobbyInfo, LocalLobbies, Visibility};
pub use lockstep::{Client, Frame, Host, LockstepConfig, RosterEvent, SessionEvent};
pub use loopback::{LinkConditions, LoopbackNet, LoopbackSocket};
pub use reliable::{DEFAULT_MAX_MESSAGE, Endpoint};
pub use sim::{
    NetModule, NetPlayers, apply_frame, decode_snapshot, encode_snapshot, module_names, player_action,
    restore_snapshot,
};
pub use simulate::{PeerReport, SimulateOptions, SimulateReport, simulate, simulate_each};
pub use transport::{
    Datagram, Delivery, MAX_UNRELIABLE, Micros, NetError, Packet, PeerId, Transport, TransportStats, codes,
};
pub use udp::{Conditioned, UdpDatagram};
