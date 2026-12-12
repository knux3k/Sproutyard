// Card game on a board (starter template `cards`, decision 0741).
// Each side holds a hand of cards with a number on every edge (north, east, south, west).
// You place one card a turn on an empty cell. Every enemy card next to it whose facing edge is
// lower than the matching edge of yours turns to your side (a tie holds; turned cards turn
// nothing further). The computer answers by CONFIG.policy. When the board is full, more cards
// on your side wins; a tie is a loss. The deal was searched: CONFIG.plan is a winning line.
//
// Keys: WASD, arrows or the left stick move the cursor; Q and E (pad shoulders) pick a card
// from your hand; Space, Enter or pad South places it; R starts again; F1 toggles the
// autopilot, which plays CONFIG.plan (the tests use it to prove the deal can be won).
//
// This one file is one script on the entity `game`. The deal, the art and the numbers live in
// the CONFIG block below; `game_make` rewrites only that block (from brief.json), so changes
// elsewhere in this file are kept. Everything that changes during play lives in self.state
// (snapshots and the state hash); nothing here uses physics. The cards are drawn on the screen
// (UiNode, UiRect, UiText); the table and the two figures are in the world. The map has one
// row per card: `*p3718` is yours (north 3, east 7, south 1, west 8), `*o...` the computer's.

// BEGIN GAME CONFIG
const CONFIG: any = {
  "art": {
    "enemy": {
      "color": [0.9, 0.3, 0.3],
      "kind": "shape"
    },
    "player": {
      "color": [0.3, 0.8, 1.0],
      "kind": "shape"
    }
  },
  "colors": {
    "accent": [1.0, 0.638, 0.133],
    "background": [0.007, 0.01, 0.027]
  },
  "cols": 3,
  "difficulty": "normal",
  "map": [
    "*p2274",
    "*p5296",
    "*p1287",
    "*p1823",
    "*p3457",
    "*p2569",
    "*o4443",
    "*o5721",
    "*o4677",
    "*o4368",
    "*o2767",
    "*o6645"
  ],
  "plan": [
    [0, 0],
    [1, 2],
    [2, 3],
    [3, 11],
    [5, 5],
    [4, 10]
  ],
  "policy": "greedy",
  "rows": 4,
  "sfx": {
    "flip": "../assets/sfx/coin.wav",
    "lost": "../assets/sfx/lose.wav",
    "place": "../assets/sfx/jump.wav",
    "won": "../assets/sfx/win.wav"
  },
  "title": "Neon Duel",
  "turnTicks": 40,
  "words": {
    "lose": "GAME OVER",
    "pickups": "CARDS",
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

const COLS: number = CONFIG.cols;
const ROWS: number = CONFIG.rows;
const CELLS = COLS * ROWS;
const CARDS = CONFIG.map.map((row: string) => ({ mine: row[1] === "p", edge: [row[2], row[3], row[4], row[5]].map(Number) }));
const MINE = CARDS.filter((c: any) => c.mine).length;
const IDENTITY = { x: 0, y: 0, z: 0, w: 1 };
// North, east, south, west as column and row steps: my edge k faces their edge (k + 2) % 4.
const NEAR: [number, number][] = [[0, -1], [1, 0], [0, 1], [-1, 0]];
const PITCH = 60;
const CARD = 56;

const many = (n: number, v: any): any[] => {
  const out: any[] = [];
  for (let i = 0; i < n; i++) out.push(v);
  return out;
};
const rgba = (c: Rgb, a = 1) => ({ r: c[0], g: c[1], b: c[2], a });
const flat = (c: Rgb) => ({ base_color: rgba(c), metallic: 0, roughness: 0.8 });
const SIDE: Rgb[] = [[0.1, 0.1, 0.13], [0.04, 0.2, 0.7], [0.65, 0.08, 0.08]];

// Changes part of one entity's component (nothing when it is gone).
function put(id: number, name: string, partial: any): void {
  const e = engine.entity(id);
  if (e) e.patch(name as any, partial);
}

// The look of one slot as a child of `parent`: a model, or a placeholder shape of `size` m.
function dress(parent: number, slot: string, size: number, shape: string): void {
  const art = CONFIG.art[slot];
  if (art.kind === "model") {
    const k = art.scale;
    engine.spawn({ Model: { asset: art.asset }, ChildOf: { parent, translation: { x: 0, y: 0, z: 0 }, rotation: IDENTITY, scale: { x: k, y: k, z: k } } }, slot + "-look");
    return;
  }
  const c: Rgb = art.kind === "shape" ? art.color : [0.7, 0.7, 0.7];
  const k = size * (art.scale ?? 1);
  engine.spawn(
    { Model: { asset: shape }, Material: flat(c), ChildOf: { parent, translation: { x: 0, y: k / 2, z: 0 }, rotation: IDENTITY, scale: { x: k, y: k, z: k } } },
    slot + "-look",
  );
}

// A screen rectangle or label, centred `x` and `y` pixels from the middle of the screen.
function rect(x: number, y: number, size: number, layer: number, color: Rgb, name: string): number {
  return engine.spawn({ UiNode: { anchor: "Center", layer, offset: { x, y }, size: { x: size, y: size } }, UiRect: { color: rgba(color) } }, name).id;
}
function label(x: number, y: number, text: string, color: Rgb): number {
  return engine.spawn({ UiNode: { anchor: "Center", layer: 3, offset: { x, y }, size: { x: 16, y: 16 } }, UiText: { color: rgba(color), size: 16, text } }, "edge").id;
}
const at = (id: number, x: number, y: number) => put(id, "UiNode", { offset: { x, y } });

// Where a cell and a hand slot are on the screen.
const cellXY = (i: number) => ({ x: ((i % COLS) - (COLS - 1) / 2) * PITCH, y: (Math.floor(i / COLS) - (ROWS - 1) / 2) * PITCH + 8 });
function slotXY(card: number): { x: number; y: number } {
  const mine = CARDS[card].mine;
  const n = mine ? MINE : CARDS.length - MINE;
  const k = mine ? card : card - MINE;
  const rows = Math.ceil(n / 2);
  return { x: (mine ? -270 : 210) + (k % 2) * PITCH, y: (Math.floor(k / 2) - (rows - 1) / 2) * PITCH + 8 };
}

// ---------------------------------------------------------------------------------------

export function start(self: Entity): void {
  const s = self.state;
  s.auto = s.auto ?? false;
  setup(s);
}

// What a new game starts with: the table, the figures and every card in its hand.
function setup(s: any): void {
  s.result = "playing";
  s.ids = [] as number[];
  s.cell = many(CELLS, -1);
  s.side = many(CELLS, 0);
  s.used = many(CARDS.length, false);
  s.turn = "me";
  s.wait = 0;
  s.step = 0;
  s.hold = 0;
  s.dir = "";
  s.cur = 0;
  s.sel = 0;
  const accent: Rgb = CONFIG.colors.accent;
  const text: Rgb = [0.95, 0.95, 0.95];
  s.curId = rect(0, 0, CARD + 8, 0, accent, "cursor");
  s.selId = rect(0, 0, CARD + 8, 0, accent, "selected");
  s.ids.push(s.curId, s.selId);
  for (let i = 0; i < CELLS; i++) {
    const p = cellXY(i);
    s.ids.push(rect(p.x, p.y, CARD, 1, SIDE[0], "cell"));
  }
  s.rect = [] as number[];
  s.txt = [] as number[][];
  for (let c = 0; c < CARDS.length; c++) {
    const p = slotXY(c);
    const r = rect(p.x, p.y, CARD, 2, SIDE[CARDS[c].mine ? 1 : 2], "card");
    const t = [0, 1, 2, 3].map((k) => label(p.x, p.y, String(CARDS[c].edge[k]), text));
    s.rect.push(r);
    s.txt.push(t);
    s.ids.push(r, ...t);
    place(s, c, p.x, p.y);
  }
  for (const [k, who] of [[-1, "player"], [1, "enemy"]] as [number, string][]) {
    const id = engine.spawn({ Transform: { translation: { x: k * 4.6, y: 0, z: -2.4 }, rotation: IDENTITY, scale: { x: 1, y: 1, z: 1 } } }, who).id;
    dress(id, who, 1.2, k < 0 ? "primitive:capsule" : "primitive:cube");
    s.ids.push(id);
  }
  const bar = engine.find("banner");
  if (bar) put(bar.id, "UiNode", { offset: { x: 0, y: -150 } });
  mark(s);
  banner(CONFIG.title, 2);
}

// A card's rectangle and its four edge numbers, centred on a point.
function place(s: any, card: number, x: number, y: number): void {
  at(s.rect[card], x, y);
  const t = s.txt[card];
  at(t[0], x, y - 19);
  at(t[1], x + 19, y);
  at(t[2], x, y + 19);
  at(t[3], x - 19, y);
}

// The cards of one side that are still in hand, by index.
const hand = (s: any, mine: boolean) => CARDS.map((_: any, i: number) => i).filter((i: number) => CARDS[i].mine === mine && !s.used[i]);

// The cursor on the board and the picked card of your hand.
function mark(s: any): void {
  s.markCur = s.cur;
  s.markSel = s.sel;
  const p = cellXY(s.cur);
  at(s.curId, p.x, p.y);
  const mine = hand(s, true);
  if (mine.length > 0 && mine.indexOf(s.sel) < 0) s.sel = mine[0];
  const q = mine.length > 0 ? slotXY(s.sel) : { x: 0, y: 2000 };
  at(s.selId, q.x, q.y);
}

export function clearBanner(self: Entity): void {
  if (self.state.result === "playing") banner("", 0);
}

function banner(text: string, seconds: number): void {
  const b = engine.find("banner");
  if (!b) return;
  const ui = b.get("UiText")!;
  ui.text = text;
  b.set("UiText", ui);
  if (seconds > 0) engine.after(seconds, clearBanner);
}

const count = (s: any, side: number) => s.side.filter((v: number, i: number) => v === side && s.cell[i] >= 0).length;
const free = (s: any) => s.cell.filter((v: number) => v < 0).length;

function hud(s: any): void {
  const text = engine.find("hud");
  if (!text) return;
  const ui = text.get("UiText")!;
  const auto = s.auto ? "  AUTOPILOT" : "";
  ui.text = `YOU ${count(s, 1)}  CPU ${count(s, 2)}  ${CONFIG.words.pickups} LEFT ${free(s)}${auto}`;
  if (ui.text !== text.get("UiText")!.text) text.set("UiText", ui);
}

function restart(s: any): void {
  for (const id of s.ids) if (engine.entity(id)) engine.destroy(id);
  engine.cancel();
  setup(s);
  announce("restarted");
}

// ---------------------------------------------------------------------------------------
// The rules: the same as the search that proved the deal (templates/cards/mod.rs).

// The cells whose cards `card` would turn on `cell`, played by `side` (1 you, 2 the computer).
function turns(s: any, side: number, card: number, cell: number): number[] {
  const out: number[] = [];
  const c = cell % COLS;
  const r = Math.floor(cell / COLS);
  for (let k = 0; k < 4; k++) {
    const nc = c + NEAR[k][0];
    const nr = r + NEAR[k][1];
    if (nc < 0 || nc >= COLS || nr < 0 || nr >= ROWS) continue;
    const n = nr * COLS + nc;
    const other = s.cell[n];
    if (other >= 0 && s.side[n] !== side && CARDS[card].edge[k] > CARDS[other].edge[(k + 2) % 4]) out.push(n);
  }
  return out;
}

function play(s: any, side: number, card: number, cell: number): void {
  const hit = turns(s, side, card, cell);
  s.cell[cell] = card;
  s.side[cell] = side;
  s.used[card] = true;
  const p = cellXY(cell);
  place(s, card, p.x, p.y);
  put(s.rect[card], "UiRect", { color: rgba(SIDE[side]) });
  for (const n of hit) {
    s.side[n] = side;
    put(s.rect[s.cell[n]], "UiRect", { color: rgba(SIDE[side]) });
  }
  announce("place", { side, card, cell });
  if (hit.length > 0) announce("flip", { count: hit.length });
  s.turn = side === 1 ? "cpu" : "me";
  s.wait = CONFIG.turnTicks;
  if (free(s) === 0) finish(s);
  mark(s);
}

function finish(s: any): void {
  const a = count(s, 1);
  const b = count(s, 2);
  s.turn = "done";
  if (a > b) {
    s.result = "won";
    s.wonTick = engine.tick;
    announce("won", { you: a, cpu: b });
    banner(CONFIG.words.win, 0);
  } else {
    s.result = "lost";
    announce("lost", { you: a, cpu: b });
    banner(a === b ? "DRAW" : CONFIG.words.lose, 0);
  }
}

// The computer's move by CONFIG.policy: "first" plays its first card on the first free cell;
// "greedy" plays the move that turns the most cards, ties to the lower card and lower cell.
function cpuMove(s: any): void {
  const cards = hand(s, false);
  const cells: number[] = [];
  for (let i = 0; i < CELLS; i++) if (s.cell[i] < 0) cells.push(i);
  if (cards.length === 0 || cells.length === 0) return;
  let best = { card: cards[0], cell: cells[0], n: CONFIG.policy === "first" ? 0 : turns(s, 2, cards[0], cells[0]).length };
  if (CONFIG.policy !== "first") {
    for (const card of cards) {
      for (const cell of cells) {
        const n = turns(s, 2, card, cell).length;
        if (n > best.n) best = { card, cell, n };
      }
    }
  }
  play(s, 2, best.card, best.cell);
}

// ---------------------------------------------------------------------------------------

export function update(self: Entity): void {
  const s = self.state;
  if (engine.justPressed("autoplay")) s.auto = !s.auto;
  if (engine.justPressed("restart")) {
    restart(s);
    hud(s);
    return;
  }
  if (s.result === "playing") {
    if (s.wait > 0) s.wait -= 1;
    else if (s.turn === "cpu") cpuMove(s);
    else if (s.auto) autopilot(s);
    else controls(s);
  }
  hud(s);
}

// A person's controls: the cursor moves one cell at once, then repeats while held.
function controls(s: any): void {
  const mx = engine.action("move_x");
  const my = engine.action("move_y");
  let dir = "";
  if (Math.abs(mx) > 0.5 || Math.abs(my) > 0.5) {
    if (Math.abs(mx) >= Math.abs(my)) dir = mx > 0 ? "r" : "l";
    else dir = my > 0 ? "u" : "d";
  }
  if (dir === "") s.hold = 0;
  else if (dir !== s.dir || s.hold === 0) {
    step(s, dir);
    s.hold = 1;
  } else if (++s.hold > 20 && s.hold % 8 === 0) step(s, dir);
  s.dir = dir;
  const mine = hand(s, true);
  if (mine.length > 0) {
    const k = mine.indexOf(s.sel);
    if (engine.justPressed("card_next")) s.sel = mine[(k + 1) % mine.length];
    if (engine.justPressed("card_prev")) s.sel = mine[(k + mine.length - 1) % mine.length];
    if (engine.justPressed("place") && s.cell[s.cur] < 0) play(s, 1, s.sel, s.cur);
  }
  // Patching a node every tick is the slow part (a patch marks the screen changed): only when
  // the cursor or the picked card moved.
  if (s.cur !== s.markCur || s.sel !== s.markSel) mark(s);
}

function step(s: any, dir: string): void {
  let c = s.cur % COLS;
  let r = Math.floor(s.cur / COLS);
  if (dir === "l") c = Math.max(0, c - 1);
  if (dir === "r") c = Math.min(COLS - 1, c + 1);
  if (dir === "u") r = Math.max(0, r - 1);
  if (dir === "d") r = Math.min(ROWS - 1, r + 1);
  s.cur = r * COLS + c;
}

// Autopilot: plays CONFIG.plan, one turn after another.
function autopilot(s: any): void {
  const m = CONFIG.plan[s.step];
  if (m === undefined) return;
  s.step += 1;
  s.sel = m[0];
  s.cur = m[1];
  play(s, 1, m[0], m[1]);
}
