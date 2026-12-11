# 0576: When the host leaves, the lowest slot left takes over

Status: accepted

## Problem

A lockstep session (decision 0210) ends when its host's game closes: every client gets
`HostLost`. In co-op that ends everyone's game for one player's crash. NET-9 asks that the
remaining peer with the lowest slot becomes host from the last confirmed tick, and that the
rest finish with equal hashes.

## Decision

- Opt-in: `LockstepConfig::host_migration` (off by default). A game must turn its `Client`
  into a `Host` when told to, so an existing game keeps its `HostLost`.
- Who: every client keeps the roster (slot to peer, from the frames it ran; a snapshot
  welcome now carries it at its end) and works the new host out alone, with no vote: the
  lowest slot whose peer it has not given up on. The candidate gets `Promoted`, the others
  `HostMigrated` and switch to it. A candidate that is silent too is given up after one more
  time-out and the next is tried, so a peer that missed a roster change converges a little
  later instead of choosing differently for good.
- From when: the new host carries on from the last frame it received from the old host. It
  hands out the old frames it had not run first, unchanged, then its own. It keeps its own
  slot (the sim sees the old host's `Leave`, nothing else changes).
- The others: each sends `RESUME` (slot, next tick, token). Up to the new host's first own
  frame and within its kept frames (a client keeps its last 600 run frames, about 10 s), it
  gets the frames it lacks. Past that tick it ran old-host frames the new host never got,
  whatever the numbers say, so it gets a snapshot. Tick numbers alone were wrong here: a
  protocol test caught a survivor accepted at an equal tick with different frames.
- Inputs: the old host may have acknowledged changes it never stamped, so after the switch
  every player sends every action again (the diff starts from "unknown"). A press and
  release the old host never stamped is lost; held values are not.
- Progress is read only from the welcome a client last got: `INPUTS` carry the welcome
  number at their end and the host caps progress at its own tick, so a packet from before a
  resync cannot skip frames.
- Wire: new kind `RESUME`, fields appended to `WELCOME` and `INPUTS`; older peers ignore both
  (as for 0575), so no version bump. An older host never migrates.
- `Lobbies::set_owner` hands a lobby over (`LocalLobbies`; other backends refuse until wired).

## Alternatives

- The longest-standing lobby member (what Steam does with lobby ownership): the lockstep
  layer has no lobby; the slot is what every peer already agrees on.
- A vote among survivors: one more round trip and a protocol for split votes, for a choice
  every peer can make alone.
- Start from the latest tick any survivor has (gathering frames from all of them): avoids a
  snapshot for the ahead ones but makes the new host wait for everyone first. A snapshot is
  already the tool for joins and resyncs.
- Rollback to the last tick all peers confirmed: needs every peer to keep snapshots.

## Consequences

A network split leaves two sessions, each with its own host; lockstep cannot tell a split from
a crash. Real networks and Steam are unchecked (OWN-6).
