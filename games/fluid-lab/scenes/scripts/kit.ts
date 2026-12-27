// What the buttons say and do, and the ready-made tanks.
export type Tool = { name: string; say: string; icon: string; tool: number; kind: number; color: number[] };

const fluid = (name: string, kind: number, color: number[], say: string): Tool => ({ name, say, icon: "drop", tool: 0, kind, color });
const solid = (name: string, kind: number, color: number[], say: string): Tool => ({ ...fluid(name, kind, color, say), icon: "brick" });
const powder = (name: string, kind: number, color: number[], say: string): Tool => ({ ...fluid(name, kind, color, say), icon: "grains" });
const thing = (name: string, icon: string, tool: number, color: number[], say: string): Tool => ({ name, say, icon, tool, kind: 0, color });

/** The rows of tabs: what each one's 14 places hold. */
export const LIQUIDS: Tool[] = [
  fluid("Water", 1, [0.1, 0.45, 0.95], "Freezes at 0°, boils at 100°."),
  fluid("Lava", 2, [1, 0.22, 0.02], "Sets to stone when it cools."),
  fluid("Oil", 3, [0.62, 0.3, 0.03], "Floats on water. Burns when hot."),
  fluid("Acid", 4, [0.35, 0.85, 0.03], "Eats walls, stone and wax. Makes hydrogen from metal."),
  fluid("Nitrogen", 5, [0.55, 0.8, 1], "Liquid at -196°. Freezes what it touches."),
  fluid("Honey", 6, [1, 0.42, 0.02], "Runs when warm, sets when cold."),
  fluid("Wax", 7, [1, 0.12, 0.3], "Melts at 54°. Rises when warm."),
  fluid("Mercury", 8, [0.55, 0.6, 0.68], "Heavier than all the others."),
  fluid("Nitro", 9, [0.02, 0.68, 0.4], "Keep it away from heat."),
  fluid("Brine", 10, [0.12, 0.6, 0.72], "Salt water. Freezes at -21°, leaves salt when it boils."),
  fluid("Vinegar", 11, [0.8, 0.75, 0.35], "Foams up with baking soda. Dissolves rust."),
  fluid("Alcohol", 12, [0.5, 0.42, 0.95], "Burns clean. Boils at 78°, before water does."),
  fluid("Peroxide", 13, [0.3, 0.88, 0.88], "Rust or coal turns it to hot foam."),
  fluid("Hot iron", 14, [1, 0.35, 0.08], "Molten, at 1700°. Sets to iron at 1100°."),
];
export const POWDERS: Tool[] = [
  powder("Sand", 36, [0.75, 0.48, 0.16], "Piles up. Melts to glass in great heat."),
  powder("Salt", 37, [0.95, 0.88, 0.82], "Melts ice, and turns water to brine."),
  powder("Gunpowder", 38, [0.17, 0.17, 0.21], "Goes off at 190°."),
  powder("Sodium", 39, [0.62, 0.55, 0.36], "Blows up in water."),
  powder("Coal", 40, [0.1, 0.1, 0.12], "Burns long and hot where there is air."),
  powder("Soda", 41, [0.88, 0.82, 0.95], "Baking soda. Foams in vinegar and acid, puts out fire."),
  powder("Thermite", 42, [0.42, 0.14, 0.12], "Light it with fire. Burns to molten iron, even in water."),
  powder("Cement", 43, [0.36, 0.36, 0.32], "Sets to stone when it gets wet."),
  powder("Magnesium", 44, [0.6, 0.64, 0.7], "Burns white hot. Water makes it worse."),
  powder("Rust", 45, [0.45, 0.12, 0.03], "What water makes of iron. Sets off peroxide."),
];
/** These come as bricks or, CRUSH kinds further on, as powder. */
export const CRUSH = 8;
export const SOLIDS: Tool[] = [
  solid("Ice", 20, [0.62, 0.86, 1], "Melts at 1°."),
  solid("Stone", 21, [0.3, 0.27, 0.27], "Melts to lava at 900°."),
  solid("Hard wax", 22, [0.75, 0.12, 0.24], "Melts at 54°."),
  solid("Toffee", 23, [0.55, 0.16, 0.02], "Melts to honey at 40°."),
  solid("Frozen Hg", 24, [0.34, 0.38, 0.44], "Frozen mercury. Melts at -36°."),
  solid("Iron", 25, [0.24, 0.28, 0.36], "Heavy. Rusts in water, faster in brine."),
  solid("Glass", 26, [0.4, 0.8, 0.72], "Acid leaves it alone. Cracks when hot and splashed."),
  solid("Dry ice", 27, [0.85, 0.9, 1], "At -78° it turns to gas and fog, never to liquid."),
];
const CRUSHED = ["Snow", "Grit", "Wax dust", "Sugar", "Hg frost", "Filings", "Shards", "Dry snow"];
export const GASES: Tool[] = [
  { ...fluid("Fire", 50, [1, 0.32, 0.03], "Lights what burns."), icon: "flame" },
  { ...fluid("Hydrogen", 54, [0.55, 0.62, 1], "Rises fast. One spark and it goes off, and leaves water."), icon: "cloud" },
  { ...fluid("CO2", 55, [0.55, 0.6, 0.66], "Cold and heavy. Sinks, and puts out fire."), icon: "cloud" },
  { ...fluid("Steam", 48, [0.85, 0.9, 0.95], "Turns back to water where it cools."), icon: "cloud" },
];

const POURED: Tool[][] = [LIQUIDS, POWDERS, SOLIDS, GASES];

/** What a button pours: its kind and name in the form that is chosen. */
export function pours(tab: number, slot: number, loose: boolean): Tool {
  const t = POURED[tab][slot];
  if (tab !== 2 || !loose) return t;
  return { ...t, name: CRUSHED[slot], kind: t.kind + CRUSH, icon: "grains" };
}

/** The row that is always there. */
export const HANDS: Tool[] = [
  thing("Heat", "flame", 1, [1, 0.32, 0.03], "Hold to heat."),
  thing("Cool", "flake", 2, [0.3, 0.7, 1], "Hold to cool."),
  thing("Stir", "stir", 3, [0.85, 0.88, 0.92], "Drag to mix. Breaks solids down to powder."),
  thing("Tap", "tap", 7, [0.95, 0.72, 0.2], "Tap the tank to place it. It pours what you poured last."),
  thing("Erase", "erase", 9, [0.95, 0.35, 0.4], "Rubs out everything, taps too."),
];
/** What stays where it is put. */
export const BLOCKS: Tool[] = [
  thing("Wall", "wall", 4, [0.55, 0.6, 0.65], "Drag to build."),
  thing("Metal", "metal", 10, [0.6, 0.66, 0.74], "A wall that carries heat and stands any blast."),
  thing("Burner", "burner", 5, [1, 0.32, 0.03], "A block that stays hot, at 300°."),
  thing("Chiller", "chiller", 6, [0.3, 0.7, 1], "A block that stays cold, at -80°."),
  thing("Fuse", "fuse", 11, [0.95, 0.6, 0.2], "Draw a line. Fire runs along it."),
  thing("Fan", "fan", 12, [0.2, 0.85, 0.75], "Blows gas, liquid and powder. Press the button again to turn it."),
];
export const TOOLS: Tool[] = [...HANDS, ...BLOCKS, thing("Drain", "drain", 8, [0.6, 0.35, 0.8], "Whatever touches it is gone.")];
export const TABS = [
  { name: "Liquids", icon: "drop" }, { name: "Powders", icon: "grains" }, { name: "Solids", icon: "brick" }, { name: "Gases", icon: "cloud" }, { name: "Blocks", icon: "blocks" },
];

/** What the job says is under the finger: kinds from 1, walls from 71. */
export const NAMES: Record<number, string> = {
  1: "Water", 2: "Lava", 3: "Oil", 4: "Acid", 5: "Liquid nitrogen", 6: "Honey", 7: "Wax", 8: "Mercury", 9: "Nitro", 10: "Brine",
  11: "Vinegar", 12: "Alcohol", 13: "Peroxide", 14: "Molten iron", 15: "Molten glass", 16: "Foam",
  20: "Ice", 21: "Stone", 22: "Hard wax", 23: "Toffee", 24: "Frozen mercury", 25: "Iron", 26: "Glass", 27: "Dry ice",
  28: "Snow", 29: "Crushed stone", 30: "Wax dust", 31: "Toffee sugar", 32: "Mercury frost", 33: "Iron filings", 34: "Glass shards", 35: "Dry ice snow",
  36: "Sand", 37: "Salt", 38: "Gunpowder", 39: "Sodium", 40: "Coal", 41: "Baking soda", 42: "Thermite", 43: "Cement", 44: "Magnesium", 45: "Rust",
  48: "Steam", 49: "Smoke", 50: "Fire", 51: "Cold mist", 52: "Mercury vapour", 53: "Bubbles", 54: "Hydrogen", 55: "CO2", 56: "Alcohol vapour",
  71: "Tank", 72: "Wall", 73: "Burner", 74: "Chiller", 75: "Metal", 76: "Fuse", 77: "Burning fuse", 78: "Fan", 79: "Fan", 80: "Fan", 81: "Fan", 82: "Drain", 83: "Tap",
};

const WALL = 2, HOT = 3, COLD = 4, METAL = 5, FUSE = 6, FAN = 8;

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
  { name: "Iceberg", steps: [box(1, 0, 0, 1, 0.26, 3), box(20, 0.3, 0.27, 0.7, 0.5, -60), tap(2, 0.85, 0.9)] },
  { name: "Fireworks", steps: [
    box(1, 0, 0, 1, 0.12), wall(WALL, 0.08, 0.3, 0.34, 0.325), wall(WALL, 0.08, 0.3, 0.1, 0.4), wall(WALL, 0.32, 0.3, 0.34, 0.4), box(9, 0.1, 0.325, 0.32, 0.38),
    wall(WALL, 0.66, 0.42, 0.92, 0.445), wall(WALL, 0.66, 0.42, 0.68, 0.52), wall(WALL, 0.9, 0.42, 0.92, 0.52), box(9, 0.68, 0.445, 0.9, 0.5),
    wall(WALL, 0.38, 0.58, 0.62, 0.605), wall(WALL, 0.38, 0.58, 0.4, 0.68), wall(WALL, 0.6, 0.58, 0.62, 0.68), box(9, 0.4, 0.605, 0.6, 0.66), box(2, 0.19, 0.93, 0.23, 0.96, 1200),
    box(2, 0.77, 0.7, 0.81, 0.73, 1200), box(2, 0.48, 0.86, 0.52, 0.89, 1200),
  ] },
  { name: "Powders", steps: [
    box(1, 0, 0, 0.36, 0.2), wall(WALL, 0.36, 0, 0.385, 0.34), wall(HOT, 0.7, 0, 1, 0.03, 300), box(40, 0.72, 0.03, 0.98, 0.15), wall(WALL, 0.675, 0, 0.7, 0.2),
    wall(WALL, 0.05, 0.62, 0.26, 0.645), box(39, 0.08, 0.645, 0.23, 0.7), wall(WALL, 0.74, 0.55, 0.95, 0.575), box(38, 0.77, 0.575, 0.92, 0.64), tap(36, 0.53, 0.9),
  ] },
  { name: "Slush bar", steps: [
    wall(WALL, 0.32, 0, 0.345, 0.4), wall(WALL, 0.655, 0, 0.68, 0.4), box(28, 0, 0, 0.32, 0.18, -8), box(1, 0, 0.18, 0.32, 0.3, 2),
    box(36, 0.345, 0, 0.655, 0.14), box(1, 0.345, 0.14, 0.655, 0.3), box(28, 0.68, 0, 1, 0.16, -8), box(6, 0.68, 0.16, 1, 0.3), box(20, 0.4, 0.45, 0.6, 0.6, -20),
  ] },
  { name: "Foam party", steps: [
    wall(WALL, 0.47, 0, 0.5, 0.3), box(41, 0.08, 0, 0.4, 0.12), tap(11, 0.24, 0.8), box(13, 0.5, 0, 1, 0.16), wall(WALL, 0.66, 0.6, 0.86, 0.625), box(45, 0.7, 0.625, 0.82, 0.68),
  ] },
  { name: "Foundry", steps: [
    box(36, 0, 0, 1, 0.07), wall(METAL, 0.16, 0.1, 0.19, 0.3), wall(METAL, 0.6, 0.1, 0.63, 0.3), wall(METAL, 0.16, 0.07, 0.63, 0.1), box(1, 0.7, 0.07, 1, 0.2),
    wall(METAL, 0.24, 0.56, 0.45, 0.585), wall(METAL, 0.24, 0.56, 0.265, 0.7), box(42, 0.265, 0.585, 0.42, 0.72), wall(FUSE, 0.42, 0.585, 0.437, 0.9), wall(FUSE, 0.42, 0.885, 0.84, 0.9),
    wall(WALL, 0.75, 0.62, 0.95, 0.645), box(40, 0.78, 0.645, 0.92, 0.7), wall(HOT, 0.84, 0.86, 0.87, 0.9, 300),
  ] },
  { name: "Gas works", steps: [
    wall(WALL, 0.05, 0.1, 0.5, 0.125), wall(WALL, 0.05, 0.1, 0.075, 0.6), wall(WALL, 0.475, 0.1, 0.5, 0.45), ...slope(0.05, 0.6, 0.62, 0.8, WALL, 20), wall(METAL, 0.6, 0.62, 0.62, 0.82),
    box(11, 0.075, 0.125, 0.475, 0.27), box(44, 0.2, 0.36, 0.34, 0.44), wall(FUSE, 0.54, 0.7, 0.9, 0.715),
    wall(WALL, 0.62, 0.25, 0.9, 0.275), box(27, 0.68, 0.275, 0.84, 0.36, -95), wall(FAN + 3, 0.96, 0.27, 1, 0.4), box(1, 0, 0, 1, 0.06),
  ] },
];
