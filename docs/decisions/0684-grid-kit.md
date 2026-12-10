# 0684: Grid games kit

Date: 2026-12-10. Status: accepted (KIT-18). Focuses 1 (modularity), 2 (limited context),
3 (performance).

## Decision

- The kit `grid` has `grid.ts` (a module: `init`, `step`, `play`, `click`, `undo`, `reset`,
  `onMessage`, `turn`, `targets`), `board.ts` (the whole script for a board that plays the
  shipped rules), `breakthrough.ts` (the example rules) and an input map (`grid_left`,
  `grid_right`, `grid_up`, `grid_down`, `select`, `cancel`, `undo`).
- A game's rules are one plain object, `Rules`: `sides`, `setup(w, h)`, `moves(cells, w, h,
  side, from)`, `apply(cells, from, to)` and `result(cells, w, h, mover)`. The board is a string
  with one character per cell ("." empty, "1" to "9" the side + 1 of a piece), so rules are pure
  functions on text, cheap to test and to hash.
- Everything that changes is in `self.state.board`: cells, turn, picked cell and its targets,
  cursor, result, last move, history. The board is drawn by plain entities (a tile and a piece
  per cell) made once at `init`; a change recolours tiles and switches pieces on or off, and a
  quiet board writes nothing. Ids stop growing, and a draw is a function of the state alone.
- One cursor serves keys, pad and pointer. The pointer moves it once the pointer moves (a
  resting pointer does not hold the cursor); `select` acts on the cursor cell: pick a piece,
  move the picked one to a target, or let go (`cancel` also lets go).
- Undo keeps one string per position (the start and after each move) and takes back
  `undo_steps` moves by restoring the earlier string, cursor included, so the state hash
  equals the one at that earlier position (the test compares the two with the tick count
  equal). History is bounded by `history_max`, oldest dropped.
- Events: `grid.select`, `grid.move {from,to,side,took}`, `grid.turn`, `grid.end`,
  `grid.undo`. Messages `move`, `select`, `undo`, `reset` let a machine player, a network or
  a script drive the board the same way as a person.

## Why

- Board games vary in rules and not in the rest; keeping the rules a pure object keeps the
  part an agent writes small and the part that must be right (selection, turns, undo,
  drawing) written once.
- Snapshots of a short string per move are simpler and safer than inverse moves: undo cannot
  drift from play for any rule set, and the cost is the history cap times the board size.
- Spawned drawing entities (instead of a scene full of tiles) keep the kit a one-entity
  scene change and make boards of any size.

## Rejected

- Drawing from rules callbacks per cell: more code in each game, no gain.
- Animating moves: a pure state-to-look function keeps undo, saves and replays exact; a game
  that wants tweens adds them on the piece entities from `grid.move`.
- A rules object with turns that skip or repeat (extra moves after a capture): `result` and
  `apply` cannot say "same side again". Left for a game that needs it; the kit's turn is
  `(side + 1) % sides`.

## Consequences

- The board lies flat in the X/Z plane, axis aligned, and is not moved after `init`.
- Number taken from the spare of the localisation area (0684), the kits area having none left.
