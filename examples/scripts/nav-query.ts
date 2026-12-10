// Asks for routes every tick (package NAV-2, decision 0488): six `engine.navPath` calls and
// one `engine.navReachable` against `NavSettings.searches_per_tick` 4, so four routes come
// back and three calls get null. Each answer is an event a scenario counts.
// Hooks and engine API: docs/ai/reference/sproutyard.d.ts.

const AREA = 10;

export function update(self: Entity): void {
  for (let i = 0; i < 6; i++) {
    // Ground floor, up the ladder, through the door into the upper west room.
    const r = engine.navPath(AREA, { x: 6, y: 0, z: 4 }, { x: -8, y: 3, z: 0 });
    if (!r) {
      engine.emit("nav_none", {});
    } else if (r.complete && r.corners[r.corners.length - 1].y > 2.9) {
      engine.emit("nav_climbs", { corners: r.corners.length, length: r.length });
    } else {
      engine.emit("nav_short", { corners: r.corners.length });
    }
  }
  if (engine.navReachable(AREA, { x: 6, y: 0, z: 4 }, { x: 8, y: 0, z: -8 }) === null) {
    engine.emit("nav_none", {});
  }
}
