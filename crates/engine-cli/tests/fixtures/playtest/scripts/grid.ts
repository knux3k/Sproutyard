// A grid walk with two planted faults for the playtest proofs (decision 0639).
// `D` is a one-way drop: the player can step down into it but never up out of it, so the
// pit below (`d`) is a dead end. The second pickup is walled in and cannot be reached.
// Reaching the exit emits `exit`; `won` needs both pickups as well, so it never happens.
const MAP = [
  "##########",
  "#P..*#*#E#",
  "#.#D####.#",
  "#.#d####.#",
  "#.######.#",
  "#........#",
  "##########",
];
const PLAYER = 2;
const PICKUPS = [3, 4];

function tile(x: number, y: number): string {
  return MAP[y]?.[x] ?? "#";
}

export function start(self: Entity): void {
  const s = self.state;
  s.x = 1;
  s.y = 1;
  s.got = 0;
  s.done = false;
}

export function update(self: Entity): void {
  const s = self.state;
  if (s.done || engine.tick % 4 !== 0) return;
  const ax = Math.sign(engine.action("move_x"));
  const ay = -Math.sign(engine.action("move_y"));
  let nx = s.x;
  let ny = s.y;
  if (ax !== 0 && tile(s.x + ax, s.y) !== "#") nx = s.x + ax;
  else if (ay !== 0 && tile(s.x, s.y + ay) !== "#") ny = s.y + ay;
  // One way: nothing leaves the drop or the pit upwards.
  const here = tile(s.x, s.y);
  if ((here === "D" || here === "d") && ny < s.y) ny = s.y;
  if (nx === s.x && ny === s.y) return;
  s.x = nx;
  s.y = ny;
  const p = engine.entity(PLAYER)!;
  const tr = p.get("Transform")!;
  tr.translation.x = nx;
  tr.translation.y = -ny;
  p.set("Transform", tr);
  for (const id of PICKUPS) {
    const e = engine.entity(id);
    if (!e) continue;
    const t = e.get("Transform")!;
    if (t.translation.x === nx && t.translation.y === -ny) {
      engine.destroy(id);
      s.got += 1;
      engine.emit("pickup", { got: s.got });
    }
  }
  if (tile(nx, ny) === "E") {
    s.done = true;
    engine.emit("exit");
    if (s.got === PICKUPS.length) engine.emit("won");
  }
}
