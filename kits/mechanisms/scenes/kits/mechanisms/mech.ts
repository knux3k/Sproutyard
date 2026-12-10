// Kit `mechanisms` (KIT-4): switches, combiners and movers talk on named channels. A channel
// is a level (on or off), sent as the message `signal` {channel, on, from} to every entity
// tagged `mech`. Whoever listens keeps the level in its own state, so saves, replays and hashes
// see it. Every script of the kit needs the tag `mech` on its entity (the prefabs have it).

/** Sets the level of `channel` for every other entity tagged `mech`. */
export function send(self: Entity, channel: string, on: boolean): void {
  if (channel === "") return;
  for (const e of engine.tagged("mech")) {
    if (e.id !== self.id) engine.send(e, "signal", { channel, on, from: self.id });
  }
}

/** The channel and level of a `signal` message, or null for any other message. */
export function signal(m: Message): { channel: string; on: boolean } | null {
  const d = m.detail;
  if (m.kind !== "signal" || !d || typeof d.channel !== "string") return null;
  return { channel: d.channel, on: d.on === true };
}
