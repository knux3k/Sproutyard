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
// The screen's colours, as light. Colour itself is kept for what is poured, and for one accent.
const ink = (r: number, g: number, b: number, a = 1) => ({ r: (r / 255) ** 2.2, g: (g / 255) ** 2.2, b: (b / 255) ** 2.2, a });
const BENCH = ink(16, 22, 28), TRAY = ink(27, 36, 45), PLATE = ink(39, 51, 62), HELD = ink(56, 72, 86), PALE = ink(236, 242, 246), DIM = ink(168, 184, 196), AMBER = ink(255, 176, 84);
const NONE = { r: 0, g: 0, b: 0, a: 0 };
const BRUSH = [1.6, 3.4, 6.5];
const SIZES = ["Small", "Medium", "Large"];

type Anchor = "TopLeft" | "Top" | "TopRight" | "Left" | "Center" | "Right" | "BottomLeft" | "Bottom" | "BottomRight";
type Look = { anchor: Anchor; x: number; y: number; w: number; h: number; layer?: number };
const col = (c: number[]) => ({ r: c[0], g: c[1], b: c[2], a: 1 });

function picture(name: string, at: Look, image: string, color: any, action?: string): void {
  engine.spawn({
    UiNode: { anchor: at.anchor, offset: { x: at.x, y: at.y }, size: { x: at.w, y: at.h }, layer: at.layer ?? 1 },
    UiImage: { image: `../assets/ui/${image}.png`, color }, ...(action ? { UiButton: { action } } : {}),
  }, name);
}
function label(name: string, at: Look, text: string, size: number, color: any, align: "Left" | "Center" | "Right" = "Center", wrap = false): void {
  engine.spawn({
    UiNode: { anchor: at.anchor, offset: { x: at.x, y: at.y }, size: { x: at.w, y: at.h }, layer: at.layer ?? 3 }, UiText: { text, size, color },
    UiTextStyle: { font: "builtin:sans", align, wrap, line_height: 1.15, outline: { width: 0, color: BENCH }, shadow: { color: BENCH, offset: { x: 0, y: 0 } } },
  }, name);
}
function write(name: string, text: string): void {
  const e = engine.find(name);
  if (e && e.get("UiText")?.text !== text) e.patch("UiText", { text });
}
function drop(prefix: string): void {
  for (const e of engine.query("UiNode")) if (e.name?.startsWith(prefix)) engine.destroy(e);
}

type Face = { name: string; icon: string; color: any; on: boolean; big?: boolean };
type Box = { x: number; y: number; w: number; h: number };
const FILLED = [14, 10, SOLIDS.length, 4]; // things to pour in each tab
const SLOTS = 7, HAND = 21; // where the numbers of the tray's 14 buttons and of the tools begin
const SWITCH = SOLIDS.length; // the place among the solids that turns bricks to powder
// The tray of each tab: columns, rows and the size of a tile, upright and wide. The tiles always
// fill it, so few things get big ones. tools/art.py draws the plates and samples in these sizes.
const TRAY_UP = [[5, 3, 117, 62], [5, 2, 117, 97], [3, 3, 201, 62], [2, 2, 306, 97], [3, 2, 201, 97]];
const TRAY_WIDE = [[3, 5, 112, 86], [2, 5, 172, 86], [3, 3, 112, 148], [1, 4, 352, 109], [2, 3, 172, 148]];
const GAP = 8;

/** The tiles of the open tab. */
function tiles(s: any): Face[] {
  if (s.tab === 4) {
    return BLOCKS.map((t, i) => ({ name: t.name, icon: t.tool === 12 ? `fan${quarter(s.aim)}` : t.icon, color: col(t.color), on: s.hand === HANDS.length + i }));
  }
  const out: Face[] = [];
  for (let i = 0; i < FILLED[s.tab]; i++) {
    const t = pours(s.tab, i, s.loose);
    out.push({ name: t.name, icon: t.icon, color: col(t.color), on: s.hand < 0 && s.tab === s.from && s.slot === i, big: true });
  }
  if (s.tab === 2) out.push({ name: s.loose ? "To bricks" : "To powder", icon: "swap", color: AMBER, on: false });
  return out;
}

/** The tools that are always at hand. */
function tools(s: any): Face[] {
  const out: Face[] = HANDS.map((t, i) => {
    // The tap wears the colour of what it will pour.
    const color = t.tool === 7 ? col(pours(s.from, s.slot, s.loose).color) : PALE;
    return { name: t.name, icon: t.icon, color, on: s.hand === i };
  });
  out.push({ name: SIZES[s.size], icon: "ring", color: PALE, on: false }, { name: "Drain", icon: "drain", color: PALE, on: s.hand === TOOLS.length - 1 });
  return out;
}

/** Lays out the screen for its shape: the bar on top, the tank, and the tray with the tools. */
function layout(self: Entity): void {
  const s = self.state, aspect = engine.screen.aspect, wide = aspect >= 1;
  s.aspect = aspect;
  drop("hud");
  // The screen is 640 units wide upright and 720 units high on its side.
  engine.setResource("ScreenUiScale", { reference: wide ? { x: 1280, y: 720 } : { x: 640, y: 1138 }, mode: "MatchWidthOrHeight", match_height: wide ? 1 : 0 });
  const W = wide ? 720 * aspect : 640, H = wide ? 720 : 640 / aspect;
  const left = wide ? 372 : 0, pad = 10, tabs = wide ? 48 : 54, tray = wide ? 462 : 202, tool = wide ? 74 : 74;
  const foot = wide ? 2 * tool + GAP + pad : tool + pad; // the tools' height, with the space under them
  const top = wide ? pad : H - foot - pad - tray - pad - tabs; // where the tabs begin
  s.tray = { x: 0, y: top, w: wide ? left : W, h: tabs + tray + 2 * pad, in: top + tabs + pad, tabs };
  s.room = { x: left + pad, y: 76, w: W - left - 2 * pad, h: (wide ? H - pad : top - 48) - 76, W, H };
  // The bar: which tank it is, a fresh start, and on the right how it is looked at.
  const x = left + pad;
  picture("hud-tank", spot(x, pad, 250, 56), "bar-250", PLATE, "tanks");
  label("hud-tankname", spot(x + 16, pad + 15, 190, 30, 3), "", 22, PALE, "Left");
  picture("hud-tankdown", spot(x + 214, pad + 18, 22, 22, 3), "down", DIM);
  picture("hud-clear", spot(x + 258, pad, 90, 56), "bar-90", PLATE, "clear");
  label("hud-clearname", spot(x + 258, pad + 15, 90, 30, 3), "Clear", 22, PALE);
  picture("hud-heat", spot(W - pad - 128, pad, 60, 56), "bar-60", PLATE, "t6");
  picture("hud-heaticon", spot(W - pad - 115, pad + 11, 34, 34, 3), "gauge", PALE);
  picture("hud-pause", spot(W - pad - 60, pad, 60, 56), "bar-60", PLATE, "t7");
  picture("hud-pauseicon", spot(W - pad - 46, pad + 12, 32, 32, 3), "pause", PALE);
  // What is in hand, or under the finger: beside the bar's buttons, or over the tray.
  if (wide) label("hud-say", spot(x + 364, pad + 5, W - pad - 142 - (x + 364), 50, 3), "", 20, DIM, "Left", true);
  else label("hud-say", spot(pad + 4, top - 38, W - 2 * pad - 8, 28, 3), "", 20, DIM, "Left");
  // The tools.
  tools(s).forEach((_, i) => {
    const w = wide ? 82 : 84, row = wide ? Math.floor(i / 4) : 0, n = wide ? i % 4 : i;
    const at = spot(pad + n * (w + (wide ? GAP : 5.3)), H - foot + row * (tool + GAP), w, tool);
    picture(`hud-tp${i}`, at, `plate-${w}x${tool}`, NONE, `t${HAND + i + 1}`);
    picture(`hud-tf${i}`, { ...at, layer: 4 }, `frame-${w}x${tool}`, NONE);
    picture(`hud-ti${i}`, spot(at.x + (w - 34) / 2, at.y + 8, 34, 34, 3), "ring", PALE);
    label(`hud-tn${i}`, spot(at.x, at.y + 45, w, 26, 3), "", 19, DIM);
  });
  shelf(self);
  place(self);
}

/** A place on the screen, from its upper left corner. */
function spot(x: number, y: number, w: number, h: number, layer = 2): Look {
  return { anchor: "TopLeft", x, y, w, h, layer };
}

/** The tray: its tabs, and a tile for each thing in the open one. */
function shelf(self: Entity): void {
  const s = self.state, t: Box & { in: number; tabs: number } = s.tray, wide = s.aspect >= 1;
  drop("tray");
  engine.spawn({ UiNode: { anchor: "TopLeft", offset: { x: 0, y: t.y + t.tabs }, size: { x: t.w, y: t.h - t.tabs }, layer: 1 }, UiRect: { color: TRAY } }, "tray-back");
  const tw = wide ? 74 : 128, inset = wide ? 1 : 0;
  TABS.forEach((name, i) => {
    // The open tab is of one piece with the tray.
    picture(`tray-t${i}`, spot(inset + i * tw, t.y, tw, t.tabs + (wide ? 8 : 10), 1), wide ? "tab-74" : "tab-128", i === s.tab ? TRAY : NONE, `t${i + 1}`);
    label(`tray-l${i}`, spot(inset + i * tw, t.y + t.tabs / 2 - 13, tw, 28, 3), name, wide ? 16.5 : 21, i === s.tab ? PALE : DIM);
  });
  const [cols, , w, h] = (wide ? TRAY_WIDE : TRAY_UP)[s.tab];
  const across = (t.w - 20 + GAP) / cols; // the tiles are cut to whole units, so the gaps take the rest
  tiles(s).forEach((f, i) => {
    const at = spot(10 + (i % cols) * across, t.in + Math.floor(i / cols) * (h + GAP), w, h);
    picture(`tray-p${i}`, at, `plate-${w}x${h}`, PLATE, `t${SLOTS + i + 1}`);
    picture(`tray-f${i}`, { ...at, layer: 5 }, `frame-${w}x${h}`, NONE);
    if (f.big) picture(`tray-i${i}`, { ...at, layer: 3 }, `${f.icon}-${w}x${h}`, f.color);
    else {
      const k = h > 80 ? 46 : 32, low = h > 80;
      picture(`tray-i${i}`, spot(at.x + (low ? (w - k) / 2 : w - k - 12), low ? at.y + 30 + (h - 36 - k) / 2 : at.y + (h - k) / 2, k, k, 3), f.icon, f.color);
    }
    label(`tray-n${i}`, spot(at.x + 10, f.big || h > 80 ? at.y + 5 : at.y + h / 2 - 13, w - 12, 26, 4), f.name, 19, PALE, "Left");
  });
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
  const s = self.state, wide = s.aspect >= 1, [, , w, h] = (wide ? TRAY_WIDE : TRAY_UP)[s.tab];
  const image = (name: string, file: string, color: any) => engine.find(name)?.patch("UiImage", { image: `../assets/ui/${file}.png`, color });
  tiles(s).forEach((f, i) => {
    engine.find(`tray-p${i}`)?.patch("UiImage", { color: f.on ? HELD : PLATE });
    engine.find(`tray-f${i}`)?.patch("UiImage", { color: f.on ? AMBER : NONE });
    image(`tray-i${i}`, f.big ? `${f.icon}-${w}x${h}` : f.icon, f.color);
    write(`tray-n${i}`, f.name);
  });
  tools(s).forEach((f, i) => {
    engine.find(`hud-tp${i}`)?.patch("UiImage", { color: f.on ? HELD : NONE });
    engine.find(`hud-tf${i}`)?.patch("UiImage", { color: f.on ? AMBER : NONE });
    image(`hud-ti${i}`, f.icon, f.color);
    engine.find(`hud-tn${i}`)?.patch("UiText", { text: f.name, color: f.on ? PALE : DIM });
  });
  // The ring is as big as the brush.
  const ring = engine.find("hud-ti5"), k = [18, 26, 34][s.size], tile = engine.find("hud-tp5")?.get("UiNode");
  if (ring && tile) ring.patch("UiNode", { offset: { x: tile.offset.x + (tile.size.x - k) / 2, y: tile.offset.y + 25 - k / 2 }, size: { x: k, y: k } });
  engine.find("hud-heat")?.patch("UiImage", { color: s.heat ? AMBER : PLATE });
  engine.find("hud-heaticon")?.patch("UiImage", { color: s.heat ? BENCH : PALE });
  engine.find("hud-pause")?.patch("UiImage", { color: s.paused ? AMBER : PLATE });
  image("hud-pauseicon", s.paused ? "play" : "pause", s.paused ? BENCH : PALE);
  write("hud-tankname", TANKS[s.shown].name);
}

/** Which of the four pictures shows an aim: up, right, down or left. */
function quarter(aim: number): number {
  return Math.round(aim / 90) % 4;
}

/** A fan stays where the finger came down, and points to where it is dragged. */
function aim(s: any, at: any): void {
  if (!at.held) { s.fan = null; return; }
  s.fan ??= { x: at.x, y: at.y };
  const x = at.x - s.fan.x, y = at.y - s.fan.y;
  if (x * x + y * y < 6) return;
  const was = quarter(s.aim);
  s.aim = (Math.round((Math.atan2(x, y) * 12) / Math.PI) * 15 + 360) % 360;
  if (quarter(s.aim) !== was) s.relight = true;
}

/** The tool in hand, with what it pours. */
function held(s: any): Tool {
  const t = pours(s.from, s.slot, s.loose);
  if (s.hand < 0) return t;
  const tool = TOOLS[s.hand];
  return { ...tool, kind: tool.tool === 12 ? s.aim : t.kind };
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
  write("hud-tankname", TANKS[n].name);
  s.last = null;
  place(self);
}

export function start(self: Entity): void {
  self.state = {
    tab: 0, from: 0, slot: 0, aim: 0, fan: null, loose: false, hand: -1, size: 1, heat: false, paused: false, menu: false, aspect: 0, gw: 80, gh: 98, room: null, tank: null, box: null, last: null,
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

/** The ready-made tanks, each with its picture. */
function menu(self: Entity, open: boolean): void {
  const s = self.state;
  s.menu = open;
  drop("menu");
  if (!open) return;
  const wide = s.aspect >= 1, cols = wide ? 6 : 3, W = s.room.W, H = s.room.H, w = 200, h = 190, gap = 9;
  const rows = Math.ceil(TANKS.length / cols), high = rows * (h + gap) - gap, x0 = (W - cols * (w + gap) + gap) / 2, y0 = Math.max(82, (H - high) / 2 + 20);
  engine.spawn({ UiNode: { anchor: "TopLeft", offset: { x: 0, y: 0 }, size: { x: W, y: H }, layer: 10 }, UiRect: { color: { ...BENCH, a: 0.97 } } }, "menu-back");
  label("menu-title", spot(x0 + 4, y0 - 56, 400, 40, 12), "Pick a tank", 34, PALE, "Left");
  picture("menu-close", spot(x0 + cols * (w + gap) - gap - 90, y0 - 66, 90, 56, 11), "bar-90", PLATE, "back");
  label("menu-closename", spot(x0 + cols * (w + gap) - gap - 90, y0 - 51, 90, 30, 12), "Close", 22, PALE);
  TANKS.forEach((t, i) => {
    const x = x0 + (i % cols) * (w + gap), y = y0 + Math.floor(i / cols) * (h + gap), on = i === s.shown;
    picture(`menu-b${i}`, spot(x, y, w, h, 11), "card", on ? HELD : TRAY, `k${i + 1}`);
    picture(`menu-p${i}`, spot(x, y, w, 150, 12), `tank-${i}`, { r: 1, g: 1, b: 1, a: 1 });
    picture(`menu-f${i}`, spot(x, y, w, h, 13), "card-frame", on ? AMBER : NONE);
    label(`menu-t${i}`, spot(x + 12, y + 156, w - 20, 28, 13), t.name, 21, PALE, "Left");
  });
}

/** Shows a line for a while. */
function note(s: any, text: string): void {
  s.say = text;
  s.saying = 150;
}

function heat(s: any): void {
  s.heat = !s.heat;
  note(s, s.heat ? "Heat view: blue is cold, white is hottest." : "Heat view off.");
}

function pause(s: any): void {
  s.paused = !s.paused;
  note(s, s.paused ? "Paused. You can still place, build and erase." : "Running.");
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
  for (let i = 0; i < HAND + 7; i++) {
    if (!engine.justPressed(`t${i + 1}`)) continue;
    const slot = i - SLOTS, hand = i - HAND;
    s.said = 0;
    if (i < TABS.length) {
      if (s.tab === i) continue;
      s.tab = i;
      shelf(self);
    } else if (i === 5) heat(s);
    else if (i === 6) pause(s);
    else if (hand === 5) s.size = (s.size + 1) % 3;
    else if (hand === 6) s.hand = TOOLS.length - 1;
    else if (hand >= 0) s.hand = hand;
    else if (s.tab === 4) {
      if (!BLOCKS[slot]) continue;
      const next = HANDS.length + slot;
      if (BLOCKS[slot].tool === 12 && s.hand === next) s.aim = ((quarter(s.aim) + 1) % 4) * 90;
      s.hand = next;
    } else if (s.tab === 2 && slot === SWITCH) {
      s.loose = !s.loose;
      note(s, s.loose ? "These solids now pour as powder." : "These solids now pour as bricks.");
    } else if (slot < FILLED[s.tab]) {
      s.from = s.tab;
      s.slot = slot;
      s.hand = -1;
    } else continue;
    changed = true;
  }
  if (engine.justPressed("tanks")) menu(self, true);
  if (engine.justPressed("heat")) { heat(s); changed = true; }
  if (engine.justPressed("pause")) { pause(s); changed = true; }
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
  const at = finger(s), fan = s.hand >= 0 && TOOLS[s.hand].tool === 12;
  if (fan) aim(s, at);
  else s.fan = null;
  const t = held(s), on = s.fan ?? at, r = t.tool === 7 ? 1.2 : t.tool === 11 ? 0.8 : BRUSH[s.size];
  if (at.held) s.touched = true;
  const inside = at.x >= 1 && at.y >= 1 && at.x < s.gw - 1 && at.y < s.gh - 1;
  // The page holds `lean` down while the device cannot keep up. Then the fluid moves in steps of
  // two ticks, and is drawn on the ticks between them.
  const lean = engine.action("lean") > 0, still = s.t % 2 === 1;
  if (s.paused || !(lean && still)) {
    const from = s.last ?? on;
    const brush = [at.held ? t.tool : -1, t.kind, on.x, on.y, on.x - from.x, on.y - from.y, r, s.last === null, at.near && inside ? at.x : -1, at.near && inside ? at.y : -1];
    // Paused, the brush still works; what it leaves waits for time to go on.
    const out = s.paused
      ? engine.jobs.run(JOB, "place", ["f", "q", ...brush], { chunk: SIZE })[0]
      : engine.jobs.run(JOB, "step", ["f", "q", engine.jobs.read("grid"), lean ? 2 : 1, ...brush], { chunk: SIZE })[0];
    s.last = at.held ? { x: on.x, y: on.y } : null;
    sounds(s, out % 1e8, at.held && t.tool === 0);
    if (s.t % 6 === 0) say(s, t, Math.floor(out / 1e8) % 1e6, out >= 1e15 - 1);
  }
  if (!lean || still || s.t < 9) {
    if (!s.paused) s.drawn++;
    const turn = s.paused || s.t < 9 ? 0 : s.drawn;
    engine.jobs.run(JOB, "paint", ["img", engine.jobs.read("a"), engine.jobs.read("b"), engine.jobs.read("c"), engine.jobs.whole("f"), engine.jobs.whole("q"), turn, s.heat], { chunk: IMG });
  }
  const b = s.box;
  engine.find("tank")?.patch("ShaderMaterial", { params: [s.gw, s.gh, s.heat ? 1 : 0, VIEW, b[0], b[1], b[2], b[3], on.x, on.y, at.near && !s.menu ? r : 0, 0] });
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
