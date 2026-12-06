# 0453: The full tool listings may grow to 375 KB and 190 KB

Date: 2026-12-06. Status: accepted. Package ANI-2. Changes one number of decision 0657.

## Context

Decision 0657 pinned the bytes of each MCP tool listing preset. On 2026-12-03 the `all`
preset was 337,120 bytes against a limit of 360,000, "room for about two dozen new
operations". By 2026-12-06 main was at about 358,800: the room was used up, and the two
operations of the animation graph (`anim_graph_check`, `anim_graph_state`, about 3.3 KB
together after their field docs were cut) put it at 362,171. A third operation
(`anim_param`) was dropped for the same reason; component edits cover it.

## Decision

- The `all` listing limit is 375,000 bytes and the `all lean` limit 190,000 (it reached
  185,263 once main's own additions of the same day were merged in). `core` and `core
  lean`, the per-description and per-tool limits are unchanged by this decision.
- `all` (lean or not) is listed only when a client asks for it (`marionette mcp --tools all`); the
  default listing is `core` (decision 0657, point 6), which this does not touch.

## Alternatives

- Cut the descriptions of older operations to make room: every saving there costs an agent
  a failed call later, and it would be repeated by every package that adds an operation.
- Fold the graph's state into `anim_pose` or `observe_entity`: the roadmap names
  `anim_graph_state`, and a separate small answer reads better than a pose list.

## Focuses

Context and tokens: 15 KB (5 KB lean) more at most, only for clients that list everything; core stays
at 110 KB. The test still fails at the new number, so the next growth needs its own record.
