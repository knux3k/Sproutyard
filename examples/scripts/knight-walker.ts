// Walks a knight round a circle of 3 m every 12 s: stands, walks, runs, slows and stops,
// facing the way it goes. No clip moves its feet: its AnimGait steps them. Used by
// examples/knight-gait.scene.json. Stateless: the angle is read back from the position.
export function update(self: Entity): void {
  const t = (engine.tick % 720) / 60;
  let speed = 0;
  if (t >= 1 && t < 2) speed = 1.1 * (t - 1);
  else if (t >= 2 && t < 5) speed = 1.1;
  else if (t >= 5 && t < 6) speed = 1.1 + 1.1 * (t - 5);
  else if (t >= 6 && t < 9) speed = 2.2;
  else if (t >= 9 && t < 10) speed = 2.2 * (10 - t);
  const tr = self.get("Transform");
  if (!tr) return;
  const radius = 3;
  const angle = Math.atan2(tr.translation.x, tr.translation.z) + speed / 60 / radius;
  tr.translation.x = Math.sin(angle) * radius;
  tr.translation.z = Math.cos(angle) * radius;
  // Facing along the circle (counter-clockwise seen from above): a turn of angle + 90 degrees.
  const yaw = angle + Math.PI / 2;
  tr.rotation.x = 0;
  tr.rotation.y = Math.sin(yaw / 2);
  tr.rotation.z = 0;
  tr.rotation.w = Math.cos(yaw / 2);
  self.set("Transform", tr);
}
