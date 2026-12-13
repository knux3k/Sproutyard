// Kit `locomotion`: feeds the locomotion graph from a character controller, so a character
// idles, walks, runs, jumps, falls and lands with no clip named in game code. Put it on the
// entity with `CharacterController`; the animated model is that entity or its first child
// with an `AnimGraph` (the prefab's `model`). A game script imports `drive` and calls it
// after it has set `CharacterInput`.

// speed: the input's length (at most 1) times CharacterController.speed, in units/s.
// vy: vertical speed; the graph falls only below -2 units/s, so a step down or the first
// physics tick does not flicker into the fall clip.
export function drive(self: Entity): void {
  const model = self.has("AnimGraph") ? self : self.children.find((c) => c.has("AnimGraph"));
  if (!model) return;
  const input = self.get("CharacterInput");
  const controller = self.get("CharacterController");
  const state = self.get("CharacterState");
  if (!input || !controller) return;
  const amount = Math.min(1, Math.sqrt(input.move_x * input.move_x + input.move_forward * input.move_forward));
  const grounded = state ? state.grounded : true;
  model.setParam("speed", amount * controller.speed);
  model.setParam("grounded", grounded);
  model.setParam("vy", state ? state.vertical_velocity : 0);
  if (input.jump && grounded) model.trigger("jump");
}

export function update(self: Entity): void {
  drive(self);
}
