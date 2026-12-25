# 0816: The reliable layer resends a hole at once, and says what is waiting

Date: 2026-12-24. Status: accepted. Package NET-20 (`roadmap/network-3.md`). On decision 0815.

## Problem

A paced snapshot is hundreds of fragments in a row. At 5% loss a lost fragment waited for its
timeout (two round trips, doubled on each repeat), and the message behind it could not be
handed over meanwhile: joins of a big world took 8.9 s with gaps of 2.5 s between progress
reports. The host also could not tell how much it had queued for a peer, so it could not pace
parts to the link.

## Decision

- When an acknowledgement shows three later datagrams arrived past one that did not, and that
  one was last sent at least one smoothed round trip ago, it is sent again at once (counted in
  `resends`). Timeouts and their backoff are unchanged for everything else.
- `Transport::waiting(peer)` gives the bytes queued and not yet acknowledged for a peer (0 by
  default, for transports without a queue). The reliable endpoint answers with its queue plus
  its unacknowledged datagrams.

## Measured

The same join as 0815: 5.0 s (was 8.9 s), longest gap between progress reports 0.63 s (was
2.5 s). The netplay and serve process tests are unchanged.
