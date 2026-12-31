// Many Hands: one short day in a dry yard, lived up to five times. Each new day the earlier
// yous do again what they did, and you work beside them.
//
// What outlives a day is in engine.game: `day` (0 is the title), `tapes` (one string a past
// day), `now` (today's string so far). A new day is the same scene loaded again.
import { DAY_STEPS, Hand, NOTHING, SEEDS, STEP, act, hear, sample, sampleAt } from "./hands";
import { BEDS, GULLY, SIZE } from "./yard";
import { ALONE, TOGETHER } from "./plan";

const DAY = DAY_STEPS * STEP;
const DAYS = 5;
const HATS = [
  { r: 0.95, g: 0.56, b: 0.1, a: 1 }, { r: 0.86, g: 0.1, b: 0.12, a: 1 }, { r: 0.12, g: 0.36, b: 0.85, a: 1 },
  { r: 0.95, g: 0.9, b: 0.78, a: 1 }, { r: 0.5, g: 0.16, b: 0.62, a: 1 },
];
const HOME = [[7.6, 2.2], [8.7, 2.9], [6.5, 1.6], [9.8, 2.2], [8.4, 1.4]];
const INK = { r: 0.028, g: 0.045, b: 0.042, a: 1 };
const PAPER = { r: 1, g: 0.93, b: 0.78, a: 1 };
const FADED = { r: 0.45, g: 0.5, b: 0.44, a: 1 };
const SUN = { r: 1, g: 0.5, b: 0.06, a: 1 };
const CLEAR = { r: 1, g: 1, b: 1, a: 0 };
const TOOLS = ["Dig", "Bank", "Seed"];
const HINTS = ["Draw a line and you'll dig it. Water runs the way you draw.", "Draw a line to raise a bank and hold water back.", "Tap damp ground to sow wildflowers."];

const turn = (a: number) => ({ x: 0, y: Math.sin(a / 2), z: 0, w: Math.cos(a / 2) });
const lean = (a: number) => ({ x: Math.sin(a / 2), y: 0, z: 0, w: Math.cos(a / 2) });
const v3 = (x: number, y: number, z: number) => ({ x, y, z });
const none = { x: 0, y: 0, z: 0, w: 1 };

function newHand(n: number): Hand {
  const [x, z] = HOME[n];
  const at = (t: any, asset: string, extra: any = {}) => engine.spawn({ Transform: t, Model: { asset }, ...extra }).id;
  const id = at({ translation: v3(x, engine.groundHeight(x, z), z), rotation: none, scale: v3(1.25, 1.25, 1.25) }, "../assets/models/gardener.glb");
  const on = (x: number, y: number, z: number, rotation: any) => ({ parent: id, translation: v3(x, y, z), rotation, scale: v3(1, 1, 1) });
  const top = v3(x, 0, z), still = { translation: top, rotation: none, scale: v3(1, 1, 1) };
  const hat = at(still, "../assets/models/hat.glb", { ChildOf: on(0, 1.34, 0, lean(-0.08)), Material: { base_color: HATS[n], metallic: 0, roughness: 0.95 } });
  const shovel = at(still, "../assets/models/shovel.glb", { ChildOf: on(0.34, 0.42, 0.3, lean(0.25)) });
  const dust = engine.spawn({
    Transform: still, ChildOf: on(0, 0.1, 0.55, none),
    ParticleEmitter: { image: "builtin:circle", rate: 26, lifetime: 0.5, radius: 0.16, speed: 2, spread_degrees: 38, gravity: 9, start_size: 0.13, end_size: 0.05, start_color: { r: 0.3, g: 0.16, b: 0.08, a: 1 }, end_color: { r: 0.3, g: 0.16, b: 0.08, a: 0 }, blend: "Alpha", seed: n },
  });
  dust.setActive(false);
  return { id, hat, shovel, dust: dust.id, x, z, yaw: 0, todo: [], lx: x, lz: z, strokes: 0, level: 0, seeds: SEEDS, step: 0, busy: 0 };
}

// ---- The screen ----

const wide = () => engine.screen.aspect >= 1;

type Look = { anchor: string; x: number; y: number; w: number; h: number; layer?: number };
function node(at: Look): any {
  return { UiNode: { anchor: at.anchor, offset: { x: at.x, y: at.y }, size: { x: at.w, y: at.h }, layer: at.layer ?? 1 } };
}
function label(name: string, at: Look, text: string, size: number, color: any, align = "Center"): void {
  engine.spawn({
    ...node({ ...at, layer: at.layer ?? 3 }), UiText: { text, size, color },
    UiTextStyle: { font: "builtin:sans", align, wrap: true, line_height: 1, outline: { width: name === "hud-hint" ? 3 : 0, color: { r: 0.62, g: 0.76, b: 0.72, a: 1 } }, shadow: { color: INK, offset: { x: 0, y: 0 } } },
  }, name);
}
function plate(name: string, at: Look, image: string, color: any, action?: string): void {
  engine.spawn({ ...node(at), UiImage: { image: `../assets/ui/${image}.png`, color }, ...(action ? { UiButton: { action } } : {}) }, name);
}
function write(name: string, text: string): void {
  const e = engine.find(name);
  if (e && e.get("UiText")?.text !== text) e.patch("UiText", { text });
}
function dropUi(prefix: string): void {
  for (const e of engine.query("UiNode")) if (e.name?.startsWith(prefix)) engine.destroy(e);
}

/** The bar of tools and the day's clock, laid out for a wide or a tall screen. */
function hud(self: Entity): void {
  const s = self.state, w = wide();
  s.wide = w;
  engine.setResource("ScreenUiScale", { reference: w ? { x: 1280, y: 720 } : { x: 640, y: 1138 }, mode: "MatchWidthOrHeight", match_height: w ? 1 : 0 });
  dropUi("hud");
  if (s.day === 0) return;
  const top = w ? 20 : 26;
  label("hud-day", { anchor: "TopLeft", x: 26, y: top, w: 260, h: 44 }, `Day ${s.day} of ${DAYS}`, 34, INK, "Left");
  for (let i = 0; i < DAYS; i++) plate(`hud-hat${i}`, { anchor: "TopLeft", x: 26 + i * 34, y: top + 50, w: 28, h: 28 }, "dot", i < s.day ? HATS[i] : { ...INK, a: 0.18 });
  label("hud-trees", { anchor: "TopRight", x: -26, y: top, w: 260, h: 44 }, "0 of 5 trees", 34, INK, "Right");
  label("hud-flowers", { anchor: "TopRight", x: -26, y: top + 46, w: 260, h: 32 }, "0 flowers", 24, INK, "Right");
  const bar = w ? { anchor: "Top", x: 0, y: 34 } : { anchor: "Top", x: 0, y: 118 };
  plate("hud-track", { ...bar, w: w ? 460 : 588, h: 18 }, "bar", { ...INK, a: 0.22 });
  engine.spawn({ ...node({ anchor: bar.anchor, x: 0, y: bar.y + 3, w: 1, h: 12, layer: 2 }), UiRect: { color: SUN } }, "hud-sun");
  const bw = w ? 136 : 112, bh = w ? 70 : 92, gap = 10, y = w ? -22 : -34;
  const names = ["tool_dig", "tool_bank", "tool_seed", "stop", "fast"], words = ["Dig", "Bank", `Seed ${SEEDS}`, "Stop", "Faster"];
  names.forEach((action, i) => {
    const x = (i - 2) * (bw + gap);
    plate(`hud-b${i}`, { anchor: "Bottom", x, y, w: bw, h: bh }, "button", INK, action);
    label(`hud-t${i}`, { anchor: "Bottom", x, y: y - (bh - 40) / 2, w: bw, h: 40 }, words[i], w ? 30 : 28, PAPER);
  });
  label("hud-hint", { anchor: "Bottom", x: 0, y: y - bh - 12, w: w ? 760 : 590, h: w ? 32 : 62 }, HINTS[s.tool], 23, INK);
  s.look = "";
}

function panel(title: string, body: string, first: [string, string], second?: [string, string]): void {
  dropUi("panel");
  const w = wide(), pw = w ? 700 : 590, ph = w ? 380 : 470, y = w ? 10 : 0;
  plate("panel-back", { anchor: "Center", x: 0, y, w: pw, h: ph, layer: 10 }, "panel", INK);
  label("panel-title", { anchor: "Center", x: 0, y: y - ph / 2 + 76, w: pw - 70, h: 70, layer: 12 }, title, 58, PAPER);
  label("panel-body", { anchor: "Center", x: 0, y: y + (w ? 6 : 0), w: pw - 90, h: ph - 260, layer: 12 }, body, 27, PAPER);
  const by = y + ph / 2 - 74, bw = second ? (pw - 90) / 2 : 330;
  const button = (x: number, [text, action]: [string, string], strong: boolean) => {
    plate(`panel-${action}`, { anchor: "Center", x, y: by, w: bw, h: 76, layer: 11 }, "button", strong ? SUN : FADED, action);
    label(`panel-${action}-t`, { anchor: "Center", x, y: by + 2, w: bw, h: 40, layer: 12 }, text, 30, INK);
  };
  button(second ? -bw / 2 - 8 : 0, first, true);
  if (second) button(bw / 2 + 8, second, false);
}

// ---- The day ----

export function start(self: Entity): void {
  const day = engine.game.get("day") ?? 0;
  const tapes = (engine.game.get("tapes") ?? []) as string[];
  engine.game.set("now", "");
  const hands: Hand[] = tapes.map((_, i) => newHand(i));
  if (day > 0) hands.push(newHand(tapes.length));
  const marks: number[] = [];
  self.state = { t: 0, day, hands, tool: 0, phase: day ? "play" : "title", down: false, line: false, at: null, tap: null, quiet: 0, look: "", aspect: 0, wide: true, marks, bot: 0, shown: 0 };
  if (day > 0) {
    for (let i = 0; i < 48; i++) {
      const m = engine.spawn({ Transform: { translation: v3(0, -5, 0), rotation: none, scale: v3(0.17, 0.05, 0.17) }, Model: { asset: "primitive:sphere" }, Material: { base_color: { ...HATS[hands.length - 1], a: 1 }, metallic: 0, roughness: 0.6 } });
      m.setActive(false);
      marks.push(m.id);
    }
    const ring = engine.spawn({ Transform: { translation: v3(0, -5, 0), rotation: none, scale: v3(1.5, 0.03, 1.5) }, Model: { asset: "primitive:cylinder" }, Material: { base_color: { ...PAPER, a: 0.4 }, metallic: 0, roughness: 0.8 } }, "ring");
    self.state.ring = ring.id;
  }
  hud(self);
  if (day === 0) panel("Many Hands", "You have one minute to bring water to five sleeping trees. Then the day starts over, and yesterday's you works beside you.", ["Start day 1", "next"]);
}

/** Where the ray under a screen point meets the ground. */
function ground(px: number, py: number): { x: number; z: number } | null {
  const r = engine.screenRay(px, py);
  if (!r || r.direction.y > -0.05) return null;
  const o = r.origin, d = r.direction;
  let k = (2.8 - o.y) / d.y, step = 0.25;
  for (let i = 0; i < 60; i++) {
    const x = o.x + d.x * k, y = o.y + d.y * k, z = o.z + d.z * k;
    const h = engine.groundHeight(Math.max(0, Math.min(SIZE, x)), Math.max(0, Math.min(SIZE, z)));
    if (y <= h) {
      if (step < 0.03) return x < -0.6 || z < -0.6 || x > SIZE + 0.6 || z > SIZE + 0.6 ? null : { x: Math.max(0.3, Math.min(SIZE - 0.3, x)), z: Math.max(0.3, Math.min(SIZE - 0.3, z)) };
      k -= step;
      step /= 4;
    }
    k += step;
  }
  return null;
}

/** Your finger or mouse: the ground point pressed, latched until the next sample. */
function press(self: Entity): void {
  const s = self.state, touching = engine.action("touch.count") > 0;
  if (touching) s.quiet = 45; // the browser repeats a tap as a mouse click
  else if (s.quiet > 0) s.quiet--;
  const down = touching || (s.quiet === 0 && engine.action("use") > 0);
  const x = touching ? engine.action("touch.0.x") : engine.pointer.x, y = touching ? engine.action("touch.0.y") : engine.pointer.y;
  if (down && !s.down) s.line = y < (s.wide ? 0.86 : 0.88) && y > (s.wide ? 0.06 : 0.13) ? 1 : 0; // not the buttons
  s.down = down;
  if (!down || !s.line) return;
  const g = ground(x, y);
  if (!g) return;
  if (s.line === 1) { s.line = 2; s.tap = g; }
  s.at = g;
}

/** This step's sample of what you did (or of what the test's plan does). */
function mine(self: Entity, k: number): string {
  const s = self.state;
  if (s.bot) {
    const lines = (s.bot === 1 ? TOGETHER : ALONE)[s.day - 1] ?? [];
    let n = k;
    for (const [wait, tool, ...pts] of lines) {
      n -= wait;
      if (n < 0) return NOTHING;
      if (n < pts.length / 2) return sample(n === 0 ? 4 + tool : 1 + tool, pts[n * 2], pts[n * 2 + 1]);
      n -= pts.length / 2;
    }
    return NOTHING;
  }
  if (s.stop) { s.stop = 0; return sample(7, 0, 0); }
  if (s.tap) { const p = s.tap; s.tap = null; return sample(4 + s.tool, p.x, p.z); }
  if (s.down && s.line === 2 && s.at) return sample(1 + s.tool, s.at.x, s.at.z);
  return NOTHING;
}

function pose(h: Hand, t: number, live: boolean): void {
  const e = engine.entity(h.id);
  if (!e) return;
  const working = h.busy > 0, walking = !working && h.todo.length > 0;
  const y = engine.groundHeight(h.x, h.z) + (walking ? Math.abs(Math.sin(h.step * 0.26)) * 0.12 : 0);
  const a = h.yaw / 2, b = (working ? 0.12 + 0.1 * Math.sin(t * 0.35) : walking ? 0.1 : 0.02 * Math.sin(t * 0.05 + h.id)) / 2;
  // Turned to face the way, then bent forward: yaw times pitch.
  const rotation = { x: Math.cos(a) * Math.sin(b), y: Math.sin(a) * Math.cos(b), z: -Math.sin(a) * Math.sin(b), w: Math.cos(a) * Math.cos(b) };
  e.set("Transform", { translation: v3(h.x, y, h.z), rotation, scale: v3(1.25, 1.25, 1.25) });
  const dust = engine.entity(h.dust);
  if (dust && dust.active !== working) dust.setActive(working);
  if (working || t % 10 === 0) engine.entity(h.shovel)?.patch("ChildOf", { rotation: lean(working ? 0.55 + 0.4 * Math.sin(t * 0.35) : 0.25), translation: v3(working ? 0.1 : 0.34, 0.42, working ? 0.42 : 0.3) });
  if (working && live && t % 20 === 0) engine.playSound("../assets/sfx/dig.wav", { volume: 0.5, pitch: 0.9 + (t % 7) * 0.04 });
}

/** The camera, far enough back that the whole yard fits the window's shape. */
function frame(self: Entity): void {
  const cam = engine.find("camera"), s = self.state;
  if (!cam || s.aspect === engine.screen.aspect) return;
  s.aspect = engine.screen.aspect;
  const half = Math.tan((14 * Math.PI) / 180), w = wide();
  const dist = Math.max(w ? 11.8 / half / s.aspect : 11.4 / half / s.aspect, 10.6 / half), pitch = w ? 0.9 : 1.2;
  const look = v3(10, 1, w ? 11.5 : 10.4);
  const p = v3(look.x, look.y + dist * Math.sin(pitch), look.z + dist * Math.cos(pitch));
  cam.patch("Transform", { translation: p });
  cam.set("LookAt", { target: look, up: v3(0, 1, 0) });
  hud(self);
}

function sunlight(t: number): void {
  const k = t / DAY, a = -0.95 + 1.75 * k, low = 0.45 + 0.75 * Math.sin(Math.PI * Math.min(1, k * 0.9 + 0.08));
  engine.find("sun")?.set("DirectionalLight", {
    direction: v3(-Math.sin(a) * 0.9, -low, 0.28), illuminance: 1.0 + 0.45 * low,
    color: { r: 1, g: 0.66 + 0.24 * low, b: 0.36 + 0.42 * low, a: 1 },
  });
}

function reload(day: number, tapes: string[]): void {
  engine.game.set("day", day);
  engine.game.set("tapes", tapes);
  engine.setResource("TimeControl", { ...(engine.resource("TimeControl") as any), scale: 1 });
  engine.setResource("SceneChange", { path: "main.scene.json" });
}

export function update(self: Entity): void {
  const s = self.state, garden = engine.find("garden");
  frame(self);
  if (engine.justPressed("autoplay")) engine.game.set("bot", 1);
  if (engine.justPressed("autoplay_alone")) engine.game.set("bot", 2);
  s.bot = engine.game.get("bot") ?? 0;
  const t = s.t++;
  if (t % 10 === 0) sunlight(s.phase === "title" ? DAY * 0.3 : Math.min(t, DAY));
  if (s.phase === "title") {
    if (engine.justPressed("next") || s.bot) reload(1, []);
    return;
  }
  const hands = s.hands as Hand[], live = hands[hands.length - 1], beat = t % STEP === 0, k = t / STEP;
  const tapes = (engine.game.get("tapes") ?? []) as string[];
  if (s.phase === "play") {
    ["tool_dig", "tool_bank", "tool_seed"].forEach((a, i) => { if (engine.justPressed(a)) s.tool = i; });
    if (engine.justPressed("stop")) s.stop = 1;
    if (engine.justPressed("fast")) {
      const c = engine.resource("TimeControl") as any;
      engine.setResource("TimeControl", { ...c, scale: (c?.scale ?? 1) > 1 ? 1 : 4 });
      s.look = "";
    }
    press(self);
    if (beat) {
      const now = mine(self, k);
      engine.game.set("now", ((engine.game.get("now") as string) ?? "") + now);
      hear(live, now);
      tapes.forEach((tape, i) => hear(hands[i], sampleAt(tape, k)));
    }
    hands.forEach((h, i) => { act(h, i, beat, garden); pose(h, t, h === live); });
  }
  if (t % 5 === 0) show(self, garden, live, t);
  if (s.phase === "play") {
    const trees = garden ? ((garden.state.awake ?? []) as number[]).reduce((a, b) => a + b, 0) : 0;
    if (t >= DAY || trees === 5) finish(self, trees, garden?.state.flowers ?? 0);
    return;
  }
  // The day is over.
  if (s.phase === "glow" && t - s.done > 210) { s.phase = "end"; won(s); }
  if (s.phase === "end" && (engine.justPressed("next") || (s.bot && t - s.done > 60))) {
    if (s.won || s.day >= DAYS) { if (!s.bot) reload(1, []); }
    else reload(s.day + 1, [...tapes, engine.game.get("now") as string]);
  } else if (s.phase === "end" && engine.justPressed("redo")) {
    if (s.won) { dropUi("panel"); dropUi("hud"); s.phase = "watch"; } else reload(s.day, tapes);
  } else if (s.phase === "watch" && (engine.justPressed("next") || (engine.action("use") > 0 && t - s.done > 90))) {
    s.phase = "end";
    won(s);
  }
}

function won(s: any): void {
  const n = s.day;
  panel("The yard is awake", `Five trees and ${s.flowers} flowers, in ${n === 1 ? "a single day" : `${n} days`}. ${n === 1 ? "You did that alone!" : `${n} pairs of hands, and all of them yours.`}`, ["Play again", "next"], ["Just look", "redo"]);
}

function finish(self: Entity, trees: number, flowers: number): void {
  const s = self.state;
  s.phase = "end"; s.done = s.t; s.flowers = flowers; s.won = trees === 5;
  engine.setResource("TimeControl", { ...(engine.resource("TimeControl") as any), scale: 1 });
  const garden = engine.find("garden");
  if (garden) engine.send(garden, "evening", {});
  engine.emit("day_over", { day: s.day, trees, flowers });
  for (const h of s.hands as Hand[]) { h.todo = []; h.busy = 0; pose(h, 0, false); }
  for (const id of s.marks) engine.entity(id)?.setActive(false);
  const got = `${trees} of 5 trees woke and ${flowers} flowers opened.`;
  if (s.won) s.phase = "glow"; // a moment to see the last tree open
  else if (s.day >= DAYS) panel("The last evening", `${got} Redo this day, or start again with what you know now.`, ["Start again", "next"], ["Redo day 5", "redo"]);
  else panel(`Day ${s.day} is over`, `${got} Tomorrow the yard is dry again, but today's you will be there, doing all of this once more.`, [`Start day ${s.day + 1}`, "next"], [`Redo day ${s.day}`, "redo"]);
}

/** Numbers, buttons, the ring under you and the dots of the work still to do. */
function show(self: Entity, garden: Entity | null, live: Hand, t: number): void {
  const s = self.state;
  if (s.phase === "watch") return;
  const trees = garden ? ((garden.state.awake ?? []) as number[]).reduce((a, b) => a + b, 0) : 0;
  write("hud-trees", `${trees} of 5 trees`);
  write("hud-flowers", `${garden?.state.flowers ?? 0} flowers`);
  write("hud-t2", `Seed ${live.seeds}`);
  const full = s.wide ? 454 : 582, w = Math.max(2, full * Math.min(1, t / DAY));
  engine.find("hud-sun")?.patch("UiNode", { size: { x: w }, offset: { x: (w - full) / 2 } });
  const fast = ((engine.resource("TimeControl") as any)?.scale ?? 1) > 1, look = `${s.tool}${fast}`;
  if (look !== s.look && t > 5) { // the nodes made this tick cannot be found yet
    s.look = look;
    for (let i = 0; i < 5; i++) {
      const on = i === s.tool || (i === 4 && fast);
      engine.find(`hud-b${i}`)?.patch("UiImage", { color: on ? SUN : INK });
      engine.find(`hud-t${i}`)?.patch("UiText", { color: on ? INK : PAPER });
    }
    write("hud-hint", HINTS[s.tool]);
  }
  if (s.phase !== "play") return;
  engine.entity(s.ring)?.patch("Transform", { translation: v3(live.x, engine.groundHeight(live.x, live.z) + 0.03, live.z) });
  const n = Math.min(s.marks.length, live.todo.length / 4), skip = Math.max(1, Math.ceil(live.todo.length / 4 / s.marks.length));
  for (let i = 0; i < Math.max(n, s.shown); i++) {
    const m = engine.entity(s.marks[i]), j = i * skip * 4;
    if (!m) continue;
    const on = i < n && j < live.todo.length;
    if (m.active !== on) m.setActive(on);
    if (on) m.patch("Transform", { translation: v3(live.todo[j], Math.max(engine.groundHeight(live.todo[j], live.todo[j + 1]), engine.fluidSurface(live.todo[j], live.todo[j + 1]) ?? 0) + 0.1, live.todo[j + 1]) });
  }
  s.shown = n;
}
