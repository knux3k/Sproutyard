// Kit `workers` (KIT-20): many small workers as rows of a `Crowd` (not entities), each with
// needs that run down, and a job board with a matcher. Import it into the board entity's own
// script, or use `board_body.ts` as the whole script:
//
//   import * as workers from "../kits/workers/workers";
//   export function start(self: Entity) { workers.init(self); }
//   export function onMessage(self: Entity, m: Message) { workers.onMessage(self, m); }
//   export function think(self: Entity, from: number, to: number) { workers.think(self, from, to); }
//   export function match(self: Entity) { workers.match(self); }
//
// The entity that runs it has the `Crowd` (or `crowd` in the parameters names it). Places
// are the crowd's goal indices, by name; stores are counts by name. Everything lives in
// `self.state.workers`, per worker in arrays indexed by crowd row, so saves, replays and
// hashes see it. A worker taken out as an entity (`crowdTake`) keeps its row, so it keeps
// its job and needs, which stand still until `crowdPut` puts it back.
//
// A job is posted with `post(self, job)`; kinds: haul {from, to, amount?, workers?} moves
// `carry` units a trip between two stores; fetch {from, amount?} takes units into a worker's
// hands; carry {to} puts them down; build and tend {at, seconds, workers?} stand at a place.
// `from`, `to` and `at` are place names; a store has the name of its place. `priority`
// (default 0): higher first. Matching: the nearest free workers take a job, best first.
// Needs: {name: {max, drain, low, place, refill}}: at or below `low` a worker leaves its job
// for `place`, refills there at `refill` a second, then goes back to the job.

export interface Need { max: number; drain: number; low: number; place: string; refill: number }
export interface Job {
  id: number;
  kind: "haul" | "fetch" | "carry" | "build" | "tend";
  from?: string;
  to?: string;
  at?: string;
  amount: number;
  workers: number;
  priority: number;
  seconds: number;
  moved: number;
  out: number;
  taken: number;
}
export interface Workers {
  crowd: number;
  places: Record<string, number>;
  stores: Record<string, number>;
  carry: number;
  think_seconds: number;
  match_seconds: number;
  needs: Record<string, Need>;
  jobs: Job[];
  next: number;
  rows: number;
  /** Per row: job id (0 none), phase, carried units, need trip (index + 1), phase to go
   *  back to, seconds of work left, and each need's value (by need name). */
  job: number[];
  ph: number[];
  load: number[];
  nt: number[];
  bk: number[];
  wk: number[];
  nd: Record<string, number[]>;
}

// Phases of a worker.
export const IDLE = 0, TO_FROM = 1, TO_TO = 2, WORKING = 3, REFILL = 4;

/** Fills the missing fields of `self.state.workers` with the defaults. */
export function init(self: Entity): Workers {
  const p = self.state.workers ?? {};
  const crowd: number = p.crowd ?? self.id;
  const cap: number = engine.entity(crowd)?.get("Crowd" as any)?.capacity ?? 0;
  const needs: Record<string, Need> = {};
  for (const k of Object.keys(p.needs ?? {})) {
    const n = p.needs[k];
    needs[k] = { max: n.max ?? 100, drain: n.drain ?? 1, low: n.low ?? 20, place: n.place ?? "", refill: n.refill ?? 20 };
  }
  const rows: number = p.rows ?? cap;
  // Jobs given in the parameters start on the board with the defaults filled in.
  const given: Array<Partial<Job> & { kind: Job["kind"] }> = p.jobs ?? [];
  const jobs: Job[] = p.next ? given as Job[] : given.map((j, i) => ({
    id: i + 1, kind: j.kind, from: j.from, to: j.to, at: j.at, amount: j.amount ?? 1e9,
    workers: j.workers ?? 1, priority: j.priority ?? 0, seconds: j.seconds ?? 1,
    moved: 0, out: 0, taken: 0,
  }));
  const w: Workers = {
    crowd, places: p.places ?? {}, stores: p.stores ?? {}, carry: p.carry ?? 1,
    think_seconds: p.think_seconds ?? 1, match_seconds: p.match_seconds ?? 1,
    needs, jobs, next: p.next ?? jobs.length + 1, rows,
    job: p.job ?? new Array(rows).fill(0), ph: p.ph ?? new Array(rows).fill(0),
    load: p.load ?? new Array(rows).fill(0), nt: p.nt ?? new Array(rows).fill(0),
    bk: p.bk ?? new Array(rows).fill(0), wk: p.wk ?? new Array(rows).fill(0), nd: p.nd ?? {},
  };
  for (const k of Object.keys(needs)) {
    if (!w.nd[k]) w.nd[k] = new Array(rows).fill(needs[k].max);
  }
  self.state.workers = w;
  return w;
}

/** Posts a job; returns its id. */
export function post(self: Entity, j: Partial<Job> & { kind: Job["kind"] }): number {
  const w: Workers = self.state.workers;
  const id = w.next++;
  w.jobs.push({
    id, kind: j.kind, from: j.from, to: j.to, at: j.at, amount: j.amount ?? 1e9,
    workers: j.workers ?? 1, priority: j.priority ?? 0, seconds: j.seconds ?? 1,
    moved: 0, out: 0, taken: 0,
  });
  engine.emit("workers.posted", { job: id, kind: j.kind });
  return id;
}

/** Takes a job off the board; its workers go idle on their next turn (loads stay with them). */
export function cancel(self: Entity, id: number): void {
  const w: Workers = self.state.workers;
  w.jobs = w.jobs.filter((j) => j.id !== id);
}

export function onMessage(self: Entity, m: Message): void {
  if (m.kind === "workers.post") post(self, m.detail);
  else if (m.kind === "workers.cancel") cancel(self, m.detail.job);
}

// The place a job's worker walks to first, and where it walks next.
function first(j: Job): string {
  return (j.kind === "haul" || j.kind === "fetch" ? j.from : j.kind === "carry" ? j.to : j.at) ?? "";
}

// Sends a worker toward `place` and mirrors its state in the row's numbers (phase, job).
function go(w: Workers, r: number, place: string, ph: number): void {
  w.ph[r] = ph;
  const g = w.places[place];
  if (g !== undefined) engine.crowdGoalRow(w.crowd, r, g);
  engine.crowdSetData(w.crowd, r, 0, [ph, w.job[r]]);
}

function idle(w: Workers, r: number): void {
  w.job[r] = 0;
  w.ph[r] = IDLE;
  engine.crowdSetData(w.crowd, r, 0, [IDLE, 0]);
}

// A worker back from a need trip returns to what it was doing.
function resume(w: Workers, r: number, byId: Map<number, Job>): void {
  const j = byId.get(w.job[r]);
  const ph = w.bk[r];
  if (!j || ph === IDLE) return idle(w, r);
  if (ph === TO_TO) go(w, r, j.to ?? "", TO_TO);
  else if (ph === WORKING) go(w, r, j.at ?? "", TO_FROM);
  else go(w, r, first(j), TO_FROM);
}

/** One slice of the worker pass: rows `from` to `to`. Needs run down, arrivals are handled. */
export function think(self: Entity, from: number, to: number): void {
  const w: Workers = self.state.workers;
  if (!w) return;
  const dt = w.think_seconds;
  const byId = new Map<number, Job>(w.jobs.map((j) => [j.id, j]));
  const names = Object.keys(w.needs);
  for (let r = from; r < to && r < w.rows; r++) {
    const row = engine.crowdRow(w.crowd, r);
    if (!row || row.status === "out") continue;
    // Needs run down; a worker not already on a need trip goes to the first one at or below
    // its low mark.
    let ph = w.ph[r];
    for (const k of names) {
      const n = w.needs[k];
      w.nd[k][r] = Math.max(0, w.nd[k][r] - n.drain * dt);
    }
    if (ph !== REFILL) {
      for (let i = 0; i < names.length; i++) {
        const n = w.needs[names[i]];
        if (w.nd[names[i]][r] <= n.low) {
          w.bk[r] = ph;
          w.nt[r] = i + 1;
          go(w, r, n.place, REFILL);
          engine.emit("workers.need", { row: r, need: names[i], job: w.job[r] });
          ph = REFILL;
          break;
        }
      }
      if (ph === REFILL) continue;
    }
    if (ph === REFILL) {
      const k = names[w.nt[r] - 1];
      const n = w.needs[k];
      if (row.status === "arrived" && row.goal === w.places[n.place]) {
        w.nd[k][r] = Math.min(n.max, w.nd[k][r] + n.refill * dt);
        if (w.nd[k][r] >= n.max) {
          w.nt[r] = 0;
          engine.emit("workers.back", { row: r, need: k, job: w.job[r] });
          resume(w, r, byId);
        }
      }
      continue;
    }
    if (ph === IDLE) continue;
    const j = byId.get(w.job[r]);
    if (!j) { idle(w, r); continue; }
    if (ph === WORKING) {
      w.wk[r] -= dt;
      if (w.wk[r] <= 0) {
        engine.emit(j.kind === "build" ? "workers.built" : "workers.tended", { row: r, job: j.id, at: j.at });
        idle(w, r);
        finish(w, j);
      }
      continue;
    }
    if (row.status !== "arrived") continue;
    if (ph === TO_FROM && row.goal === w.places[first(j)]) {
      if (j.kind === "haul" || j.kind === "fetch") {
        const left = j.amount - j.moved - j.out;
        const take = Math.max(0, Math.min(w.carry, w.stores[j.from ?? ""] ?? 0, left));
        if (take <= 0) {
          idle(w, r);
          if (j.kind === "fetch") finish(w, j);
          continue;
        }
        w.stores[j.from ?? ""] -= take;
        w.load[r] += take;
        j.out += take;
        if (j.kind === "fetch") { j.moved += take; j.out -= take; idle(w, r); if (j.moved >= j.amount) finish(w, j); }
        else go(w, r, j.to ?? "", TO_TO);
      } else if (j.kind === "carry") {
        w.stores[j.to ?? ""] = (w.stores[j.to ?? ""] ?? 0) + w.load[r];
        j.moved += w.load[r];
        w.load[r] = 0;
        idle(w, r);
        finish(w, j);
      } else {
        w.ph[r] = WORKING;
        w.wk[r] = j.seconds;
        engine.crowdSetData(w.crowd, r, 0, [WORKING, j.id]);
      }
    } else if (ph === TO_TO && row.goal === w.places[j.to ?? ""]) {
      w.stores[j.to ?? ""] = (w.stores[j.to ?? ""] ?? 0) + w.load[r];
      j.moved += w.load[r];
      j.out -= w.load[r];
      w.load[r] = 0;
      if (j.moved >= j.amount) { idle(w, r); finish(w, j); }
      else go(w, r, j.from ?? "", TO_FROM);
    }
  }
  // A haul with nobody on it and an empty source ends short of its amount.
  for (const j of w.jobs) {
    if (j.kind === "haul" && j.taken === 0 && j.out === 0 && j.moved > 0 && (w.stores[j.from ?? ""] ?? 0) <= 0) finish(w, j);
  }
}

// A job is done when its amount is moved or its work done: off the board, an event.
function finish(w: Workers, j: Job): void {
  const i = w.jobs.findIndex((x) => x.id === j.id);
  if (i < 0) return;
  w.jobs.splice(i, 1);
  engine.emit("workers.done", { job: j.id, kind: j.kind, moved: j.moved });
}

/** The matcher: free workers take open jobs, highest priority first, nearest first. */
export function match(self: Entity): void {
  const w: Workers = self.state.workers;
  if (!w || w.jobs.length === 0) return;
  const byId = new Map<number, Job>(w.jobs.map((j) => [j.id, j]));
  for (const j of w.jobs) { j.taken = 0; j.out = 0; }
  for (let r = 0; r < w.rows; r++) {
    const j = byId.get(w.job[r]);
    if (j) { j.taken++; j.out += w.ph[r] === TO_TO ? w.load[r] : 0; }
  }
  const open = w.jobs.filter((j) => j.taken < j.workers).sort((a, b) => b.priority - a.priority || a.id - b.id);
  if (open.length === 0) return;
  const goals = engine.entity(w.crowd)?.get("Crowd" as any)?.goals ?? [];
  // Free workers with their positions, read once for the pass.
  const free: Array<{ r: number; x: number; z: number }> = [];
  for (let r = 0; r < w.rows; r++) {
    if (w.job[r] !== 0 || w.ph[r] !== IDLE || w.nt[r] !== 0) continue;
    const row = engine.crowdRow(w.crowd, r);
    if (row && row.status !== "out") free.push({ r, x: row.position.x, z: row.position.z });
  }
  for (const j of open) {
    if (free.length === 0) break;
    const g = goals[w.places[first(j)]];
    if (!g) continue;
    const want = Math.min(j.workers - j.taken, free.length);
    // Nearest first, the row number breaking ties, so the choice is the same on every run.
    free.sort((a, b) => (a.x - g.x) ** 2 + (a.z - g.z) ** 2 - ((b.x - g.x) ** 2 + (b.z - g.z) ** 2) || a.r - b.r);
    for (const f of free.splice(0, want)) {
      w.job[f.r] = j.id;
      go(w, f.r, first(j), TO_FROM);
      j.taken++;
    }
    engine.emit("workers.matched", { job: j.id, workers: want });
  }
}
