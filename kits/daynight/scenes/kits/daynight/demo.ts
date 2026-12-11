// Kit `daynight`: the jump scene's play, so the proof replays. At tick 100 the game sets the
// clock to 17:30: the hours skipped make no events and the phase follows at once.
export function update(_self: Entity): void {
  if (engine.tick === 100) engine.send(engine.tagged("daynight")[0], "set_hour", { hours: 17.5 });
}
