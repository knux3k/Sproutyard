// The gardeners' work, the same code for you and for every past you: a day is a string of
// samples, one each STEP ticks, and playing a string again gives the same walk and the same
// strokes. Only the ground and water they meet can differ, which is the game.

export const STEP = 6; // ticks a sample
export const DAY_STEPS = 600; // samples a day (60 s)
export const DIG = 0;
export const BANK = 1;
export const SEED = 2;
export const SEEDS = 8;
const WIDTH = 5; // characters a sample
const REACH = 0.7;
const WALK = 3.2 / 60;
const STROKE = 55; // mm of ground a stroke moves at its centre
const RADIUS = 0.72;

export type Hand = {
  id: number; hat: number; shovel: number; dust: number;
  x: number; z: number; yaw: number;
  /** Places still to work, four numbers each: x, z, tool, 1 at the start of a line. */
  todo: number[];
  /** Where the line being drawn has got to. */
  lx: number; lz: number;
  /** Strokes made here, and the level this line's floor or crest is held to. */
  strokes: number; level: number;
  seeds: number; step: number; busy: number;
};

const two = (v: number) => Math.max(0, Math.min(200, Math.round(v * 10))).toString(36).padStart(2, "0");
/** One sample: 0 nothing, 1 to 3 a tool going on, 4 to 6 the same tool starting a line, 7 stop. */
export const sample = (code: number, x: number, z: number) => `${code}${two(x)}${two(z)}`;
export const NOTHING = "00000";
export const sampleAt = (tape: string, k: number) => tape.substr(k * WIDTH, WIDTH);

/** Takes one sample into a gardener's list of places. */
export function hear(h: Hand, s: string): void {
  const code = s.charCodeAt(0) - 48;
  if (!(code > 0)) return;
  if (code === 7) { h.todo = []; h.strokes = 0; return; }
  const x = parseInt(s.substr(1, 2), 36) / 10, z = parseInt(s.substr(3, 2), 36) / 10;
  const tool = (code - 1) % 3;
  if (h.todo.length > 320) return;
  if (code > 3) { h.todo.push(x, z, tool, 1); h.lx = x; h.lz = z; return; }
  const gap = tool === SEED ? 0.9 : 0.45;
  const d = Math.hypot(x - h.lx, z - h.lz), n = Math.floor(d / gap);
  const ox = h.lx, oz = h.lz;
  for (let i = 1; i <= n; i++) {
    h.lx = ox + (x - ox) * i * gap / d;
    h.lz = oz + (z - oz) * i * gap / d;
    h.todo.push(h.lx, h.lz, tool, 0);
  }
}

/** The ground around a place, so a trench is measured from the yard and not from itself. */
function around(x: number, z: number): number {
  let sum = 0;
  for (const [dx, dz] of [[1.1, 0], [-1.1, 0], [0, 1.1], [0, -1.1]]) {
    sum += engine.groundHeight(Math.max(0, Math.min(20, x + dx)), Math.max(0, Math.min(20, z + dz)));
  }
  return sum / 4;
}

function next(h: Hand): void { h.todo.splice(0, 4); h.strokes = 0; }

/** One stroke of work at the first place of the list (each STEP ticks). */
function work(h: Hand, who: number, garden: Entity | null): void {
  const [x, z, tool, first] = h.todo;
  const here = engine.groundHeight(x, z);
  if (tool === SEED) {
    if (h.seeds <= 0) { next(h); return; }
    if (++h.strokes < 3) return;
    if (garden) engine.send(garden, "seed", { x, z, who });
    h.seeds--;
    next(h);
    return;
  }
  if (h.strokes === 0) {
    const mean = around(x, z);
    if (tool === DIG) {
      // The floor of a line only ever falls, so water follows it the way it was drawn.
      const start = engine.fluidDepth(x, z) > 0.01 ? here - 0.03 : mean - 0.22;
      h.level = first ? start : Math.min(h.level - 0.008, mean - 0.2);
      h.level = Math.max(h.level, mean - 0.85, 0.2);
    } else {
      h.level = first ? mean + 0.3 : Math.max(Math.min(h.level, mean + 0.7), mean + 0.12);
    }
  }
  h.strokes++;
  const left = tool === DIG ? here - h.level : h.level - here;
  if (left < 0.02 || h.strokes > 18) { next(h); return; }
  engine.groundEdit({ mode: tool === DIG ? "lower" : "raise", x, z, radius: RADIUS, amount: Math.min(STROKE, Math.ceil(left * 1000)) });
  h.busy = 8;
}

/** One tick of a gardener: walk to the first place, or work there. */
export function act(h: Hand, who: number, beat: boolean, garden: Entity | null): void {
  if (h.busy > 0) h.busy--;
  if (h.todo.length === 0) return;
  const dx = h.todo[0] - h.x, dz = h.todo[1] - h.z, d = Math.hypot(dx, dz);
  if (d > 0.05) {
    const want = Math.atan2(dx, dz);
    let turn = want - h.yaw;
    turn -= 2 * Math.PI * Math.round(turn / (2 * Math.PI));
    h.yaw += turn * 0.25;
  }
  if (d > REACH) {
    h.x += (dx / d) * WALK;
    h.z += (dz / d) * WALK;
    h.step += 1;
  } else if (beat) {
    work(h, who, garden);
  }
}
