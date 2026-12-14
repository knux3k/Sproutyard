# Touch: fingers, taps, drags and pinches

Fingers on a touch screen (a phone or tablet browser playing a web package) arrive as
recorded actions, like keys: a replay of a touch game gives the same hash anywhere, with no
touch screen. Read them with `engine.action(name)`; positions are 0 to 1 across and down the
game view from its top-left, like `engine.pointer`.

| Action | Value |
| --- | --- |
| `touch.count` | fingers down now |
| `touch.0.x`, `touch.0.y` | the oldest finger down |
| `touch.1.x`, `touch.1.y` | the second oldest (for two-finger controls) |
| `touch.tap` | 1 on the tick a tap ends, 0 after: a touch under 0.3 s that barely moved, with no other finger down |
| `touch.tap.x`, `touch.tap.y` | where the last tap was |
| `touch.drag` | 1 while one finger is down and has moved past the tap distance |
| `touch.pinch` | with two or more fingers: their distance over their distance when the second landed (above 1 spreads); 0 otherwise |

```ts
export function update(self: Entity) {
  if (engine.justPressed("touch.tap")) {
    const r = engine.screenRay(engine.action("touch.tap.x"), engine.action("touch.tap.y"));
    const hit = engine.raycast(r.origin, r.direction);
    if (hit) engine.log(`tapped ${hit.entity}`);
  }
  if (engine.action("touch.drag") > 0.5) {
    // Follow the finger: compare with last tick's touch.0.x in the script's state.
  }
}
```

A tap also arrives as a mouse click at that place, so a `UiButton` works by touch with no
script. Drag and pinch values are absolute: keep last tick's value to get a change.
