// Kit `scoreboard`: a screen text (`UiNode` + `UiText`) showing one value of the first entity
// tagged `tag`: `show` is "score", "lives" or "time" (m:ss). It writes the text only when
// the shown value changes. Anchors keep it in its corner at any window size. Parameters in
// `self.state.hud`: `show` ("score"), `tag` ("rules"), `label` (the word before the value;
// "" for none).
import { shown } from "./scoreboard";

export function start(self: Entity): void {
  const p = self.state.hud ?? {};
  self.state.hud = {
    show: p.show ?? "score",
    tag: p.tag ?? "rules",
    label: p.label ?? "",
    text: "",
    rules: 0,
  };
}

function clock(seconds: number): string {
  const s = Math.ceil(seconds - 1e-6);
  return `${Math.floor(s / 60)}:${String(s % 60).padStart(2, "0")}`;
}

export function update(self: Entity): void {
  const h = self.state.hud;
  // The rules entity is looked up by tag once, then by id (a scan of all entities a tick adds up).
  let rules = h.rules > 0 ? engine.entity(h.rules) : null;
  if (rules === null) {
    rules = engine.tagged(h.tag)[0] ?? null;
    h.rules = rules ? rules.id : 0;
  }
  const b = rules ? rules.state.board : undefined;
  if (!b) return;
  const v = h.show === "lives" ? String(b.lives) : h.show === "time" ? clock(shown(b)) : String(b.score);
  const text = h.label === "" ? v : `${h.label} ${v}`;
  if (text === h.text) return;
  h.text = text;
  self.patch("UiText", { text });
}
