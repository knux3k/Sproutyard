// A game's own console command (decision 0638): `greet <words>` keeps what was typed in
// the saved game state, where the hash sees it.

export function start(self: Entity): void {
  engine.command("greet", "keep the words typed after it");
}

export function onEvent(self: Entity, event: EngineEvent): void {
  if (event.kind === "console_command" && event.detail.name === "greet") {
    engine.game.set("greeted", event.detail.args);
  }
}

export function update(self: Entity): void {}
