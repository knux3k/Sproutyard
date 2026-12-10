# 0577: A dropped player keeps its slot for a grace time

Status: accepted

## Problem

A player whose game crashes or whose network drops comes back as a new player in whatever
slot is free. Scripts know players by slot (`p<n>.` actions, `NetPlayers`), so the game
loses who they were. NET-9: a rejoin within the grace time restores the same slot.

## Decision

- `LockstepConfig::rejoin_grace_us` (0 by default: freed at once, as before). The host keeps a
  dropped slot that long; late joiners get other slots.
- Who may take it: the same address, or the token of the player's last welcome (a new field
  at the end of `WELCOME`), sent in `HELLO` (second byte 2) by `Client::rejoin`. A new run of
  a game on UDP has a new port, so the address alone is not enough. A token is made from a
  counter, the host's address, slot and tick; it tells slots apart, it is not a secret (no
  lockstep message is authenticated). A token is kept across a rejoin.
- How: like a late join, with the kept slot: a `Join` in the next frame, a snapshot, and a
  `Rejoined` event on the host. A survivor of a migration that the new host does not know (it
  timed out, or its join never reached the new host) is taken back the same way, into its
  slot when that slot is free.
- The host now calls `Transport::forget` on a peer it drops, so a peer that comes back from
  the same address with a fresh transport starts a fresh reliable stream.

## Alternatives

- Address only: fails for a restarted game on UDP.
- A secret token from the operating system's random source: protects nothing while frames
  and inputs are unauthenticated, and the protocol layer reads no clock or OS state.

## Consequences

An older host ignores the token and treats a rejoin as a join. Two machines on real networks
are unchecked (OWN-6).
