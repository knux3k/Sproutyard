// A playtest bot (decision 0639): it reads where the player is and writes the actions it
// wants in `self.state.press`; the playtest feeds them as input. It walks the shortest way
// to the exit, found by breadth-first search on the same map the game uses.
const MAP = [
  "##########",
  "#P..*#*#E#",
  "#.#D####.#",
  "#.#d####.#",
  "#.######.#",
  "#........#",
  "##########",
];

function open(x: number, y: number): boolean {
  return (MAP[y]?.[x] ?? "#") !== "#";
}

export function update(self: Entity): void {
  const tr = engine.find("player")!.get("Transform")!;
  const x = Math.round(tr.translation.x);
  const y = -Math.round(tr.translation.y);
  let goal = -1;
  for (let r = 0; r < MAP.length; r++) {
    const c = MAP[r].indexOf("E");
    if (c >= 0) goal = r * 100 + c;
  }
  const from = new Map<number, number>();
  from.set(y * 100 + x, -1);
  const queue = [y * 100 + x];
  for (let i = 0; i < queue.length && !from.has(goal); i++) {
    const k = queue[i];
    for (const [dx, dy] of [[1, 0], [-1, 0], [0, 1], [0, -1]]) {
      const nx = (k % 100) + dx;
      const ny = Math.floor(k / 100) + dy;
      const n = ny * 100 + nx;
      if (from.has(n) || !open(nx, ny)) continue;
      from.set(n, k);
      queue.push(n);
    }
  }
  let step = goal;
  while (from.has(step) && from.get(step) !== y * 100 + x && from.get(step) !== -1) step = from.get(step)!;
  const dx = Math.sign((step % 100) - x);
  const dy = Math.sign(Math.floor(step / 100) - y);
  self.state.press = { move_x: dx, move_y: -dy };
}
