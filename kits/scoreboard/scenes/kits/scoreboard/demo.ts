// Kit `scoreboard`: the test scene's play, so the proof replays: at tick 20 and 40 the score
// goes up, at 50 and 100 a life is lost. It talks to the entity tagged `rules` by message.
export function update(_self: Entity): void {
  const rules = engine.tagged("rules")[0];
  if (!rules) return;
  const t = engine.tick;
  if (t === 20) engine.send(rules, "score", { n: 5 });
  if (t === 40) engine.send(rules, "score", { n: 10 });
  if (t === 50 || t === 100) engine.send(rules, "life", { n: -1 });
}
