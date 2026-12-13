// Branching story (starter template `story`, decision 0747).
// A guide and you talk through a few scenes. In each scene you choose how to act (kindly,
// boldly or warily); the mix of your choices decides which of four endings you reach, and one
// of them (CONFIG.trueEnding) is the win. R starts the story again to find the others; the HUD
// counts the endings found.
//
// Keys: Space, Enter or pad South shows the rest of a line and goes on; Up, Down, the stick or
// the pad pick a choice and Enter or South takes it (the mouse clicks both); R starts again;
// F1 plays the route to the true ending, F2 to F4 the routes to the other three (the tests use
// them to prove every ending can be reached).
//
// This one file is one script on the entity `game`. The story is the dialogue text in CONFIG.map
// (one row per line, the `dialogue` kit's format, read by the kit when this script loads); the
// kit shows the lines and the choices. This script adds the picture (a backdrop that changes
// with the scene and two portraits, the speaker's lit), the ending, the HUD and the autopilot.
// The text, the art and the numbers live in the CONFIG block below; `game_make` rewrites only
// that block (from brief.json), so changes elsewhere in this file are kept. Everything that
// changes during play lives in self.state (snapshots and the state hash) or, for the story's
// own counts, in the game's keys (`engine.game`).
import * as kit from "../kits/dialogue/dialogue";

// BEGIN GAME CONFIG
const CONFIG: any = {
  "acts": 4,
  "art": {
    "guide": {
      "color": [0.95, 0.7, 0.35],
      "kind": "shape"
    },
    "player": {
      "color": [0.35, 0.7, 0.95],
      "kind": "shape"
    }
  },
  "auto": 0.2,
  "choiceTicks": 24,
  "colors": {
    "accent": [1.0, 0.638, 0.133],
    "background": [0.007, 0.01, 0.027]
  },
  "cps": 90,
  "difficulty": "normal",
  "endings": [
    {
      "id": "kind",
      "title": "THE OPEN DOOR"
    },
    {
      "id": "bold",
      "title": "THE LONG ROAD"
    },
    {
      "id": "wary",
      "title": "THE QUIET LAMP"
    },
    {
      "id": "mixed",
      "title": "THE CROSSROADS"
    }
  ],
  "map": [
    "# The story, in the dialogue kit's format (see the header of kits/dialogue/dialogue.ts).",
    "# true ending: kind",
    "== start",
    "~ set kind = 0",
    "~ set bold = 0",
    "~ set wary = 0",
    "~ set ending = none",
    "~ set scene = 0",
    ": The festival starts at dusk and the town bell has gone missing.",
    "Tamsin: Welcome. Walk the path with me, and choose as you like.",
    "Tamsin: Lately I trust the ones who think of others first.",
    "-> act1",
    "== act1",
    "~ set scene = 1",
    ": At the east gate. A stranger stops you and asks which way you are headed.",
    "* Ask who they are first. -> act1_wary",
    "* Say you have no time. -> act1_bold",
    "* Walk with them for a while. -> act1_kind",
    "== act1_kind",
    "~ add kind 1",
    "You: I am going that way anyway. Come along.",
    "Tamsin: Walking with another. I noticed that.",
    "-> act2",
    "== act1_bold",
    "~ add bold 1",
    "You: I cannot stop. Keep up if you can.",
    "Tamsin: Quick on your feet. Hard to follow, though.",
    "-> act2",
    "== act1_wary",
    "~ add wary 1",
    "You: Who are you, and where do you come from?",
    "Tamsin: A careful question. Good manners, in a way.",
    "-> act2",
    "== act2",
    "~ set scene = 2",
    ": At the market square. Someone has left a small bundle on the path.",
    "* Open it at once. -> act2_bold",
    "* Look for its owner. -> act2_kind",
    "* Leave it where it lies. -> act2_wary",
    "== act2_kind",
    "~ add kind 1",
    "You: Somebody must be missing this.",
    "Tamsin: You gave up time for a stranger's thing.",
    "-> act3",
    "== act2_bold",
    "~ add bold 1",
    "You: Let us see what is inside.",
    "Tamsin: Curious hands. They find things.",
    "-> act3",
    "== act2_wary",
    "~ add wary 1",
    "You: It is not mine. Best not to touch it.",
    "Tamsin: You let it be. Some would call that wise.",
    "-> act3",
    "== act3",
    "~ set scene = 3",
    ": At the well court. Two travellers are arguing over one map.",
    "* Pick the road for them. -> act3_bold",
    "* Stay out of it. -> act3_wary",
    "* Offer to share your own map. -> act3_kind",
    "== act3_kind",
    "~ add kind 1",
    "You: Take mine. There is room for both of you.",
    "Tamsin: A kind gift, and it cost you something.",
    "-> act4",
    "== act3_bold",
    "~ add bold 1",
    "You: That way. No more talk about it.",
    "Tamsin: The argument ended, at least.",
    "-> act4",
    "== act3_wary",
    "~ add wary 1",
    "You: This is between the two of you.",
    "Tamsin: You kept your own counsel. That is a skill.",
    "-> act4",
    "== act4",
    "~ set scene = 4",
    ": At the hill gate. The last gate is shut, and the guard looks tired.",
    "* Wait for the guard to decide. -> act4_wary",
    "* Ask them to open it, now. -> act4_bold",
    "* Offer to hold the lamp while they rest. -> act4_kind",
    "== act4_kind",
    "~ add kind 1",
    "You: Sit down a while. I will hold the lamp.",
    "Tamsin: You gave away your hands to help.",
    "-> finale",
    "== act4_bold",
    "~ add bold 1",
    "You: Open it. I have come a long way.",
    "Tamsin: You asked plainly, and plainly you were heard.",
    "-> finale",
    "== act4_wary",
    "~ add wary 1",
    "You: I can wait until you are ready.",
    "Tamsin: Patience. It is rarer than courage.",
    "-> finale",
    "== finale",
    "Tamsin: Then it is decided. Here is where the path ends.",
    "[kind >= 3] -> end_kind",
    "[bold >= 3] -> end_bold",
    "[wary >= 3] -> end_wary",
    "-> end_mixed",
    "== end_kind",
    "~ set ending = kind",
    ": THE OPEN DOOR at the hill gate.",
    "Tamsin: Every door you passed stays open behind you, and people leave a light on.",
    "-> END",
    "== end_bold",
    "~ set ending = bold",
    ": THE LONG ROAD at the hill gate.",
    "Tamsin: The road is yours, and it is long, and you walk it fast.",
    "-> END",
    "== end_wary",
    "~ set ending = wary",
    ": THE QUIET LAMP at the hill gate.",
    "Tamsin: You keep the lamp lit and the watch, and no trouble finds the place.",
    "-> END",
    "== end_mixed",
    "~ set ending = mixed",
    ": THE CROSSROADS at the hill gate.",
    "Tamsin: You stand where the roads meet, and every one of them is still possible.",
    "-> END"
  ],
  "places": [
    "the east gate",
    "the market square",
    "the well court",
    "the hill gate"
  ],
  "routes": [
    {
      "ending": "kind",
      "nodes": [
        "act1_wary",
        "act2_kind",
        "act3_kind",
        "act4_kind"
      ],
      "title": "THE OPEN DOOR"
    },
    {
      "ending": "bold",
      "nodes": [
        "act1_wary",
        "act2_bold",
        "act3_bold",
        "act4_bold"
      ],
      "title": "THE LONG ROAD"
    },
    {
      "ending": "wary",
      "nodes": [
        "act1_wary",
        "act2_bold",
        "act3_wary",
        "act4_wary"
      ],
      "title": "THE QUIET LAMP"
    },
    {
      "ending": "mixed",
      "nodes": [
        "act1_wary",
        "act2_bold",
        "act3_bold",
        "act4_wary"
      ],
      "title": "THE CROSSROADS"
    }
  ],
  "sfx": {
    "choice": "../assets/sfx/coin.wav",
    "ending": "../assets/sfx/power-up.wav",
    "won": "../assets/sfx/win.wav"
  },
  "title": "The Lamp Keeper",
  "trueEnding": "kind",
  "words": {
    "lose": "GAME OVER",
    "pickups": "ENDING",
    "win": "YOU MADE IT"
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

// The story, read and checked by the kit now: a broken link would stop this script's load
// with the file and the line (CONFIG row + 1).
const FILES = { story: kit.dialogue("scripts/game.ts CONFIG.map", CONFIG.map.join("\n"), 1) };
const IDENTITY = { x: 0, y: 0, z: 0, w: 1 };
const rgba = (c: Rgb, a = 1) => ({ r: c[0], g: c[1], b: c[2], a });
const mix = (a: Rgb, b: Rgb, t: number): Rgb => [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t, a[2] + (b[2] - a[2]) * t];
// Where the two figures stand and how tall they are, in world units (the view is 10 tall).
const PORTRAIT = { player: -5.2, guide: 5.2, y: 1.1, size: 5.4 };
const LIT = 1;
const DIM = 0.5;

// Changes part of one entity's component (nothing when it is gone).
function put(id: number, name: string, partial: any): void {
  const e = engine.entity(id);
  if (e) e.patch(name as any, partial);
}

function spawn(s: any, components: any, name: string): number {
  const id = engine.spawn(components, name).id;
  s.ids.push(id);
  return id;
}

const at = (x: number, y: number) => ({ translation: { x, y, z: 0 }, rotation: IDENTITY, scale: { x: 1, y: 1, z: 1 } });

// The look of one figure: its image when it has one, else a body and a head in the slot's
// colour. Returns the sprites and their colours, so the lit one can be shown at full colour.
function portrait(s: any, slot: string): { id: number; c: Rgb }[] {
  const art = CONFIG.art[slot];
  const x = (PORTRAIT as any)[slot];
  const k = PORTRAIT.size * (art.scale ?? 1);
  if (art.kind === "sprite") {
    const a = art.aspect;
    const e: any = {
      Transform: at(x, PORTRAIT.y),
      Sprite: { image: art.image, color: rgba([DIM, DIM, DIM]), size: a >= 1 ? { x: k, y: k / a } : { x: k * a, y: k }, layer: 2 },
    };
    if (art.region) e.SpriteRegion = { x: art.region[0], y: art.region[1], width: art.region[2], height: art.region[3] };
    return [{ id: spawn(s, e, slot), c: [1, 1, 1] }];
  }
  const c: Rgb = art.kind === "shape" ? art.color : [0.7, 0.7, 0.7];
  const body = spawn(s, { Transform: at(x, PORTRAIT.y - k * 0.2), Sprite: { image: "builtin:white", color: rgba(c), size: { x: k * 0.45, y: k * 0.55 }, layer: 2 } }, slot);
  const head = spawn(s, { Transform: at(x, PORTRAIT.y + k * 0.22), Sprite: { image: "builtin:circle", color: rgba(c), size: { x: k * 0.32, y: k * 0.32 }, layer: 3 } }, slot + "-head");
  return [
    { id: body, c },
    { id: head, c },
  ];
}

// Shows `who` ("player", "guide" or "") at full colour and the other one dim.
function light(s: any, who: string): void {
  s.lit = who;
  for (const slot of ["player", "guide"]) {
    const k = who === "" || who === slot ? LIT : DIM;
    for (const p of s.fig[slot]) put(p.id, "Sprite", { color: rgba([p.c[0] * k, p.c[1] * k, p.c[2] * k]) });
  }
}

// The backdrop's colour for scene `n`: the clear colour warming towards the accent as the
// path goes on.
function tint(n: number): Rgb {
  const t = Math.min(1, 0.1 + 0.07 * n);
  return mix(CONFIG.colors.background, CONFIG.colors.accent, t);
}

// ---------------------------------------------------------------------------------------

export function start(self: Entity): void {
  const s = self.state;
  s.auto = s.auto ?? false;
  s.route = s.route ?? 0;
  s.found = s.found ?? [];
  if (self.state.dialogue === undefined) self.state.dialogue = { cps: CONFIG.cps };
  // The kit's two panels (hidden until a line is shown), made once; a restart keeps them.
  engine.spawnPrefab("kits/dialogue/box.prefab.json", {}, "dialogue box");
  engine.spawnPrefab("kits/dialogue/choices.prefab.json", {}, "dialogue choices");
  kit.init(self, FILES);
  setup(self, s);
}

// What a new story starts with: the picture, and the dialogue open at its first line.
function setup(self: Entity, s: any): void {
  s.result = "playing";
  s.ids = [] as number[];
  s.step = 0;
  s.look = 0;
  s.picks = 0;
  s.scene = 0;
  s.node = "";
  s.lit = "";
  s.hudText = "";
  s.wall = spawn(s, { Transform: at(0, 0), Sprite: { image: "builtin:white", color: rgba(tint(0)), size: { x: 24, y: 12 }, layer: -3 } }, "backdrop");
  const art = CONFIG.art.background;
  if (art && art.kind === "sprite") {
    const a = art.aspect ?? 2;
    const size = Math.max(10 * a * 1.02, (10 * 16) / 9);
    s.pic = spawn(s, { Transform: at(0, 0), Sprite: { image: art.image, color: rgba([0.8, 0.8, 0.8]), size: { x: size, y: size / a }, layer: -2 } }, "background");
  } else s.pic = 0;
  s.fig = { player: portrait(s, "player"), guide: portrait(s, "guide") };
  light(s, "");
  banner("");
  engine.game.set("scene", 0);
  engine.game.set("ending", "none");
  kit.open(self, FILES, "story");
}

function banner(text: string): void {
  const b = engine.find("banner");
  if (!b) return;
  const ui = b.get("UiText")!;
  if (ui.text === text) return;
  ui.text = text;
  b.set("UiText", ui);
}

function hud(self: Entity, s: any): void {
  const text = engine.find("hud");
  if (!text) return;
  const place = s.scene > 0 ? CONFIG.places[s.scene - 1] : "";
  const line = `${place.toUpperCase()}   ENDINGS ${s.found.length} OF ${CONFIG.endings.length}${s.auto ? "   AUTOPILOT" : ""}`;
  if (line === s.hudText) return;
  s.hudText = line;
  const ui = text.get("UiText")!;
  ui.text = line;
  text.set("UiText", ui);
}

function restart(self: Entity, s: any): void {
  for (const id of s.ids) if (engine.entity(id)) engine.destroy(id);
  engine.cancel();
  kit.close(self);
  setup(self, s);
  announce("restarted");
}

// Takes the route `k` (0 the true ending's) by itself, from the start of a story.
function play(self: Entity, s: any, k: number): void {
  if (s.picks > 0 || s.result !== "playing") restart(self, s);
  s.auto = true;
  s.route = k;
  s.step = 0;
  s.look = 0;
}

// The story is over: which ending, and whether it is the true one.
function finish(s: any): void {
  const id = String(engine.game.get("ending") ?? "none");
  const info = CONFIG.endings.find((e: any) => e.id === id);
  const title = info ? info.title : id.toUpperCase();
  if (s.found.indexOf(id) < 0) s.found.push(id);
  announce("ending", { ending: id });
  if (id === CONFIG.trueEnding) {
    s.result = "won";
    s.wonTick = engine.tick;
    announce("won", { ending: id });
    banner(`${CONFIG.words.win}: ${title}`);
  } else {
    s.result = "ended";
    banner(`${title}   PRESS R TO TRY ANOTHER PATH`);
  }
  s.ending = id;
}

// The autopilot: it lets lines run on by themselves (the kit's `auto`) and, at each choice,
// goes to the node its route names after a short look.
function autopilot(self: Entity, s: any): void {
  const d = self.state.dialogue;
  d.auto = s.auto && s.result === "playing" ? CONFIG.auto : 0;
  if (!s.auto || s.result !== "playing") return;
  if (d.mode !== "choices") {
    s.look = 0;
    return;
  }
  s.look += 1;
  if (s.look < CONFIG.choiceTicks) return;
  s.look = 0;
  const to = CONFIG.routes[s.route].nodes[s.step];
  s.step += 1;
  if (to !== undefined) kit.open(self, FILES, "story", to);
}

export function update(self: Entity): void {
  const s = self.state;
  if (engine.justPressed("restart")) restart(self, s);
  if (engine.justPressed("autoplay")) {
    if (s.auto && s.route === 0) s.auto = false;
    else play(self, s, 0);
  }
  for (let k = 2; k <= CONFIG.routes.length; k++) if (engine.justPressed("route_" + k)) play(self, s, k - 1);
  if (s.result === "playing") {
    autopilot(self, s);
    kit.update(self, FILES);
    const d = self.state.dialogue;
    // A scene change moves the backdrop's colour; a speaker lights their portrait.
    const sc = Number(engine.game.get("scene") ?? 0);
    if (sc !== s.scene) {
      s.scene = sc;
      put(s.wall, "Sprite", { color: rgba(tint(sc)) });
    }
    const who = d.who === "You" ? "player" : d.who === "" ? "" : "guide";
    if (who !== s.lit && d.mode !== "off") light(s, who);
    // A choice taken (a jump into one of the scene's answers) makes a sound.
    if (d.node !== s.node) {
      if (/^act[0-9]+_/.test(d.node)) {
        s.picks += 1;
        announce("choice", { node: d.node });
      }
      s.node = d.node;
    }
    if (!kit.active(self)) finish(s);
  }
  hud(self, s);
}

export function onMessage(self: Entity, m: Message): void {
  kit.onMessage(self, FILES, m);
}
