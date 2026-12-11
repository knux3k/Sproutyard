# 0415: Lines, links and trails are camera-facing ribbons from the quad draw hook

Date: 2026-12-10. Status: accepted. Package FRM-4.

## Context

Lasers, ropes, aim guides and motion trails need a line with a width. The porting table listed
`LineRenderer` and `TrailRenderer` as gaps, and a rope joint had nothing to draw it. The
package says to use the quad draw hooks and to escalate if a new render pass is needed;
TLS-2 (debug shapes) needs the same ribbon builder.

## Decision

- **Three optional components in a new crate `engine-line`** (feature `line`, on in the
  default build; nothing is built for a scene that has none): `Line { points, width, color,
  end_color, closed }`, `LineBetween { a, b, width, color, end_color }` and `Trail { seconds,
  width, color, end_color, points }`. No field was added to an existing component.
- **Drawing is the quad draw hook** (`QuadDrawHooks`, decision 0200): all ribbons of a
  frame are one `WorldQuads` batch of the `builtin:white` image, which the signed-distance quad
  pass draws as a solid. They are alpha blended and depth tested like world panels. No new
  render pass, so no escalation.
- **The ribbon builder is `engine_core::ribbon::ribbon`**, not in the render crate: core is
  the one crate the render, UI and line crates all reach, and the function is pure arrays
  with no GPU. One quad per segment, counter-clockwise seen from the eye; the two edge points
  of a corner are shared (mitred, cut at twice the width) so a bend has no gap; colour runs
  from `start` to `end` by distance. Points closer than 10 micrometers count as one, a line
  seen end on keeps its last side, at most 4,096 points per ribbon. TLS-2 calls the same function.
- **A trail is simulation state.** `trail_record` (`Stage::Effects`, after movement) appends
  the entity's `Position` or `Transform` translation each tick and drops the oldest beyond
  `ceil(seconds / dt) + 1` points (never more than 2,048). `points` is a field of `Trail`, so it
  is saved, restored, hashed and in a scene; clearing it restarts the trail. `seconds` is 0 to 30.
- **Entities are placed from their own `Transform` or `Position`**, not their parents', like
  `Path`. A link follows two scene ids and draws nothing while either is missing or off.
- **Frame interpolation (FRM-1) is not applied**: a ribbon is drawn from the latest tick, like
  other hook output (decision 0411).
- Bad width (not 0 to 1000), more than 4,096 points or `seconds` outside 0 to 30 refuse the
  scene with `line.line`, naming the component and field.

## Consequences

- Modularity: the module reads components and writes quads; renderer and physics are
  untouched. The shared builder keeps lines and later debug shapes identical.
- Tokens: three components with five or six fields each; the skill page `lines.md` is 2 KB.
- Performance: measured in a release build on 4 cloud cores, drawing 1,000 lines of 16 points
  plus 1,000 trails of about 60 points (about 75,000 quads, one batch) takes 1.04 ms of CPU, and
  a tick that records 1,000 trails 0.04 ms (budgets 2.0 and 0.2 ms, `engine_budgets::line_budgets`).
  GPU cost is not measured here (software renderer only).
- Graphics: flat colour, no texture, dashes, round caps or taper; a closed line has mitred
  corners. Very thin ribbons alias (no anti-aliasing of the edge beyond the renderer's own).
- Proof: `examples/lines.scene.json` (made by `examples/lines.ops.json`) with a pinned state
  hash and reference image, `crates/engine-cli/tests/line.rs`, the `lines` stability mode.
