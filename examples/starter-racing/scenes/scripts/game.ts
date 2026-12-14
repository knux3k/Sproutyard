// Racing (starter template `racing`, decision 0753).
// A closed track, laps and rivals. Your car is the `car` kit's (throttle, steer, handbrake
// drift, a chase camera); each rival is the kit's driver at its own top speed. The race ends
// when the first car has finished every lap: it is won if that car is yours, lost if not.
//
// Keys: W/S or the triggers throttle and brake, A/D or the left stick steer, Space or pad
// South the handbrake (drift), R restarts after the race, F1 toggles the autopilot (the
// kit's driver at full speed; the tests use it to prove the race can be won).
//
// This one file is two scripts: the game (entity `game`: the grid, the countdown, the places,
// the result, the HUD) and every car (spawned by the game with `role: "car"`, which hands each
// tick to the kit). The track itself (road, kerbs, gates) is in the scene; its numbers and
// the cars' starts live in the CONFIG block below, which `game_make` rewrites from brief.json
// (changes elsewhere in this file are kept). Everything that changes during play lives in
// self.state (snapshots and the state hash).
import * as car from "../kits/car/car";

// BEGIN GAME CONFIG
const CONFIG: any = {
  "art": {
    "enemy": {
      "color": [0.2, 0.5, 0.9],
      "kind": "shape"
    },
    "player": {
      "color": [0.9, 0.25, 0.15],
      "kind": "shape"
    }
  },
  "cars": [
    {
      "paint": null,
      "qw": 0.12048,
      "qy": -0.99272,
      "speed": 22.0,
      "x": 60.439,
      "z": -6.475
    },
    {
      "paint": [0.2, 0.5, 0.9],
      "qw": 0.12048,
      "qy": -0.99272,
      "speed": 17.0,
      "x": 56.167,
      "z": -5.422
    },
    {
      "paint": [0.95, 0.8, 0.2],
      "qw": 0.18738,
      "qy": -0.98229,
      "speed": 17.5,
      "x": 58.267,
      "z": -13.432
    },
    {
      "paint": [0.3, 0.8, 0.4],
      "qw": 0.18738,
      "qy": -0.98229,
      "speed": 18.0,
      "x": 54.176,
      "z": -11.813
    }
  ],
  "colors": {
    "accent": [1.0, 0.638, 0.133],
    "background": [0.068, 0.159, 0.376]
  },
  "countdown": 3,
  "gates": [
    [59.0, 0.0],
    [52.665, 20.524],
    [39.235, 37.39],
    [20.38, 47.922],
    [-0.586, 53.294],
    [-21.696, 50.265],
    [-37.952, 36.104],
    [-48.6, 17.341],
    [-52.009, -3.958],
    [-47.914, -25.153],
    [-36.488, -43.465],
    [-19.535, -56.658],
    [1.87, -57.594],
    [22.429, -50.919],
    [39.648, -37.882],
    [52.463, -20.451]
  ],
  "laps": 3,
  "length": 347.072,
  "map": [
    "59",
    "55",
    "52",
    "55",
    "52",
    "52",
    "55",
    "60",
    "56",
    "55"
  ],
  "sfx": {
    "lap": "../assets/sfx/coin.wav",
    "lost": "../assets/sfx/lose.wav",
    "won": "../assets/sfx/win.wav"
  },
  "title": "Sunset Circuit",
  "words": {
    "lose": "A RIVAL WON",
    "pickups": "LAP",
    "win": "YOU WON THE RACE"
  }
};
// END GAME CONFIG

// Emits an event and plays the sound CONFIG.sfx names for it (made by sfx_make).
function announce(kind: string, detail?: any): void {
  engine.emit(kind, detail);
  const file = CONFIG.sfx && CONFIG.sfx[kind];
  if (file) engine.playSound(file);
}

type Rgb = [number, number, number];

const GAME = 3; // the game entity's scene id
const IDENTITY = { x: 0, y: 0, z: 0, w: 1 };
const RIVAL_PAINT: Rgb = [0.2, 0.5, 0.9];
const rgba = (c: Rgb, a = 1) => ({ r: c[0], g: c[1], b: c[2], a });

// ---------------------------------------------------------------------------------------
// The cars

export function start(self: Entity): void {
  if (self.state.role === "car") return car.start(self);
  setup(self.state);
}

export function onTriggerEnter(self: Entity, other: Entity): void {
  if (self.state.role === "car") car.onTriggerEnter(self, other);
}

// A car's turn: the kit drives it; the game holds it on the grid until the lights go out, and
// hands the player's keys back after the autopilot (the kit's VehicleInput then replaces them).
function carUpdate(self: Entity): void {
  const game = engine.find("game");
  const g = game ? game.state : {};
  const c = self.state.car;
  const player = self.state.index === 0;
  if (player && c) c.p.bot = !!g.auto;
  car.update(self);
  if (engine.tick < (g.go ?? 0)) {
    self.set("VehicleInput", { throttle: 0, brake: 1, steer: 0 });
  } else if (player && !g.auto && self.has("VehicleInput")) {
    self.set("VehicleInput", { throttle: engine.action("throttle"), brake: 0, steer: engine.action("steer") });
  }
}

// Car `i` on the grid. Index 0 is yours; the rest are rivals with their own top speed.
function spawnCar(i: number): number {
  const c = CONFIG.cars[i];
  const art = CONFIG.art[i === 0 ? "player" : "enemy"];
  const paint: Rgb = i === 0 ? (art.kind === "shape" ? art.color : [0.9, 0.25, 0.15]) : (c.paint ?? RIVAL_PAINT);
  // Cars pass through one another (layer 2 touches only layer 1: the ground and the gates).
  // Touching cars are the one thing a snapshot does not restore exactly (decision 0685), so a
  // race of ghosts is the one that can be saved, rolled back and soaked; the rivals can never
  // block the line either.
  const o: any = {
    Script: { path: "scripts/game.ts" },
    CollisionLayers: { member: 2, collides_with: 1 },
    Tags: { tags: [i === 0 ? "player" : "rival"] },
    Material: { base_color: rgba(paint), metallic: 0, roughness: 0.5 },
  };
  if (art.kind === "model") {
    o.Model = { asset: art.asset };
    o.ModelPlacement = { offset: { x: 0, y: 0, z: 0 }, rotation: IDENTITY, scale: { x: art.scale, y: art.scale, z: art.scale } };
  }
  const e = engine.spawnPrefab(
    "kits/car/car.prefab.json",
    {
      at: { translation: { x: c.x, y: 0.36, z: c.z }, rotation: { x: 0, y: c.qy, z: 0, w: c.qw }, scale: { x: 1, y: 1, z: 1 } },
      overrides: o,
      state: {
        role: "car",
        index: i,
        car: { laps: CONFIG.laps, bot: i > 0, bot_speed: c.speed, camera: i === 0 ? "camera" : "", hud: "" },
      },
    },
    i === 0 ? "player" : "rival" + i,
  );
  return e.id;
}

// ---------------------------------------------------------------------------------------
// The game entity

function setup(s: any): void {
  s.result = "playing";
  s.over = false;
  s.auto = s.auto ?? false;
  s.go = engine.tick + Math.round(CONFIG.countdown / engine.dt);
  s.lap = 0;
  s.place = 1;
  s.shown = "";
  s.cars = CONFIG.cars.map((_: any, i: number) => spawnCar(i)) as number[];
  banner("", 0);
  hud(s);
}

export function clearBanner(self: Entity): void {
  if (!self.state.over) banner("", 0);
}

function banner(text: string, seconds: number): void {
  const b = engine.find("banner");
  if (!b) return;
  const ui = b.get("UiText")!;
  if (ui.text !== text) {
    ui.text = text;
    b.set("UiText", ui);
  }
  if (seconds > 0) engine.after(seconds, clearBanner);
}

// How far a car has got, as one number that grows: the gates crossed, less the distance to the
// next one. A car past the line is ahead of every car that has not finished.
function progress(id: number): number {
  const e = engine.entity(id);
  const c = e ? e.state.car : null;
  if (!e || !c) return 0;
  if (c.finished) return 1e9 - (c.t0 + c.total);
  const p = e.get("Transform")!.translation;
  const g = CONFIG.gates[c.next];
  return c.passed * 10000 - Math.hypot(p.x - g[0], p.z - g[1]);
}

function hud(s: any): void {
  const text = engine.find("hud");
  if (!text) return;
  const me = s.cars.length > 0 ? engine.entity(s.cars[0]) : null;
  const c = me ? me.state.car : null;
  const done = c ? c.lap_ticks.length : 0;
  const lap = Math.min(CONFIG.laps, done + 1);
  const t = c && c.started ? (c.finished ? c.total : engine.tick - c.t0) * engine.dt : 0;
  const kmh = Math.round(Math.abs(c ? c.speed : 0) * 3.6);
  const line = `LAP ${lap}/${CONFIG.laps}  POS ${s.place}/${s.cars.length}  TIME ${t.toFixed(1)}  ${kmh} KM/H${s.auto ? "  AUTOPILOT" : ""}`;
  if (line === s.shown) return;
  s.shown = line;
  const ui = text.get("UiText")!;
  ui.text = line;
  text.set("UiText", ui);
}

export function update(self: Entity): void {
  if (self.state.role === "car") return carUpdate(self);
  const s = self.state;
  if (engine.justPressed("autoplay")) {
    s.auto = !s.auto;
  }
  if (engine.justPressed("restart") && s.over) {
    for (const id of s.cars) if (engine.entity(id)) engine.destroy(id);
    engine.cancel();
    setup(s);
    announce("restarted");
    return;
  }

  // The lights: a number a second, then GO.
  if (engine.tick < s.go) {
    banner(String(Math.ceil((s.go - engine.tick) * engine.dt)), 0);
  } else if (engine.tick === s.go) {
    banner("GO!", 1);
  }

  // Places, from how far each car has got.
  const mine = progress(s.cars[0]);
  let place = 1;
  for (let i = 1; i < s.cars.length; i++) if (progress(s.cars[i]) > mine) place += 1;
  s.place = place;

  const me = engine.entity(s.cars[0]);
  const laps = me && me.state.car ? me.state.car.lap_ticks.length : 0;
  if (laps !== s.lap) {
    s.lap = laps;
    if (laps > 0 && laps < CONFIG.laps) announce("lap", { lap: laps });
  }

  // The first car to finish every lap decides the race.
  if (!s.over) {
    let best = -1;
    let at = 0;
    for (let i = 0; i < s.cars.length; i++) {
      const e = engine.entity(s.cars[i]);
      const c = e ? e.state.car : null;
      if (c && c.finished) {
        const t = c.t0 + c.total;
        if (best < 0 || t < at) {
          best = i;
          at = t;
        }
      }
    }
    if (best >= 0) {
      s.over = true;
      if (best === 0) {
        s.result = "won";
        s.wonTick = engine.tick;
        announce("won", { tick: engine.tick, place: 1 });
        banner(CONFIG.words.win, 0);
      } else {
        s.result = "lost";
        announce("lost", { winner: best });
        banner(CONFIG.words.lose, 0);
      }
    }
  }
  hud(s);
}
