# 0515: Pads with dead zones, local players, rumble and hot-plugging

Date: 2026-12-10. Status: accepted. Roadmap package INP-4. Focuses: modularity (pad logic is
plain data in its own crate), limited context (one page of the controls skill), performance
(nothing runs without a pad binding or a player slot), graphics (not touched).

## Context

All pads fed the same names, a stick had no dead zone or curve, a game could not shake a
pad, and a pad that was unplugged mid-press left its inputs held.

## Decision

1. **Shaping is in the action map.** A binding gets optional `dead_zone` (0 up to 1) and
   `curve` (0.5, 1, 2, 3 or 4). A stick axis uses the size of the whole stick (a round zone,
   `engine_input::shape`), keeps its share of the direction, and rises from 0 at the zone's
   edge to 1 at full tilt, then follows the curve. The simulation computes it, so a scripted
   device file shapes the same as a live pad. Only these curves: the result is products,
   one division and one square root, exactly rounded everywhere (a general power function
   would not give the same bits on every machine; integer simulation parity,
   `docs/ai/PARITY.md`). A binding without them is read as before, bit for bit. Both fields
   are left out of written maps when unset.
2. **Local players are device names.** With `--pad-players N` the host gives a pad the lowest
   free slot at its first button press (`PadState`, in `engine-gamepad`) and feeds its inputs
   as `p<slot>:pad:South`, `p<slot>:axis:LeftStickX`. The input stage turns each slot seen
   into `p<slot>.<action>` for every action that has a pad binding, from that slot's pad
   alone (the naming of decision 0211, so scripts read both the same way). Keys and the
   plain actions do not change. The map for slots is derived, not stored: no action map
   field, no resource, and a scene with no slot input hashes as before. Without the flag
   every pad feeds the plain names as before. A pad that goes away frees its slot.
3. **Hot-plugging.** A pad that disconnects releases all it held (under its slot's names).
   The host queues the recorded actions `pads.connected` (count), and with players
   `pads.joined` and `p<slot>.connected` (1 on joining, 0 on leaving), so a game can show
   "player 2 left" and a replay shows the same.
4. **Rumble is a request, logged by the simulation.** The resource `RumbleRequest {serial,
   player, low, high, seconds}` (set by a script or a scene; each higher serial is one
   request, as `ReportRequest`). The input stage writes an `EventLog` event `rumble` with
   the cleaned values (not a number is 0, strengths 0 to 1, seconds up to 10). The window host
   reads those events after each frame's ticks and plays them on the player's pad (every pad
   when players are off) through gilrs force feedback, at most eight at once. Headless
   runs only log. It is never an input and changes nothing a tick computes.

## Alternatives

- Dead zone and curve as a field of `ActionDef` or a separate resource: a binding is where
  a stick or trigger is named, so the same action can shape a stick but not a key.
- Any exponent: rejected for the cross-machine rounding above.
- `p<slot>.` actions written by the host: then a recording would hold them but a scripted
  device file could not use players. Device names keep both on one path.
- Rumble by the host reading the resource: the event log is bounded, deterministic and shows
  every request even when several fall in one frame.

## Consequences

- Hardware checks (a real pad's dead zone feel, rumble, plugging and unplugging, joining)
  wait for an owner session (OWN-8). Everything else is proven headless.
- `RumbleRequest` is registered, so it is listed in the components reference.
- Pad glyphs for prompts (AST-10) and per-player prompts are not part of this decision.
