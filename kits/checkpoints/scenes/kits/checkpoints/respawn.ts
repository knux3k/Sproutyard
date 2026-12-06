// Kit `checkpoints` (KIT-3): remember the last checkpoint touched and come back there. Import
// it into the player's own script:
//
//   import * as respawn from "../kits/checkpoints/respawn";   // path relative to your script
//   export function start(self: Entity) { respawn.init(self); }
//   export function onMessage(self: Entity, m: Message) {
//     if (respawn.onMessage(self, m)) return;
//     if (m.kind === "respawned") { /* put your own things back: health.revive(self) ... */ }
//   }
//   export function update(self: Entity) { respawn.update(self); }
//
// or use `runner.ts` as the whole script. Parameters are the starting fields of
// `self.state.respawn` (ScriptInit); missing ones get the defaults below. All state lives in
// `self.state.respawn`, so saves, replays and hashes see it.

export interface Respawn {
  /** Falling below this height counts as a death (use a very low value to switch it off). */
  kill_y: number;
  /** Metres above the checkpoint to come back at. */
  up: number;
  /** Velocity after coming back: what is reset on a respawn (default stands still). */
  velocity: { x: number; y: number; z: number };
  /** Where to come back: the start position until a checkpoint is touched. */
  at: { x: number; y: number; z: number };
  /** Id of the last checkpoint touched, 0 for the start. */
  checkpoint: number;
  deaths: number;
}

/** Fills the missing fields of `self.state.respawn`; the start counts as checkpoint 0. */
export function init(self: Entity): Respawn {
  const p = self.state.respawn ?? {};
  const t = self.get("Transform")?.translation ?? { x: 0, y: 0, z: 0 };
  const r: Respawn = {
    kill_y: p.kill_y ?? -3,
    up: p.up ?? 0.5,
    velocity: p.velocity ?? { x: 0, y: 0, z: 0 },
    at: p.at ?? { x: t.x, y: t.y, z: t.z },
    checkpoint: p.checkpoint ?? 0,
    deaths: p.deaths ?? 0,
  };
  self.state.respawn = r;
  return r;
}

function get(self: Entity): Respawn {
  const r = self.state.respawn;
  return r && typeof r.deaths === "number" ? r : init(self);
}

/** Makes checkpoint `id` at (x, y, z) the place to come back to. Event `checkpoint.reached`
 *  the first time only. */
export function reach(self: Entity, id: number, x: number, y: number, z: number): void {
  const r = get(self);
  if (r.checkpoint === id) return;
  r.checkpoint = id;
  r.at = { x, y, z };
  engine.emit("checkpoint.reached", { id, by: self.id });
}

/** Moves `self` to the last checkpoint and resets its velocity. Event `checkpoint.respawned`
 *  and message `respawned` {deaths, checkpoint} to `self` (next turn), for the game to put
 *  back what is its own (health, items). */
export function respawn(self: Entity, why = "died"): void {
  const r = get(self);
  r.deaths += 1;
  self.patch("Transform", { translation: { x: r.at.x, y: r.at.y + r.up, z: r.at.z } });
  if (self.has("RigidBody")) self.set("Velocity", { ...r.velocity });
  engine.emit("checkpoint.respawned", { deaths: r.deaths, checkpoint: r.checkpoint, why });
  engine.send(self, "respawned", { deaths: r.deaths, checkpoint: r.checkpoint });
}

/** Handles messages `checkpoint` {id, x, y, z}, `died` (from the health kit) and `respawn`.
 *  True when the message was one of them. */
export function onMessage(self: Entity, m: Message): boolean {
  if (m.kind === "checkpoint" && m.detail) {
    reach(self, m.detail.id, m.detail.x, m.detail.y, m.detail.z);
    return true;
  }
  if (m.kind === "died" || m.kind === "respawn") {
    respawn(self, m.kind === "died" ? "died" : "asked");
    return true;
  }
  return false;
}

/** Call once a tick: falling below `kill_y` is a death. */
export function update(self: Entity): void {
  const r = get(self);
  const t = self.get("Transform");
  if (t && t.translation.y < r.kill_y) respawn(self, "fell");
}
