// Kit `quests` (KIT-13): objectives with steps, counters and order, in one entity's state.
// Import it into the script of the game's quest log (tag the entity `quests`, so the tracker
// and `report` find it):
//
//   import * as quests from "../kits/quests/quests";   // path relative to your script
//   export function start(self: Entity) { quests.init(self); }
//   export function onMessage(self: Entity, m: Message) { quests.onMessage(self, m); }
//
// or use `log.ts` as the whole script. Quests are given in the entity's ScriptInit as
// `{"quests":{"list":[Quest...],"start":["id"...]}}`. Anything that sees progress calls
// `report(key, n)` (or sends the message `quest` {key, n}): the first step with that `key` that
// is not done counts it. In an ordered quest only the first step that is not done can count,
// so earlier progress on a later step is ignored. All state is in `self.state.quests`, so
// saves, replays and hashes see it. Nothing here counts time.

export interface Step {
  /** What `report` names to count this step. */
  key: string;
  /** Shown by the tracker. */
  text: string;
  /** How many reports finish the step (default 1). */
  need?: number;
}
export interface Quest {
  id: string;
  title: string;
  /** Steps must be done in the listed order. */
  ordered?: boolean;
  steps: Step[];
}
export interface Run {
  done: boolean;
  /** Reports counted per step. */
  n: number[];
}
export interface Log {
  list: Quest[];
  /** Started quests by id. */
  run: { [id: string]: Run };
  /** Ids to start when the log starts. */
  start: string[];
}

export function init(self: Entity): Log {
  const p = self.state.quests ?? {};
  const q: Log = { list: p.list ?? [], run: p.run ?? {}, start: p.start ?? [] };
  self.state.quests = q;
  for (const id of q.start) begin(self, id);
  return q;
}

function get(self: Entity): Log {
  const q = self.state.quests;
  return q && Array.isArray(q.list) && q.run ? q : init(self);
}

function need(s: Step): number {
  return s.need ?? 1;
}

/** Starts quest `id` with every step at 0; nothing happens if it is unknown or already started
 *  (a finished quest stays finished). Event `quest.started` {id}. */
export function begin(self: Entity, id: string): void {
  const q = get(self);
  if (q.run[id]) return;
  const quest = q.list.find((x) => x.id === id);
  if (!quest) return;
  q.run[id] = { done: false, n: quest.steps.map(() => 0) };
  engine.emit("quest.started", { id });
}

/** Index of the step `key` counts toward in `quest`, or -1. */
function target(quest: Quest, run: Run, key: string): number {
  for (let i = 0; i < quest.steps.length; i++) {
    const s = quest.steps[i];
    if (run.n[i] >= need(s)) continue;
    if (s.key === key) return i;
    if (quest.ordered) return -1;
  }
  return -1;
}

/** Counts `n` (at least 1) reports of `key` in every started quest. Events `quest.progress`
 *  {id, step, n, need} on each change, `quest.step` {id, step} when a step is done and
 *  `quest.done` {id} when the last one is. */
export function progress(self: Entity, key: string, n: number): void {
  if (!(n >= 1)) return;
  const q = get(self);
  for (const quest of q.list) {
    const run = q.run[quest.id];
    if (!run || run.done) continue;
    const i = target(quest, run, key);
    if (i < 0) continue;
    const want = need(quest.steps[i]);
    run.n[i] = Math.min(want, run.n[i] + Math.floor(n));
    engine.emit("quest.progress", { id: quest.id, step: i, n: run.n[i], need: want });
    if (run.n[i] < want) continue;
    engine.emit("quest.step", { id: quest.id, step: i });
    if (quest.steps.every((s, k) => run.n[k] >= need(s))) {
      run.done = true;
      engine.emit("quest.done", { id: quest.id });
    }
  }
}

/** For any script: counts a report on the entity tagged `quests`, next tick or this one. */
export function report(key: string, n: number = 1): void {
  const log = engine.tagged("quests")[0];
  if (log) engine.send(log, "quest", { key, n });
}

/** Handles messages `quest` {key, n} and `quest_start` {id}. */
export function onMessage(self: Entity, m: Message): boolean {
  const d = m.detail ?? {};
  if (m.kind === "quest" && typeof d.key === "string") {
    progress(self, d.key, typeof d.n === "number" ? d.n : 1);
    return true;
  }
  if (m.kind === "quest_start" && typeof d.id === "string") {
    begin(self, d.id);
    return true;
  }
  return false;
}

/** The tracker's text: per started quest its title, then its steps (an ordered quest shows
 *  the done steps and the next one), `[x]` done and `[ ]` not, with `n/need` when need > 1. */
export function lines(q: Log): string {
  const out: string[] = [];
  for (const quest of q.list) {
    const run = q.run[quest.id];
    if (!run) continue;
    out.push(run.done ? `${quest.title} - done` : quest.title);
    if (run.done) continue;
    let open = false;
    for (let i = 0; i < quest.steps.length; i++) {
      const s = quest.steps[i];
      const done = run.n[i] >= need(s);
      if (!done && quest.ordered) {
        if (open) break;
        open = true;
      }
      const count = need(s) > 1 && !done ? ` ${run.n[i]}/${need(s)}` : "";
      out.push(`${done ? "[x]" : "[ ]"} ${s.text}${count}`);
    }
  }
  return out.join("\n");
}
