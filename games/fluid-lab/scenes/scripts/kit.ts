// What the buttons say and do, and the ready-made tanks.
export type Tool = { name: string; say: string; icon: string; tool: number; kind: number; color: number[] };

const fluid = (name: string, kind: number, color: number[], say: string): Tool => ({ name, say, icon: "drop", tool: 0, kind, color });
const solid = (name: string, kind: number, color: number[], say: string): Tool => ({ ...fluid(name, kind, color, say), icon: "brick" });
const powder = (name: string, kind: number, color: number[], say: string): Tool => ({ ...fluid(name, kind, color, say), icon: "grains" });
const thing = (name: string, icon: string, tool: number, color: number[], say: string): Tool => ({ name, say, icon, tool, kind: 0, color });

/** The first page of things to pour. */
export const LIQUIDS: Tool[] = [
  fluid("Water", 1, [0.1, 0.45, 0.95], "Freezes at 0°, boils at 100°."),
  fluid("Lava", 2, [1, 0.22, 0.02], "Sets to stone when it cools."),
  fluid("Oil", 3, [0.62, 0.3, 0.03], "Floats on water. Burns when hot."),
  fluid("Acid", 4, [0.35, 0.85, 0.03], "Eats walls, stone and wax."),
  fluid("Nitrogen", 5, [0.55, 0.8, 1], "Liquid at -196°. Freezes what it touches."),
  fluid("Honey", 6, [1, 0.42, 0.02], "Runs when warm, sets when cold."),
  fluid("Wax", 7, [1, 0.12, 0.3], "Melts at 54°. Rises when warm."),
  fluid("Mercury", 8, [0.55, 0.6, 0.68], "Heavier than all the others."),
  fluid("Nitro", 9, [0.02, 0.68, 0.4], "Keep it away from heat."),
  fluid("Brine", 10, [0.12, 0.6, 0.72], "Salt water. Freezes at -21°, leaves salt when it boils."),
  { ...fluid("Fire", 28, [1, 0.32, 0.03], "Lights what burns."), icon: "flame" },
];

/** The second page. The first `FORMS` come as bricks or, CRUSH kinds further on, as powder. */
export const FORMS = 5;
export const CRUSH = 5;
export const SOLIDS: Tool[] = [
  solid("Ice", 11, [0.62, 0.86, 1], "Melts at 1°."),
  solid("Stone", 12, [0.3, 0.27, 0.27], "Melts to lava at 900°."),
  solid("Hard wax", 13, [0.75, 0.12, 0.24], "Melts at 54°."),
  solid("Toffee", 14, [0.55, 0.16, 0.02], "Melts to honey at 40°."),
  solid("Frozen Hg", 15, [0.34, 0.38, 0.44], "Frozen mercury. Melts at -36°."),
  powder("Sand", 21, [0.75, 0.48, 0.16], "Piles up. Melts in great heat."),
  powder("Salt", 22, [0.95, 0.88, 0.82], "Melts ice, and turns water to brine."),
  powder("Gunpowder", 23, [0.17, 0.17, 0.21], "Goes off at 190°."),
  powder("Sodium", 24, [0.62, 0.55, 0.36], "Blows up in water."),
  powder("Coal", 25, [0.1, 0.1, 0.12], "Burns long and hot where there is air."),
];
const CRUSHED = ["Snow", "Grit", "Wax dust", "Sugar", "Hg frost"];

/** What a button pours: its kind and name in the form that is chosen. */
export function pours(page: number, slot: number, loose: boolean): Tool {
  const t = page === 0 ? LIQUIDS[slot] : SOLIDS[slot];
  if (page === 0 || !loose || slot >= FORMS) return t;
  return { ...t, name: CRUSHED[slot], kind: t.kind + CRUSH, icon: "grains" };
}

export const TOOLS: Tool[] = [
  thing("Heat", "flame", 1, [1, 0.32, 0.03], "Hold to heat."),
  thing("Cool", "flake", 2, [0.3, 0.7, 1], "Hold to cool."),
  thing("Stir", "stir", 3, [0.85, 0.88, 0.92], "Drag to mix. Breaks solids down to powder."),
  thing("Wall", "wall", 4, [0.55, 0.6, 0.65], "Drag to build."),
  thing("Burner", "burner", 5, [1, 0.32, 0.03], "A block that stays hot, at 300°."),
  thing("Chiller", "chiller", 6, [0.3, 0.7, 1], "A block that stays cold, at -80°."),
  thing("Tap", "tap", 7, [0.95, 0.72, 0.2], "Tap the tank to place it. It pours what you poured last."),
  thing("Drain", "drain", 8, [0.6, 0.35, 0.8], "Whatever touches it is gone."),
  thing("Erase", "erase", 9, [0.95, 0.35, 0.4], "Rubs out everything, taps too."),
];

/** What the job says is under the finger: kinds from 1, walls from 41. */
export const NAMES: Record<number, string> = {
  1: "Water", 2: "Lava", 3: "Oil", 4: "Acid", 5: "Liquid nitrogen", 6: "Honey", 7: "Wax", 8: "Mercury", 9: "Nitro", 10: "Brine",
  11: "Ice", 12: "Stone", 13: "Hard wax", 14: "Toffee", 15: "Frozen mercury", 16: "Snow", 17: "Crushed stone", 18: "Wax dust",
  19: "Toffee sugar", 20: "Mercury frost", 21: "Sand", 22: "Salt", 23: "Gunpowder", 24: "Sodium", 25: "Coal", 26: "Steam",
  27: "Smoke", 28: "Fire", 29: "Cold mist", 30: "Mercury vapour", 31: "Bubbles",
  41: "Glass", 42: "Wall", 43: "Burner", 44: "Chiller", 45: "Drain", 46: "Tap",
};

const WALL = 2, HOT = 3, COLD = 4;

/** One step of a ready-made tank: a box of a fluid or a wall, or a tap; places are fractions of the tank, from its lower left. */
type Step = { kind?: number; wall?: number; tap?: number; at: number[]; t?: number };
const box = (kind: number, x0: number, y0: number, x1: number, y1: number, t = 20): Step => ({ kind, at: [x0, y0, x1, y1], t });
const wall = (w: number, x0: number, y0: number, x1: number, y1: number, t = 20): Step => ({ wall: w, at: [x0, y0, x1, y1], t });
const tap = (kind: number, x: number, y: number): Step => ({ tap: kind, at: [x, y] });

function cone(): Step[] {
  const out: Step[] = [];
  for (let i = 0; i < 16; i++) {
    const y = i * 0.025, half = 0.27 - i * 0.0125;
    if (i < 5) out.push(wall(WALL, 0.5 - half, y, 0.5 + half, y + 0.026));
    else out.push(wall(WALL, 0.5 - half, y, 0.445, y + 0.026, 800), wall(WALL, 0.555, y, 0.5 + half, y + 0.026, 800));
  }
  return out;
}

function slope(x0: number, y0: number, x1: number, y1: number, w: number, t: number): Step[] {
  const out: Step[] = [];
  for (let i = 0; i < 30; i++) {
    const a = i / 30, b = (i + 1) / 30, y = y0 + (y1 - y0) * a;
    out.push(wall(w, x0 + (x1 - x0) * a, y, x0 + (x1 - x0) * b + 0.01, y + 0.035, t));
  }
  return out;
}

export const TANKS: { name: string; steps: Step[] }[] = [
  { name: "Empty tank", steps: [] },
  { name: "Volcano", steps: [...cone(), box(1, 0, 0, 0.235, 0.17), box(1, 0.765, 0, 1, 0.17), box(2, 0.45, 0.13, 0.55, 0.39, 1200), tap(2, 0.5, 0.62)] },
  { name: "Lava lamp", steps: [wall(HOT, 0.25, 0, 0.75, 0.035, 98), box(1, 0, 0.035, 1, 0.5, 44), box(7, 0.12, 0.04, 0.88, 0.15, 58)] },
  { name: "Still", steps: [
    wall(HOT, 0.05, 0.1, 0.4, 0.14, 130), wall(WALL, 0.02, 0.1, 0.05, 0.56), wall(WALL, 0.4, 0.1, 0.43, 0.42), box(1, 0.05, 0.14, 0.4, 0.34, 90),
    ...slope(0.03, 0.56, 0.6, 0.86, WALL, 60), wall(COLD, 0.6, 0.86, 0.95, 0.9, 5), wall(WALL, 0.95, 0.6, 0.98, 0.9, 20),
    wall(WALL, 0.95, 0.1, 0.98, 0.4), wall(WALL, 0.43, 0.1, 0.98, 0.135),
  ] },
  { name: "Four layers", steps: [box(3, 0, 0, 0.25, 0.42), box(1, 0.25, 0, 0.5, 0.42), box(6, 0.5, 0, 0.75, 0.42), box(8, 0.75, 0, 1, 0.42)] },
  { name: "Iceberg", steps: [box(1, 0, 0, 1, 0.26, 3), box(11, 0.3, 0.27, 0.7, 0.5, -60), tap(2, 0.85, 0.9)] },
  { name: "Fireworks", steps: [
    box(1, 0, 0, 1, 0.12), wall(WALL, 0.08, 0.3, 0.34, 0.325), wall(WALL, 0.08, 0.3, 0.1, 0.4), wall(WALL, 0.32, 0.3, 0.34, 0.4), box(9, 0.1, 0.325, 0.32, 0.38),
    wall(WALL, 0.66, 0.42, 0.92, 0.445), wall(WALL, 0.66, 0.42, 0.68, 0.52), wall(WALL, 0.9, 0.42, 0.92, 0.52), box(9, 0.68, 0.445, 0.9, 0.5),
    wall(WALL, 0.38, 0.58, 0.62, 0.605), wall(WALL, 0.38, 0.58, 0.4, 0.68), wall(WALL, 0.6, 0.58, 0.62, 0.68), box(9, 0.4, 0.605, 0.6, 0.66), box(2, 0.19, 0.93, 0.23, 0.96, 1200),
    box(2, 0.77, 0.7, 0.81, 0.73, 1200), box(2, 0.48, 0.86, 0.52, 0.89, 1200),
  ] },
  { name: "Powders", steps: [
    box(1, 0, 0, 0.36, 0.2), wall(WALL, 0.36, 0, 0.385, 0.34), wall(HOT, 0.7, 0, 1, 0.03, 300), box(25, 0.72, 0.03, 0.98, 0.15), wall(WALL, 0.675, 0, 0.7, 0.2),
    wall(WALL, 0.05, 0.62, 0.26, 0.645), box(24, 0.08, 0.645, 0.23, 0.7), wall(WALL, 0.74, 0.55, 0.95, 0.575), box(23, 0.77, 0.575, 0.92, 0.64), tap(21, 0.53, 0.9),
  ] },
  { name: "Slush bar", steps: [
    wall(WALL, 0.32, 0, 0.345, 0.4), wall(WALL, 0.655, 0, 0.68, 0.4), box(16, 0, 0, 0.32, 0.18, -8), box(1, 0, 0.18, 0.32, 0.3, 2),
    box(21, 0.345, 0, 0.655, 0.14), box(1, 0.345, 0.14, 0.655, 0.3), box(16, 0.68, 0, 1, 0.16, -8), box(6, 0.68, 0.16, 1, 0.3), box(11, 0.4, 0.45, 0.6, 0.6, -20),
  ] },
];
