# 0813: Frames sent in a row of flushes, holes filled

Date: 2026-12-24. Status: accepted. Package NET-18 (`roadmap/network-3.md`). On decisions
0775 and 0812.

## Problem

Since 0775 the host sends each client up to four datagrams a flush, always from the first
frame the client has not confirmed. At 150 ms round trips that first frame stays the same for
a whole round trip, so with frames of a few hundred bytes the same four datagrams went out on
every flush and a client got at most four datagrams of frames per round trip: 8 players with
16 changing values fell 2,414 ticks behind.

## Decision

- Each client has a send cursor (the first frame not sent yet). A flush sends what the last
  two flushes sent first, then anything new, so every frame goes in three flushes in a row
  (`FRAME_REPEATS`): at 5% loss one frame in 8,000 misses all three. A client that catches up
  gets the frames not sent yet first, four datagrams a flush as before.
- `INPUTS` says, after the welcome number, the first frame the client has past the one it
  needs (0: none). When the needed frame has not moved for 1.25 smoothed round trips plus
  40 ms (`RESEND_MARGIN`), at most once a round trip, the host sends that hole again, and only
  it; with no frames past it, everything since. The fill shares the four datagrams of the
  flush and goes first; at least one datagram of new frames still goes.
- The round trip per client is smoothed from the time a frame was made to the `INPUTS` that
  confirms it, and not sampled after a resend (Karn's rule). A first version sampled every
  move, and each resend made the next wait longer: a real-socket run reached a 2.3 s guess and
  lost its players.
- A frame too large for a datagram still goes once, reliably (0775).

## Measured

`net_simulate`, 16 actions changing every tick, 75 to 95 ms each way, 5% loss, 3,600 ticks
(cloud, debug): 2 players at most 8 ticks behind (12 with 0775), 8 players 35 (2,414 with 0775),
the host 13 KB a tick (74 KB). Each player still sends 354 kbit/s: batches are repeated until
acknowledged, which is why changing values belong in streams (0812).
