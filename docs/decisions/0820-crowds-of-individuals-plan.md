# 0820: Crowds of individuals planned as NAV-8, NAV-9 and ANI-12

Status: accepted.

## Problem

A god game wants cities of hundreds of people, thousands across its world, each with a
home, work, friends and quarrels of their own. NAV-5's crowd rows (0492, 0493), CORE-10's slow
systems, KIT-20's workers (0703) and ANI-8 and ANI-10's crowd drawing (0465, 0466, 0469) carry
most of it. Checked against the code at a7de1f7, three things stand in the way:

- A crowd holds at most 64 goals and keeps 16 flow fields, each a Dijkstra over every cell of
  its area (`MAX_GOALS`, `MAX_FIELDS` in `crates/engine-nav/src/crowd.rs`). Rows that each
  head somewhere of their own, and change their minds, do not fit.
- No supported call tells which rows stand near a row: `crowdCount` with `near` scans every
  row for each question and returns a count. Rust code can read `CrowdWorld::rows`; scripts
  cannot.
- A drawn copy (`CrowdCopy`) carries one tint for its whole model.

The game also asked whether a row keeps its index. It does: across bands (a row changes band
in place), take and put (an `Out` row keeps its slot), saves and snapshots (`encode` writes
rows by position, free slots inside a chunk included). A new row takes the lowest free slot.
The engine has no generation number and sends no event when a row is freed: `crowdRemove` is
the game's own call, but a `CrowdSpawn` fills slots and a destroyed taken-out entity frees its
row without one.

## Decision

- Three packages on a new page, `docs/ai/roadmap/crowd-lives.md` (the navigation and
  animation pages have no spare numbers): NAV-8 rows with places of their own, NAV-9 who
  stands near whom, ANI-12 crowd copies that look like individuals. Numbers 0821 to 0829 are
  set aside for them; 0826 to 0829 stay spare.
- Row reuse needs no package: a game that keys its tables by row index writes an id of its own
  into the row's tag or one of its two numbers when it adds the row, and checks it on reading.
  A freed slot reads zero, a reused one another id. Engine-made ids are listed as later.
- The engine stays mechanism only: no personality, tie, mood or dye in any package. Where a
  row goes is in the state text; how a copy looks is not.
- Order: NAV-8, NAV-9, ANI-12; one thread at a time in `crowd.rs`.

## Focuses

Modularity: all opt-in, beside the existing crowd. Context: one page, three packages. Performance:
each states a cost against the 11.1 ms headset frame. Graphics: copies that differ with no extra
draw.
