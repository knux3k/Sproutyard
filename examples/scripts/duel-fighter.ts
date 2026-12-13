// One fighter of the two-player rollback example (decision 0566, roadmap NET-2). The entity
// named "fighter-<slot>" runs and jumps on that player's actions (`p<slot>.move_x`,
// `p<slot>.jump`) and swings on `p<slot>.attack`: a swing that reaches the other fighter
// knocks it back and counts a hit. Everything it remembers is on the entity (`self.state`),
// none in top-level variables, so a rollback restores all of it. On one machine the action
// map gives both players keys; over the network each player's own actions travel.
const ARENA = 6;
const REACH = 1.2;
const COOLDOWN = 20;

export function update(self: Entity): void {
  const slot = Number((self.name ?? "fighter-0").slice(8));
  const p = "p" + slot + ".";
  const pos = self.get("Position");
  const v = self.get("Velocity");
  if (pos === undefined || v === undefined) return;
  const s = self.state;
  s.cool = Math.max(0, (s.cool ?? 0) - 1);
  s.hits = s.hits ?? 0;
  if (engine.justPressed(p + "attack") && s.cool === 0) {
    s.cool = COOLDOWN;
    const other = engine.find("fighter-" + (1 - slot));
    const o = other?.get("Position");
    if (other && o && Math.abs(o.x - pos.x) < REACH && Math.abs(o.y - pos.y) < 1) {
      s.hits += 1;
      const away = o.x >= pos.x ? 1.5 : -1.5;
      other.set("Position", { x: Math.max(-ARENA, Math.min(ARENA, o.x + away)), y: o.y, z: o.z });
      engine.emit("hit", { by: slot, hits: s.hits });
    } else {
      engine.emit("swing", { by: slot });
    }
  }
  const grounded = pos.y <= 0;
  const up = grounded ? (engine.justPressed(p + "jump") ? 5 : 0) : v.y - 9.8 * engine.dt;
  self.set("Velocity", { x: engine.action(p + "move_x") * 4, y: up, z: 0 });
  if (pos.y < 0 || Math.abs(pos.x) > ARENA) {
    self.set("Position", { x: Math.max(-ARENA, Math.min(ARENA, pos.x)), y: Math.max(0, pos.y), z: pos.z });
  }
}
