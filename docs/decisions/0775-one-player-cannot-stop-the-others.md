# 0775: One player cannot stop the others, and can come back

Status: accepted; the owner approved its two `unsafe` changes in engine-steam on 2026-12-22.
Amends 0212 (Steam), 0570 (join codes), 0574 (HTTP platform) and 0577 (rejoin).

## Problem

- A joined client that sent a value that is no number ended the host and every client: the
  input queue refuses such an event, and with it the frame.
- A tick with more than about 160 input changes made a frame larger than a datagram. It was
  never sent, so every client stood still from then on. Two analog sticks each for eight
  players over a slow link had a milder form: one datagram per tick could not keep up.
- Reliable messages were numbered from 0 per address, with nothing to tell one connection from
  the next. A player who left and came back, or whose game crashed and started again, was
  answered with silence: its first message counted as an old repeat.
- Steam: an SDK from 1.62 on has a newer friends interface, so the backend did not start; the
  channel hosted sessions say hello on was never read; a message over 512 KiB was cut off in
  Steam's send buffer and its first part was glued to the next message.
- `HttpPlatform` gave up an upload after a few seconds without a network and never repeated it,
  and chose between two copies of a file by comparing the clocks of two machines.

## Decision

- The host reads from an input batch only what an honest client sends: known actions, finite
  values, each action once, 64 changes. The rest of the batch counts. Rollback does the same.
  A client with more changes sends several batches, which still run in one tick.
- A flush sends up to 4 datagrams of frames per client. A frame too large for one goes once as a
  reliable message.
- Every fragment and acknowledgement carries the number of its stream, random per connection,
  and the lowest sequence number the sender still keeps. A new number starts the receiver
  afresh, late datagrams of the last 4 streams are ignored, and a receiver that forgot a sender
  picks up at that lowest number, at the start of the next message.
- A second hello from a player the host knows means that its game was started again: the host
  drops the old player and takes the new one in (`Transport::restart` drops what was queued
  for the old one). With a grace time it gets its old slot.
- An `Endpoint` drops peers silent for 60 seconds and keeps at most 1,024, strangers going first.
- Handshakes of games joined by code count only when they come through the relay, which vouches for the
  sender's number.
- Steam messages go in parts of 128 KiB. Parts Steam has no room for wait in order, at most
  64 MB per peer, and go out in later polls. The first part is marked, so a cut message never
  reaches the next. Channel 255 is always read. A failed start shuts the API down again.
- `HttpPlatform` lists unconfirmed changes in `unsent.json` and sends them again at the next
  `pull`, in a later run too. What is in the list is this machine's; everything else follows the server.

## Alternatives

- Closing the connection of a client that sends a bad value: a bug in one input device would
  throw a player out, where ignoring one value is enough.
- Splitting a frame over several datagrams: a second kind of fragments beside the reliable ones.
- Raising Steam's send buffer: needs one more C interface, and a larger snapshot would hit the
  new limit the same way.

## Consequences

- The reliable layer's bytes changed: both sides need this version. An older build gets no
  answer, as from a host that is not there.
- The Steam parts have still not met a Steam client (`docs/ai/UNVERIFIED.md`).
- Two machines that both change stats without a network still end with the last one's table.
- Proof: `coming_back.rs` and the `reliable` tests in engine-net, the `split` tests in
  engine-steam, `offline_changes_go_up_in_the_next_run_and_others_come_down`.
