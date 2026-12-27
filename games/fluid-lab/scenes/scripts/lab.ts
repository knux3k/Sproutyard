// Fluid Lab: a tank of fluids that float, sink, freeze, boil, burn and eat each other. The
// fluids are a job (jobs/fluid.job.ts) over arrays this entity owns; this script turns fingers
// and buttons into its brush, lays out the screen, and plays what the job says happened.
import { BLOCKS, HANDS, NAMES, pours, SOLIDS, TABS, TANKS, TOOLS, type Tool } from "./kit";

const JOB = "jobs/fluid.job.ts";
const SIZE = 121088; // the job's own arrays
const TL = 32000; // picture elements of one picture
const IMG = 112000;
const CELLS = 7900;
const CELLS_UPRIGHT = 6200; // an upright screen is a phone, which has less to spend on a tick
const VIEW = 10; // the camera's height in the world
const DARK = { r: 0.006, g: 0.009, b: 0.013, a: 1 };
const CHIP = { r: 0.016, g: 0.024, b: 0.034, a: 1 };
const PALE = { r: 0.76, g: 0.84, b: 0.9, a: 1 };
const DIM = { r: 0.36, g: 0.43, b: 0.5, a: 1 };
const OPEN = { r: 0.05, g: 0.1, b: 0.15, a: 1 }; // the tab that is open
const NONE = { r: 0, g: 0, b: 0, a: 0 };
const BRUSH = [1.6, 3.4, 6.5];
const SIZES = ["Small", "Medium", "Large"];

type Look = { anchor: string; x: number; y: number; w: number; h: number; layer?: number };
const col = (c: number[]) => ({ r: c[0], g: c[1], b: c[2], a: 1 });

function picture(name: string, at: Look, image: string, color: any, action?: string): void {
  engine.spawn({
    UiNode: { anchor: at.anchor, offset: { x: at.x, y: at.y }, size: { x: at.w, y: at.h }, layer: at.layer ?? 1 },
    UiImage: { image: `../assets/ui/${image}.png`, color }, ...(action ? { UiButton: { action } } : {}),
  }, name);
}
function label(name: string, at: Look, text: string, size: number, color: any, align = "Center", wrap = false): void {
  engine.spawn({
    UiNode: { anchor: at.anchor, offset: { x: at.x, y: at.y }, size: { x: at.w, y: at.h }, layer: at.layer ?? 3 }, UiText: { text, size, color },
    UiTextStyle: { font: "builtin:sans", align, wrap, line_height: 1.15, outline: { width: 0, color: DARK }, shadow: { color: DARK, offset: { x: 0, y: 0 } } },
  }, name);
}
function write(name: string, text: string): void {
  const e = engine.find(name);
  if (e && e.get("UiText")?.text !== text) e.patch("UiText", { text });
}
function drop(prefix: string): void {
  for (const e of engine.query("UiNode")) if (e.name?.startsWith(prefix)) engine.destroy(e);
}

type Face = { name: string; icon: string; color: number[]; on: boolean; tab?: boolean };
const LIT = [0.85, 0.88, 0.92], AMBER = [0.95, 0.72, 0.2];
const BUTTONS = 28, SLOTS = 7, HAND = 21; // where the 14 places and the last row begin
const FILLED = [14, 10, SOLIDS.length, 4]; // things to pour in each tab
const SWITCH = SOLIDS.length; // the place in the tab of solids that turns bricks to powder

/** What the 28 buttons show, in four rows: five tabs, heat view, pause; the tab's 14 places;
 * heat, cool, stir, tap, erase, brush. A place may be empty. */
function faces(s: any): (Face | null)[] {
  const out: (Face | null)[] = TABS.map((t, i) => ({ ...t, color: i === s.tab ? AMBER : LIT, on: false, tab: i === s.tab }));
  out.push({ name: "Heat view", icon: "gauge", color: [1, 0.3, 0.2], on: s.heat }, { name: s.paused ? "Go on" : "Pause", icon: "pause", color: LIT, on: s.paused });
  for (let i = 0; i < 14; i++) {
    if (s.tab === 4) {
      const t = BLOCKS[i];
      out.push(t ? { name: t.name, icon: t.tool === 12 ? `fan${s.way}` : t.icon, color: t.color, on: s.hand === HANDS.length + i } : null);
    } else if (i < FILLED[s.tab]) {
      const t = pours(s.tab, i, s.loose);
      out.push({ name: t.name, icon: t.icon, color: t.color, on: s.hand < 0 && s.tab === s.from && s.slot === i });
    } else if (s.tab === 2 && i === SWITCH) out.push({ name: s.loose ? "To bricks" : "To powder", icon: "swap", color: AMBER, on: false });
    else out.push(null);
  }
  HANDS.forEach((t, i) => {
    // The tap wears the colour of what it will pour.
    out.push({ name: t.name, icon: t.icon, color: t.tool === 7 ? pours(s.from, s.slot, s.loose).color : t.color, on: s.hand === i });
  });
  out.push({ name: SIZES[s.size], icon: "ring", color: LIT, on: false }, { name: "Drain", icon: "drain", color: [0.6, 0.35, 0.8], on: s.hand === TOOLS.length - 1 });
  return out;
}

/** Where the tank may stand, in pixels of the screen's own scale, and the buttons round it. */
function layout(self: Entity): void {
  const s = self.state, aspect = engine.screen.aspect, wide = aspect >= 1;
  s.aspect = aspect;
  drop("hud");
  // The screen is 640 units wide upright and 720 units high on its side.
  engine.setResource("ScreenUiScale", { reference: wide ? { x: 1280, y: 720 } : { x: 640, y: 1138 }, mode: "MatchWidthOrHeight", match_height: wide ? 1 : 0 });
  const W = wide ? 720 * aspect : 640, H = wide ? 720 : 640 / aspect;
  const cols = wide ? 4 : 7, rows = BUTTONS / cols, gap = wide ? 6 : 5;
  const cw = wide ? 88 : (W - 14 - gap * 6) / 7, ch = wide ? (H - 20 - gap * 6) / 7 : 80;
  for (let i = 0; i < BUTTONS; i++) {
    // The four rows of an upright screen are the four columns of a wide one.
    const cx = wide ? Math.floor(i / 7) : i % 7, cy = wide ? i % 7 : Math.floor(i / 7);
    const x = (wide ? 10 : 7) + cx * (cw + gap), y = wide ? 10 + cy * (ch + gap) : -(10 + (rows - 1 - cy) * (ch + gap));
    const at = (dx: number, dy: number, w: number, h: number, layer: number): Look => ({ anchor: wide ? "TopLeft" : "BottomLeft", x: x + dx, y: wide ? y + dy : y - (ch - dy - h), w, h, layer });
    picture(`hud-c${i}`, at(0, 0, cw, ch, 1), "chip", CHIP, `t${i + 1}`);
    picture(`hud-i${i}`, at((cw - 36) / 2, ch / 2 - 34, 36, 36, 2), "drop", CHIP);
    label(`hud-n${i}`, at(0, ch / 2 + 9, cw, 24, 3), "", 16, PALE);
  }
  const left = wide ? cols * (cw + gap) + 10 : 0, tw = 104, th = wide ? 50 : 58, ty = 10;
  [["Tanks", "tanks"], ["Clear", "clear"]].forEach(([text, action], i) => {
    const x = left + 10 + i * (tw + gap);
    picture(`hud-a${i}`, { anchor: "TopLeft", x, y: ty, w: tw, h: th }, "chip", CHIP, action);
    label(`hud-l${i}`, { anchor: "TopLeft", x, y: ty + (th - 24) / 2, w: tw, h: 26 }, text, 21, PALE);
  });
  const sx = left + 24 + 2 * (tw + gap);
  label("hud-say", { anchor: "TopLeft", x: sx, y: ty + (th - 48) / 2 + 1, w: W - sx - 10, h: 50 }, "", 20, PALE, "Left", true);
  const head = ty + th + 12, foot = wide ? 12 : rows * (ch + gap) + 16;
  s.room = { x: left + 12, y: head, w: W - left - 24, h: H - head - foot, W, H };
  place(self);
  light(self);
  s.relight = true; // until the tick ends, a name still finds the button it replaces
}

/** Fits the tank into its room and tells the shader. */
function place(self: Entity): void {
  const s = self.state, r = s.room;
  const k = Math.min(r.w / s.gw, r.h / s.gh); // screen units to a cell
  const cx = r.x + r.w / 2, cy = r.y + r.h / 2, u = VIEW / r.H;
  s.tank = { x: cx - (s.gw * k) / 2, y: cy - (s.gh * k) / 2, k };
  s.box = [(cx - r.W / 2) * u, (r.H / 2 - cy) * u, (s.gw * k * u) / 2, (s.gh * k * u) / 2];
}

/** Shows every button as it is now. */
function light(self: Entity): void {
  faces(self.state).forEach((t, i) => {
    const chip = engine.find(`hud-c${i}`), icon = engine.find(`hud-i${i}`), name = engine.find(`hud-n${i}`);
    if (!t) {
      chip?.patch("UiImage", { color: NONE });
      icon?.patch("UiImage", { color: NONE });
      name?.patch("UiText", { text: "" });
      return;
    }
    chip?.patch("UiImage", { color: t.on ? PALE : t.tab ? OPEN : CHIP });
    icon?.patch("UiImage", { image: `../assets/ui/${t.icon}.png`, color: t.on && Math.min(...t.color) > 0.3 ? DARK : col(t.color) });
    name?.patch("UiText", { text: t.name, size: t.name.length > 8 ? 14.5 : 16.5, color: t.on ? DARK : PALE });
  });
}

/** The tool in hand, with what it pours. */
function held(s: any): Tool {
  const t = pours(s.from, s.slot, s.loose);
  if (s.hand < 0) return t;
  const tool = TOOLS[s.hand];
  return { ...tool, kind: tool.tool === 12 ? s.way : t.kind };
}

/** A fresh tank, shaped for the screen as it is now, with what `TANKS[n]` puts in it. */
function build(self: Entity, n: number): void {
  const s = self.state, r = s.room;
  const cells = s.aspect < 1 ? CELLS_UPRIGHT : CELLS;
  const across = Math.max(50, Math.min(150, Math.round(Math.sqrt((cells * r.w) / r.h))));
  s.gw = across;
  s.gh = Math.max(50, Math.min(150, Math.floor(cells / across)));
  engine.jobs.run(JOB, "reset", ["f", "q", s.gw, s.gh, n + 5], { chunk: SIZE });
  for (const step of TANKS[n].steps) {
    const a = step.at;
    if (step.tap) engine.jobs.run(JOB, "tap", ["f", "q", step.tap, a[0], a[1]], { chunk: SIZE });
    else engine.jobs.run(JOB, "fill", ["f", "q", step.kind ?? 0, step.wall ?? 0, a[0], a[1], a[2], a[3], step.t ?? 20], { chunk: SIZE });
  }
  const image = (name: string, first: number, width: number, height: number) => ({ name, array: "img", first, width, height, channels: 0, nearest: false });
  const w = s.gw * 2, h = s.gh * 2;
  self.set("JobImages", { images: [image("matter", 0, w, h), image("warmth", TL, w, h), image("gas", TL * 2, w, h), image("walls", TL * 3, s.gw, s.gh * 2)] });
  s.shown = n;
  s.last = null;
  place(self);
}

export function start(self: Entity): void {
  self.state = {
    tab: 0, from: 0, slot: 0, way: 0, loose: false, hand: -1, size: 1, heat: false, paused: false, menu: false, aspect: 0, gw: 80, gh: 98, room: null, tank: null, box: null, last: null,
    down: false, on: false, quiet: 0, said: 0, say: "", saying: 0, under: 0, shown: 0, touched: false, sizzle: 0, crackle: 0, boom: 0, pour: 0, t: 0, drawn: 0,
  };
  engine.jobs.set("f", new Float32Array(SIZE));
  engine.jobs.set("q", new Int32Array(SIZE));
  engine.jobs.set("grid", new Float32Array(SIZE));
  engine.jobs.set("img", new Int32Array(IMG));
  for (const name of ["a", "b", "c"]) engine.jobs.set(name, new Float32Array(IMG));
  layout(self);
  build(self, 1);
}

function menu(self: Entity, open: boolean): void {
  const s = self.state;
  s.menu = open;
  drop("menu");
  if (!open) return;
  const wide = engine.screen.aspect >= 1, bh = wide ? 42 : 62, gap = wide ? 6 : 8, h = TANKS.length * (bh + gap) + (wide ? 90 : 110);
  picture("menu-back", { anchor: "Center", x: 0, y: 0, w: 440, h, layer: 10 }, "panel", DARK);
  label("menu-title", { anchor: "Center", x: 0, y: -h / 2 + 44, w: 380, h: 40, layer: 12 }, "Tanks", 32, PALE);
  TANKS.forEach((t, i) => {
    const y = -h / 2 + (wide ? 96 : 112) + i * (bh + gap);
    picture(`menu-b${i}`, { anchor: "Center", x: 0, y, w: 380, h: bh, layer: 11 }, "row", i === s.shown ? PALE : { r: 0.03, g: 0.044, b: 0.06, a: 1 }, `k${i + 1}`);
    label(`menu-t${i}`, { anchor: "Center", x: 0, y: y + 1, w: 380, h: 30, layer: 12 }, t.name, 25, i === s.shown ? DARK : PALE);
  });
}

function buttons(self: Entity): void {
  const s = self.state;
  if (s.menu) {
    TANKS.forEach((_, i) => {
      if (engine.justPressed(`k${i + 1}`)) { build(self, i); s.touched = false; menu(self, false); }
    });
    if (engine.justPressed("tanks") || engine.justPressed("back")) menu(self, false);
    return;
  }
  let changed = false;
  for (let i = 0; i < BUTTONS; i++) {
    if (!engine.justPressed(`t${i + 1}`)) continue;
    const slot = i - SLOTS, hand = i - HAND;
    s.said = 0;
    if (i < TABS.length) s.tab = i;
    else if (i === 5) s.heat = !s.heat;
    else if (i === 6) s.paused = !s.paused;
    else if (hand === 5) s.size = (s.size + 1) % 3;
    else if (hand === 6) s.hand = TOOLS.length - 1;
    else if (hand >= 0) s.hand = hand;
    else if (s.tab === 4) {
      if (!BLOCKS[slot]) continue;
      const next = HANDS.length + slot;
      if (BLOCKS[slot].tool === 12 && s.hand === next) s.way = (s.way + 1) % 4;
      s.hand = next;
    } else if (s.tab === 2 && slot === SWITCH) {
      s.loose = !s.loose;
      s.say = s.loose ? "These solids now pour as powder." : "These solids now pour as bricks.";
      s.saying = 150;
    } else if (slot < FILLED[s.tab]) {
      s.from = s.tab;
      s.slot = slot;
      s.hand = -1;
    } else continue;
    changed = true;
  }
  if (engine.justPressed("tanks")) menu(self, true);
  if (engine.justPressed("heat")) { s.heat = !s.heat; changed = true; }
  if (engine.justPressed("pause")) { s.paused = !s.paused; changed = true; }
  if (engine.justPressed("size")) { s.size = (s.size + 1) % 3; changed = true; }
  if (engine.justPressed("clear")) build(self, 0);
  if (changed) {
    engine.playSound("../assets/sfx/tick.wav", { volume: 0.2 });
    light(self);
  }
}

/** The finger or the mouse in cells of the tank, and whether it is held there. */
function finger(s: any): { x: number; y: number; held: boolean; near: boolean } {
  const touching = engine.action("touch.count") > 0;
  if (touching) s.quiet = 45; // the browser repeats a tap as a mouse click
  else if (s.quiet > 0) s.quiet--;
  const px = touching ? engine.action("touch.0.x") : engine.pointer.x, py = touching ? engine.action("touch.0.y") : engine.pointer.y;
  const x = (px * s.room.W - s.tank.x) / s.tank.k, y = s.gh - (py * s.room.H - s.tank.y) / s.tank.k;
  const near = x > -1 && y > -1 && x < s.gw + 1 && y < s.gh + 1;
  const down = !s.menu && (touching || (s.quiet === 0 && engine.action("use") > 0));
  if (down && !s.down) s.on = near; // a stroke that began on a button never draws
  s.down = down;
  return { x, y, held: down && s.on, near: near && (touching || (s.quiet === 0 && engine.pointer.inside)) };
}

function sounds(s: any, happened: number, pouring: boolean): void {
  const boiled = happened % 1000, burning = Math.floor(happened / 1000) % 1000, blasts = Math.floor(happened / 1e6) % 100;
  s.sizzle += boiled;
  if (s.sizzle > 14 && s.t % 9 === 0) {
    engine.playSound("../assets/sfx/sizzle.wav", { volume: Math.min(0.34, 0.08 + s.sizzle * 0.003), pitch: 0.8 + (s.t % 7) * 0.06 });
    engine.emit("lab_boiled", { pieces: s.sizzle });
    s.sizzle = 0;
  }
  if (burning > 4 && s.t % 33 === 0) engine.playSound("../assets/sfx/fire.wav", { volume: Math.min(0.5, 0.12 + burning * 0.002), pitch: 0.9 + (s.t % 5) * 0.05 });
  if (s.boom > 0) s.boom--;
  if (blasts > 0 && s.boom === 0) {
    engine.playSound("../assets/sfx/boom.wav", { volume: Math.min(0.9, 0.35 + blasts * 0.02), pitch: 0.85 + (s.t % 6) * 0.06 });
    engine.emit("lab_blast", { pieces: blasts });
    s.boom = 10;
  }
  if (pouring && s.t % 26 === 0) engine.playSound("../assets/sfx/pour.wav", { volume: 0.34, pitch: 0.9 + (s.t % 5) * 0.05 });
}

export function update(self: Entity): void {
  const s = self.state;
  s.t++;
  if (s.relight) { s.relight = false; light(self); }
  if (Math.abs(engine.screen.aspect - s.aspect) > 0.01) {
    layout(self);
    if (!s.touched) build(self, s.shown); // nothing made by hand is lost
    if (s.menu) menu(self, true);
  }
  buttons(self);
  const at = finger(s), t = held(s), r = t.tool === 7 ? 1.2 : t.tool === 11 ? 0.8 : BRUSH[s.size];
  if (at.held) s.touched = true;
  const inside = at.x >= 1 && at.y >= 1 && at.x < s.gw - 1 && at.y < s.gh - 1;
  // The page holds `lean` down while the device cannot keep up. Then the fluid moves in steps of
  // two ticks, and is drawn on the ticks between them.
  const lean = engine.action("lean") > 0, still = s.t % 2 === 1;
  if (!s.paused && !(lean && still)) {
    const from = s.last ?? at;
    const args = [
      "f", "q", engine.jobs.read("grid"), lean ? 2 : 1, at.held ? t.tool : -1, t.kind, at.x, at.y, at.x - from.x, at.y - from.y, r, s.last === null,
      at.near && inside ? at.x : -1, at.near && inside ? at.y : -1,
    ];
    const out = engine.jobs.run(JOB, "step", args, { chunk: SIZE })[0];
    s.last = at.held ? { x: at.x, y: at.y } : null;
    sounds(s, out % 1e8, at.held && t.tool === 0);
    if (s.t % 6 === 0) say(s, t, Math.floor(out / 1e8) % 1e6, out >= 1e15 - 1);
  }
  if (!lean || still || s.t < 9) {
    if (!s.paused) s.drawn++;
    const turn = s.paused || s.t < 9 ? 0 : s.drawn;
    engine.jobs.run(JOB, "paint", ["img", engine.jobs.read("a"), engine.jobs.read("b"), engine.jobs.read("c"), engine.jobs.whole("f"), engine.jobs.whole("q"), turn, s.heat], { chunk: IMG });
  }
  const b = s.box;
  engine.find("tank")?.patch("ShaderMaterial", { params: [s.gw, s.gh, s.heat ? 1 : 0, VIEW, b[0], b[1], b[2], b[3], at.x, at.y, at.near && !s.menu ? r : 0, 0] });
}

function say(s: any, t: any, seen: number, full: boolean): void {
  const kind = Math.floor(seen / 10000), degrees = (seen % 10000) - 300;
  s.under = kind;
  let text = `${t.name}. ${t.say}`;
  if (s.saying > 0) {
    s.saying -= 6;
    text = s.say;
  } else if (s.said < 25) s.said++;
  else if (kind > 0 || s.heat) text = seen > 0 ? `${NAMES[kind] ?? "Air"}, ${degrees}°C` : text;
  if (full) text = "The tank holds no more. Drain or erase some.";
  write("hud-say", text);
}
