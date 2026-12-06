// Kit `scoreboard` (KIT-14): a score, lives and a timer in one entity's state, with events at
// the limits. Import it into the script of the game's rules entity (tag it `rules`, so the
// HUD finds it):
//
//   import * as board from "../kits/scoreboard/scoreboard";   // path relative to your script
//   export function start(self: Entity) { board.init(self); }
//   export function onMessage(self: Entity, m: Message) { board.onMessage(self, m); }
//   export function update(self: Entity) { board.update(self); }
//
// or use `rules.ts` as the whole script. Parameters are the starting fields of
// `self.state.board` (ScriptInit); missing ones get the defaults below. All state lives
// there, so saves, replays and hashes see it. The timer counts the script's own updates, and a
// paused game runs no updates (CORE-1), so a pause never counts.

export interface Board {
  score: number;
  /** Score that fires `board.goal` once (0 = no goal). */
  goal: number;
  lives: number;
  /** Lives at the start, shown as the most. */
  lives_max: number;
  /** "down": counts `time` to 0 from `limit`; "up": counts up from 0, stopping at `limit` when it is above 0; "off". */
  timer: "down" | "up" | "off";
  /** Seconds. */
  limit: number;
  /** Seconds counted so far. */
  time: number;
  running: boolean;
  /** Set once the goal, `board.out` or `board.time_up` has fired, so each fires once. */
  over: boolean;
}

export function init(self: Entity): Board {
  const p = self.state.board ?? {};
  const b: Board = {
    score: p.score ?? 0,
    goal: p.goal ?? 0,
    lives: p.lives ?? 3,
    lives_max: p.lives_max ?? p.lives ?? 3,
    timer: p.timer ?? "off",
    limit: p.limit ?? 60,
    time: p.time ?? 0,
    running: p.running ?? (p.timer ?? "off") !== "off",
    over: p.over ?? false,
  };
  self.state.board = b;
  return b;
}

function get(self: Entity): Board {
  const b = self.state.board;
  return b && typeof b.score === "number" && typeof b.over === "boolean" ? b : init(self);
}

/** Adds `n` (may be negative) to the score. Events `board.score` {score, by}, and `board.goal`
 *  the first time the score reaches `goal`. */
export function add(self: Entity, n: number): void {
  const b = get(self);
  if (b.over || n === 0) return;
  b.score += n;
  engine.emit("board.score", { score: b.score, by: n });
  if (b.goal > 0 && b.score >= b.goal) finish(b, "board.goal");
}

/** Adds `n` lives (negative takes them), never above `lives_max`. Events `board.life`
 *  {lives}, and `board.out` when none are left. */
export function life(self: Entity, n: number): void {
  const b = get(self);
  if (b.over || n === 0) return;
  b.lives = Math.max(0, Math.min(b.lives_max, b.lives + n));
  engine.emit("board.life", { lives: b.lives, by: n });
  if (b.lives === 0) finish(b, "board.out");
}

function finish(b: Board, kind: string): void {
  b.over = true;
  b.running = false;
  engine.emit(kind, { score: b.score, lives: b.lives, time: b.time });
}

/** Starts (or resumes) the timer. */
export function start(self: Entity): void {
  const b = get(self);
  if (!b.over && b.timer !== "off") b.running = true;
}
/** Stops the timer where it is. */
export function stop(self: Entity): void {
  get(self).running = false;
}
/** Back to the start: score 0, full lives, time 0, running again if there is a timer. */
export function reset(self: Entity): void {
  const b = get(self);
  b.score = 0;
  b.lives = b.lives_max;
  b.time = 0;
  b.over = false;
  b.running = b.timer !== "off";
}

/** Seconds left on a "down" timer, the time so far on an "up" one. */
export function shown(b: Board): number {
  return b.timer === "down" ? Math.max(0, b.limit - b.time) : b.time;
}

/** Handles messages `score` {n}, `life` {n}, `timer_start`, `timer_stop`, `reset`. */
export function onMessage(self: Entity, m: Message): boolean {
  const n = m.detail && typeof m.detail.n === "number" ? m.detail.n : 1;
  switch (m.kind) {
    case "score":
      add(self, n);
      return true;
    case "life":
      life(self, n);
      return true;
    case "timer_start":
      start(self);
      return true;
    case "timer_stop":
      stop(self);
      return true;
    case "reset":
      reset(self);
      return true;
  }
  return false;
}

/** Call once a tick: counts the timer; at the limit `board.time_up` (a "down" timer always, an
 *  "up" timer with a limit). */
export function update(self: Entity): void {
  const b = get(self);
  if (!b.running) return;
  b.time += engine.dt;
  if (b.limit > 0 && b.time >= b.limit - 1e-6) {
    b.time = b.limit;
    if (b.timer === "down" || b.timer === "up") finish(b, "board.time_up");
  }
}
