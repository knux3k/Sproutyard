// Kit `grid` (KIT-18): a board of cells with pieces, turn order, legal-move highlighting,
// select-and-move by pointer or pad, and undo. The rules of the game are a `Rules` object
// (Breakthrough ships in `breakthrough.ts`); the kit does everything else.
//
// Put this script on one entity (the board; its position is the centre of the board, which
// lies flat in the X/Z plane, row 0 at -Z). Or import it into your own script:
//
//   import * as grid from "../kits/grid/grid";            // relative to your script
//   import { myRules } from "./my_rules";
//   export function start(self: Entity) { grid.init(self, myRules); }
//   export function update(self: Entity) { grid.step(self, myRules); }
//   export function onMessage(self: Entity, m: Message) { grid.onMessage(self, m, myRules); }
//
// Parameters are the fields of `self.state.grid` (`Params`), set in the entity's `ScriptInit`.
// All state is in `self.state.board` (`Board`), so saves, replays and hashes see it, and a
// board is drawn by plain entities (`tile`, `piece`) spawned once at `init` and only
// recoloured or switched on and off afterwards: ids stop growing, undo restores the picture.
//
// Cells are numbered row by row: cell = row * w + column. `cells` is a string, one character
// per cell: "." empty, "1" a piece of side 0, "2" a piece of side 1 (up to "9").

/** What a game supplies. All of it is pure: the same input gives the same answer. */
export interface Rules {
  /** Number of sides, taking turns in order 0, 1, ... */
  sides: number;
  /** The starting `cells` for a board of `w` x `h`. */
  setup(w: number, h: number): string;
  /** The cells the piece on `from` may go to, for `side` (empty when it is not that side's piece). */
  moves(cells: string, w: number, h: number, side: number, from: number): number[];
  /** `cells` after the piece on `from` goes to `to` (a legal move; takes whatever is there). */
  apply(cells: string, from: number, to: number): string;
  /** After `mover` has moved: 0 the game goes on, side + 1 that side has won, -1 a draw. */
  result(cells: string, w: number, h: number, mover: number): number;
}

export interface Params {
  /** Board size in cells. */
  w: number;
  h: number;
  /** Cell size in metres. */
  cell: number;
  /** Moves kept for undo (the oldest are dropped). */
  history_max: number;
  /** Moves an undo takes back (2 for a game against a machine side). */
  undo_steps: number;
  /** The pointer picks cells (the keys and pad always can). */
  pointer: boolean;
}

export const DEFAULTS: Params = { w: 6, h: 6, cell: 1, history_max: 128, undo_steps: 1, pointer: true };

/** Everything that changes, in `self.state.board`. `sel` is the picked cell (-1 none) and
 *  `targets` where it may go; `cur` the cursor; `over` is 0 while playing, side + 1 for a
 *  win, -1 for a draw; `lf`, `lt` the last move (-1 none). `hist` holds one string for the
 *  start and one after each move: "cells|turn|from|to|over|cur|moves". `tiles`, `pieces`
 *  `id0` is the id of the first drawing entity: the tile of cell i is `id0 + 2 * i`, its piece
 *  the next id; `shown` holds three characters per cell (tile class, piece, picked flag) for
 *  what each cell looks like now. */
export interface Board {
  cells: string;
  turn: number;
  sel: number;
  targets: number[];
  cur: number;
  over: number;
  moves: number;
  lf: number;
  lt: number;
  hist: string[];
  px: number;
  py: number;
  ox: number;
  oy: number;
  oz: number;
  id0: number;
  shown: string;
  dirty: boolean;
}

type RGB = [number, number, number];
/** Tile looks by class: a, b the two checker colours, l last move, c cursor, s selected,
 *  t target, u target under the cursor. Pieces: one colour per side, brighter when picked. */
export const LOOK: { tile: Record<string, RGB>; piece: RGB[] } = {
  tile: {
    a: [0.62, 0.55, 0.45],
    b: [0.36, 0.3, 0.25],
    l: [0.6, 0.58, 0.3],
    c: [0.5, 0.6, 0.75],
    s: [0.9, 0.75, 0.2],
    t: [0.3, 0.65, 0.35],
    u: [0.45, 0.85, 0.5],
  },
  piece: [[0.92, 0.9, 0.85], [0.14, 0.16, 0.22], [0.8, 0.3, 0.25], [0.25, 0.5, 0.8]],
};

/** This tick's controls from the actions of `grid.actions.json`. */
export interface Pad {
  dx: number;
  dy: number;
  select: boolean;
  cancel: boolean;
  undo: boolean;
}

export function pad(): Pad {
  const j = (n: string) => (engine.justPressed(n) ? 1 : 0);
  return {
    dx: j("grid_right") - j("grid_left"),
    dy: j("grid_down") - j("grid_up"),
    select: engine.justPressed("select"),
    cancel: engine.justPressed("cancel"),
    undo: engine.justPressed("undo"),
  };
}

export function params(p?: Partial<Params>): Params {
  return { ...DEFAULTS, ...(p ?? {}) };
}

const centre = (b: Board, P: Params, i: number) => ({
  x: b.ox + ((i % P.w) - (P.w - 1) / 2) * P.cell,
  z: b.oz + (Math.floor(i / P.w) - (P.h - 1) / 2) * P.cell,
});

/** Starts a board: the position, the drawing entities, the first turn. Safe to call again. */
export function init(self: Entity, rules: Rules): Board {
  const P = params(self.state.grid);
  self.state.grid = P;
  if (self.state.board) return self.state.board;
  const t = self.get("Transform")!.translation;
  const cells = rules.setup(P.w, P.h);
  const b: Board = {
    cells, turn: 0, sel: -1, targets: [], cur: Math.floor(P.h / 2) * P.w + Math.floor(P.w / 2), over: 0, moves: 0,
    lf: -1, lt: -1, hist: [], px: 0, py: 0, ox: t.x, oy: t.y, oz: t.z, id0: 0, shown: "", dirty: true,
  };
  const p = engine.pointer;
  b.px = p.x;
  b.py = p.y;
  const id = { x: 0, y: 0, z: 0, w: 1 };
  for (let i = 0; i < P.w * P.h; i++) {
    const c = centre(b, P, i);
    const tile = engine.spawn(
      {
        Transform: { translation: { x: c.x, y: b.oy - 0.05, z: c.z }, rotation: id, scale: { x: P.cell * 0.96, y: 0.1, z: P.cell * 0.96 } },
        Model: { asset: "primitive:cube" },
        Material: { base_color: { r: 0.5, g: 0.5, b: 0.5, a: 1 }, metallic: 0, roughness: 0.8 },
      },
      "tile",
    );
    const piece = engine.spawn(
      {
        Transform: { translation: { x: c.x, y: b.oy + 0.15, z: c.z }, rotation: id, scale: { x: P.cell * 0.7, y: 0.3, z: P.cell * 0.7 } },
        Model: { asset: "primitive:cylinder" },
        Material: { base_color: { r: 1, g: 1, b: 1, a: 1 }, metallic: 0, roughness: 0.5 },
        Inactive: {},
      },
      "piece",
    );
    if (i === 0) b.id0 = tile.id;
    else if (tile.id !== b.id0 + 2 * i || piece.id !== tile.id + 1) throw new Error("grid: drawing entities must get consecutive ids");
  }
  b.shown = " ".repeat(3 * P.w * P.h);
  b.hist.push(snap(b));
  self.state.board = b;
  return b;
}

function snap(b: Board): string {
  return `${b.cells}|${b.turn}|${b.lf}|${b.lt}|${b.over}|${b.cur}|${b.moves}`;
}

function restore(b: Board, s: string): void {
  const f = s.split("|");
  b.cells = f[0];
  b.turn = +f[1];
  b.lf = +f[2];
  b.lt = +f[3];
  b.over = +f[4];
  b.cur = +f[5];
  b.moves = +f[6];
  b.sel = -1;
  b.targets = [];
  b.dirty = true;
}

/** The side to move (0-based), or -1 when the game is over. */
export function turn(self: Entity): number {
  const b: Board | undefined = self.state.board;
  return b && b.over === 0 ? b.turn : -1;
}

/** Where the picked piece may go (empty when none is picked). */
export function targets(self: Entity): number[] {
  return self.state.board?.targets ?? [];
}

/** Plays a legal move for the side to move. Returns false (and does nothing) for any other.
 *  Events: grid.move {from, to, side, took}, grid.turn {side}, grid.end {winner}. */
export function play(self: Entity, rules: Rules, from: number, to: number): boolean {
  const b = init(self, rules);
  const P: Params = self.state.grid;
  if (b.over !== 0 || !rules.moves(b.cells, P.w, P.h, b.turn, from).includes(to)) return false;
  const took = b.cells[to] !== ".";
  const side = b.turn;
  b.cells = rules.apply(b.cells, from, to);
  b.lf = from;
  b.lt = to;
  b.moves += 1;
  b.sel = -1;
  b.targets = [];
  b.cur = to;
  b.over = rules.result(b.cells, P.w, P.h, side);
  if (b.over === 0) b.turn = (side + 1) % rules.sides;
  b.hist.push(snap(b));
  if (b.hist.length > P.history_max + 1) b.hist.shift();
  b.dirty = true;
  engine.emit("grid.move", { from, to, side, took });
  if (b.over !== 0) engine.emit("grid.end", { winner: b.over > 0 ? b.over - 1 : -1 });
  else engine.emit("grid.turn", { side: b.turn });
  return true;
}

/** Takes back `n` moves (default `undo_steps`), as far as the history goes. The board, the
 *  turn and the cursor are exactly as they were after that earlier move. Returns the moves
 *  taken back. Event: grid.undo {moves}. */
export function undo(self: Entity, n?: number): number {
  const b: Board | undefined = self.state.board;
  if (!b) return 0;
  const P: Params = self.state.grid;
  const k = Math.min(n ?? P.undo_steps, b.hist.length - 1);
  if (k <= 0) return 0;
  b.hist.length -= k;
  restore(b, b.hist[b.hist.length - 1]);
  engine.emit("grid.undo", { moves: k });
  return k;
}

/** Starts the game again from the setup (the history is cleared). */
export function reset(self: Entity, rules: Rules): void {
  const b: Board | undefined = self.state.board;
  if (!b) {
    init(self, rules);
    return;
  }
  const P: Params = self.state.grid;
  b.cells = rules.setup(P.w, P.h);
  b.turn = 0;
  b.over = 0;
  b.moves = 0;
  b.lf = b.lt = -1;
  b.cur = Math.floor(P.h / 2) * P.w + Math.floor(P.w / 2);
  b.hist = [snap(b)];
  b.sel = -1;
  b.targets = [];
  b.dirty = true;
}

/** Acts on a cell as a press of "select" would: picks a piece, or moves the picked one,
 *  or lets go. Event: grid.select {cell, targets}. */
export function click(self: Entity, rules: Rules, cell: number): void {
  const b = init(self, rules);
  const P: Params = self.state.grid;
  if (b.over !== 0 || cell < 0 || cell >= P.w * P.h) return;
  if (b.sel >= 0 && b.targets.includes(cell)) {
    play(self, rules, b.sel, cell);
    return;
  }
  const t = rules.moves(b.cells, P.w, P.h, b.turn, cell);
  if (t.length > 0 && cell !== b.sel) {
    b.sel = cell;
    b.targets = t;
    b.dirty = true;
    engine.emit("grid.select", { cell, targets: t.length });
  } else if (b.sel >= 0) {
    b.sel = -1;
    b.targets = [];
    b.dirty = true;
  }
}

// The cell under the pointer, or -1.
function pick(b: Board, P: Params): number {
  const p = engine.pointer;
  if (!p.inside) return -1;
  const r = engine.screenRay(p.x, p.y);
  if (r === null || Math.abs(r.direction.y) < 1e-6) return -1;
  const t = (b.oy - r.origin.y) / r.direction.y;
  if (t <= 0) return -1;
  const c = Math.floor((r.origin.x + r.direction.x * t - b.ox) / P.cell + P.w / 2);
  const rw = Math.floor((r.origin.z + r.direction.z * t - b.oz) / P.cell + P.h / 2);
  return c < 0 || c >= P.w || rw < 0 || rw >= P.h ? -1 : rw * P.w + c;
}

/** One tick of input and drawing. */
export function step(self: Entity, rules: Rules, c?: Pad): void {
  const b = init(self, rules);
  const P: Params = self.state.grid;
  const k = c ?? pad();
  if (k.undo) undo(self);
  if (k.cancel && b.sel >= 0) {
    b.sel = -1;
    b.targets = [];
    b.dirty = true;
  }
  // The pointer moves the cursor once it moves (a resting pointer does not hold it).
  const p = engine.pointer;
  if (P.pointer && (p.x !== b.px || p.y !== b.py)) {
    const hit = pick(b, P);
    if (hit >= 0 && hit !== b.cur) {
      b.cur = hit;
      b.dirty = true;
    }
  }
  b.px = p.x;
  b.py = p.y;
  if (k.dx !== 0 || k.dy !== 0) {
    const col = Math.min(P.w - 1, Math.max(0, (b.cur % P.w) + k.dx));
    const row = Math.min(P.h - 1, Math.max(0, Math.floor(b.cur / P.w) + k.dy));
    b.cur = row * P.w + col;
    b.dirty = true;
  }
  if (k.select) click(self, rules, b.cur);
  if (b.dirty) draw(b, P);
}

/** Messages: `move` {from, to}, `select` {cell}, `undo` {n?}, `reset`. */
export function onMessage(self: Entity, m: Message, rules: Rules): void {
  const d: any = m.detail ?? {};
  if (m.kind === "move") play(self, rules, d.from, d.to);
  else if (m.kind === "select") click(self, rules, d.cell);
  else if (m.kind === "undo") undo(self, d.n);
  else if (m.kind === "reset") reset(self, rules);
}

// Recolours what changed and switches pieces on and off. A cell's look is a two-character
// key (tile class, piece class), compared with `shown` so a quiet board writes nothing.
function draw(b: Board, P: Params): void {
  b.dirty = false;
  const n = P.w * P.h;
  let shown = "";
  for (let i = 0; i < n; i++) {
    const target = b.sel >= 0 && b.targets.includes(i);
    const tile =
      i === b.sel ? "s" : target ? (i === b.cur ? "u" : "t") : i === b.cur ? "c" : i === b.lf || i === b.lt ? "l" : ((i % P.w) + Math.floor(i / P.w)) % 2 === 0 ? "a" : "b";
    const ch = b.cells[i];
    const up = i === b.sel ? "!" : " ";
    const old = b.shown.substr(3 * i, 3);
    shown += tile + ch + up;
    if (old === tile + ch + up) continue;
    if (old[0] !== tile) {
      const [r, g, bl] = LOOK.tile[tile];
      engine.entity(b.id0 + 2 * i)!.patch("Material", { base_color: { r, g, b: bl, a: 1 } });
    }
    if (old[1] !== ch || old[2] !== up) {
      const e = engine.entity(b.id0 + 2 * i + 1)!;
      if (ch === ".") {
        // A switched-off piece goes back to the colour it was made with, so the state does not
        // remember what stood on the cell before (undo must give the same hash).
        if (old[1] !== "." && old[1] !== " ") {
          e.patch("Material", { base_color: { r: 1, g: 1, b: 1, a: 1 } });
          e.setActive(false);
        }
      } else {
        const lift = i === b.sel ? 0.25 : 0;
        const [r, g, bl] = LOOK.piece[(+ch - 1) % LOOK.piece.length].map((v) => Math.min(1, v + lift)) as RGB;
        e.patch("Material", { base_color: { r, g, b: bl, a: 1 } });
        if (old[1] === "." || old[1] === " ") e.setActive(true);
      }
    }
  }
  b.shown = shown;
}
