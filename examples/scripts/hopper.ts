// Drives the hopper of examples/one-way-platforms.scene.json (package PHY-2): jumps up
// through the one-way ledges and drops back down through them on a fixed schedule. Before
// each move it checks that the hopper stands where the last move should have put it; a
// `misplaced` event says it did not.

// Centre heights: floor top 0, low ledge top 3.25, high ledge top 6.75, plus the hopper's
// half height (0.8) and the controller's gap.
const FLOOR = 0.81;
const LOW = 4.06;
const HIGH = 7.56;

// Tick, where it should stand then, what it does next.
const PLAN: [number, number, string][] = [
  [30, FLOOR, "jump"],
  [150, LOW, "jump"],
  [270, HIGH, "drop"],
  [390, LOW, "drop"],
  [510, FLOOR, "jump"],
  [640, LOW, "none"],
];

export function update(self: Entity): void {
  for (const [tick, want, next] of PLAN) {
    if (engine.tick !== tick) continue;
    const t = self.get("Transform");
    const y = t ? t.translation.y : 0;
    engine.emit("checked", { tick: tick, y: y });
    if (Math.abs(y - want) > 0.05) engine.emit("misplaced", { tick: tick, y: y, want: want });
    if (next === "jump") {
      const i = self.get("CharacterInput");
      if (i) {
        i.jump = true;
        self.set("CharacterInput", i);
      }
    } else if (next === "drop") {
      const d = self.get("OneWayDrop");
      if (d) {
        d.drop = true;
        self.set("OneWayDrop", d);
      }
    }
  }
}
