// Kit `quests`: a screen text (`UiNode` + `UiText`) listing the started quests of the first
// entity tagged `tag` (default `quests`). It writes the text only when it changes. Parameter in
// `self.state.tracker`: `tag`.
import { lines } from "./quests";

export function start(self: Entity): void {
  const p = self.state.tracker ?? {};
  self.state.tracker = { tag: p.tag ?? "quests", text: "", log: 0 };
}

export function update(self: Entity): void {
  const t = self.state.tracker;
  // The log is looked up by tag once, then by id (a scan of all entities a tick adds up).
  let log = t.log > 0 ? engine.entity(t.log) : null;
  if (log === null) {
    log = engine.tagged(t.tag)[0] ?? null;
    t.log = log ? log.id : 0;
  }
  const q = log ? log.state.quests : undefined;
  if (!q) return;
  const text = lines(q);
  if (text === t.text) return;
  t.text = text;
  self.patch("UiText", { text });
}
