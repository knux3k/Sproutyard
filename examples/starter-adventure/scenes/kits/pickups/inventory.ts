// Kit `pickups` (KIT-2): a counted inventory in script state. Import it into the collecting
// entity's own script (path relative to your script):
//
//   import * as inventory from "../kits/pickups/inventory";
//   export function start(self: Entity) { inventory.init(self); }
//   export function onMessage(self: Entity, m: Message) {
//     if (inventory.onMessage(self, m)) return;
//     ...
//   }
//
// or use `collector.ts` as the whole script. The collector needs the tag pickups look for
// (default `player`). State: `self.state.inventory.items`, item name to count.

/** Makes `self.state.inventory` if missing; keeps a starting inventory given as a parameter. */
export function init(self: Entity): Record<string, number> {
  const p = self.state.inventory ?? {};
  self.state.inventory = { items: p.items ?? {} };
  return self.state.inventory.items;
}

/** How many of `item` an entity holds (a read-only copy for entities other than `self`). */
export function count(e: Entity, item: string): number {
  const inv = e.state.inventory;
  const n = inv && inv.items ? inv.items[item] : undefined;
  return typeof n === "number" ? n : 0;
}

/** Adds `n` of `item`; event `inventory.changed` {item, count}. */
export function add(self: Entity, item: string, n = 1): void {
  const items = self.state.inventory?.items ?? init(self);
  items[item] = (items[item] ?? 0) + n;
  engine.emit("inventory.changed", { item, count: items[item] });
}

/** Removes `n` of `item` if there are that many. True when it did. */
export function take(self: Entity, item: string, n = 1): boolean {
  const items = self.state.inventory?.items ?? init(self);
  const have = items[item] ?? 0;
  if (have < n) return false;
  if (have === n) delete items[item];
  else items[item] = have - n;
  engine.emit("inventory.changed", { item, count: have - n });
  return true;
}

/** Handles `pickup` and `take` messages ({item, count}). True when the message was one. */
export function onMessage(self: Entity, m: Message): boolean {
  if (m.kind !== "pickup" && m.kind !== "take") return false;
  const d = m.detail ?? {};
  if (typeof d.item !== "string") return true;
  const n = typeof d.count === "number" ? d.count : 1;
  if (m.kind === "pickup") add(self, d.item, n);
  else take(self, d.item, n);
  return true;
}
