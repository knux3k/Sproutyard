// The tank: fluids as particles that carry matter and heat, on a grid that keeps them from
// being squeezed (FLIP, with a density for every fluid, so oil floats and mercury sinks).
//
// What lasts from tick to tick lives in two arrays, `f` (numbers) and `q` (whole numbers), cut
// into the blocks named below, because a job keeps no state of its own; `grid` is scratch that
// comes in as zeros and is dropped, since every array that lasts is copied twice a tick. P is
// the most particles, G the most cells; a cell is 1 unit wide, y points up, and the outer ring
// of cells is always solid.
type i32 = number;

const P = 16000;
const G = 8000;
const DT = 0.016666666666666666;
const GRAVITY = 140.0;
const REST = 3.7; // particles in a full cell

// Blocks of `f`: per particle ...
const X = 0;
const Y = 16000;
const U = 32000;
const V = 48000;
const T = 64000; // degrees Celsius
const A = 80000; // heat stored toward the next change of state; for gases, seconds lived
// ... per cell ...
const TG = 96000; // temperature
const SRC = 104000; // matter expanding in the cell
const PRES = 112000; // the last pressure, where the next solve starts
// ... per kind (16 numbers each).
const PROP = 120000;
const TICK = 121024; // how long this step is, in seconds

// Blocks of `grid`: per cell, and 12 for each floating solid.
const GU = 0; // speed through the left face
const GV = 8000; // speed through the lower face
const MU = 16000;
const MV = 24000;
const PU = 32000;
const PV = 40000;
const DEN = 48000;
const MAS = 56000;
const HC = 64000;
const VIS = 72000;
const BODY = 80000;
const BODIES = 1000;

// Blocks of `q`.
const KIND = 0;
const SORT = 16000;
const BO = 32000;
const START = 48000; // one more than there are cells
const WA = 56002; // what stands in the cell: see the wall numbers
const LAB = 64002;
const STK = 72002;
const MASK = 80002; // liquid and solid particles in the cell
const GRAINS = 88002; // powder particles in the cell; the solid and liquid ones are in MASK too
const HD = 96002; // counters: 0 particles, 1 random state, 2 width, 3 height, 4 blasts
const TAPS = 96066; // 8 taps: kind, x, y
const WX = 97000; // the fans' wind in the cell, thousandths, to the right ...
const WY = 105000; // ... and up
const AIM = 113000; // where a fan's cell points, degrees clockwise from up, and 1; 0: as its wall number says
const ASLEEP = -2; // in BO: a grain at rest on others

const WATER = 1;
const LAVA = 2;
const OIL = 3;
const ACID = 4;
const CRYO = 5;
const HONEY = 6;
const WAX = 7;
const MERCURY = 8;
const NITRO = 9;
const BRINE = 10;
const VINEGAR = 11;
const ALCOHOL = 12;
const PEROXIDE = 13;
const IRONMELT = 14;
const GLASSMELT = 15;
const FOAM = 16;
// Solids: bricks, which hold together. Crushed, each becomes the powder CRUSH further on.
const ICE = 20;
const STONE = 21;
const HARDWAX = 22;
const TOFFEE = 23;
const HARDMERC = 24;
const IRON = 25;
const GLASS = 26;
const DRYICE = 27;
const CRUSH = 8;
// Powders: loose grains, which pile up, and thicken a liquid to slush.
const SNOW = 28;
const GRIT = 29;
const CRUMBS = 30;
const SUGAR = 31;
const FROST = 32;
const FILINGS = 33;
const SHARDS = 34;
const DRYSNOW = 35;
const SAND = 36;
const SALT = 37;
const GUNPOWDER = 38;
const SODIUM = 39;
const COAL = 40;
const SODA = 41;
const THERMITE = 42;
const CEMENT = 43;
const MAGNESIUM = 44;
const RUST = 45;
// Gases.
const STEAM = 48;
const SMOKE = 49;
const FIRE = 50;
const MIST = 51;
const VAPOUR = 52;
const FIZZ = 53;
const HYDROGEN = 54;
const CO2 = 55;
const SPIRIT = 56;

// What stands in a cell. All below DRAIN are solid.
const EDGE = 1;
const WALL = 2;
const HOT = 3;
const COLD = 4;
const METAL = 5;
const FUSE = 6;
const LIT = 7; // a fuse that burns
const FAN = 8; // and three more: blowing up, right, down, left
const DRAIN = 12;
const NOZZLE = 13;

function rnd(q: Int32Array): number {
  let s = q[HD + 1];
  s ^= s << 13;
  s ^= (s >>> 17) | 0;
  s ^= s << 5;
  q[HD + 1] = s;
  return (s >>> 8) / 16777216;
}

function blocked(q: Int32Array, c: i32): boolean {
  const w = q[WA + c];
  return w > 0 && w < DRAIN;
}

function cellOf(q: Int32Array, x: number, y: number): i32 {
  return (y | 0) * q[HD + 2] + (x | 0);
}

function prop(
  f: Float32Array, k: i32, rho: number, visc: number, cls: number, heat: number, cond: number,
  low: number, lowKind: number, lowStore: number, high: number, highKind: number, highStore: number,
  rise: number, life: number, r: number, g: number, b: number,
): void {
  const o = PROP + k * 16;
  f[o] = rho;
  f[o + 1] = visc;
  f[o + 2] = cls;
  f[o + 3] = heat;
  f[o + 4] = cond;
  f[o + 5] = low;
  f[o + 6] = lowKind;
  f[o + 7] = lowStore;
  f[o + 8] = high;
  f[o + 9] = highKind;
  f[o + 10] = highStore;
  f[o + 11] = rise;
  f[o + 12] = life;
  f[o + 13] = r;
  f[o + 14] = g;
  f[o + 15] = b;
}

// An empty tank of `gw` by `gh` cells.
export function reset(f: Float32Array, q: Int32Array, gw: i32, gh: i32, seed: i32): void {
  for (let i = 0; i < f.length; i++) f[i] = 0;
  for (let i = 0; i < q.length; i++) q[i] = 0;
  q[HD + 1] = seed * 7919 + 13;
  q[HD + 2] = gw;
  q[HD + 3] = gh;
  for (let c = 0; c < G; c++) f[TG + c] = 20;
  for (let j = 0; j < gh; j++) {
    for (let i = 0; i < gw; i++) {
      if (i === 0 || j === 0 || i === gw - 1 || j === gh - 1) q[WA + j * gw + i] = EDGE;
    }
  }
  //           dens visc cls heat cond  low  becomes store  high becomes store rise life  colour
  prop(f, WATER, 1.0, 0.0, 0, 1.0, 0.16, 0, ICE, 24, 100, STEAM, 110, 0, 0, 0.13, 0.52, 0.93);
  prop(f, LAVA, 2.3, 1.0, 0, 1.0, 0.11, 700, STONE, 170, 9999, 0, 0, 0, 0, 0.75, 0.1, 0.03);
  prop(f, OIL, 0.8, 0.0, 0, 0.6, 0.08, -999, 0, 0, 9999, 0, 0, 0, 0, 0.78, 0.5, 0.16);
  prop(f, ACID, 1.1, 0.0, 0, 1.0, 0.16, -999, 0, 0, 140, SMOKE, 30, 0, 0, 0.62, 0.92, 0.12);
  prop(f, CRYO, 0.85, 0.0, 0, 1.0, 0.16, -999, 0, 0, -185, MIST, 60, 0, 0, 0.72, 0.86, 1);
  prop(f, HONEY, 1.4, 5.0, 0, 0.9, 0.08, -15, TOFFEE, 12, 330, SMOKE, 60, 0, 0, 0.98, 0.66, 0.1);
  prop(f, WAX, 1.04, 0.35, 0, 0.8, 0.12, 44, HARDWAX, 12, 420, SMOKE, 40, 0, 0, 0.98, 0.33, 0.55);
  prop(f, MERCURY, 5.0, 0.0, 0, 0.5, 0.3, -39, HARDMERC, 10, 357, VAPOUR, 60, 0, 0, 0.74, 0.77, 0.82);
  prop(f, NITRO, 1.2, 0.05, 0, 0.8, 0.14, -999, 0, 0, 9999, 0, 0, 0, 0, 0.1, 0.8, 0.6);
  prop(f, BRINE, 1.12, 0.0, 0, 1.0, 0.16, -21, ICE, 30, 106, STEAM, 110, 0, 0, 0.2, 0.66, 0.84);
  prop(f, VINEGAR, 1.02, 0.0, 0, 1.0, 0.16, -999, 0, 0, 101, STEAM, 110, 0, 0, 0.9, 0.88, 0.62);
  prop(f, ALCOHOL, 0.82, 0.0, 0, 0.7, 0.12, -999, 0, 0, 78, SPIRIT, 45, 0, 0, 0.72, 0.68, 0.98);
  prop(f, PEROXIDE, 1.1, 0.0, 0, 1.0, 0.16, -999, 0, 0, 130, STEAM, 60, 0, 0, 0.55, 0.95, 0.95);
  prop(f, IRONMELT, 4.2, 0.1, 0, 0.9, 0.3, 1100, IRON, 120, 9999, 0, 0, 0, 0, 1, 0.35, 0.1);
  prop(f, GLASSMELT, 2.2, 2.0, 0, 0.9, 0.12, 640, GLASS, 90, 9999, 0, 0, 0, 0, 0.95, 0.45, 0.2);
  prop(f, FOAM, 0.2, 0.7, 0, 0.3, 0.03, -999, 0, 0, 9999, 0, 0, 0, 9, 0.97, 0.96, 0.93);
  prop(f, ICE, 0.9, 0.0, 1, 0.6, 0.2, -999, 0, 0, 1, WATER, 70, 0, 0, 0.8, 0.93, 1);
  prop(f, STONE, 2.6, 0.0, 1, 0.9, 0.1, -999, 0, 0, 900, LAVA, 60, 0, 0, 0.36, 0.32, 0.34);
  prop(f, HARDWAX, 1.06, 0.0, 1, 0.8, 0.12, -999, 0, 0, 54, WAX, 12, 0, 0, 0.8, 0.28, 0.46);
  prop(f, TOFFEE, 1.45, 0.0, 1, 0.9, 0.08, -999, 0, 0, 40, HONEY, 12, 0, 0, 0.72, 0.4, 0.08);
  prop(f, HARDMERC, 5.2, 0.0, 1, 0.5, 0.3, -999, 0, 0, -36, MERCURY, 10, 0, 0, 0.56, 0.59, 0.64);
  prop(f, IRON, 4.4, 0.0, 1, 0.7, 0.35, -999, 0, 0, 1180, IRONMELT, 70, 0, 0, 0.52, 0.55, 0.6);
  prop(f, GLASS, 2.3, 0.0, 1, 0.9, 0.08, -999, 0, 0, 780, GLASSMELT, 50, 0, 0, 0.62, 0.84, 0.8);
  prop(f, DRYICE, 1.5, 0.0, 1, 0.8, 0.2, -999, 0, 0, -78, CO2, 110, 0, 0, 0.93, 0.95, 0.99);
  prop(f, SNOW, 0.85, 0.05, 1, 0.6, 0.2, -999, 0, 0, 1, WATER, 45, 0, 0, 0.93, 0.97, 1);
  prop(f, GRIT, 2.4, 0.05, 1, 0.9, 0.1, -999, 0, 0, 900, LAVA, 45, 0, 0, 0.5, 0.46, 0.45);
  prop(f, CRUMBS, 1.06, 0.05, 1, 0.8, 0.12, -999, 0, 0, 54, WAX, 9, 0, 0, 0.96, 0.52, 0.66);
  prop(f, SUGAR, 1.45, 0.05, 1, 0.9, 0.08, -999, 0, 0, 40, HONEY, 9, 0, 0, 0.86, 0.6, 0.28);
  prop(f, FROST, 5.0, 0.05, 1, 0.5, 0.3, -999, 0, 0, -36, MERCURY, 8, 0, 0, 0.7, 0.74, 0.8);
  prop(f, FILINGS, 3.6, 0.05, 1, 0.7, 0.3, -999, 0, 0, 1180, IRONMELT, 50, 0, 0, 0.42, 0.44, 0.49);
  prop(f, SHARDS, 2.2, 0.05, 1, 0.9, 0.08, -999, 0, 0, 780, GLASSMELT, 40, 0, 0, 0.7, 0.9, 0.87);
  prop(f, DRYSNOW, 1.3, 0.05, 1, 0.8, 0.2, -999, 0, 0, -78, CO2, 35, 0, 0, 0.95, 0.96, 1);
  prop(f, SAND, 1.9, 0.05, 1, 0.8, 0.08, -999, 0, 0, 1050, GLASSMELT, 90, 0, 0, 0.87, 0.72, 0.44);
  prop(f, SALT, 1.7, 0.05, 1, 0.8, 0.1, -999, 0, 0, 9999, 0, 0, 0, 0, 0.97, 0.93, 0.9);
  prop(f, GUNPOWDER, 1.3, 0.05, 1, 0.6, 0.1, -999, 0, 0, 9999, 0, 0, 0, 0, 0.24, 0.23, 0.26);
  prop(f, SODIUM, 0.95, 0.05, 1, 0.6, 0.25, -999, 0, 0, 9999, 0, 0, 0, 0, 0.8, 0.76, 0.62);
  prop(f, COAL, 1.4, 0.05, 1, 0.8, 0.1, -999, 0, 0, 9999, 0, 0, 0, 0, 0.1, 0.1, 0.12);
  prop(f, SODA, 1.6, 0.05, 1, 0.8, 0.1, -999, 0, 0, 110, CO2, 60, 0, 0, 0.95, 0.92, 0.98);
  prop(f, THERMITE, 2.6, 0.05, 1, 0.7, 0.15, -999, 0, 0, 9999, 0, 0, 0, 0, 0.52, 0.3, 0.28);
  prop(f, CEMENT, 1.8, 0.05, 1, 0.8, 0.1, -999, 0, 0, 9999, 0, 0, 0, 0, 0.62, 0.62, 0.58);
  prop(f, MAGNESIUM, 1.5, 0.05, 1, 0.6, 0.2, -999, 0, 0, 9999, 0, 0, 0, 0, 0.78, 0.8, 0.84);
  prop(f, RUST, 2.8, 0.05, 1, 0.8, 0.1, -999, 0, 0, 1300, IRONMELT, 90, 0, 0, 0.66, 0.3, 0.12);
  prop(f, STEAM, 0, 0, 2, 0.35, 0.03, 88, WATER, 520, 9999, 0, 0, 27, 0, 0.95, 0.96, 1);
  prop(f, SMOKE, 0, 0, 2, 0.05, 0.02, -999, 0, 0, 9999, 0, 0, 13, 5, 0.2, 0.19, 0.22);
  prop(f, FIRE, 0, 0, 2, 0.2, 0.08, -999, 0, 0, 9999, 0, 0, 30, 0.7, 0.95, 0.45, 0.08);
  prop(f, MIST, 0, 0, 2, 0.1, 0.03, -999, 0, 0, 9999, 0, 0, -7, 3.5, 0.68, 0.85, 1);
  prop(f, VAPOUR, 0, 0, 2, 0.3, 0.03, 300, MERCURY, 40, 9999, 0, 0, 9, 0, 0.95, 0.96, 1);
  prop(f, FIZZ, 0, 0, 2, 0.1, 0.02, -999, 0, 0, 9999, 0, 0, 18, 1.2, 0.85, 1, 0.6);
  prop(f, HYDROGEN, 0, 0, 2, 0.05, 0.03, -999, 0, 0, 9999, 0, 0, 40, 30, 0.8, 0.85, 1);
  prop(f, CO2, 0, 0, 2, 0.1, 0.02, -999, 0, 0, 9999, 0, 0, -11, 7, 0.8, 0.84, 0.88);
  prop(f, SPIRIT, 0, 0, 2, 0.3, 0.03, 70, ALCOHOL, 260, 9999, 0, 0, 24, 0, 0.8, 0.76, 0.98);
}

/** The temperature a fluid is poured at. */
function pourHeat(k: i32): number {
  if (k === LAVA) return 1200;
  if (k === CRYO) return -196;
  if (k === IRONMELT) return 1700;
  if (k === DRYICE || k === DRYSNOW || k === CO2) return -95;
  if (k === SPIRIT) return 100;
  if (k === ICE || k === SNOW) return -15;
  if (k === HARDMERC || k === FROST) return -90;
  if (k === FIRE) return 1000;
  if (k === STEAM) return 130;
  return 20;
}

function emit(f: Float32Array, q: Int32Array, k: i32, x: number, y: number, u: number, v: number, t: number): boolean {
  const n = q[HD];
  if (n >= P) return false;
  q[HD] = n + 1;
  q[KIND + n] = k;
  q[BO + n] = -1;
  f[X + n] = x;
  f[Y + n] = y;
  f[U + n] = u;
  f[V + n] = v;
  f[T + n] = t;
  f[A + n] = 0;
  return true;
}

// Drops the particles marked dead (kind 0), the last one taking the freed place.
function compact(f: Float32Array, q: Int32Array): void {
  let n = q[HD];
  let i = 0;
  while (i < n) {
    if (q[KIND + i] === 0) {
      n--;
      q[KIND + i] = q[KIND + n];
      q[BO + i] = q[BO + n];
      f[X + i] = f[X + n];
      f[Y + i] = f[Y + n];
      f[U + i] = f[U + n];
      f[V + i] = f[V + n];
      f[T + i] = f[T + n];
      f[A + i] = f[A + n];
    } else {
      i++;
    }
  }
  q[HD] = n;
}

// Fills a box (fractions of the tank) with a fluid, or with a wall when `wall` is not 0.
export function fill(
  f: Float32Array, q: Int32Array, kind: i32, wall: i32, x0: number, y0: number, x1: number, y1: number, t: number,
): void {
  const gw = q[HD + 2];
  const w = gw - 2;
  const h = q[HD + 3] - 2;
  const ax = 1 + x0 * w;
  const ay = 1 + y0 * h;
  const bx = 1 + x1 * w;
  const by = 1 + y1 * h;
  if (wall !== 0) {
    for (let j = Math.floor(ay) | 0; j < by; j++) {
      for (let i = Math.floor(ax) | 0; i < bx; i++) {
        const c = j * gw + i;
        if (q[WA + c] === EDGE) continue;
        q[WA + c] = wall;
        f[TG + c] = t;
      }
    }
    return;
  }
  for (let y = ay + 0.25; y < by; y += 0.5) {
    for (let x = ax + 0.25; x < bx; x += 0.5) {
      if (!blocked(q, cellOf(q, x, y))) emit(f, q, kind, x + (rnd(q) - 0.5) * 0.1, y + (rnd(q) - 0.5) * 0.1, 0, 0, t);
    }
  }
}

export function tap(f: Float32Array, q: Int32Array, kind: i32, x: number, y: number): void {
  const w = q[HD + 2] - 2;
  const h = q[HD + 3] - 2;
  addTap(q, kind, (1 + x * w) | 0, (1 + y * h) | 0);
}

function addTap(q: Int32Array, kind: i32, x: i32, y: i32): void {
  const c = y * q[HD + 2] + x;
  if (blocked(q, c)) return;
  for (let k = 0; k < 8; k++) {
    const o = TAPS + k * 4;
    // A tap close by is given the new fluid instead of a neighbour.
    if (q[o] !== 0 && Math.abs(q[o + 1] - x) < 4 && Math.abs(q[o + 2] - y) < 4) {
      q[o] = kind;
      return;
    }
  }
  for (let k = 0; k < 8; k++) {
    const o = TAPS + k * 4;
    if (q[o] === 0) {
      q[o] = kind;
      q[o + 1] = x;
      q[o + 2] = y;
      q[WA + c] = NOZZLE;
      return;
    }
  }
}

// The brush: what a finger does this tick. Tools: 0 pour `kind`, 1 heat, 2 cool, 3 stir,
// 4 wall, 5 burner, 6 chiller, 7 tap of `kind`, 8 drain, 9 erase, 10 metal, 11 fuse, 12 a fan aimed `kind`
// degrees clockwise from up
// blowing up, right, down or left (`kind` 0 to 3).
function brush(
  f: Float32Array, q: Int32Array, tool: i32, kind: i32, x: number, y: number, dx: number, dy: number, r: number, first: boolean,
): void {
  const gw = q[HD + 2];
  const gh = q[HD + 3];
  if (tool === 0) {
    const tries = (8 + r * r * 1.6) | 0;
    for (let k = 0; k < tries; k++) {
      const a = rnd(q) * 6.2831853;
      const d = Math.sqrt(rnd(q)) * r;
      const s = rnd(q);
      const px = x + Math.cos(a) * d - dx * s;
      const py = y + Math.sin(a) * d - dy * s;
      if (px < 1 || py < 1 || px >= gw - 1 || py >= gh - 1) continue;
      const c = cellOf(q, px, py);
      if (blocked(q, c) || q[MASK + c] > 3) continue;
      q[MASK + c] += 1;
      if (!emit(f, q, kind, px, py, dx * 6, dy * 6 - 12, pourHeat(kind))) return;
    }
    return;
  }
  if (tool === 7) {
    if (first && x >= 2 && y >= 2 && x < gw - 2 && y < gh - 2) addTap(q, kind, x | 0, y | 0);
    return;
  }
  const n = q[HD];
  if (tool < 4 || tool === 9) {
    const reach = tool === 3 ? r + 2 : r;
    for (let i = 0; i < n; i++) {
      const ex = f[X + i] - x;
      const ey = f[Y + i] - y;
      const d2 = ex * ex + ey * ey;
      if (d2 > reach * reach) continue;
      if (tool === 3) {
        // Stirring carries what is near the finger along with it.
        const k = 0.5 * (1 - d2 / (reach * reach));
        const lim = 110.0;
        const was = q[KIND + i];
        if (was >= ICE && was < SNOW && Math.abs(dx) + Math.abs(dy) > 0.15 && rnd(q) < k * 0.35) q[KIND + i] = was + CRUSH;
        q[BO + i] = -1;
        f[U + i] = f[U + i] + (Math.max(-lim, Math.min(lim, dx * 60)) - f[U + i]) * k;
        f[V + i] = f[V + i] + (Math.max(-lim, Math.min(lim, dy * 60)) - f[V + i]) * k;
      } else if (tool === 9) {
        q[KIND + i] = 0;
      } else {
        const heat = f[PROP + q[KIND + i] * 16 + 3];
        const by = tool === 1 ? 7.0 : -4.5;
        f[T + i] = Math.max(-200, Math.min(1500, f[T + i] + by / Math.max(0.3, heat)));
      }
    }
  }
  if (tool === 3) return;
  const s = Math.max(Math.abs(dx), Math.abs(dy));
  const steps = Math.min(200, s + 1) | 0;
  for (let k = 0; k <= steps; k++) {
    const cx = x - (dx * k) / (steps + 1);
    const cy = y - (dy * k) / (steps + 1);
    for (let j = Math.max(1, cy - r) | 0; j <= cy + r; j++) {
      if (j >= gh - 1) break;
      for (let i = Math.max(1, cx - r) | 0; i <= cx + r; i++) {
        if (i >= gw - 1) break;
        const ex = i + 0.5 - cx;
        const ey = j + 0.5 - cy;
        if (ex * ex + ey * ey > r * r) continue;
        const c = j * gw + i;
        if (tool === 1) {
          if (q[WA + c] !== HOT && q[WA + c] !== COLD) f[TG + c] = Math.min(900, f[TG + c] + 9);
        } else if (tool === 2) {
          if (q[WA + c] !== HOT && q[WA + c] !== COLD) f[TG + c] = Math.max(-150, f[TG + c] - 6);
        } else if (tool === 9) {
          if (q[WA + c] === NOZZLE) {
            for (let m = 0; m < 8; m++) {
              if (q[TAPS + m * 4] !== 0 && q[TAPS + m * 4 + 1] === i && q[TAPS + m * 4 + 2] === j) q[TAPS + m * 4] = 0;
            }
          }
          if (q[WA + c] !== 0) f[TG + c] = 20;
          q[WA + c] = 0;
        } else if (q[WA + c] !== NOZZLE) {
          const w = tool === 4 ? WALL : tool === 5 ? HOT : tool === 6 ? COLD : tool === 10 ? METAL : tool === 11 ? FUSE : tool === 12 ? FAN + ((((kind + 45) / 90) | 0) % 4) : DRAIN;
          if (tool === 12) q[AIM + c] = kind + 1;
          if (q[WA + c] !== w) {
            q[WA + c] = w;
            f[TG + c] = w === HOT ? 300 : w === COLD ? -80 : 20;
          }
        }
      }
    }
  }
}

// Moves a particle by (dx, dy) in steps shorter than a cell, sliding along what stands in
// its way, so that a fast one never crosses a thin wall.
function move(f: Float32Array, q: Int32Array, i: i32, dx: number, dy: number): void {
  let x = f[X + i];
  let y = f[Y + i];
  const far = Math.max(Math.abs(dx), Math.abs(dy));
  const steps = (1 + far * 1.2) | 0;
  if (steps === 1) {
    const nx = Math.fround(x + dx);
    const ny = Math.fround(y + dy);
    if ((nx | 0) === (x | 0) && (ny | 0) === (y | 0)) {
      f[X + i] = nx;
      f[Y + i] = ny;
      return;
    }
  }
  let sx = dx / steps;
  let sy = dy / steps;
  for (let k = 0; k < steps; k++) {
    // Rounded as it will be stored, or the last digit could carry it into the wall.
    const nx = Math.fround(x + sx);
    const ny = Math.fround(y + sy);
    if (blocked(q, cellOf(q, nx, y))) {
      f[U + i] = f[U + i] * -0.05;
      sx = 0;
    } else {
      x = nx;
    }
    if (blocked(q, cellOf(q, x, ny))) {
      f[V + i] = f[V + i] * -0.05;
      sy = 0;
    } else {
      y = ny;
    }
  }
  f[X + i] = x;
  f[Y + i] = y;
}

// Sorts the particles by cell: START[c] .. START[c + 1] lists the cell's in SORT.
function sortCells(f: Float32Array, q: Int32Array): void {
  const n = q[HD];
  const cells = q[HD + 2] * q[HD + 3];
  for (let c = 0; c <= cells; c++) q[START + c] = 0;
  for (let c = 0; c < cells; c++) {
    q[MASK + c] = 0;
    q[GRAINS + c] = 0;
  }
  for (let i = 0; i < n; i++) {
    const c = cellOf(q, f[X + i], f[Y + i]);
    q[START + c] += 1;
    const k = q[KIND + i];
    if (k < STEAM) q[MASK + c] += 1;
    if (k >= SNOW && k < STEAM) q[GRAINS + c] += 1;
  }
  let sum = 0;
  for (let c = 0; c <= cells; c++) {
    sum += q[START + c];
    q[START + c] = sum;
  }
  for (let i = n - 1; i >= 0; i--) {
    const c = cellOf(q, f[X + i], f[Y + i]);
    const s = q[START + c] - 1;
    q[START + c] = s;
    q[SORT + s] = i;
  }
}

// Pushes particles closer than half a cell apart, within `reach` of (ox, oy). Gases push gases,
// matter pushes matter.
function pushApart(f: Float32Array, q: Int32Array, ox: number, oy: number, reach: number): void {
  const gw = q[HD + 2];
  const n = q[HD];
  for (let i = 0; i < n; i++) {
    const ki = q[KIND + i];
    if (ki === FIRE || ki === SMOKE) continue; // these scatter by themselves
    let x: number = f[X + i];
    let y: number = f[Y + i];
    if (Math.abs(x - ox) > reach || Math.abs(y - oy) > reach) continue;
    const x0 = x;
    const y0 = y;
    const cx = x | 0;
    const cy = y | 0;
    const gi = ki >= STEAM;
    const bi = q[BO + i];
    const wi = bi >= 0 ? 0.0 : 0.8;
    const i0 = x - cx < 0.5 ? cx - 1 : cx;
    const j0 = y - cy < 0.5 ? cy - 1 : cy;
    for (let j = j0; j < j0 + 2; j++) {
      const c = j * gw + i0;
      const end = q[START + c + 2];
      for (let s = q[START + c]; s < end; s++) {
        const o = q[SORT + s];
        if (o <= i) continue;
        const dx = f[X + o] - x;
        if (dx >= 0.5 || dx <= -0.5) continue;
        const dy = f[Y + o] - y;
        const d2 = dx * dx + dy * dy;
        if (d2 >= 0.25 || d2 < 0.0000001) continue;
        const ko = q[KIND + o];
        if (ko >= STEAM !== gi || ko === FIRE || ko === SMOKE) continue;
        const bo = q[BO + o];
        if ((bi >= 0 && bo >= 0) || (bi === ASLEEP && bo === ASLEEP)) continue;
        const d = Math.sqrt(d2);
        // Unlike fluids push harder, so drops of one find each other.
        const k = ((ko === ki ? 0.45 : 0.75) * (0.5 - d)) / d;
        x -= dx * k * wi;
        y -= dy * k * wi;
        if (bo < 0) nudge(f, q, o, dx * k * 0.8, dy * k * 0.8);
      }
    }
    if (x !== x0 || y !== y0) nudge(f, q, i, x - x0, y - y0);
  }
}

function nudge(f: Float32Array, q: Int32Array, i: i32, dx: number, dy: number): void {
  const x = Math.fround(f[X + i] + dx);
  const y = Math.fround(f[Y + i] + dy);
  const c = cellOf(q, x, y);
  if (c < 0 || c >= q[HD + 2] * q[HD + 3] || blocked(q, c)) return;
  f[X + i] = x;
  f[Y + i] = y;
}

/** Density at a temperature: warm wax, water and lava are lighter, which is what turns a lava lamp. */
function density(f: Float32Array, k: i32, t: number): number {
  const rho = f[PROP + k * 16];
  if (k === WAX) return rho - 0.0042 * (Math.min(120, t) - 52);
  if (k === WATER) return rho - 0.0005 * (t - 20);
  return rho;
}

function viscosity(f: Float32Array, k: i32, t: number): number {
  const v = f[PROP + k * 16 + 1];
  if (k === LAVA) return Math.min(14, v * Math.exp((1150 - t) * 0.006));
  if (k === HONEY) return Math.max(0.15, Math.min(14, v * Math.exp((20 - t) * 0.035)));
  return v;
}

// Writes the particles' speeds to the faces, weighted by mass.
function toGrid(f: Float32Array, grid: Float32Array, q: Int32Array): boolean {
  const gw = q[HD + 2];
  const cells = gw * q[HD + 3];
  const n = q[HD];
  for (let c = 0; c < cells; c++) {
    grid[GU + c] = 0;
    grid[GV + c] = 0;
    grid[MU + c] = 0;
    grid[MV + c] = 0;
    grid[DEN + c] = 0;
    grid[MAS + c] = 0;
    grid[VIS + c] = 0;
  }
  let thick = false;
  for (let i = 0; i < n; i++) {
    const k = q[KIND + i];
    if (k >= STEAM) continue;
    const x = f[X + i];
    const y = f[Y + i];
    const m = density(f, k, f[T + i]);
    const vis = viscosity(f, k, f[T + i]);
    if (vis > 0) thick = true;
    const ix = x | 0;
    const iy = y | 0;
    const c = iy * gw + ix;
    grid[MAS + c] += m;
    grid[VIS + c] += vis;
    const hx = x - 0.5;
    const hy = y - 0.5;
    const jx = hx | 0;
    const jy = hy | 0;
    const ax = x - ix;
    const ay = y - iy;
    const bx = hx - jx;
    const by = hy - jy;
    // Left faces sit at (i, j + 0.5), lower faces at (i + 0.5, j), densities at centres.
    let o = jy * gw + ix;
    const u = f[U + i] * m;
    let w = (1 - ax) * (1 - by) * m;
    grid[MU + o] += w;
    grid[GU + o] += w * f[U + i];
    w = ax * (1 - by) * m;
    grid[MU + o + 1] += w;
    grid[GU + o + 1] += w * f[U + i];
    w = (1 - ax) * by;
    grid[MU + o + gw] += w * m;
    grid[GU + o + gw] += w * u;
    w = ax * by;
    grid[MU + o + gw + 1] += w * m;
    grid[GU + o + gw + 1] += w * u;
    o = iy * gw + jx;
    const v = f[V + i] * m;
    w = (1 - bx) * (1 - ay);
    grid[MV + o] += w * m;
    grid[GV + o] += w * v;
    w = bx * (1 - ay);
    grid[MV + o + 1] += w * m;
    grid[GV + o + 1] += w * v;
    w = (1 - bx) * ay;
    grid[MV + o + gw] += w * m;
    grid[GV + o + gw] += w * v;
    w = bx * ay;
    grid[MV + o + gw + 1] += w * m;
    grid[GV + o + gw + 1] += w * v;
    o = jy * gw + jx;
    grid[DEN + o] += (1 - bx) * (1 - by);
    grid[DEN + o + 1] += bx * (1 - by);
    grid[DEN + o + gw] += (1 - bx) * by;
    grid[DEN + o + gw + 1] += bx * by;
  }
  for (let c = 0; c < cells; c++) {
    if (grid[MU + c] > 0) grid[GU + c] = grid[GU + c] / grid[MU + c];
    if (grid[MV + c] > 0) grid[GV + c] = grid[GV + c] / grid[MV + c];
    grid[PU + c] = grid[GU + c];
    grid[PV + c] = grid[GV + c];
    const m = q[MASK + c];
    if (m > 0) {
      grid[MAS + c] = grid[MAS + c] / m;
      grid[VIS + c] = grid[VIS + c] / m;
      const g = grainy(q, c);
      if (g > 0.1 && g < 0.95) {
        // Grains in a liquid: slush, thickest where there is as much of the one as the other.
        grid[VIS + c] += 9 * g * (1 - g);
        thick = true;
      }
    }
  }
  return thick;
}

/** How much of a cell's matter is grains, 0 to 1. */
function grainy(q: Int32Array, c: i32): number {
  return q[MASK + c] > 0 ? q[GRAINS + c] / q[MASK + c] : 0.0;
}

// Thick fluids: every face drawn toward its neighbours, solved in place so that any
// thickness is stable. Thick fluid sticks to walls.
function thicken(grid: Float32Array, q: Int32Array): void {
  const gw = q[HD + 2];
  const cells = gw * q[HD + 3];
  for (let it = 0; it < 5; it++) {
    for (let c = gw + 1; c < cells - gw - 1; c++) {
      if (q[MASK + c] === 0) continue;
      const vis = grid[VIS + c];
      if (vis <= 0.0) continue;
      smooth(grid, q, GU, MU, PU, c, 1, vis, gw);
      smooth(grid, q, GV, MV, PV, c, gw, vis, gw);
    }
  }
}

function smooth(grid: Float32Array, q: Int32Array, g: i32, m: i32, p: i32, c: i32, back: i32, vis: number, gw: i32): void {
  const k = q[MASK + c - back] > 0 ? 0.5 * (vis + grid[VIS + c - back]) : vis;
  let sum = 0.0;
  let w = 0.0;
  for (let s = 0; s < 4; s++) {
    const o = c + (s === 0 ? 1 : s === 1 ? -1 : s === 2 ? gw : -gw);
    if (blocked(q, o)) {
      w += 1;
    } else if (grid[m + o] > 0) {
      sum += grid[g + o];
      w += 1;
    }
  }
  grid[g + c] = (grid[p + c] + k * sum) / (1 + k * w);
}

// Makes the flow neither pile up nor thin out: the pressure solve, with each face as light as
// the fluid beside it, so a light fluid is pushed up through a heavy one.
function project(f: Float32Array, grid: Float32Array, q: Int32Array): void {
  const gw = q[HD + 2];
  const cells = gw * q[HD + 3];
  let n = 0;
  for (let c = gw + 1; c < cells - gw - 1; c++) {
    if (q[MASK + c] > 0 && !blocked(q, c)) {
      q[STK + n] = c;
      n++;
    }
  }
  // MU and MV now hold how easily each face moves: 0 at a wall, else 1 / density.
  for (let c = gw; c < cells; c++) {
    const here = blocked(q, c);
    if (here || blocked(q, c - 1)) {
      grid[MU + c] = 0;
      grid[GU + c] = 0;
    } else {
      grid[MU + c] = ease(grid, q, c, c - 1);
    }
    if (here || blocked(q, c - gw)) {
      grid[MV + c] = 0;
      grid[GV + c] = 0;
    } else {
      grid[MV + c] = ease(grid, q, c, c - gw);
    }
  }
  for (let s = 0; s < n; s++) {
    const c = q[STK + s];
    // What the walls beside it were given belongs to this cell.
    let den = grid[DEN + c];
    if (blocked(q, c - 1)) den += 0.7 * grid[DEN + c - 1];
    if (blocked(q, c + 1)) den += 0.7 * grid[DEN + c + 1];
    if (blocked(q, c - gw)) den += 0.7 * grid[DEN + c - gw];
    if (blocked(q, c + gw)) den += 0.7 * grid[DEN + c + gw];
    const over = den / REST - 1;
    let grow = f[SRC + c];
    if (over > 0) grow += Math.min(1.5, over) * 14;
    grid[HC + c] = grow;
  }
  // The last tick's pressure is close to this one's, so start from it.
  for (let c = 0; c < cells; c++) {
    const p = q[MASK + c] > 0 ? f[PRES + c] * 0.85 : 0.0;
    f[PRES + c] = p;
    if (p === 0.0 || blocked(q, c)) continue;
    grid[GU + c] -= grid[MU + c] * p;
    grid[GU + c + 1] += grid[MU + c + 1] * p;
    grid[GV + c] -= grid[MV + c] * p;
    grid[GV + c + gw] += grid[MV + c + gw] * p;
  }
  for (let it = 0; it < 14; it++) {
    for (let s = 0; s < n; s++) {
      // There and back, so that what is left over favours no side.
      const c = q[STK + ((it & 1) === 0 ? s : n - 1 - s)];
      const l = grid[MU + c];
      const r = grid[MU + c + 1];
      const b = grid[MV + c];
      const t = grid[MV + c + gw];
      const sum = l + r + b + t;
      if (sum <= 0.0) continue;
      const out = grid[GU + c + 1] - grid[GU + c] + grid[GV + c + gw] - grid[GV + c] - grid[HC + c];
      const p = (out * -1.75) / sum;
      f[PRES + c] += p;
      grid[GU + c] -= l * p;
      grid[GU + c + 1] += r * p;
      grid[GV + c] -= b * p;
      grid[GV + c + gw] += t * p;
    }
  }
  for (let c = 0; c < cells; c++) f[SRC + c] = f[SRC + c] * 0.5;
  // Along a wall the fluid slides: faces inside the wall take the speed beside it.
  for (let s = 0; s < n; s++) {
    const c = q[STK + s];
    for (let k = -1; k < 2; k += 2) {
      if (blocked(q, c + k)) {
        slide(grid, GV, PV, c + k, c);
        slide(grid, GV, PV, c + k + gw, c + gw);
      }
      if (blocked(q, c + k * gw)) {
        slide(grid, GU, PU, c + k * gw, c);
        slide(grid, GU, PU, c + k * gw + 1, c + 1);
      }
    }
  }
}

function slide(grid: Float32Array, g: i32, p: i32, to: i32, from: i32): void {
  grid[g + to] = grid[g + from];
  grid[p + to] = grid[p + from];
}

function ease(grid: Float32Array, q: Int32Array, a: i32, b: i32): number {
  const ha = q[MASK + a] > 0;
  const hb = q[MASK + b] > 0;
  if (ha && hb) return 2 / (grid[MAS + a] + grid[MAS + b]);
  if (ha) return 1 / grid[MAS + a];
  if (hb) return 1 / grid[MAS + b];
  return 1;
}

function sample(f: Float32Array, g: i32, x: number, y: number, gw: i32): number {
  const i = x | 0;
  const j = y | 0;
  const a = x - i;
  const b = y - j;
  const o = g + j * gw + i;
  return (f[o] * (1 - a) + f[o + 1] * a) * (1 - b) + (f[o + gw] * (1 - a) + f[o + gw + 1] * a) * b;
}

function fromGrid(f: Float32Array, grid: Float32Array, q: Int32Array): void {
  const gw = q[HD + 2];
  const n = q[HD];
  for (let i = 0; i < n; i++) {
    const k = q[KIND + i];
    const x = f[X + i];
    const y = f[Y + i];
    if (k >= STEAM) {
      // Gases drift up (cold mist down) and are carried by the liquid they are in.
      const c = cellOf(q, x, y);
      const wet = q[MASK + c] > 0 ? 1.0 : 0.0;
      const rise = f[PROP + k * 16 + 11];
      let u = (wet > 0 ? sample(grid, GU, x, y - 0.5, gw) : 0.0) + (rnd(q) - 0.5) * 22;
      if (rise > 0 && blocked(q, c + gw)) {
        // Under a ceiling: along it toward the nearest way up.
        for (let s = 1; s < 8; s++) {
          const l = !blocked(q, c - s) && !blocked(q, c - s + gw);
          const r = !blocked(q, c + s) && !blocked(q, c + s + gw);
          if (l || r) {
            if (l !== r) u += l ? -26 : 26;
            break;
          }
          if (blocked(q, c - s) || blocked(q, c + s)) break;
        }
      }
      const v = (wet > 0 ? sample(grid, GV, x - 0.5, y, gw) : 0.0) + rise * (0.7 + rnd(q) * 0.6);
      f[U + i] = f[U + i] * 0.9 + u * 0.1;
      f[V + i] = f[V + i] * 0.88 + v * 0.12;
      continue;
    }
    // The four corners' weights serve the speed now and, for its change, the speed before.
    const thin = k >= ICE ? 0.0 : Math.max(0, 0.93 - viscosity(f, k, f[T + i]) * 3);
    let gx = x | 0;
    let gy = (y - 0.5) | 0;
    let ax = x - gx;
    let ay = y - 0.5 - gy;
    let w11 = ax * ay;
    let w10 = ax - w11;
    let w01 = ay - w11;
    let w00 = 1 - ax - w01;
    let o = gy * gw + gx;
    let now = grid[GU + o] * w00 + grid[GU + o + 1] * w10 + grid[GU + o + gw] * w01 + grid[GU + o + gw + 1] * w11;
    if (thin > 0) now += thin * (f[U + i] - (grid[PU + o] * w00 + grid[PU + o + 1] * w10 + grid[PU + o + gw] * w01 + grid[PU + o + gw + 1] * w11));
    f[U + i] = now;
    gx = (x - 0.5) | 0;
    gy = y | 0;
    ax = x - 0.5 - gx;
    ay = y - gy;
    w11 = ax * ay;
    w10 = ax - w11;
    w01 = ay - w11;
    w00 = 1 - ax - w01;
    o = gy * gw + gx;
    now = grid[GV + o] * w00 + grid[GV + o + 1] * w10 + grid[GV + o + gw] * w01 + grid[GV + o + gw + 1] * w11;
    if (thin > 0) now += thin * (f[V + i] - (grid[PV + o] * w00 + grid[PV + o + 1] * w10 + grid[PV + o + gw] * w01 + grid[PV + o + gw + 1] * w11));
    f[V + i] = now;
    if (k < ICE || k >= SNOW) {
      // Drops smaller than a cell share one speed there, so light and heavy ones would stay
      // mixed for ever: each also slips past its neighbours by its own weight.
      const m = density(f, k, f[T + i]);
      const near = grid[MAS + cellOf(q, x, y)];
      const g = grainy(q, cellOf(q, x, y));
      // In slush the two hold each other up and part slowly.
      const slip = Math.max(-1, Math.min(1, (near - m) * 2.5)) * 0.16 * Math.max(0.06, 1 - 5 * g * (1 - g));
      if (slip !== 0) nudge(f, q, i, 0, (slip * f[TICK] * 60) / (1 + 3 * viscosity(f, k, f[T + i])));
    }
  }
}

// Ice, stone and the like: particles in touching cells are one stiff body, which gets the
// speed and turn its particles have together. The fluid pushed them, so the body floats.
function bodies(f: Float32Array, grid: Float32Array, q: Int32Array): void {
  const gw = q[HD + 2];
  const cells = gw * q[HD + 3];
  const n = q[HD];
  const dt = f[TICK];
  for (let c = 0; c < cells; c++) q[LAB + c] = 0;
  let any = false;
  for (let i = 0; i < n; i++) {
    q[BO + i] = -1;
    if (q[KIND + i] >= ICE && q[KIND + i] < SNOW) {
      any = true;
      q[LAB + cellOf(q, f[X + i], f[Y + i])] -= 1;
    }
  }
  if (!any) return;
  for (let c = 0; c < cells; c++) {
    if (q[LAB + c] * -2 < q[MASK + c]) q[LAB + c] = 0;
  }
  let count = 0;
  for (let c = 0; c < cells; c++) {
    if (q[LAB + c] >= 0 || count >= BODIES) continue;
    count++;
    let top = 1;
    q[STK] = c;
    q[LAB + c] = count;
    while (top > 0) {
      top--;
      const o = q[STK + top];
      for (let s = 0; s < 4; s++) {
        const p = o + (s === 0 ? 1 : s === 1 ? -1 : s === 2 ? gw : -gw);
        if (q[LAB + p] < 0) {
          q[LAB + p] = count;
          q[STK + top] = p;
          top++;
        }
      }
    }
  }
  for (let o = 0; o < count * 12; o++) grid[BODY + o] = 0;
  for (let i = 0; i < n; i++) {
    const k = q[KIND + i];
    if (k < ICE || k >= SNOW) continue;
    const b = q[LAB + cellOf(q, f[X + i], f[Y + i])] - 1;
    if (b < 0) continue;
    q[BO + i] = b;
    const o = BODY + b * 12;
    const m = f[PROP + k * 16];
    grid[o] += m;
    grid[o + 1] += m * f[X + i];
    grid[o + 2] += m * f[Y + i];
    grid[o + 3] += m * f[U + i];
    grid[o + 4] += m * f[V + i];
  }
  for (let b = 0; b < count; b++) {
    const o = BODY + b * 12;
    const m = Math.max(0.001, grid[o]);
    for (let s = 1; s < 5; s++) grid[o + s] = grid[o + s] / m;
  }
  for (let i = 0; i < n; i++) {
    if (q[BO + i] < 0) continue;
    const o = BODY + q[BO + i] * 12;
    const m = f[PROP + q[KIND + i] * 16];
    const rx = f[X + i] - grid[o + 1];
    const ry = f[Y + i] - grid[o + 2];
    grid[o + 5] += m * (rx * f[V + i] - ry * f[U + i]);
    grid[o + 6] += m * (rx * rx + ry * ry + 0.1);
  }
  for (let b = 0; b < count; b++) {
    const o = BODY + b * 12;
    grid[o + 5] = Math.max(-9, Math.min(9, (grid[o + 5] / Math.max(0.001, grid[o + 6])) * 0.995));
  }
  // Against the walls: where the body would enter one, a push at the middle of the contact.
  for (let it = 0; it < 4; it++) {
    for (let b = 0; b < count; b++) {
      for (let s = 7; s < 12; s++) grid[BODY + b * 12 + s] = 0;
    }
    for (let i = 0; i < n; i++) {
      if (q[BO + i] < 0) continue;
      const o = BODY + q[BO + i] * 12;
      const x = f[X + i];
      const y = f[Y + i];
      const rx = x - grid[o + 1];
      const ry = y - grid[o + 2];
      const u = grid[o + 3] - grid[o + 5] * ry;
      const v = grid[o + 4] + grid[o + 5] * rx;
      const px = x + Math.max(-0.9, Math.min(0.9, u * dt * 1.5));
      const py = y + Math.max(-0.9, Math.min(0.9, v * dt * 1.5));
      const c = cellOf(q, px, py);
      if (!blocked(q, c)) continue;
      const here = cellOf(q, x, y);
      let nx = 0.0;
      let ny = 0.0;
      if (blocked(q, cellOf(q, px, y))) nx = u > 0 ? -1 : 1;
      if (blocked(q, cellOf(q, x, py))) ny = v > 0 ? -1 : 1;
      if (nx === 0.0 && ny === 0.0 && c !== here) ny = v > 0 ? -1 : 1;
      if (u * nx + v * ny >= 0) continue;
      grid[o + 7] += 1;
      grid[o + 8] += rx;
      grid[o + 9] += ry;
      grid[o + 10] += nx;
      grid[o + 11] += ny;
    }
    for (let b = 0; b < count; b++) {
      const o = BODY + b * 12;
      const k = grid[o + 7];
      if (k === 0) continue;
      const len = Math.hypot(grid[o + 10], grid[o + 11]);
      if (len < 0.001) continue;
      const nx = grid[o + 10] / len;
      const ny = grid[o + 11] / len;
      const rx = grid[o + 8] / k;
      const ry = grid[o + 9] / k;
      const m = Math.max(0.001, grid[o]);
      const inertia = Math.max(0.001, grid[o + 6]);
      const u = grid[o + 3] - grid[o + 5] * ry;
      const v = grid[o + 4] + grid[o + 5] * rx;
      const vn = u * nx + v * ny;
      if (vn >= 0) continue;
      const rn = rx * ny - ry * nx;
      const jn = -vn / (1 / m + (rn * rn) / inertia);
      const tx = -ny;
      const ty = nx;
      const rt = rx * ty - ry * tx;
      const want = -(u * tx + v * ty) / (1 / m + (rt * rt) / inertia);
      const jt = Math.max(-0.5 * jn, Math.min(0.5 * jn, want));
      grid[o + 3] += (jn * nx + jt * tx) / m;
      grid[o + 4] += (jn * ny + jt * ty) / m;
      grid[o + 5] += (jn * rn + jt * rt) / inertia;
    }
  }
  for (let i = 0; i < n; i++) {
    if (q[BO + i] < 0) continue;
    const o = BODY + q[BO + i] * 12;
    const rx = f[X + i] - grid[o + 1];
    const ry = f[Y + i] - grid[o + 2];
    // The speed that carries the particle along its arc, so that turning does not stretch it.
    const a = grid[o + 5] * dt;
    const s = Math.sin(a) / dt;
    const c = (Math.cos(a) - 1) / dt;
    f[U + i] = grid[o + 3] + c * rx - s * ry;
    f[V + i] = grid[o + 4] + s * rx + c * ry;
  }
}

/** Whether grains can stand on a cell: a wall, a brick, or a cell full of grains. */
function firm(q: Int32Array, c: i32): boolean {
  return blocked(q, c) || q[LAB + c] > 0 || (q[MASK + c] > 2 && q[GRAINS + c] * 1.6 >= q[MASK + c]);
}

function open(q: Int32Array, c: i32): boolean {
  return !blocked(q, c) && q[LAB + c] <= 0 && q[GRAINS + c] < 2;
}

// Powder: a grain with firm ground under it rests, or rolls where the pile is too steep. It is
// what tells sand from water, since the pressure alone would let a pile run flat.
function grains(f: Float32Array, q: Int32Array): void {
  const gw = q[HD + 2];
  const n = q[HD];
  for (let i = 0; i < n; i++) {
    const k = q[KIND + i];
    if (k < SNOW || k >= STEAM) continue;
    const y = f[Y + i];
    const c = cellOf(q, f[X + i], y);
    if (q[GRAINS + c] * 1.6 < q[MASK + c]) continue; // slush flows
    if (Math.abs(f[U + i]) + Math.abs(f[V + i]) > 60) continue;
    if (Math.abs(q[WX + c]) + Math.abs(q[WY + c]) > 150) continue; // blown about
    const under = c - gw;
    if (!firm(q, under)) continue;
    if (q[MASK + c] < 3 && y - (y | 0) > 0.45) continue; // not down yet
    const l = open(q, c - 1) && (open(q, under - 1) || (open(q, c - 2) && open(q, under - 2) && rnd(q) < 0.3));
    const r = open(q, c + 1) && (open(q, under + 1) || (open(q, c + 2) && open(q, under + 2) && rnd(q) < 0.3));
    if (l || r) {
      const side = l && r ? (rnd(q) < 0.5 ? -1.0 : 1.0) : l ? -1.0 : 1.0;
      f[U + i] = side * (12 + rnd(q) * 14);
      f[V + i] = Math.max(-14, Math.min(0, f[V + i]));
    } else {
      f[U + i] = 0;
      f[V + i] = 0;
      q[BO + i] = ASLEEP;
    }
  }
}

// Heat, every other tick: gathered per cell, passed between neighbours (walls and air too), given back.
function conduct(f: Float32Array, grid: Float32Array, q: Int32Array): void {
  const gw = q[HD + 2];
  const cells = gw * q[HD + 3];
  const n = q[HD];
  // GU: heat; HC: how much heat a degree takes; PU: how well the cell conducts.
  for (let c = 0; c < cells; c++) {
    grid[GU + c] = 0;
    grid[HC + c] = 0;
    grid[PU + c] = 0;
  }
  for (let i = 0; i < n; i++) {
    const c = cellOf(q, f[X + i], f[Y + i]);
    const o = PROP + q[KIND + i] * 16;
    grid[HC + c] += f[o + 3];
    grid[GU + c] += f[o + 3] * f[T + i];
    grid[PU + c] += f[o + 4];
  }
  for (let c = 0; c < cells; c++) {
    const w = q[WA + c];
    if (w > 0 && w < DRAIN) {
      grid[HC + c] = 3;
      grid[PU + c] = w === METAL ? 1.5 : w === HOT || w === COLD ? 0.6 : 0.12;
    } else {
      // Air: a little heat of its own.
      grid[GU + c] += 0.12 * f[TG + c];
      grid[HC + c] += 0.12;
      grid[PU + c] += 0.015;
      f[TG + c] = grid[GU + c] / grid[HC + c];
    }
    grid[PV + c] = f[TG + c];
  }
  for (let c = gw; c < cells; c++) {
    pass(f, grid, q, c, c - 1);
    pass(f, grid, q, c, c - gw);
  }
  for (let c = 0; c < cells; c++) {
    const w = q[WA + c];
    if (w === HOT || w === COLD) {
      grid[PV + c] = f[TG + c]; // burners and chillers keep theirs
    } else if (w > 0 && w < DRAIN) {
      grid[PV + c] += (20 - grid[PV + c]) * (w === METAL ? 0.001 : 0.006);
    } else if (q[MASK + c] === 0) {
      grid[PV + c] += (20 - grid[PV + c]) * 0.024;
      // Warm air rises.
      if (c > gw && f[TG + c - gw] > f[TG + c] && !blocked(q, c - gw)) grid[PV + c] += (f[TG + c - gw] - f[TG + c]) * 0.4;
    }
  }
  for (let i = 0; i < n; i++) {
    const c = cellOf(q, f[X + i], f[Y + i]);
    const t = f[T + i] + grid[PV + c] - f[TG + c];
    f[T + i] = t + (grid[PV + c] - t) * 0.28;
  }
  for (let c = 0; c < cells; c++) f[TG + c] = grid[PV + c];
}

function pass(f: Float32Array, grid: Float32Array, q: Int32Array, a: i32, b: i32): void {
  const d = f[TG + a] - f[TG + b];
  if (d < 0.05 && d > -0.05) return;
  const ka = grid[PU + a];
  const kb = grid[PU + b];
  const flow = (d * 4 * ka * kb) / (ka + kb + 0.000001);
  // Never more than the smaller side can take in one tick.
  const most = 0.2 * Math.abs(d) * Math.min(grid[HC + a], grid[HC + b]);
  const h = Math.max(-most, Math.min(most, flow));
  grid[PV + a] -= h / grid[HC + a];
  grid[PV + b] += h / grid[HC + b];
}

/** The step from a cell to the next: 0 up, 1 right, 2 down, 3 left. */
function ahead(way: i32, gw: i32): i32 {
  return way === 0 ? gw : way === 1 ? 1 : way === 2 ? -gw : -1;
}

// The wind of the fans: straight on up to the next wall, far through air and less far through
// what fills a cell.
function wind(q: Int32Array): void {
  const gw = q[HD + 2];
  const cells = gw * q[HD + 3];
  for (let c = 0; c < cells; c++) {
    q[WX + c] = 0;
    q[WY + c] = 0;
  }
  for (let c = 0; c < cells; c++) {
    const way = q[WA + c] - FAN;
    if (way < 0 || way > 3) continue;
    const turned = (q[AIM + c] > 0 ? q[AIM + c] - 1 : way * 90) * 0.017453292519943295;
    const dx = Math.sin(turned);
    const dy = Math.cos(turned);
    let x = (c % gw) + 0.5;
    let y = ((c / gw) | 0) + 0.5;
    let force = 1000.0;
    while (force > 120) {
      x += dx;
      y += dy;
      const o = cellOf(q, x, y);
      if (q[WA + o] >= FAN && q[WA + o] < DRAIN) continue; // out of the fan itself
      if (blocked(q, o)) break;
      if (Math.abs(q[WX + o]) < Math.abs(dx * force)) q[WX + o] = (dx * force) | 0;
      if (Math.abs(q[WY + o]) < Math.abs(dy * force)) q[WY + o] = (dy * force) | 0;
      force *= 0.975 - 0.09 * Math.min(1, (q[MASK + o] - q[GRAINS + o] * 0.7) * 0.25);
    }
  }
}

// Wind pushes what it meets, light things most, and lifts powder off its pile.
function fans(f: Float32Array, q: Int32Array): void {
  wind(q);
  const gw = q[HD + 2];
  const cells = gw * q[HD + 3];
  const by = 0.013 * f[TICK] * 60;
  for (let c = 0; c < cells; c++) {
    if (q[WX + c] === 0 && q[WY + c] === 0) continue;
    const x = q[WX + c] * by;
    const y = q[WY + c] * by;
    // Under the surface a fan stirs: any faster than this and the whirl throws itself hollow.
    const most = q[MASK + c] > 2 && q[MASK + c + gw] > 2 ? 42.0 : 150.0;
    for (let m = q[START + c]; m < q[START + c + 1]; m++) {
      const i = q[SORT + m];
      const k = q[KIND + i];
      if (q[BO + i] === ASLEEP) q[BO + i] = -1;
      const loose = k >= SNOW && k < STEAM;
      // Weight counts for little (its fourth root), so that the wind still lifts sand and lava.
      const ease = 1 / Math.sqrt(Math.sqrt(Math.max(0.5, f[PROP + k * 16])));
      const lift = loose ? Math.abs(x) * rnd(q) * 1.6 : 0.0;
      if (x > 0 && f[U + i] < most) f[U + i] = Math.min(most, f[U + i] + x * ease);
      if (x < 0 && f[U + i] > -most) f[U + i] = Math.max(-most, f[U + i] + x * ease);
      if (y + lift > 0) f[V + i] = Math.min(150, f[V + i] + (y + lift) * ease);
      else if (y < 0 && f[V + i] > -most) f[V + i] = Math.max(-most, f[V + i] + y * ease);
    }
  }
}

/** One particle, by chance, of this cell or one beside it, or -1. */
function beside(q: Int32Array, c: i32, gw: i32): i32 {
  const s = (rnd(q) * 5) | 0;
  const o = c + (s === 0 ? 1 : s === 1 ? -1 : s === 2 ? gw : s === 3 ? -gw : 0);
  const a = q[START + o];
  const m = q[START + o + 1] - a;
  return m > 0 ? q[SORT + a + ((rnd(q) * m) | 0)] : -1;
}

/** Notes a blast for the next tick. Only a few push the tank about; the rest burn with them. */
function blast(q: Int32Array, c: i32): void {
  const b = q[HD + 4];
  if (b >= 6) return;
  q[HD + 4] = b + 1;
  q[HD + 8 + b] = c;
}

/** Makes a particle another kind, at `t` degrees. */
function turn(f: Float32Array, q: Int32Array, i: i32, k: i32, t: number): void {
  q[KIND + i] = k;
  f[A + i] = 0;
  f[T + i] = t;
}

/** A puff of foam from a drop that turns to it: five times its size, and it lifts what is above. */
function froth(f: Float32Array, q: Int32Array, i: i32, c: i32, t: number): void {
  const x = f[X + i];
  const y = f[Y + i];
  turn(f, q, i, FOAM, t);
  for (let m = 0; m < 4; m++) {
    if (q[HD] < P - 2500) emit(f, q, FOAM, x + rnd(q) * 0.2, y, (rnd(q) - 0.5) * 30, 30, t);
  }
  f[SRC + c] = Math.min(40, f[SRC + c] + 14);
}

/** What a flame lights, by chance: each fuel catches in its own way. Returns whether it did. */
function light(f: Float32Array, q: Int32Array, p: i32, c: i32): boolean {
  const k = q[KIND + p];
  const r = rnd(q);
  if (k === OIL || k === COAL || k === NITRO || k === GUNPOWDER || k === SODIUM) {
    if (r > (k === OIL ? 0.15 : 0.8)) return false;
    f[T + p] = Math.max(f[T + p], k === COAL ? 650 : 450);
  } else if (k === MAGNESIUM || k === THERMITE) {
    if (r > 0.3) return false;
    f[T + p] = Math.max(f[T + p], 1000);
  } else if (k === ALCOHOL) {
    if (r > 0.3 || f[A + p] < 0) return false;
    f[A + p] = -3; // seconds it will burn
  } else if (k === HYDROGEN || k === SPIRIT) {
    // Hydrogen burns to water.
    turn(f, q, p, k === HYDROGEN && r < 0.35 ? STEAM : FIRE, k === SPIRIT ? 900 : 1300);
    if (k === HYDROGEN) f[SRC + c] = Math.min(40, f[SRC + c] + 12);
  } else {
    return false;
  }
  return true;
}

/** Puts out what burns there: a flame, or fuel that is hot enough to. Returns whether it did. */
function smother(f: Float32Array, q: Int32Array, p: i32): boolean {
  if (p < 0) return false;
  const k = q[KIND + p];
  if (k === FIRE) q[KIND + p] = 0;
  else if ((k === OIL || k === COAL) && f[T + p] > 200) f[T + p] = 60;
  else if (k === ALCOHOL && f[A + p] < 0) f[A + p] = 0;
  else return false;
  return true;
}

// Fuses: a lit one lights the next, throws sparks and is gone.
function burnFuses(f: Float32Array, q: Int32Array): number {
  const gw = q[HD + 2];
  const cells = gw * q[HD + 3];
  let lit = 0;
  for (let c = gw; c < cells - gw; c++) {
    const w = q[WA + c];
    if (w === FUSE && f[TG + c] > 170) {
      q[WA + c] = LIT;
    } else if (w === LIT) {
      lit++;
      f[TG + c] = 700;
      const o = c + (((rnd(q) * 3) | 0) - 1) * gw + ((rnd(q) * 3) | 0) - 1;
      if (q[WA + o] === FUSE && rnd(q) < 0.6) q[WA + o] = LIT;
      else if (!blocked(q, o) && rnd(q) < 0.25) emit(f, q, FIRE, (o % gw) + 0.5, ((o / gw) | 0) + 0.5, 0, 10, 1000);
      if (rnd(q) < 0.035) {
        // The last of it always hands the fire on, or a thin fuse could go out halfway.
        q[WA + c] = 0;
        for (let j = -1; j < 2; j++) {
          for (let m = -1; m < 2; m++) {
            if (q[WA + c + j * gw + m] === FUSE) q[WA + c + j * gw + m] = LIT;
          }
        }
      }
    }
  }
  return lit;
}

// What heat and neighbours do to each particle. Returns packed counts of what happened:
// boiled + 1000 * burning + 1000000 * blasts.
function react(f: Float32Array, q: Int32Array): number {
  const gw = q[HD + 2];
  const n = q[HD];
  let boiled = 0;
  let burning = burnFuses(f, q);
  let blasts = 0;
  for (let i = 0; i < n; i++) {
    const k = q[KIND + i];
    const x = f[X + i];
    const y = f[Y + i];
    const c = cellOf(q, x, y);
    const o = PROP + k * 16;
    const t = f[T + i];
    if (q[WA + c] === DRAIN) {
      q[KIND + i] = 0;
      continue;
    }
    if (k === ALCOHOL && f[A + i] < 0) {
      // It burns at the top of the pool, too cool to boil what is under it.
      const up = c + gw;
      if (q[MASK + up] < 2 && !blocked(q, up)) {
        burning++;
        f[A + i] += DT * (0.5 + rnd(q));
        if (f[A + i] >= 0) q[KIND + i] = 0;
        if (rnd(q) < 0.05) emit(f, q, FIRE, x, y + 0.6, f[U + i], 18, 900);
        const p = beside(q, c, gw);
        if (p >= 0 && rnd(q) < 0.12) light(f, q, p, c);
      } else if (rnd(q) < 0.02) {
        f[A + i] = 0;
      }
      continue;
    }
    // Changes of state: the heat past the limit is stored until there is enough of it.
    if (t < f[o + 5]) {
      f[A + i] += t - f[o + 5];
      f[T + i] = f[o + 5];
      if (f[A + i] < -f[o + 7]) {
        q[KIND + i] = f[o + 6] | 0;
        f[A + i] = 0;
      }
      continue;
    }
    if (t > f[o + 8]) {
      f[A + i] += t - f[o + 8];
      f[T + i] = f[o + 8];
      if (f[A + i] > f[o + 10]) {
        const to = f[o + 9] | 0;
        q[KIND + i] = to;
        f[A + i] = 0;
        if (k === BRINE && rnd(q) < 0.35) {
          q[KIND + i] = SALT; // what the water leaves behind
        } else if ((k === DRYICE || k === DRYSNOW) && rnd(q) < 0.4) {
          turn(f, q, i, MIST, -60);
        } else if (to >= STEAM) {
          boiled++;
          f[T + i] = f[T + i] + 12;
          f[V + i] += 20;
          f[SRC + c] = Math.min(40, f[SRC + c] + 5);
        }
      }
      continue;
    }
    const life = f[o + 12];
    if (life > 0) {
      f[A + i] += DT * (0.6 + rnd(q) * 0.8);
      if (f[A + i] > life) {
        if (k === FIRE && rnd(q) < 0.2) {
          turn(f, q, i, SMOKE, 160);
        } else if (k === FOAM && rnd(q) < 0.2) {
          turn(f, q, i, WATER, t);
        } else {
          q[KIND + i] = 0;
        }
        continue;
      }
      if (k === FIRE) {
        if (q[MASK + c] > 2 && rnd(q) < 0.2) q[KIND + i] = 0; // smothered
        // A flame is too thin to warm a cell of matter, but one grain or drop it can light.
        const p = beside(q, c, gw);
        if (p >= 0 && q[KIND + p] === CO2) q[KIND + i] = 0;
        else if (p >= 0 && light(f, q, p, c)) burning++;
        const o2 = c + (rnd(q) < 0.5 ? 1 : gw) * (rnd(q) < 0.5 ? 1 : -1);
        if (q[WA + o2] === FUSE && rnd(q) < 0.3) q[WA + o2] = LIT;
      } else if (k === CO2) {
        smother(f, q, beside(q, c, gw)); // it takes the air from what burns
      } else if (k === FOAM && t > 90) {
        f[A + i] += 0.05;
      } else if (k === HYDROGEN && t > 420) {
        light(f, q, i, c);
      }
      continue;
    }
    if (k === OIL && t > 210) {
      const up = c + gw;
      if (q[MASK + up] < 2 && !blocked(q, up)) {
        burning++;
        f[A + i] += DT * (0.5 + rnd(q));
        f[T + i] = Math.max(t, 420);
        if (rnd(q) < 0.1) emit(f, q, FIRE, x, y + 0.6, f[U + i], 18, 1000);
        if (f[A + i] > 4) q[KIND + i] = rnd(q) < 0.5 ? SMOKE : 0;
      }
    } else if (k === NITRO && t > 110) {
      blasts++;
      q[KIND + i] = FIRE;
      f[T + i] = 1500;
      f[A + i] = 0;
      f[SRC + c] = 60;
      if (rnd(q) < 0.25) blast(q, c);
    } else if (k === GUNPOWDER && t > 190) {
      blasts++;
      q[KIND + i] = FIRE;
      f[T + i] = 1300;
      f[A + i] = 0;
      f[SRC + c] = Math.min(40, f[SRC + c] + 14);
      if (rnd(q) < 0.05) blast(q, c);
    } else if (k === COAL && t > 270) {
      const s = (rnd(q) * 4) | 0;
      const air = c + (s === 0 ? 1 : s === 1 ? -1 : s === 2 ? gw : -gw);
      if (q[MASK + air] < 2 && !blocked(q, air)) {
        burning++;
        f[A + i] += DT * (0.5 + rnd(q));
        f[T + i] = Math.min(950, t + 45);
        if (rnd(q) < 0.05) emit(f, q, FIRE, x, y + 0.6, 0, 16, 1000);
        if (f[A + i] > 5) q[KIND + i] = SMOKE;
      }
    } else if (k === THERMITE && t > 650) {
      // It carries its own air, so nothing stops it, and what is left is molten iron.
      burning++;
      f[T + i] = Math.max(t, 1500);
      if (rnd(q) < 0.08) {
        turn(f, q, i, rnd(q) < 0.7 ? IRONMELT : FIRE, 2300);
        if (rnd(q) < 0.3) emit(f, q, FIRE, x, y + 0.6, (rnd(q) - 0.5) * 90, 60, 1200);
      }
    } else if (k === MAGNESIUM && t > 450) {
      // Too hot for water to put out: it tears the water apart instead.
      burning++;
      f[A + i] += DT * (0.5 + rnd(q));
      f[T + i] = 1700;
      const p = beside(q, c, gw);
      if (p >= 0 && q[KIND + p] === WATER && rnd(q) < 0.05) turn(f, q, p, HYDROGEN, 90);
      else if (p >= 0) light(f, q, p, c);
      if (rnd(q) < 0.06) emit(f, q, FIRE, x, y + 0.6, (rnd(q) - 0.5) * 40, 30, 1200);
      if (f[A + i] > 3) q[KIND + i] = rnd(q) < 0.6 ? SMOKE : 0;
    } else if (k === SODA) {
      // On a fire it falls apart to CO2, which takes up the heat.
      let hit = false;
      for (let m = 0; m < 3; m++) hit = smother(f, q, beside(q, c, gw)) || hit;
      if (hit && rnd(q) < 0.3) {
        turn(f, q, i, CO2, 40);
        for (let m = 0; m < 2; m++) {
          if (q[HD] < P - 2500) emit(f, q, CO2, x + rnd(q) * 0.2, y + 0.3, (rnd(q) - 0.5) * 40, 10, 40);
        }
      }
    } else if (k === SPIRIT && t > 420) {
      light(f, q, i, c);
    } else if (k === CEMENT || k === IRON || k === FILINGS || k === GLASS) {
      const p = beside(q, c, gw);
      const kp = p >= 0 ? q[KIND + p] : 0;
      if (kp !== WATER && kp !== BRINE) continue;
      if (k === CEMENT) {
        // Wet cement drinks the water and sets.
        if (rnd(q) < 0.012) {
          turn(f, q, i, STONE, t + 8);
          if (rnd(q) < 0.4) q[KIND + p] = 0;
        }
      } else if (k === GLASS) {
        if (t > 250 && rnd(q) < 0.1) q[KIND + i] = SHARDS; // cooled too fast
      } else if (rnd(q) < (kp === BRINE ? 0.004 : 0.001) * (k === IRON ? 1 : 2)) {
        turn(f, q, i, RUST, t);
      }
    } else if (k === VINEGAR || k === PEROXIDE) {
      const p = beside(q, c, gw);
      const kp = p >= 0 ? q[KIND + p] : 0;
      if (k === PEROXIDE) {
        // Rust and coal set it off, and so does its own heat.
        if (((kp === RUST || kp === COAL) && rnd(q) < 0.2) || (t > 60 && rnd(q) < 0.02)) froth(f, q, i, c, 96);
      } else if (kp === SODA && rnd(q) < 0.25) {
        turn(f, q, p, rnd(q) < 0.5 ? CO2 : FOAM, 15);
        froth(f, q, i, c, 15);
      } else if (kp === RUST && rnd(q) < 0.02) {
        q[KIND + p] = 0;
      } else if (kp === MAGNESIUM && rnd(q) < 0.02) {
        turn(f, q, p, HYDROGEN, t);
      }
    } else if (k === SODIUM || k === SALT) {
      const p = beside(q, c, gw);
      const kp = p >= 0 ? q[KIND + p] : 0;
      const wet = kp === WATER || kp === BRINE || kp === ACID;
      if (k === SODIUM && wet && rnd(q) < 0.12) {
        blasts++;
        q[KIND + i] = FIRE;
        f[T + i] = 1100;
        f[A + i] = 0;
        q[KIND + p] = STEAM;
        f[A + p] = 0;
        f[T + p] = 130;
        f[SRC + c] = Math.min(40, f[SRC + c] + 12);
        if (rnd(q) < 0.12) blast(q, c);
      } else if (k === SODIUM && t > 250) {
        burning++;
        q[KIND + i] = FIRE;
        f[T + i] = 1000;
        f[A + i] = 0;
      } else if (k === SALT && (kp === WATER || kp === ICE || kp === SNOW) && rnd(q) < (kp === WATER ? 0.03 : 0.06)) {
        // Salt goes into water, and melts ice, which gets colder by it.
        if (kp !== WATER) f[T + p] = Math.min(f[T + p], -4);
        q[KIND + p] = BRINE;
        f[A + p] = 0;
        f[A + i] += 1;
        if (f[A + i] > 2.5) q[KIND + i] = 0;
      }
    } else if (k === ACID) {
      const s = (rnd(q) * 4) | 0;
      const o2 = c + (s === 0 ? 1 : s === 1 ? -1 : s === 2 ? gw : -gw);
      if (q[WA + o2] >= WALL && rnd(q) < 0.02) {
        if (q[WA + o2] !== NOZZLE) q[WA + o2] = 0;
        f[TG + o2] = 20;
        f[A + i] += 5;
      } else {
        const p = beside(q, c, gw);
        if (p >= 0) {
          const kp = q[KIND + p];
          // Powder has more of itself to bite on.
          const loose = kp >= GRIT;
          const metal = kp === IRON || kp === FILINGS || kp === MAGNESIUM;
          const bites = (kp >= STONE && kp <= HARDMERC) || (kp >= GRIT && kp <= FROST) || kp === HONEY || kp === RUST || kp === CEMENT;
          if (kp === SODA && rnd(q) < 0.25) {
            // The one eats the other up: salt water is left.
            turn(f, q, p, rnd(q) < 0.5 ? CO2 : FOAM, 25);
            if (rnd(q) < 0.5) froth(f, q, i, c, 25);
            else turn(f, q, i, BRINE, t);
            continue;
          }
          if ((metal || bites) && rnd(q) < (loose ? 0.12 : 0.06)) {
            turn(f, q, p, metal ? HYDROGEN : FIZZ, t);
            f[A + i] += 7;
            f[T + i] = f[T + i] + 12;
          }
        }
      }
      if (f[A + i] > 20) {
        q[KIND + i] = FIZZ;
        f[A + i] = 0;
      }
    } else if (f[A + i] !== 0) {
      f[A + i] = f[A + i] * 0.98;
    }
  }
  return Math.min(499, boiled) + 1000 * Math.min(499, burning) + 1000000 * Math.min(49, blasts);
}

function explode(f: Float32Array, q: Int32Array): void {
  const count = q[HD + 4];
  q[HD + 4] = 0;
  const gw = q[HD + 2];
  const gh = q[HD + 3];
  const n = q[HD];
  for (let b = 0; b < count; b++) {
    const c = q[HD + 8 + b];
    const cx = (c % gw) + 0.5;
    const cy = ((c / gw) | 0) + 0.5;
    for (let i = 0; i < n; i++) {
      const dx = f[X + i] - cx;
      const dy = f[Y + i] - cy;
      const d2 = dx * dx + dy * dy;
      if (d2 > 200) continue;
      const k = 260 / (6 + d2);
      if (q[BO + i] === ASLEEP) q[BO + i] = -1;
      f[U + i] = Math.max(-240, Math.min(240, f[U + i] + dx * k));
      f[V + i] = Math.max(-240, Math.min(240, f[V + i] + dy * k));
    }
    for (let j = -3; j < 4; j++) {
      for (let i = -3; i < 4; i++) {
        const x = cx + i;
        const y = cy + j;
        if (x < 1 || y < 1 || x >= gw - 1 || y >= gh - 1 || i * i + j * j > 10) continue;
        const o = cellOf(q, x, y);
        if (q[WA + o] === WALL && rnd(q) < 0.3) q[WA + o] = 0;
      }
    }
  }
}

/** What is under (lx, ly), times 1e8: kind * 10000 + degrees + 300; plus 1e15 when the tank holds no more. */
function seen(f: Float32Array, q: Int32Array, lx: number, ly: number): number {
  let out = 0.0;
  if (lx >= 0) {
    const c = cellOf(q, lx, ly);
    let see = q[WA + c] > 0 ? 70 + q[WA + c] : 0;
    if (see === 0) {
      const s = q[START + c];
      if (s < q[START + c + 1]) see = q[KIND + q[SORT + s]];
    }
    out = 100000000 * (see * 10000 + Math.floor(Math.max(-299, Math.min(2000, f[TG + c]))) + 300);
  }
  if (q[HD] > P - 700) out += 1000000000000000;
  return out;
}

// Stirring while time stands still. Nothing flows, so the finger moves matter itself: along with
// it in the middle and back around both sides, which leaves everywhere as full as it was.
function churn(f: Float32Array, q: Int32Array, x: number, y: number, dx: number, dy: number, r: number): void {
  const far = Math.sqrt(dx * dx + dy * dy);
  if (far < 0.05) return;
  const reach = (r + 2) * 1.5;
  const steps = Math.min(120, Math.ceil(far)) | 0;
  const sx = dx / steps;
  const sy = dy / steps;
  for (let s = 1; s <= steps; s++) {
    const cx = x - dx + sx * s;
    const cy = y - dy + sy * s;
    for (let i = 0, n = q[HD]; i < n; i++) {
      const ex = f[X + i] - cx;
      const ey = f[Y + i] - cy;
      const near = 1 - (ex * ex + ey * ey) / (reach * reach);
      if (near <= 0) continue;
      const k = q[KIND + i];
      if (k >= ICE && k < SNOW) {
        // Bricks stay whole until they are crushed.
        if (rnd(q) >= near * near * 0.2) continue;
        q[KIND + i] = k + CRUSH;
      }
      q[BO + i] = -1;
      const back = ((sx * ey - sy * ex) * -4 * near) / (reach * reach);
      const u = sx * near * near + back * ey;
      const v = sy * near * near - back * ex;
      move(f, q, i, u + (rnd(q) - 0.5) * near * 0.3, v + (rnd(q) - 0.5) * near * 0.3);
    }
    if ((s & 1) === 0 || s === steps) {
      sortCells(f, q);
      pushApart(f, q, cx, cy, reach + 1);
    }
  }
}

// The brush while time stands still: what it places or takes away is there at once, and starts
// to move and react with the next step(). Arguments and what it returns are as in step().
export function place(
  f: Float32Array, q: Int32Array, tool: i32, kind: i32, x: number, y: number, dx: number, dy: number, r: number,
  first: boolean, lx: number, ly: number,
): number {
  if (tool >= 0) {
    sortCells(f, q);
    // Nothing spreads out now, so gases fill a cell too: a held finger would use up the tank.
    for (let c = 0, cells = q[HD + 2] * q[HD + 3]; c < cells; c++) q[MASK + c] = q[START + c + 1] - q[START + c];
    if (tool === 3) churn(f, q, x, y, dx, dy, r);
    else brush(f, q, tool, kind, x, y, dx, dy, r, first);
    // What a new wall covers is gone, as in a step.
    for (let i = 0, n = q[HD]; i < n; i++) {
      if (blocked(q, cellOf(q, f[X + i], f[Y + i]))) q[KIND + i] = 0;
    }
    compact(f, q);
    sortCells(f, q);
    wind(q);
  }
  return seen(f, q, lx, ly);
}

// One tick. `tool` is -1 when nothing touches the tank; x, y, dx, dy are in cells. `pace` is 1,
// or 2 for a step as long as two ticks, which costs little more than one: what goes by chance
// or by the tick is then done twice. Returns what react() counted, plus what seen() says of (lx, ly).
export function step(
  f: Float32Array, q: Int32Array, grid: Float32Array, pace: i32, tool: i32, kind: i32, x: number, y: number, dx: number, dy: number, r: number,
  first: boolean, lx: number, ly: number,
): number {
  const dt = DT * pace;
  f[TICK] = dt;
  for (let turn = 0; turn < pace; turn++) {
    if (tool >= 0) brush(f, q, tool, kind, x, y, dx / pace, dy / pace, r, first && turn === 0);
    for (let k = 0; k < 8; k++) {
      const o = TAPS + k * 4;
      if (q[o] === 0 || q[HD] > P - 600) continue;
      const c = q[o + 2] * q[HD + 2] + q[o + 1];
      if (q[WA + c] !== NOZZLE) {
        q[o] = 0;
        continue;
      }
      for (let m = 0; m < 2; m++) {
        if (q[MASK + c] < 5) emit(f, q, q[o], q[o + 1] + rnd(q), q[o + 2] + rnd(q) * 0.6 - turn * 0.3, 0, -16, pourHeat(q[o]));
      }
    }
  }
  explode(f, q);
  compact(f, q);
  for (let i = 0, n = q[HD]; i < n; i++) {
    // A wall drawn over a fluid takes its place.
    if (blocked(q, cellOf(q, f[X + i], f[Y + i]))) {
      q[KIND + i] = 0;
      continue;
    }
    if (q[BO + i] === ASLEEP) continue;
    const v = q[KIND + i] < STEAM ? Math.max(-260, f[V + i] - GRAVITY * dt) : f[V + i];
    if (q[BO + i] >= 0) {
      // A brick moves by the speed its walls allowed; its weight counts from the next solve, or
      // each step would press a standing one a little flatter.
      move(f, q, i, f[U + i] * dt, f[V + i] * dt);
      f[V + i] = v;
    } else {
      f[V + i] = v;
      move(f, q, i, f[U + i] * dt, v * dt);
    }
  }
  compact(f, q);
  sortCells(f, q);
  // Keeping the particles spread and passing heat on take turns, for half of the cost.
  q[HD + 6] = 1 - q[HD + 6];
  if (q[HD + 6] === 1 || pace > 1) {
    pushApart(f, q, 0, 0, 1000);
    sortCells(f, q);
  }
  fans(f, q);
  if (toGrid(f, grid, q)) thicken(grid, q);
  project(f, grid, q);
  fromGrid(f, grid, q);
  bodies(f, grid, q);
  grains(f, q);
  if (q[HD + 6] === 0 || pace > 1) conduct(f, grid, q);
  let out = react(f, q);
  if (pace > 1) out += react(f, q);
  return out + seen(f, q, lx, ly);
}

// Pictures of the tank for the shader. TL is the most picture elements (2 by 2 to a cell).
const TL = 32000;

function pack(r: number, g: number, b: number, a: number): i32 {
  return byte(r) | (byte(g) << 8) | (byte(b) << 16) | (byte(a) << 24);
}

function byte(v: number): i32 {
  return (Math.max(0, Math.min(1, v)) * 255 + 0.5) | 0;
}

/** A temperature as 0 to 1, finest where water lives: 0 at -200, 0.25 at 0, 0.55 at 100, 1 at 1500. */
function warmth(t: number): number {
  if (t < 0) return Math.max(0, 0.25 + t * 0.00125);
  if (t < 100) return 0.25 + t * 0.003;
  return Math.min(1, 0.55 + 0.45 * Math.sqrt((t - 100) / 1400));
}

// Draws into `img`: the colour of matter and how much there is; warmth, stiffness, foam and
// glow; the colour of gas and how much; and, one element to a cell, the walls over the light. `a`, `b` and
// `c` come in as zeros and are only scratch: sums per element, three to each array. The colour of
// matter is drawn every tick, the rest every other one, which the eye does not see. `heat` is
// the heat view, the only one that needs the warmth of empty places.
export function paint(
  img: Int32Array, a: Float32Array, b: Float32Array, c: Float32Array, f: Float32Array, q: Int32Array, tick: i32, heat: boolean,
): void {
  const gw = q[HD + 2];
  const gh = q[HD + 3];
  const tw = gw * 2;
  const th = gh * 2;
  const n = q[HD];
  const all = (tick & 1) === 0;
  for (let i = 0; i < n; i++) {
    const k = q[KIND + i];
    if (k === 0 || (!all && k >= STEAM)) continue;
    const x = f[X + i] * 2;
    const y = th - f[Y + i] * 2;
    const ix = x | 0;
    const iy = y | 0;
    if (ix < 1 || iy < 1 || ix > tw - 2 || iy > th - 2) continue;
    const dx = x - ix - 0.5;
    const dy = y - iy - 0.5;
    // The nine weights: a soft dot one and a half elements wide.
    const x0 = 0.5 * (0.5 - dx) * (0.5 - dx);
    const x1 = 0.75 - dx * dx;
    const x2 = 0.5 * (0.5 + dx) * (0.5 + dx);
    const top = (iy - 1) * tw + ix;
    if (k >= STEAM) {
      // Gases thin out as they age.
      const life = f[PROP + k * 16 + 12];
      const left = life > 0 ? Math.max(0, 1 - f[A + i] / life) : 1.0;
      const pale = k === SMOKE ? 0.0 : k === FIRE ? 0.3 : k === HYDROGEN || k === SPIRIT ? 0.35 : k === CO2 ? 0.6 : 1.0;
      for (let j = 0; j < 3; j++) {
        const o = top + j * tw;
        const wy = (j === 1 ? 0.75 - dy * dy : j === 0 ? 0.5 * (0.5 - dy) * (0.5 - dy) : 0.5 * (0.5 + dy) * (0.5 + dy)) * left;
        c[o - 1] += wy * x0;
        c[o] += wy * x1;
        c[o + 1] += wy * x2;
        if (pale > 0) {
          c[o + TL - 1] += wy * x0 * pale;
          c[o + TL] += wy * x1 * pale;
          c[o + TL + 1] += wy * x2 * pale;
        }
        if (k === FIRE) {
          c[o + TL * 2 - 1] += wy * x0;
          c[o + TL * 2] += wy * x1;
          c[o + TL * 2 + 1] += wy * x2;
        }
      }
      continue;
    }
    // Melts shine by their own heat, 0 as they set to 1 as poured; solids glow with what is in them.
    const t = f[T + i];
    const o1 = PROP + k * 16;
    let r = f[o1 + 13];
    let g = f[o1 + 14];
    let l = f[o1 + 15];
    let glow = 0.0;
    const melt = k === LAVA || k === IRONMELT || k === GLASSMELT;
    if (melt) {
      glow = Math.max(0, Math.min(1, k === LAVA ? (t - 680) / 520 : k === IRONMELT ? (t - 1000) / 900 : (t - 600) / 500));
      r += (1 - r) * glow;
      g += glow * 0.55;
      l += glow * glow * (k === IRONMELT ? 0.6 : 0.3);
    } else if (t > 350 && k >= ICE) {
      glow = Math.min(1, (t - 350) / 550);
      r += (1 - r) * glow * 0.8;
      g += (0.4 - g) * glow * 0.6;
      l += (0.1 - l) * glow * 0.6;
      if (k === MAGNESIUM && t > 700) {
        r = 1;
        g = 1;
        l = 1;
        glow = 1.6;
      }
    }
    if (k === STONE || k === ICE || k === IRON || k >= SNOW) {
      const j = (((i * 37) & 15) * 0.009 - 0.06) * (k >= SNOW ? 1.7 : 1);
      r += j;
      g += j;
      l += j;
    }
    let shine = 0.0;
    if (all) {
      if (melt) shine = 0.35 + glow * 0.65;
      else if (glow > 0) shine = glow * 0.6;
      else if (k === WATER) shine = -Math.min(1, Math.max(0, (Math.abs(f[U + i]) + Math.abs(f[V + i]) - 45) / 90));
    }
    const stiff = !all || k < ICE ? 0.0 : k >= SNOW ? 0.5 : 1.0;
    for (let j = 0; j < 3; j++) {
      const o = top + j * tw;
      const wy = j === 1 ? 0.75 - dy * dy : j === 0 ? 0.5 * (0.5 - dy) * (0.5 - dy) : 0.5 * (0.5 + dy) * (0.5 + dy);
      const w0 = wy * x0;
      const w1 = wy * x1;
      const w2 = wy * x2;
      a[o - 1] += w0 * r;
      a[o] += w1 * r;
      a[o + 1] += w2 * r;
      a[o + TL - 1] += w0 * g;
      a[o + TL] += w1 * g;
      a[o + TL + 1] += w2 * g;
      a[o + TL * 2 - 1] += w0 * l;
      a[o + TL * 2] += w1 * l;
      a[o + TL * 2 + 1] += w2 * l;
      b[o - 1] += w0;
      b[o] += w1;
      b[o + 1] += w2;
      if (stiff > 0) {
        b[o + TL - 1] += w0 * stiff;
        b[o + TL] += w1 * stiff;
        b[o + TL + 1] += w2 * stiff;
      }
      if (shine !== 0) {
        b[o + TL * 2 - 1] += w0 * shine;
        b[o + TL * 2] += w1 * shine;
        b[o + TL * 2 + 1] += w2 * shine;
      }
    }
  }
  for (let y = 0; y < th; y++) {
    for (let x = 0; x < tw; x++) {
      const o = y * tw + x;
      const w = b[o];
      if (w > 0.0001) {
        // Colour is stored times cover, as light, so that blending with empty places keeps it.
        const cover = Math.min(1, w * 1.15);
        const m = (Math.sqrt(cover) / w) * 255;
        const r = Math.min(255, a[o] * m) | 0;
        const g = Math.min(255, a[o + TL] * m) | 0;
        const l = Math.min(255, a[o + TL * 2] * m) | 0;
        img[o] = r | (g << 8) | (l << 16) | (((cover * 255) | 0) << 24);
      } else {
        img[o] = 0;
      }
      if (!all) continue;
      const s = c[o];
      const gas = s > 0.0001;
      let warm = 79; // room temperature
      if (gas || heat) warm = byte(warmth(f[TG + (gh - 1 - (y >> 1)) * gw + (x >> 1)]));
      if (w > 0.0001) {
        const e = b[o + TL * 2];
        const soft = b[o + TL];
        if (soft !== 0 || e !== 0) {
          img[o + TL] = warm | (byte(soft / w) << 8) | (byte(-e / w) << 16) | (byte((e / w) * Math.min(1, w * 1.5)) << 24);
        } else {
          img[o + TL] = warm;
        }
      } else {
        img[o + TL] = warm;
      }
      // Red: flame; green: how light the rest is; both times the amount, as light.
      img[o + TL * 2] = gas ? pack(Math.sqrt(Math.min(1, c[o + TL * 2] * 0.8)), Math.sqrt(Math.min(1, c[o + TL] * 0.8)), 0, s * 0.8) : 0;
    }
  }
  if ((tick & 3) !== 0) return; // light and walls change slowly
  // The light of lava and fire, spread wide: summed over blocks of 4 by 4 cells, blurred four
  // times, and written below the walls, one element to a cell.
  const lw = (gw >> 2) + 1;
  const lh = (gh >> 2) + 1;
  for (let k = 0; k < lw * lh; k++) {
    a[k] = 0;
    a[TL + k] = 0;
  }
  for (let y = 0; y < th; y++) {
    for (let x = 0; x < tw; x++) {
      const o = y * tw + x;
      a[(y >> 3) * lw + (x >> 3)] += (Math.max(0, b[o + TL * 2]) + c[o + TL * 2] * 1.6) * 0.0156;
    }
  }
  for (let it = 0; it < 6; it++) {
    const from = (it & 1) === 0 ? 0 : TL;
    const to = TL - from;
    for (let y = 0; y < lh; y++) {
      for (let x = 0; x < lw; x++) {
        const o = y * lw + x;
        const l = x > 0 ? a[from + o - 1] : 0.0;
        const r = x < lw - 1 ? a[from + o + 1] : 0.0;
        const u = y > 0 ? a[from + o - lw] : 0.0;
        const d = y < lh - 1 ? a[from + o + lw] : 0.0;
        a[to + o] = a[from + o] * 0.32 + (l + r + u + d) * 0.165;
      }
    }
  }
  const below = TL * 3 + gw * gh;
  for (let j = 0; j < gh; j++) {
    for (let i = 0; i < gw; i++) {
      // Blended between block centres.
      const x = Math.max(0, i * 0.25 - 0.375);
      const y = Math.max(0, j * 0.25 - 0.375);
      const v = sample(a, 0, Math.min(x, lw - 1.01), Math.min(y, lh - 1.01), lw);
      // Beside it the wind, for the shader's streaks: half is none.
      const o = (gh - 1 - j) * gw + i;
      img[below + j * gw + i] = pack(Math.sqrt(v), Math.sqrt(0.5 + q[WX + o] * 0.0005), Math.sqrt(0.5 + q[WY + o] * 0.0005), 1);
    }
  }
  for (let j = 0; j < gh; j++) {
    for (let i = 0; i < gw; i++) {
      const w = q[WA + (gh - 1 - j) * gw + i];
      let p = 0;
      if (w === EDGE) p = pack(0.2, 0.25, 0.3, 1);
      else if (w === WALL) p = pack(0.42, 0.48, 0.54, 1);
      else if (w === HOT) p = pack(1, 0.36, 0.1, 1);
      else if (w === COLD) p = pack(0.25, 0.62, 1, 1);
      else if (w === METAL) p = pack(0.7, 0.75, 0.82, 1);
      else if (w === FUSE) p = pack(0.62, 0.46, 0.26, 1);
      else if (w === LIT) p = pack(1, 0.75, 0.2, 1);
      else if (w >= FAN && w < DRAIN) {
        // The side it blows from is bright.
        const to = q[WA + (gh - 1 - j) * gw + i + ahead(w - FAN, gw)];
        p = to === w ? pack(0.12, 0.4, 0.38, 1) : pack(0.35, 0.95, 0.85, 1);
      } else if (w === DRAIN) p = pack(0.32, 0.12, 0.42, 1);
      else if (w === NOZZLE) p = pack(0.95, 0.78, 0.35, 1);
      img[TL * 3 + j * gw + i] = p;
    }
  }
}
