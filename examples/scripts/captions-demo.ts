// Posts the sounds and the caption of the captions example (decision 0687, roadmap A11Y-1).
// Tick 30: a footstep from the right. Tick 60: a spoken line with no sound at all. Tick 90:
// the same footstep again, so the repeat shows once. It keeps nothing between ticks.
export function update(_self: Entity): void {
  if (engine.tick === 30 || engine.tick === 90) engine.playSound("builtin:jump", { at: { x: 8, y: 0, z: 0 } });
  if (engine.tick === 60) engine.caption("npc.hello", { speaker: "Mara", text: "Over here!", importance: 2 });
}
