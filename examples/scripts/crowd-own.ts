// Every row of the crowd heads for a place of its own (package NAV-8, decision 0821): from
// tick 10 each of the 2,000 rows gets a point of its own, 250 a tick (a script call costs a
// few microseconds, so 2,000 in one tick would take most of a headset frame), then every second a tenth of them
// change their minds for 20 seconds. Of each second's 200, one in ten follows another row and
// one in twenty follows the courier entity. After that the rows are left to arrive.

const ROWS = 2000;
const CHANGE = 200;
const FIRST = 10;
const PER_TICK = 250;
const LAST = FIRST + 60 * 20;

// An integer hash of `n` to a point in the 180 m square round the centre (walls included:
// the crowd moves a target off a wall to the nearest open cell).
function point(n: number): Vec3 {
  let h = Math.imul(n + 1, 0x9e3779b1) >>> 0;
  h = Math.imul(h ^ (h >>> 15), 0x85ebca6b) >>> 0;
  const x = (h & 0xffff) / 65535;
  const z = (h >>> 16) / 65535;
  return { x: -90 + 180 * x, y: 0, z: -90 + 180 * z };
}

export function update(self: Entity): void {
  const t = engine.tick;
  if (t >= FIRST && t < FIRST + ROWS / PER_TICK) {
    const from = (t - FIRST) * PER_TICK;
    for (let r = from; r < from + PER_TICK; r++) engine.crowdSend(self, r, point(r));
    return;
  }
  if (t <= FIRST || t > LAST || (t - FIRST) % 60 !== 0) return;
  const k = (t - FIRST) / 60;
  const courier = engine.find("courier")!;
  for (let i = 0; i < CHANGE; i++) {
    const r = (k * CHANGE + i) % ROWS;
    if (i % 20 === 0) engine.crowdSend(self, r, { entity: courier });
    else if (i % 10 === 0) engine.crowdSend(self, r, { row: (r + 7) % ROWS });
    else engine.crowdSend(self, r, point(r + k * ROWS));
  }
}
