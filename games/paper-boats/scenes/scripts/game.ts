// Paper Boats: a hillside, a lake held back by earth, and five boats that want the sea. You
// dig, raise, pour and colour the water; the engine's fluid does everything else. Each level is a
// scene of its own (its number ends the name of the entity this runs on); its rules are in land.ts.
import { L, LAKE_LEVEL, LEVELS, SEA_LEVEL, W } from "./land";
import { INK, PAPER, bar, dropUi, label, panel, picker, plate, wide, write } from "./screen";

const TOOLS = ["Dig", "Raise", "Pour", "Ink"];
const ACTIONS = ["tool_dig", "tool_raise", "tool_pour", "tool_ink"];
const HINTS = [
  "Drag to dig, and lead the water where you want it.", "Drag to build up a bank and turn the water.",
  "Hold to pour water: float a stuck boat, or cool lava.", "Hold to colour the water and watch it mix.",
];
const COLORS = [
  { r: 1, g: 0.3, b: 0.18, a: 1 }, { r: 1, g: 0.72, b: 0.1, a: 1 }, { r: 0.98, g: 0.95, b: 0.86, a: 1 },
  { r: 0.95, g: 0.32, b: 0.6, a: 1 }, { r: 0.46, g: 0.3, b: 0.85, a: 1 },
];
const HOME_Z = 23.6; // a boat past this line is at sea
const v3 = (x: number, y: number, z: number) => ({ x, y, z });
const none = { x: 0, y: 0, z: 0, w: 1 };

const TIP = 2.3; // the jug's lip over the ground
const FALL = [{ r: 0.3, g: 0.78, b: 0.95, a: 1 }, { r: 0.95, g: 0.12, b: 0.45, a: 1 }]; // water, ink

/** `wait` counts down to a burnt or lost boat's return to the lake, and is -1 when it will not return; `still` is ticks since it last got anywhere. */
type Boat = { id: number; n: number; home: number; wait: number; still: number; far: number };

function launch(n: number): number {
  const a = n * 1.26;
  return engine.spawn({
    Transform: { translation: v3(9 + 2.6 * Math.cos(a), 4.75, 4.3 + 1.2 * Math.sin(a)), rotation: { x: 0, y: Math.sin(n), z: 0, w: Math.cos(n) }, scale: v3(1, 1, 1) },
    RigidBody: { kind: "Dynamic", linear_damping: 0, angular_damping: 1.2, gravity_scale: 1, lock_rotations: false },
    Collider: { shape: { Cuboid: { half_extents: v3(0.3, 0.2, 0.55) } }, friction: 0.05, restitution: 0.15, density: 230, sensor: false },
    Velocity: v3(0, 0, 0), Model: { asset: "../assets/models/boat.glb" }, Material: { base_color: COLORS[n], metallic: 0, roughness: 0.85 },
  }, `boat${n}`).id;
}

function hud(self: Entity): void {
  const s = self.state, w = wide();
  engine.setResource("ScreenUiScale", { reference: w ? { x: 1280, y: 720 } : { x: 640, y: 1138 }, mode: "MatchWidthOrHeight", match_height: w ? 1 : 0 });
  dropUi("hud");
  if (s.phase === "title") return;
  const v = LEVELS[s.level - 1];
  const top = w ? 20 : 24;
  label("hud-boats", { anchor: "TopLeft", x: 24, y: top, w: 330, h: 44 }, "", 32, INK, "Left");
  for (let i = 0; i < 5; i++) plate(`hud-dot${i}`, { anchor: "TopLeft", x: 24 + i * 34, y: top + 48, w: 28, h: 28 }, "dot", { ...INK, a: 0.18 });
  label("hud-houses", { anchor: "TopRight", x: -24, y: top, w: 270, h: 44 }, "", 32, INK, "Right");
  plate("hud-m", { anchor: "TopRight", x: -24, y: top + 46, w: 116, h: 48 }, "button", INK, "menu");
  label("hud-mt", { anchor: "TopRight", x: -24, y: top + 53, w: 116, h: 34 }, "Levels", 24, PAPER);
  label("hud-name", { anchor: w ? "TopLeft" : "Top", x: w ? 24 : 0, y: w ? top + 92 : top + 54, w: 280, h: 40 }, `${s.level}. ${v.name}`, 26, INK, w ? "Left" : "Center");
  const names = [...TOOLS, "Restart"], acts = [...ACTIONS, "again"];
  const bw = w ? 136 : 114, bh = w ? 66 : 88, y = w ? -20 : -26;
  names.forEach((text, i) => {
    const x = (i - 2) * (bw + 9);
    plate(`hud-b${i}`, { anchor: "Bottom", x, y, w: bw, h: bh }, "button", INK, acts[i]);
    label(`hud-t${i}`, { anchor: "Bottom", x, y: y - (bh - 40) / 2 + (i < 3 && budget(v, i) ? 11 : 0), w: bw, h: 40 }, text, w ? 29 : 27, PAPER);
    if (i < 3 && budget(v, i)) label(`hud-n${i}`, { anchor: "Bottom", x, y: y - (bh - 40) / 2 - 17, w: bw, h: 26 }, "", 19, PAPER);
  });
  label("hud-hint", { anchor: "Bottom", x: 0, y: y - bh - 10, w: w ? 760 : 600, h: 34 }, s.stirred ? HINTS[s.tool] : v.tip, w ? 23 : 22, INK);
  s.look = "";
}

/** Strokes of a tool a level allows; 0 is no limit. Ink is always free. */
function budget(v: any, tool: number): number {
  return [v.dig, v.raise, v.pour, 0][tool];
}

export function start(self: Entity): void {
  const level = Number((self.name ?? "game1").slice(4)) || 1, v = LEVELS[level - 1];
  const play = engine.game.get("play") ?? 0;
  const boats: Boat[] = [0, 1, 2, 3, 4].map((n) => ({ id: launch(n), n, home: 0, wait: 0, still: 0, far: 0 }));
  const falls: number[][] = [];
  (v.route as number[][]).forEach(([x, z], i, all) => {
    if (i) falls.push([(x + all[i - 1][0]) / 2, (z + all[i - 1][1]) / 2]);
    falls.push([x, z]);
  });
  const spray = falls.map(([x, z], i) => {
    const e = engine.spawn({
      Transform: { translation: v3(x, engine.groundHeight(x, z) + 0.2, z), rotation: none, scale: v3(1, 1, 1) },
      ParticleEmitter: { image: "builtin:circle", rate: 34, lifetime: 0.55, radius: 0.5, speed: 1.3, spread_degrees: 50, gravity: 5, start_size: 0.1, end_size: 0.02, start_color: { r: 1, g: 1, b: 1, a: 0.85 }, end_color: { r: 1, g: 1, b: 1, a: 0 }, blend: "Alpha", seed: i },
    });
    e.setActive(false);
    return e.id;
  });
  // The jug, what falls from it, and where that lands; out of sight until it pours.
  const hidden = (name: string, more: any) => {
    const e = engine.spawn({ Transform: { translation: v3(9, 9, 9), rotation: none, scale: v3(1, 1, 1) }, ...more }, name);
    e.setActive(false);
  };
  hidden("jug", { Model: { asset: "../assets/models/jug.glb" }, Material: { base_color: { r: 1, g: 0.95, b: 0.85, a: 1 }, metallic: 0, roughness: 0.85 } });
  hidden("fall", { Model: { asset: "../assets/models/fall.glb" }, Material: { base_color: FALL[0], metallic: 0, roughness: 0.15 } });
  hidden("splash", { ParticleEmitter: { image: "builtin:circle", rate: 90, lifetime: 0.5, radius: 0.2, speed: 2.6, spread_degrees: 62, gravity: 9, start_size: 0.13, end_size: 0.04, start_color: { r: 1, g: 1, b: 1, a: 0.95 }, end_color: { r: 0.75, g: 0.95, b: 1, a: 0 }, blend: "Alpha", seed: 5 } });
  // Embers and a warm light over each stream of lava, for as long as it runs.
  const embers: number[][] = [];
  for (const run of v.runs as number[][][]) for (const [x, z] of run.slice(0, 3)) {
    const e = engine.spawn({
      Transform: { translation: v3(x, engine.groundHeight(x, z) + 0.6, z), rotation: none, scale: v3(1, 1, 1) },
      PointLight: { color: { r: 1, g: 0.32, b: 0.06, a: 1 }, intensity: 2.2, range: 3.2 },
      ParticleEmitter: { image: "builtin:circle", rate: 9, lifetime: 1.6, radius: 0.55, speed: 0.7, spread_degrees: 30, gravity: -0.5, start_size: 0.1, end_size: 0.03, start_color: { r: 1, g: 0.5, b: 0.05, a: 1 }, end_color: { r: 0.9, g: 0.1, b: 0, a: 0 }, blend: "Alpha", seed: 40 + embers.length },
    });
    e.setActive(false);
    embers.push([e.id, x, z]);
  }
  self.state = {
    jug: { x: 9, z: 9, tip: 0, on: false, falls: false }, embers,
    t: 0, level, phase: play ? "play" : "title", tool: 0, boats, falls, spray, steam: [], soggy: v.houses.map(() => 0), used: [0, 0, 0, 0], quiet: 0, down: false,
    line: 0, at: null, last: null, stirred: false, look: "", aspect: 0, bot: 0, step: 0, clock: 0, stones: 0,
  };
  if (!play) panel("Paper Boats", "Five paper boats are stuck in a mountain lake. Dig, and let real flowing water carry them down to the sea. Six hillsides, each harder than the last.", ["Start", "next"], ["Levels", "menu"]);
}

/** Where the ray under a screen point meets the land or the water on it. */
function ground(px: number, py: number): { x: number; z: number } | null {
  const r = engine.screenRay(px, py);
  if (!r || r.direction.y > -0.05) return null;
  const o = r.origin, d = r.direction;
  let k = (6.2 - o.y) / d.y, step = 0.3;
  for (let i = 0; i < 90; i++) {
    const x = o.x + d.x * k, y = o.y + d.y * k, z = o.z + d.z * k;
    const h = engine.groundHeight(Math.max(0, Math.min(W, x)), Math.max(0, Math.min(L, z)));
    if (y <= h) {
      if (step < 0.03) return x < -0.5 || z < -0.5 || x > W + 0.5 || z > L + 0.5 ? null : { x: Math.max(0.4, Math.min(W - 0.4, x)), z: Math.max(0.4, Math.min(L - 0.4, z)) };
      k -= step;
      step /= 4;
    }
    k += step;
  }
  return null;
}

function press(s: any): void {
  const touching = engine.action("touch.count") > 0;
  if (touching) s.quiet = 45; // the browser repeats a tap as a mouse click
  else if (s.quiet > 0) s.quiet--;
  const down = touching || (s.quiet === 0 && engine.action("use") > 0);
  const x = touching ? engine.action("touch.0.x") : engine.pointer.x, y = touching ? engine.action("touch.0.y") : engine.pointer.y;
  if (!down) s.last = null;
  if (down && !s.down) s.line = y < 0.86 && y > (wide() ? 0.04 : 0.125) ? 1 : 0; // not the buttons
  s.down = down;
  s.at = down && s.line ? ground(x, y) : null;
}

/** A stroke's worth of water or ink, or a share of it. */
function wet(tool: number, x: number, z: number, share: number): void {
  engine.fluidAdd("water", x, z, 0.5, (tool === 2 ? 0.16 : 0.03) * share);
  if (tool === 3) engine.fluidAdd("ink", x, z, 0.5, 0.012 * share);
}

/** The jug: it comes to the finger, tips, runs for as long as it is held, and follows a drag. */
function pour(s: any, t: number): void {
  const j = s.jug, tool = s.tool, most = s.phase === "free" ? 0 : budget(LEVELS[s.level - 1], tool);
  const held = s.at && tool >= 2 && !(most && s.used[tool] >= most);
  if (!held && !j.on) return;
  if (held) {
    if (!j.on) { j.on = true; j.x = s.at.x; j.z = s.at.z; }
    j.x += (s.at.x - j.x) * 0.3;
    j.z += (s.at.z - j.z) * 0.3;
  }
  j.tip = Math.max(0, Math.min(1, j.tip + (held ? 0.09 : -0.12)));
  const run = held ? Math.max(0, j.tip - 0.5) * 2 : 0; // it starts thin and grows to full
  if (run) {
    wet(tool, j.x, j.z, run / 6); // a stroke is six ticks
    s.used[tool] += run / 6;
    if (t % 27 === 0) engine.playSound("../assets/sfx/pour.wav", { volume: 0.45, pitch: 0.95 + (t % 5) * 0.03 });
  }
  if (j.tip === 0) j.on = false;
  const top = Math.max(engine.groundHeight(j.x, j.z), engine.fluidSurface(j.x, j.z) ?? 0), lip = top + TIP;
  const jug = engine.find("jug"), fall = engine.find("fall"), splash = engine.find("splash");
  if (!jug || !fall || !splash) return;
  const a = (-0.15 + 1.2 * j.tip) / 2;
  if (jug.active !== j.on) jug.setActive(j.on);
  jug.patch("Transform", { translation: v3(j.x, lip, j.z), rotation: { x: Math.sin(a), y: 0, z: 0, w: Math.cos(a) } });
  const falls = run > 0;
  if (falls !== j.falls) {
    j.falls = falls;
    fall.setActive(falls);
    splash.setActive(falls);
    fall.patch("Material", { base_color: FALL[tool - 2] ?? FALL[0] });
  }
  if (!falls) return;
  const w = (0.45 + 0.75 * run) * (tool === 2 ? 1 : 0.6), k = 0.08 * Math.sin(t * 0.9);
  fall.patch("Transform", { translation: v3(j.x, lip, j.z), scale: v3(w * (1 + k), TIP + 0.1, w * (1 - k)) });
  splash.patch("Transform", { translation: v3(j.x, top + 0.08, j.z) });
}

/** One stroke of a tool, if the level has any left. */
function use(s: any, tool: number, x: number, z: number, t: number): boolean {
  const most = s.phase === "free" ? 0 : budget(LEVELS[s.level - 1], tool);
  if (most && s.used[tool] >= most) return false;
  if (tool === 0) {
    if (engine.groundHeight(x, z) < 0.35) return true; // never through the board
    engine.groundEdit({ mode: "lower", x, z, radius: 0.85, amount: 85 });
    engine.groundEdit({ mode: "paint", x, z, radius: 0.9, amount: 90, layer: 1 });
  } else if (tool === 1) {
    if (engine.groundHeight(x, z) < 6) engine.groundEdit({ mode: "raise", x, z, radius: 0.85, amount: 85 });
  } else wet(tool, x, z, 1);
  s.used[tool]++;
  if (tool < 2 && t % 12 === 0) engine.playSound("../assets/sfx/dig.wav", { volume: 0.4, pitch: 0.85 + (t % 7) * 0.04 });
  return true;
}

/** The hand's strokes this tenth of a second: a quick drag is filled in, so it leaves no gaps. */
function draw(s: any, t: number): void {
  const a = s.last ?? s.at, b = s.at, n = Math.max(1, Math.min(6, Math.floor(Math.hypot(b.x - a.x, b.z - a.z) / 0.5)));
  for (let i = 1; i <= n; i++) use(s, s.tool, a.x + ((b.x - a.x) * i) / n, a.z + ((b.z - a.z) * i) / n, t);
  s.last = b;
}

/** The test's players: F1 plays the level's plan, then lends stuck boats a hand; F2 only opens the lake. */
function bot(s: any, t: number): void {
  if (t % 6 !== 0 || t < 30) return;
  const v = LEVELS[s.level - 1];
  let k = s.step++;
  for (const [tool, passes, line] of (s.bot === 2 ? v.plan.slice(-1) : v.plan) as [number, number, number[][]][]) {
    const spots: number[][] = [];
    line.forEach(([x, z], i) => {
      const [px, pz] = line[Math.max(0, i - 1)], n = Math.max(1, Math.round(Math.hypot(x - px, z - pz) / 0.5));
      for (let j = i ? 1 : n; j <= n; j++) spots.push([px + ((x - px) * j) / n, pz + ((z - pz) * j) / n]);
    });
    if (k < spots.length * passes) { const [x, z] = spots[k % spots.length]; use(s, tool, x, z, t); return; }
    k -= spots.length * passes;
  }
  if (s.bot === 2) return;
  const late = (s.boats as Boat[]).filter((b) => !b.home && !b.wait && b.still > 150)[0];
  const p = late && engine.entity(late.id)?.get("Transform")?.translation;
  if (!p || k < 60) return;
  const route = v.route as number[][];
  let [gx, gz] = route[route.length - 1];
  for (const [x, z] of route) if (z > p.z + 0.8) { gx = x; gz = z; break; }
  const d = Math.hypot(gx - p.x, gz - p.z) || 1, f = 0.4 + ((t / 6) % 4) * 0.45;
  if (late.still % 180 < 60) use(s, 0, p.x + ((gx - p.x) / d) * f, p.z + ((gz - p.z) / d) * f, t);
  else use(s, 2, p.x - ((gx - p.x) / d) * 0.5, p.z - ((gz - p.z) / d) * 0.5, t);
}

function puff(s: any, x: number, z: number): void {
  if (s.steam.length > 7) return;
  const id = engine.spawn({
    Transform: { translation: v3(x, engine.groundHeight(x, z) + 0.15, z), rotation: none, scale: v3(1, 1, 1) },
    ParticleEmitter: { image: "builtin:circle", rate: 26, lifetime: 1.5, radius: 0.25, speed: 0.9, spread_degrees: 25, gravity: -0.6, start_size: 0.22, end_size: 0.75, start_color: { r: 1, g: 1, b: 1, a: 0.6 }, end_color: { r: 1, g: 1, b: 1, a: 0 }, blend: "Alpha", seed: s.t % 97 },
  }).id;
  s.steam.push([id, s.t + 60]);
  engine.playSound("../assets/sfx/steam.wav", { volume: 0.3, pitch: 0.8 + (s.t % 5) * 0.08 });
}

/** Lava that water covers turns to stone: the fluid goes, the ground takes its place. */
function cool(s: any, x: number, z: number): void {
  const gone = engine.fluidRemove("lava", x, z, 0.35);
  if (gone < 0.002) return;
  engine.groundEdit({ mode: "raise", x, z, radius: 0.4, amount: Math.min(60, Math.round(gone * 1200)) });
  engine.groundEdit({ mode: "paint", x, z, radius: 0.7, amount: 255, layer: 2 });
  if (s.stones++ % 3 === 0) puff(s, x, z);
}

export function onEvent(self: Entity, e: any): void {
  const d = e.detail ?? e;
  if (e.kind === "fluid_meet") cool(self.state, d.x, d.z);
}

/** Open lava, not the last of it under a stream. */
function hot(x: number, z: number): boolean {
  const lava = engine.fluidVolume("lava", x, z, 0.35);
  return lava > 0.012 && lava > engine.fluidVolume("water", x, z, 0.35);
}

function sail(s: any): void {
  for (const b of s.boats as Boat[]) {
    if (b.wait) {
      if (b.wait > 0 && --b.wait === 0) { b.id = launch(b.n); b.still = 0; b.far = 0; }
      continue;
    }
    const e = engine.entity(b.id), p = e?.get("Transform")?.translation;
    if (!e || !p) continue;
    if (!b.home && p.z > HOME_Z && p.x > 0 && p.x < W) {
      b.home = 1;
      engine.emit("boat_home", { boat: b.n });
      engine.playSound("../assets/sfx/home.wav", { volume: 0.6, pitch: 1 + 0.06 * b.n });
    }
    // A breeze down the valley: boats on the lake drift to its lower shore, where the way out is.
    if (p.z < 8.6) {
      const v = e.get("Velocity"), d = Math.hypot(9 - p.x, 9.6 - p.z) || 1;
      if (v && Math.hypot(v.x, v.z) < 0.7) e.patch("Velocity", { x: v.x + (0.09 * (9 - p.x)) / d, z: v.z + (0.09 * (9.6 - p.z)) / d });
    }
    if (p.z > b.far + 0.3) { b.far = p.z; b.still = 0; } else b.still += 6;
    const burnt = !b.home && hot(p.x, p.z);
    if (burnt || p.y < -1 || p.x < -0.5 || p.x > W + 0.5 || p.z < -0.5 || p.z > L + 0.5) {
      if (burnt) puff(s, p.x, p.z);
      engine.emit("boat_lost", { boat: b.n, burnt });
      engine.destroy(e);
      b.wait = b.home || !LEVELS[s.level - 1].back ? -1 : 25;
    }
  }
}

/** The sea keeps its level, foam shows where water falls, and houses mind their floors. */
function tend(s: any): void {
  const v = LEVELS[s.level - 1];
  // The spring tops the lake up to where it began, so an open dam runs for good and a closed one never spills.
  const low0 = LAKE_LEVEL - (engine.fluidSurface(9, 3) ?? 0);
  engine.find("spring")?.patch("FluidSource", { rate: Math.max(0, Math.min(v.spring, low0 * 9)) });
  const over = (engine.fluidSurface(3, 28) ?? 0) - SEA_LEVEL;
  if (over > 0.03) engine.fluidRemove("water", 9, 27.4, 3, Math.min(3, over * W * 7));
  (s.falls as number[][]).forEach(([x, z], i) => {
    const e = engine.entity(s.spray[i]), top = engine.fluidSurface(x, z);
    if (!e) return;
    const low = s.falls[i + 1] ? engine.fluidSurface(x + (s.falls[i + 1][0] - x) * 0.5, z + (s.falls[i + 1][1] - z) * 0.5) : null;
    const on = top !== null && low !== null && engine.fluidDepth(x, z) > 0.06 && top - low > 0.12;
    if (e.active !== on) e.setActive(on);
    if (on) e.patch("Transform", { translation: { y: top + 0.05 } });
  });
  // A meeting is told once, when it begins, so what still lies under water is looked for.
  for (const run of v.runs as number[][][]) for (const [i, [x, z]] of run.entries()) for (let k = 0; k < 5 && run[i + 1]; k++) {
    const px = x + ((run[i + 1][0] - x) * k) / 5, pz = z + ((run[i + 1][1] - z) * k) / 5;
    const lava = engine.fluidVolume("lava", px, pz, 0.35);
    if (lava > 0.002 && engine.fluidVolume("water", px, pz, 0.35) > lava) cool(s, px, pz);
  }
  for (const [id, x, z] of s.embers as number[][]) {
    const e = engine.entity(id), on = hot(x, z);
    if (e && e.active !== on) e.setActive(on);
  }
  (v.houses as number[][]).forEach(([x, z], i) => {
    if (s.soggy[i] < 4) s.soggy[i] = engine.fluidDepth(x + 0.8, z) > 0.12 || engine.fluidDepth(x - 0.8, z) > 0.12 || engine.fluidDepth(x, z + 0.8) > 0.12 ? s.soggy[i] + 1 : 0;
    if (s.soggy[i] === 4) { s.soggy[i] = 5; engine.emit("house_wet", { house: i }); }
  });
}

/** The camera, far enough back that the whole board fits the window's shape. */
function frame(self: Entity): void {
  const s = self.state, cam = engine.find("camera");
  if (!cam || s.aspect === engine.screen.aspect) return;
  s.aspect = engine.screen.aspect;
  const w = wide(), half = Math.tan((14 * Math.PI) / 180), pitch = w ? 0.98 : 1.12;
  const dist = Math.max((w ? 15.6 : 14.6) / half, 10.2 / half / s.aspect + 9), look = v3(9, 1, w ? 15.6 : 15.4);
  cam.patch("Transform", { translation: v3(look.x, look.y + dist * Math.sin(pitch), look.z + dist * Math.cos(pitch)) });
  cam.set("LookAt", { target: look, up: v3(0, 1, 0) });
  hud(self);
}

function go(level: number): void {
  engine.game.set("play", 1);
  engine.setResource("SceneChange", { path: level === 1 ? "main.scene.json" : `level${level}.scene.json` });
}
const dryCount = (s: any): number => s.soggy.filter((w: number) => w < 4).length;
const clock = (sec: number): string => `${Math.floor(sec / 60)}:${String(sec % 60).padStart(2, "0")}`;

/** Won, lost, or still going: the level's rules, looked at twice a second. */
function judge(s: any, t: number): void {
  const v = LEVELS[s.level - 1], boats = s.boats as Boat[], home = boats.filter((b) => b.home).length, dry = dryCount(s);
  const left = home + boats.filter((b) => !b.home && b.wait >= 0).length, sec = Math.round(s.clock / 60);
  const got = home >= v.need && s.got; // enough were home while the houses stood: it cannot be lost now
  s.why = got ? "" : dry < v.dry ? "Too many houses are under water." : left < v.need ? `Only ${left} of the ${v.need} boats you need are left.` : "";
  if (!s.why && home < v.need) return;
  // Boats still on their way may come home too, for a little while.
  if (!s.why) s.got = true;
  if (!s.why && left > home && dry >= v.dry && s.clock < v.par * 60 && !s.bot) return;
  s.phase = s.why ? "lost" : "won";
  s.done = t;
  s.stars = s.why ? 0 : 1 + (dry === v.houses.length ? 1 : 0) + (sec <= v.par ? 1 : 0);
  s.sum = `${home} boats home in ${clock(sec)}, ${dry} of ${v.houses.length} houses dry. Stars: one for the boats, one for every house dry, one for ${clock(v.par)} or faster.`;
  if (!s.why) {
    engine.playSound("../assets/sfx/won.wav", { volume: 0.7 });
    engine.game.set(`stars${s.level}`, Math.max(s.stars, engine.game.get(`stars${s.level}`) ?? 0));
  }
  engine.emit(s.why ? "level_lost" : "level_won", { level: s.level, ticks: s.clock, home, dry, stars: s.stars, used: s.used.slice(0, 3).map(Math.round) });
}

export function update(self: Entity): void {
  const s = self.state;
  frame(self);
  if (engine.justPressed("autoplay")) engine.game.set("bot", 1);
  if (engine.justPressed("careless")) engine.game.set("bot", 2);
  s.bot = engine.game.get("bot") ?? 0;
  const t = s.t++;
  if (engine.justPressed("again")) { go(s.level); return; }
  for (let n = 1; n <= LEVELS.length; n++) if (engine.justPressed(`level${n}`)) { go(n); return; }
  if (engine.justPressed("menu")) {
    s.menu = !s.menu;
    if (s.menu) picker(LEVELS.map((v) => v.name), LEVELS.map((_, i) => engine.game.get(`stars${i + 1}`) ?? 0), s.level);
    else { dropUi("panel"); if (s.phase === "title") s.phase = "play"; hud(self); }
    return;
  }
  if (t % 6 === 0) { sail(s); for (const [id, end] of s.steam) if (t > end) { const e = engine.entity(id); if (e) engine.destroy(e); } s.steam = s.steam.filter((x: number[]) => t <= x[1]); }
  if (t % 30 === 0) tend(s);
  if (s.menu) return;
  if (s.phase === "title") {
    if (engine.justPressed("next") || s.bot) { s.phase = "play"; dropUi("panel"); hud(self); }
    return;
  }
  ACTIONS.forEach((a, i) => { if (engine.justPressed(a)) { s.tool = i; s.stirred = true; } });
  if (s.phase !== "end") press(s);
  if (s.at && s.tool < 2 && t % 6 === 0) draw(s, t);
  pour(s, t);
  if (s.bot) bot(s, t);
  if (s.clock === 900) s.stirred = true; // the level's own tip has been read by now
  if (t % 10 === 0) show(s);
  if (s.phase === "play") {
    s.clock++;
    if (t % 30 === 0) judge(s, t);
  } else if ((s.phase === "won" || s.phase === "lost") && t - s.done > 120) {
    const more = s.phase === "won" && s.level < LEVELS.length;
    if (s.phase === "won") panel(more ? "All at sea" : "The last boat is home", s.sum, more ? ["Next level", "next"] : ["Levels", "menu"], ["Play again", "again"], s.stars);
    else panel("Not this time", s.why, ["Try again", "again"], ["Levels", "menu"]);
    s.phase = "end"; s.at = null; s.more = more;
  } else if (s.phase === "end" && s.more && engine.justPressed("next")) go(s.level + 1);
}

function show(s: any): void {
  if (s.t < 6) return; // nodes made this tick cannot be found yet
  const v = LEVELS[s.level - 1], home = (s.boats as Boat[]).filter((b) => b.home).length, dry = dryCount(s);
  write("hud-boats", v.need < 5 ? `${home} at sea, need ${v.need}` : `${home} of 5 boats at sea`);
  write("hud-houses", v.dry ? `${dry} dry, need ${v.dry}` : `${dry} of ${v.houses.length} houses dry`);
  for (let i = 0; i < 3; i++) if (budget(v, i)) write(`hud-n${i}`, `${Math.max(0, Math.ceil(budget(v, i) - s.used[i]))} left`);
  const boats = (s.boats as Boat[]).map((b) => (b.home ? 1 : b.wait < 0 ? 2 : 0)), out = budget(v, s.tool) > 0 && s.used[s.tool] >= budget(v, s.tool), look = `${s.tool}${boats}${s.stirred}${out}`;
  if (look === s.look) return;
  s.look = look;
  bar(s.tool);
  boats.forEach((b, n) => { if (b) engine.find(`hud-dot${n}`)?.patch("UiImage", { color: b === 1 ? COLORS[n] : { r: 0.25, g: 0.2, b: 0.2, a: 0.75 } }); });
  if (out) write("hud-hint", ["No digging left. Use another tool, or restart.", "No earth left. Use another tool, or restart.", "The jug is empty. Use another tool, or restart."][s.tool]);
  else if (s.stirred) write("hud-hint", HINTS[s.tool]);
}
