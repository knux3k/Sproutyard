# 0569: Server-authoritative play: one simulation decides, guests predict and draw the past

Date: 2026-12-16
Status: accepted (design only: roadmap package NET-3; the build is NET-11 to NET-16)

## Problem

Lockstep (decision 0210) and rollback (decision 0566) make every peer run the whole
deterministic simulation from everyone's input. That fits co-op and duels, and fails three
kinds of game:

- shooters and other fast games with more than a few players: one slow peer holds up a
  lockstep tick for all, and rollback's traffic grows with the square of the players (8 is
  its limit);
- larger worlds: every peer simulates everything, so the slowest machine sets the size of the
  world, and a late joiner needs a snapshot of all of it;
- games where a player must not be able to change the result: in lockstep every peer holds
  the full state (a wall hack is reading memory) and a modified peer is only caught as a
  desync, after the fact.

The usual answer is a server that alone runs the authoritative world, sends each player the
part that player can see, and lets each player's machine predict only that player's own
character. The engine already has the connection layer for it: hosted sessions
(`crates/engine-net/src/hosted.rs`, decision 0214) do the handshake, keep-alives, time-outs
and leaving, and leave the game messages to the game. This record decides what goes on top.

## Decision

### 1. Roles: one authority, any number of viewers

- The **authority** (a dedicated server, NET-5's `serve`, or a player's machine acting as a
  listen server) runs the one `Sim` whose state counts. It is an ordinary simulation:
  guests' input enters as per-player actions `p<slot>.<action>` and the roster as
  `NetPlayers`, exactly as in lockstep (decision 0211). It never reads latency, addresses or
  peers. It stays deterministic, so its run is recorded (initial snapshot plus the input it
  stamped) and replays to its own hash: replays (NET-6), long-replay seeking (NET-10), crash
  reports and `state_diff` all work on the server unchanged.
- A **guest** runs a *view simulation*: the same scene file and the same modules, loaded
  from the file (never from a whole snapshot of the server, which would carry hidden state),
  then kept current by replication (section 2): what is relevant to it arrives as entities
  entering. Its state is never hashed against the server's. What a
  guest shows can be wrong for a moment; what the server decides cannot be changed by a guest.
- **Single-player is a listen server with no guests.** The same scene, the same scripts and
  the same `p0.<action>` input path run; with nobody to send to, no snapshot is built and
  nothing is replicated, so it costs nothing. That is how scripts stay the same in
  single-player and online (section 7).
- The session is a new pair beside lockstep and rollback, `AuthorityServer` and
  `AuthorityGuest`, built on `HostedHost` / `HostedGuest` for the connection, with game
  channels 1 (input, unreliable), 2 (snapshots, unreliable) and 3 (entities entering and
  leaving, events; reliable). Its messages start with a kind and an `authority::VERSION`
  byte; another version is refused with a message, as every protocol in this crate does.

### 2. What is replicated, and how it is chosen per entity

- **Per type, a replication list.** The game names, in its session config, the component
  types that guests receive (for example `Transform`, `Animator`, the game's `Health`). A type
  not on the list never leaves the server: hidden state (another player's cards, an AI's plan,
  the seed) stays hidden. Flat and inspectable: one list per game, no attribute on each type.
  Resources are replicated only when listed too (a score, a match clock), as one pseudo-entity.
- **Per entity, a new optional component `Replicate`** with plain fields: `priority` (a
  weight, default 1), `radius` (metres from a viewer within which it is relevant; 0 uses the
  session default), `always` (relevant to everyone: the match state, the flag), and `rate`
  (send at most every n-th snapshot, for slow scenery). Entities without `Replicate` are not
  replicated at all: on a guest they stay as the scene file placed them (static level
  geometry), and like every entity it does not predict they get no script turn there.
- **Ownership: a new component `NetOwner { slot }`.** The entities a player controls (its
  character, and what it spawns, section 4). A guest's *viewpoints* are the entities it owns;
  an entity is relevant to a guest when it is `always`, owned by it, or within `radius` of one
  of its viewpoints. Relevance is computed on the server after each tick over a grid of 32 m
  cells (the world cells of decision 0377 when the scene has them), outside the simulation:
  it reads positions and writes nothing back.
- **Entering and leaving.** When an entity becomes relevant to a guest, the server sends it
  whole on the reliable channel (all listed components, the scene id, `NetOwner`); when it
  stops being relevant or is removed, a reliable "leaves" with the tick. Updates on the
  unreliable channel for an entity the guest does not have yet are dropped; it arrives on
  the reliable channel and the next update applies.
- **Scene ids.** The server's `SceneId`s are the ids on the wire and in the guest's view
  simulation. Entities a guest spawns itself while predicting take ids from the top of the
  64-bit range, which the server never allocates, so the two never collide.

### 3. Delta encoding

- **Snapshots** go out every `snapshot_every` ticks (default 3: 20 a second at 60 ticks;
  1 to 6 allowed). Each is one or more datagrams of at most `MAX_UNRELIABLE` (1,150 bytes);
  a snapshot is never split across fragments that must all arrive.
- **Baselines.** The server keeps, per guest, the last 32 snapshots it sent (only what it
  sent: entity ids, component values). Every input packet a guest sends acknowledges the
  newest snapshot it received. Each entity is encoded against its value in the newest
  acknowledged snapshot, or whole when there is none (the classic scheme: a lost packet costs
  nothing, the next one is encoded against something older that did arrive).
- **Fields.** Values are read through the type registry (reflection), not hand-written per
  type. Per component a change mask with one bit per field; integers as zig-zag variable-length
  differences; floats as the XOR of their bits with the baseline's, so they arrive exactly
  unless the type is quantised; text and lists as bytes with a length limit. `Transform` is
  quantised: translation in steps of 1/1024 m (about 1 mm) as integer differences, rotation
  as "smallest three" in 48 bits, scale only when it changed. A game may quantise its own float
  fields by a step in the replication list. The server's own state is never quantised; the
  guest compares against quantised values with that step as the tolerance.
- **Priority within a budget.** Each relevant entity gains `priority` each snapshot it waits,
  divided by (1 + distance / 10 m) from the nearest viewpoint; entities are written in that
  order until the guest's byte budget for this snapshot is used, and the written ones reset
  to 0. Nothing is ever starved, near things update most often, and the budget is a hard
  ceiling (section 6).
- **Events.** Sounds and one-shot effects the server's simulation logs for entities relevant
  to a guest travel on the reliable channel with their tick and play at that tick of the
  guest's drawn time (section 5). Events of the guest's own predicted entities are played from
  its own prediction instead (section 4).
- Every decoder is bounded (entities per packet, fields per component, text length, packet
  size), never panics, and gets a fuzz target (TLS-8).

### 4. Prediction and correction for the local character

- A guest runs ahead of the server: its simulation tick is its estimate of the server's tick
  plus half the round trip plus a small buffer (one tick plus the measured jitter), so its
  input for tick T reaches the server just before the server runs T. Time sync is rollback's
  (decision 0566): the guest compares its lead with how early its input arrives, as the server
  reports it in each snapshot, and skips or repeats a step at most once in 20 ticks.
- **Input** travels as changes per tick, as in lockstep and rollback, with every tick the
  server has not acknowledged repeated in each packet (at most 16), so one lost packet costs
  nothing. The server applies input at the tick it was meant for; input that arrives late is
  applied at the next tick the server runs and counted; a tick with no input from a guest keeps
  its last values ("no change", the same guess rollback makes). The server clamps every value
  to its action's range and refuses more ticks of input than real time allows.
- **What is predicted: the entities with a new marker component `NetPredict` that the guest
  owns** (its character, the projectile it just fired), nothing else. The guest keeps, for
  those entities only, a copy of their components for each tick since the newest server state
  (at most 30 ticks). When a snapshot brings the server's state of a predicted entity for tick
  T, the guest compares it with its own copy for T. Equal within the quantisation step: nothing
  happens. Different: it puts the server's values back at T and runs the ticks from T to now
  again with its kept input.
- **The re-run is narrow.** Running the whole schedule up to 30 times per snapshot would cost
  what rollback costs per tick for a whole world (4.1 ms per restore of 1,000 entities,
  decision 0567). A prediction step instead runs, for the predicted entities only, input,
  their scripts, logic, and the character controller's move against the colliders as they
  stand (the controller is a sequence of shape queries, so it needs no rigid-body step), and
  nothing for other entities. Bodies a predicted character pushes are not predicted: the
  server's result arrives and corrects them.
- **Corrections are smoothed for the eye, not the state.** The simulation takes the corrected
  value at once; the drawn placement keeps an offset from the old one that decays with a
  half-life of 50 ms through the smooth-motion cache of decision 0410 (presentation only);
  over 1 m it snaps.
- **Spawns while predicting** (a shot) get a guest-side id (section 2) and a key (owner slot,
  tick, count within the tick). The server's entity with the same key replaces it when it
  arrives; one the server never confirms within the prediction window is removed. Effects of
  predicted ticks go through rollback's `EffectFeed` in its predicted mode (decision 0568), so
  a re-run never plays a sound twice and a cancelled shot cancels its flash.
- Scripts on predicted entities run on both sides. A predicted script that writes to an entity
  it does not predict is ignored on the guest (the server's write arrives anyway) and reported
  once, as rollback reports module state a restore would lose.

### 5. Drawing remote entities slightly in the past

- Everything a guest does not predict is a **proxy**: a new derived marker `NetProxy`, like
  `Off` (decision 0342) not a scene type, never saved or hashed. Systems that would move a
  proxy leave it alone on the guest: scripts get no turn for it, its body is kinematic and
  placed from replication, navigation, paths, timelines and the built-in movers skip it.
  Animation, sound placement, particles and trails still run, from replicated values.
- A guest keeps the last snapshots of each proxy's replicated values and draws proxies at
  **server time minus an interpolation delay**: by default two snapshot intervals plus the
  measured jitter, at least 50 ms (about 100 ms at 20 snapshots a second), blending the two
  snapshots around that time (position straight, rotation along the short arc, as decision
  0410 blends ticks). When no newer snapshot is there it extrapolates by the last velocity for
  at most 100 ms, then holds still. A teleport (more than `snap_distance` between snapshots)
  is not blended.
- Proxies are placed in the guest's view simulation at that same drawn time, so the local
  character collides with what the player sees. The server moves the character against the
  present; where the two differ (a door closing, another player in the way) the server wins
  and section 4 corrects.
- The local player therefore sees two times at once: its own predicted entities ahead of the
  server, everyone else behind it. That is the standard compromise; section 6 sets bounds.

### 6. Hit checks that allow for delay

- A player aims at what is drawn: a proxy roughly (round trip / 2 + interpolation delay)
  behind the server. The guest sends, with each tick's input, how many ticks behind the server
  its drawn proxies were, as the reserved per-player action `p<slot>.net.view_lag`. Because it
  is input it is stamped, recorded and replayed: the server's simulation still never reads
  latency.
- Entities with a new component `LagCompensated` have their collider placements kept by the
  physics module in a bounded history of the last `max_rewind` ticks (default 12, 200 ms at 60
  ticks; at most 30). A new script and Rust query, `raycastAsSeenBy(slot, origin, direction,
  max)` (and a sphere cast), tests these entities' colliders as they were `view_lag` ticks ago
  (clamped to `max_rewind`) and everything else as it is now. Nothing is moved back: the query
  tests stored shapes, so the world and its hash are untouched.
- In single-player `view_lag` is 0 and the call equals `raycast`. A game that does not want
  "shot behind a wall" calls the plain `raycast` instead; the cap bounds how far behind the
  advantage of a high-latency player can reach.

### 7. Scripts stay the same in single-player

- Scripts read input as `p<slot>.<action>` and the roster from `NetPlayers`, the rule co-op
  already has (skill `sproutyard-multiplayer`). Single-player feeds slot 0.
- A script never asks whether it runs on a server or a guest. Proxies get no script turn on a
  guest, predicted entities run the same script on both sides, and the server runs all of
  them: the code is the same, only which entities it runs for differs.
- What differs per machine (which slot is "me", which camera follows whom, the HUD) is
  presentation. The host fills a presentation resource `NetView { slot }` that no system
  reads, and a camera follows "the viewing player's owned entity" through a presentation
  hook, so the camera code too is one piece.

### 8. Bandwidth budgets

Defaults, all in the session config. The estimate is for a moving character: scene id
(2 bytes), component and field masks (2), position differences (about 5), rotation (6):
about 15 bytes per update, so one 1,150-byte datagram carries about 70 moving entities.

| Direction | Default budget | What it covers |
| --- | --- | --- |
| Server to one guest | 48 KB/s (384 kbit/s): 2,400 bytes per snapshot at 20 a second | about 140 moving entities at the full rate; more at lower rates by priority |
| Guest to server | 6 KB/s | 60 input packets a second of about 40 bytes (changes, repeats, view lag, acknowledgement) plus UDP and IP headers (28 bytes each) |
| Server, 32 guests | about 1.5 MB/s up (12 Mbit/s) | a rented server or a good home line; 8 guests about 0.4 MB/s |
| Entering entities | reliable, counted in the same budget | a burst on joining is spread over snapshots by priority |

The server measures and reports bytes per guest, entities sent per snapshot and how long the
lowest priority waited; `net_simulate` reports the same (NET-12).

CPU budgets for the packages to meet (release build, the cloud container): relevance and
priority for 32 guests over 5,000 replicated entities at most 1 ms per snapshot; encoding one
guest's snapshot of 1,000 relevant entities at most 0.3 ms; a guest re-running 12 prediction
ticks for one character at most 1 ms.

## Alternatives

- **Hosted sessions with game-written messages only (today)**: every game writes its own
  replication, prediction and interpolation, the hardest networking code there is. Kept as
  the low level; this record is the engine's answer above it.
- **Lockstep with a server that only relays**: still waits for the slowest player and still
  gives everyone the whole state. Rejected for these games; lockstep stays for co-op and
  factories.
- **Rollback the whole world on the guest** (decision 0566 with a server): restores every
  entity up to 30 times per snapshot and needs the whole state on every guest. Rejected; the
  narrow prediction step reuses its pieces (input as changes, time sync, `EffectFeed`).
- **Hand-written serialisers per type** or a derive macro: faster, but every game type needs
  code and the scene format already describes every type through the registry. Rejected for
  now; a hot type can get a hand-written codec later behind the same interface.
- **A field attribute marking replicated fields**: would change every replicated type and its
  hash rules. A list per game does the same without touching types.
- **Predicting everything near the player** (physics props, other players): wrong guesses for
  other players are corrected every snapshot and look worse than drawing them 100 ms late.
  Rejected; a game can put `NetPredict` on more of its own entities.
- **Rewinding the physics world for hit checks**: moves bodies and touches the state hash.
  Testing stored shapes gives the same answer for the shapes that matter.

## Consequences

- The simulation stays unaware of the network (area rule of the network page): latency enters
  only as recorded input (`net.view_lag`), relevance and encoding run outside the tick.
- Opt-in: a scene without `Replicate`, `NetOwner`, `NetPredict` or `LagCompensated` hashes
  and runs as before, and no existing component gains a field.
- A server's recording replays to its hash with the existing tools; a guest's view is checked
  by numbers instead (how far each proxy and each prediction was from the server's state at
  the same tick), not by hashes.
- Anti-cheat beyond the server owning the state (aim assistance, speed checks per game) and
  voice are not in this plan. Very large shared worlds (many servers) are not either; one
  server with relevance and world cells is the limit planned.
- Real networks and real machines are owner checks (OWN-6), as for every network package.
- Focuses: modularity (a new session beside the others, opt-in components, a list per game
  instead of code per type); tokens (one skill page, `net_simulate` answers bounded like the
  others); performance (stated CPU and byte budgets; the narrow re-run instead of a world
  rollback); graphics (remote motion is drawn smoothly from snapshots through the existing
  smooth-motion cache, corrections never jump on screen).

## Packages for the next plan refresh

On [roadmap/network-2.md](../ai/roadmap/network-2.md), each at most L, in build order:

| ID | Package | Tier, size | Needs |
| --- | --- | --- | --- |
| NET-11 | Field codec: registry values as compact bytes, deltas, quantised `Transform`, fuzzed | Opus, M | none |
| NET-12 | Authority session: server, view simulation, proxies, relevance, snapshots within a budget, `net_simulate` mode `authority` | Opus, L | NET-11, NET-1 |
| NET-13 | Remote entities drawn in the past: snapshot buffers, interpolation delay, extrapolation cap, events at their time | Opus, M | NET-12, FRM-1 |
| NET-14 | Predicting the local character: `NetPredict`, the narrow re-run, smoothed corrections, predicted spawns | Opus, L | NET-13 |
| NET-15 | Hits that allow for delay: `LagCompensated`, `net.view_lag`, `raycastAsSeenBy` | Opus, M | NET-14 |
| NET-16 | An online arena: example, `serve` and `netplay` in authority mode, skill page, stability mode | Sonnet, M | NET-15, NET-5 |
