# 0492: Crowds are rows in one component, routed by shared flow fields

Date: 2026-12-09. Status: accepted. Package NAV-5.

## Decision

A crowd is one component, `Crowd`, on one entity. Its agents are rows (`Row`: position,
velocity, goal, kind, a tag and two numbers the game owns, status, band, last tick moved;
64 bytes, plain data) in an array the navigation crate's crowd module owns, not entities.
`kinds` give speed, radius and the entity whose `CrowdDraw` (package ANI-8) draws them;
`goals` are world points by index (up to 64).

Every row with the same goal follows one flow field: a Dijkstra from the goal's cell over the
whole `NavArea` or `NavSurface`, in the grid's integer costs, built `field_cells_per_tick`
cells a tick (`CrowdSettings`, default 32,768), one field per job. A row heads for the
furthest cell within six steps down the field that a straight line from its cell's centre
reaches; that answer is cached per cell. A row that stood still last tick takes one step to
the next cell's centre instead, which from anywhere in its cell stays in open cells (this is
what frees rows pushed into a wall's clearance ring or held at a corner).

A tick in which the area's cells changed starts a new build of every field on that area;
rows follow the old field until the new one is complete. A crowd keeps at most 16 fields,
the least recently asked for going first.

The rows are scene data: the module writes them into `Crowd::state` (base64 of LEB128
numbers, 1,024 rows a string, float bits exact) before every read of the scene, so snapshots,
saves and the state hash need nothing else, and reads them when it starts. Fields, builds in
progress and the far list (decision 0493) are saved in the module's snapshot bytes; the
per-cell cache is a function of the field and the grid, emptied with each new field and each
change of cells, so a restored world finds the same answers.

The game gives meaning through calls that act on rows: add (`CrowdSpawn`, `crowd_add`,
`engine.crowdAdd`), remove, set goals by filter (goal, kind, tag, a sphere), count, read a
row, and take a row out as a real entity (`Transform` + `CrowdMember`) and put it back as the
same row. Events `crowd_arrived` and `crowd_blocked` go to the event log, at most
`events_per_tick` (64) per crowd and tick; the rest are counted. Arrived rows stand and are
left out of avoidance, so a crowd does not jam on its own goal.

## Why

- Entities: 10,000 `NavAgent`s, each with a transform, a route and a search, cost ten times
  NAV-1's 1.0 ms for 1,000. Rows in one array cost a cache-friendly pass, and the scene stays
  a flat list with one entity per crowd.
- Flow fields: four goals for 10,000 rows is four searches, not 10,000; a field answers any
  start, so rows added, put back or pushed off course need no new search. The cost is memory:
  4 bytes a cell a field (1 MB for a 1 km area at 2 m cells), which the cap of 16 bounds.
- Repair as a rebuild: an incremental repair (D* Lite and kin) keeps per-cell state that
  must stay exact across saves and threads. A rebuild in slices is the same code as the first
  build, and its bound is stated: `cells / field_cells_per_tick + 1` ticks (9 for a 1 km area
  at 2 m cells). Navigation does not say which cells changed, only that some did, so every
  field on the area is rebuilt.
- One step to the next cell when standing: without it, 5,445 of the 10,000 rows of the test
  crossing stood for good at wall ends (pushed into a clearance ring, or aiming past a
  corner); with it every row arrives.

Measured on `examples/nav-crowd-10k.scene.json` (10,000 rows in four streams crossing a
1 km area round 64 pillars and two 400 m walls; release, 4 cloud cores): every row arrives by
860 s; 1.73 ms a tick from 120 to 140 s (1,541 rising to 2,541 rows in band 0); 0.9 ms with
none in band 0; 5.5 ms at the peak, when 9,100 rows cross round the anchor in band 0. Band 0
costs grow with its rows (decision 0493), so a game keeps it to what the player sees.

## Consequences

- Rows do not carry components; a game that needs one on a row takes it out.
- `Crowd::state` is large in a saved scene (about 40 bytes a row) and is rewritten at every
  read of the scene, not every tick.
- Not built: shared fields between crowds with the same goal, fields over terrain tiles
  (NAV-6), round-world bands (cells are on the XZ plane).
- The five `crowd_*` operations add about 7 KB to the `all` tool listing and 5.5 KB to
  `all` lean. Their limits in `engine-agent/tests/output_budget.rs` go to 427,500 and
  223,500 (427,080 and 223,135 measured with the operations of 0424 and 0697). The crowd
  operations stay out of the core preset, and the row view of `crowd_info` is listed as a
  plain object.
- The skill page `sproutyard-round-worlds/crowds.md` is listed as an MCP resource, which took
  `resources/list` to 12,081 bytes; its limit in `engine-agent/tests/mcp_client.rs` goes from
  12,000 to 12,500.
