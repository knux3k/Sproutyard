// Fluid Lab: a tank of fluids that float, sink, freeze, boil, burn and eat each other. The
// fluids are a job (jobs/fluid.job.ts) over arrays this entity owns; this script turns fingers
// and buttons into its brush, lays out the screen, and plays what the job says happened.
import { NAMES, TANKS, TOOLS } from "./kit";

const JOB = "jobs/fluid.job.ts";
const SIZE = 268288; // both of the job's arrays
const TL = 33600; // picture elements of one picture
const IMG = 117600;
const CELLS = 7900;
const CELLS_UPRIGHT = 6200; // an upright screen is a phone, which has less to spend on a tick
const VIEW = 10; // the camera's height in the world
const DARK = { r: 0.006, g: 0.009, b: 0.013, a: 1 };
const CHIP = { r: 0.016, g: 0.024, b: 0.034, a: 1 };
const PALE = { r: 0.76, g: 0.84, b: 0.9, a: 1 };
const DIM = { r: 0.36, g: 0.43, b: 0.5, a: 1 };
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
function label(name: string, at: Look, text: string, size: number, color: any, align = "Center"): void {
  engine.spawn({
    UiNode: { anchor: at.anchor, offset: { x: at.x, y: at.y }, size: { x: at.w, y: at.h }, layer: at.layer ?? 3 }, UiText: { text, size, color },
    UiTextStyle: { font: "builtin:sans", align, wrap: false, line_height: 1, outline: { width: 0, color: DARK }, shadow: { color: DARK, offset: { x: 0, y: 0 } } },
  }, name);
}
function write(name: string, text: string): void {
  const e = engine.find(name);
  if (e && e.get("UiText")?.text !== text) e.patch("UiText", { text });
}
function drop(prefix: string): void {
  for (const e of engine.query("UiNode")) if (e.name?.startsWith(prefix)) engine.destroy(e);
}

/** Where the tank may stand, in pixels of the screen's own scale, and the buttons round it. */
function layout(self: Entity): void {
  const s = self.state, aspect = engine.screen.aspect, wide = aspect >= 1;
  s.aspect = aspect;
  drop("hud");
  // The screen is 640 units wide upright and 720 units high on its side.
  engine.setResource("ScreenUiScale", { reference: wide ? { x: 1280, y: 720 } : { x: 640, y: 1138 }, mode: "MatchWidthOrHeight", match_height: wide ? 1 : 0 });
  const W = wide ? 720 * aspect : 640, H = wide ? 720 : 640 / aspect;
  const cols = wide ? 2 : 6, rows = 18 / cols, gap = 6;
  const cw = wide ? 116 : (W - 20 - gap * 5) / 6, ch = wide ? (H - 20 - gap * 8) / 9 : 84;
  TOOLS.forEach((t, i) => {
    const cx = i % cols, cy = Math.floor(i / cols);
    const x = 10 + cx * (cw + gap), y = wide ? 10 + cy * (ch + gap) : -(10 + (rows - 1 - cy) * (ch + gap));
    const at = (dx: number, dy: number, w: number, h: number, layer: number): Look => ({ anchor: wide ? "TopLeft" : "BottomLeft", x: x + dx, y: wide ? y + dy : y - (ch - dy - h), w, h, layer });
    picture(`hud-c${i}`, at(0, 0, cw, ch, 1), "chip", CHIP, `t${i + 1}`);
    picture(`hud-i${i}`, at((cw - 38) / 2, 7, 38, 38, 2), t.icon, col(t.color));
    label(`hud-n${i}`, at(0, ch - 29, cw, 24, 3), t.name, 20, PALE);
  });
  const left = wide ? cols * (cw + gap) + 10 : 0;
  const tops: [string, string][] = [["Tanks", "tanks"], ["Heat view", "heat"], ["Pause", "pause"], [SIZES[s.size], "size"], ["Clear", "clear"]];
  const tw = wide ? 122 : (W - 20 - gap * 4) / 5, th = wide ? 50 : 62, ty = 10;
  tops.forEach(([text, action], i) => {
    const x = left + 10 + i * (tw + gap);
    picture(`hud-a${i}`, { anchor: "TopLeft", x, y: ty, w: tw, h: th }, "chip", CHIP, action);
    label(`hud-l${i}`, { anchor: "TopLeft", x, y: ty + (th - 24) / 2, w: tw, h: 26 }, text, 21, PALE);
  });
  const sx = wide ? left + 24 + 5 * (tw + gap) : 14, sy = wide ? ty + 13 : ty + th + 10;
  label("hud-say", { anchor: "TopLeft", x: sx, y: sy, w: W - sx - 10, h: 28 }, "", 21, PALE, "Left");
  const head = wide ? ty + th + 12 : sy + 38, foot = wide ? 12 : rows * (ch + gap) + 16;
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

function light(self: Entity): void {
  const s = self.state;
  TOOLS.forEach((t, i) => {
    const on = i === s.tool;
    engine.find(`hud-c${i}`)?.patch("UiImage", { color: on ? PALE : CHIP });
    engine.find(`hud-n${i}`)?.patch("UiText", { color: on ? DARK : PALE });
    // The fluid a tap will pour stays marked while another tool is held.
    if (!on && t.tool === 7) engine.find(`hud-i${i}`)?.patch("UiImage", { color: col(TOOLS[s.fluid].color) });
  });
  engine.find("hud-a1")?.patch("UiImage", { color: s.heat ? PALE : CHIP });
  engine.find("hud-l1")?.patch("UiText", { color: s.heat ? DARK : PALE });
  engine.find("hud-a2")?.patch("UiImage", { color: s.paused ? PALE : CHIP });
  engine.find("hud-l2")?.patch("UiText", { color: s.paused ? DARK : PALE, text: s.paused ? "Go on" : "Pause" });
  write("hud-l3", SIZES[s.size]);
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
    tool: 0, fluid: 0, size: 1, heat: false, paused: false, menu: false, aspect: 0, gw: 80, gh: 98, room: null, tank: null, box: null, last: null,
    down: false, on: false, quiet: 0, said: 0, shown: 0, touched: false, sizzle: 0, crackle: 0, boom: 0, pour: 0, t: 0,
  };
  engine.jobs.set("f", new Float32Array(SIZE));
  engine.jobs.set("q", new Int32Array(SIZE));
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
  const bh = 66, h = TANKS.length * (bh + 8) + 110;
  picture("menu-back", { anchor: "Center", x: 0, y: 0, w: 440, h, layer: 10 }, "panel", DARK);
  label("menu-title", { anchor: "Center", x: 0, y: -h / 2 + 44, w: 380, h: 40, layer: 12 }, "Tanks", 32, PALE);
  TANKS.forEach((t, i) => {
    const y = -h / 2 + 112 + i * (bh + 8);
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
  TOOLS.forEach((t, i) => {
    if (!engine.justPressed(`t${i + 1}`)) return;
    s.tool = i;
    if (t.kind) s.fluid = i;
    s.said = 0;
    changed = true;
  });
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
  const at = finger(s), t = TOOLS[s.tool], r = t.tool === 7 ? 1.2 : BRUSH[s.size];
  if (at.held) s.touched = true;
  const inside = at.x >= 1 && at.y >= 1 && at.x < s.gw - 1 && at.y < s.gh - 1;
  if (!s.paused) {
    const from = s.last ?? at;
    const args = [
      "f", "q", at.held ? t.tool : -1, t.tool === 7 ? TOOLS[s.fluid].kind : t.kind, at.x, at.y, at.x - from.x, at.y - from.y, r, s.last === null,
      at.near && inside ? at.x : -1, at.near && inside ? at.y : -1,
    ];
    const out = engine.jobs.run(JOB, "step", args, { chunk: SIZE })[0];
    s.last = at.held ? { x: at.x, y: at.y } : null;
    sounds(s, out % 1e8, at.held && t.tool === 0);
    if (s.t % 6 === 0) say(s, t, Math.floor(out / 1e8) % 1e6, out >= 1e15 - 1);
  }
  engine.jobs.run(JOB, "paint", ["img", engine.jobs.read("a"), engine.jobs.read("b"), engine.jobs.read("c"), engine.jobs.whole("f"), engine.jobs.whole("q")], { chunk: IMG });
  const b = s.box;
  engine.find("tank")?.patch("ShaderMaterial", { params: [s.gw, s.gh, s.heat ? 1 : 0, VIEW, b[0], b[1], b[2], b[3], at.x, at.y, at.near && !s.menu ? r : 0, 0] });
}

function say(s: any, t: any, seen: number, full: boolean): void {
  const kind = Math.floor(seen / 10000), degrees = (seen % 10000) - 300;
  let text = `${t.name}. ${t.say}`;
  if (s.said < 25) s.said++;
  else if (kind > 0 || s.heat) text = seen > 0 ? `${NAMES[kind] ?? "Air"}, ${degrees}°C` : text;
  if (full) text = "The tank holds no more. Drain or erase some.";
  write("hud-say", text);
}
