// Looks up `crate` by name: two entities in the fixture share it.
export function update(self: Entity): void {
  const c = engine.find("crate");
  if (c) engine.log(c.id);
}
