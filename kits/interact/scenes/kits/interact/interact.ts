// Kit `interact` (KIT-16): the nearest usable thing in reach gets a prompt ("Press E to open")
// and a highlight; pressing the action uses it. Import it into the player's own script:
//
//   import * as interact from "../kits/interact/interact";
//   export function start(self: Entity) { interact.init(self); }
//   export function update(self: Entity) { /* move */ interact.update(self); }
//
// or use `interactor.ts` as the whole script. A thing is usable when it has the tag `tag`
// ("usable"), a `Transform` and (with `scan` "physics") a `Collider`; its own script state
// `usable` may set `verb`, `message`, `lift` and `enabled` (false: not offered). The prompt
// text keeps the token `{bind:<action>}`, which the renderer draws as the player's current
// key or button, so a rebind changes the prompt and the simulation never sees the binding.
// Parameters in `self.state.interact`: `action` ("interact"), `tag` ("usable"), `reach` (2 m),
// `scan` ("physics" or "tag", see `nearest`), `verb` ("use"), `message` ("interact"), `text`
// ("Press {key} to {verb}"), `prompt` ("interact_prompt") and `highlight`
// ("interact_highlight") entity names, `lift` (where the highlight sits from the thing's
// origin, {x: 0, y: -0.38, z: 0}; a thing's `usable.lift` wins).

type Vec = { x: number; y: number; z: number };

/** Makes `self.state.interact` from the parameters given, keeping what is already there. */
export function init(self: Entity): any {
  const p = self.state.interact ?? {};
  if (p.near !== undefined) return p;
  self.state.interact = {
    action: p.action ?? "interact",
    tag: p.tag ?? "usable",
    reach: p.reach ?? 2,
    scan: p.scan ?? "physics",
    verb: p.verb ?? "use",
    message: p.message ?? "interact",
    text: p.text ?? "Press {key} to {verb}",
    prompt: p.prompt ?? "interact_prompt",
    highlight: p.highlight ?? "interact_highlight",
    lift: p.lift ?? { x: 0, y: -0.38, z: 0 },
    near: 0,
    at: 0,
    shown: "",
    uses: 0,
  };
  return self.state.interact;
}

function at(e: Entity): Vec | null {
  const t = e.get("Transform");
  return t ? t.translation : null;
}

/** The id of the nearest usable thing in reach (0 for none), measured between origins; ties
 *  go to the lower id. With `scan` "physics" it looks only at what overlaps a ball of `reach`
 *  (usable things need a collider); with "tag" at every tagged thing (no physics needed, but
 *  each player reads every thing's place each tick: for a few things only). */
export function nearest(self: Entity): number {
  const s = init(self);
  const me = at(self);
  if (!me) return 0;
  const r2 = s.reach * s.reach;
  let best = 0;
  let bestD = Infinity;
  const found = s.scan === "tag" ? engine.tagged(s.tag) : engine.overlap({ Ball: { radius: s.reach } }, me);
  for (const e of found) {
    if (e.id === self.id || !e.hasTag(s.tag)) continue;
    const p = at(e);
    if (!p) continue;
    const d = (p.x - me.x) ** 2 + (p.y - me.y) ** 2 + (p.z - me.z) ** 2;
    if (d > r2 || d >= bestD || !e.active) continue;
    const u = e.state.usable;
    if (u && u.enabled === false) continue;
    best = e.id;
    bestD = d;
  }
  return best;
}

function verbOf(s: any, e: Entity | null): string {
  const u = e ? e.state.usable : undefined;
  return u && typeof u.verb === "string" ? u.verb : s.verb;
}

/** Writes the prompt text and moves the highlight; writes nothing when nothing changed. */
function show(s: any, e: Entity | null): void {
  const text = e ? s.text.replace("{key}", `{bind:${s.action}}`).replace("{verb}", verbOf(s, e)) : "";
  const id = e ? e.id : 0;
  const prompt = engine.find(s.prompt);
  if (prompt && (text !== s.shown || id !== s.at)) {
    if (e && prompt.has("UiFollow")) prompt.patch("UiFollow", { target: id });
    prompt.patch("UiText", { text });
  }
  s.shown = text;
  s.at = id;
  const h = engine.find(s.highlight);
  if (!h) return;
  const p = e ? at(e) : null;
  if (!p) {
    if (h.active) h.setActive(false);
    return;
  }
  const u = e ? e.state.usable : undefined;
  const lift = u && u.lift ? u.lift : s.lift;
  const want = { x: p.x + lift.x, y: p.y + lift.y, z: p.z + lift.z };
  const now = at(h);
  if (!now || now.x !== want.x || now.y !== want.y || now.z !== want.z) {
    h.patch("Transform", { translation: want });
  }
  if (!h.active) h.setActive(true);
}

/** Once a tick: finds the nearest usable thing, shows it, and uses it on a press of `action`:
 *  message `message` {by, verb} to the thing (when it has a script) and event `interact.used`
 *  {target, verb, message}. A change of the nearest thing records event `interact.near`
 *  {target} (0: none). Returns the nearest thing's id. */
export function update(self: Entity): number {
  const s = init(self);
  const near = nearest(self);
  if (near !== s.near) {
    s.near = near;
    engine.emit("interact.near", { target: near });
  }
  const e = near !== 0 ? engine.entity(near) : null;
  show(s, e);
  if (e && engine.justPressed(s.action)) {
    const u = e.state.usable;
    const message = u && typeof u.message === "string" ? u.message : s.message;
    const verb = verbOf(s, e);
    if (e.has("Script")) engine.send(e, message, { by: self.id, verb });
    s.uses += 1;
    engine.emit("interact.used", { target: near, verb, message });
  }
  return near;
}
