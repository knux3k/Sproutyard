// Rules for the kit `grid`: Breakthrough, a small two-side game on any board from 4x4 up.
// Each side starts with two full rows. A piece steps one cell straight ahead onto an empty
// cell, or one cell diagonally ahead onto an empty cell or an enemy piece (which it takes).
// Side 0 starts at the bottom (high rows, +Z) and moves up the screen; side 1 the other way.
// A side wins by reaching the far row, by taking the last enemy piece, or because the other
// side cannot move.
//
// A game with other rules writes an object of the same shape (`Rules` in grid.ts) and passes
// it to `grid.init`, `grid.step` and `grid.onMessage`; this file is the model to copy.

import type { Rules } from "./grid";

const dir = (side: number) => (side === 0 ? -1 : 1);

function moves(cells: string, w: number, h: number, side: number, from: number): number[] {
  if (cells[from] !== String(side + 1)) return [];
  const c = from % w, r = Math.floor(from / w), nr = r + dir(side);
  const out: number[] = [];
  if (nr < 0 || nr >= h) return out;
  for (let dc = -1; dc <= 1; dc++) {
    const nc = c + dc;
    if (nc < 0 || nc >= w) continue;
    const to = nr * w + nc, there = cells[to];
    if (dc === 0 ? there === "." : there !== String(side + 1)) out.push(to);
  }
  return out;
}

function canMove(cells: string, w: number, h: number, side: number): boolean {
  for (let i = 0; i < cells.length; i++) if (moves(cells, w, h, side, i).length > 0) return true;
  return false;
}

export const breakthrough: Rules = {
  sides: 2,
  setup(w, h) {
    let s = "";
    for (let r = 0; r < h; r++) {
      const ch = r < 2 ? "2" : r >= h - 2 ? "1" : ".";
      s += ch.repeat(w);
    }
    return s;
  },
  moves,
  apply(cells, from, to) {
    const a = cells.split("");
    a[to] = a[from];
    a[from] = ".";
    return a.join("");
  },
  result(cells, w, h, mover) {
    const mine = String(mover + 1), theirs = String(2 - mover);
    const far = mover === 0 ? 0 : h - 1;
    for (let c = 0; c < w; c++) if (cells[far * w + c] === mine) return mover + 1;
    if (!cells.includes(theirs)) return mover + 1;
    if (!canMove(cells, w, h, 1 - mover)) return mover + 1;
    return 0;
  },
};
