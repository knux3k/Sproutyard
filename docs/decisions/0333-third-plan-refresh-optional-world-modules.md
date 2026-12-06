# 0333: Third plan refresh: ten optional world modules, nineteen packages

Date: 2026-12-06. Status: accepted. Focuses 1 (modularity), 2 (limited context), 3
(performance), 4 (graphics).

## Context

The owner asked for the roadmap to be reviewed against ten capabilities that games with
large simulated worlds need, each as an optional module any game could use: terrain that
is dug and streamed, large worlds, crowds, hand interaction with any device, procedural
motion, saving the whole simulation, mods, time and scheduling, weather, and spatial
sound. Rules given: off by default and free when off; deterministic and in the state
hash; operations, saved with the scene, readable by game code; game rules stay out; cost
stated, with a headset as the tightest budget. A separate thread designs the fluid module
(decision 0719: PHY-5 rewritten, PHY-7 to PHY-12, WLD-10).

What the review found (the table is in `docs/ai/roadmap/modules.md`):

- Much is on main: saves with versions, migrations and crash-safe writes; pause and
  speed; animation graphs; the pointer; sky and time of day; flat and round navigation
  for a thousand agents; distance sound with voice limits; grab and throw for tracked
  controllers.
- Open packages cover a part of seven capabilities (WLD-3, NAV-2, NAV-4, XR-3, ANI-3,
  ANI-4, ANI-6, NET-6, NET-8, SHP-7, AUD-4).
- Nothing covered: loading a world by position, positions that stay exact far out,
  crowds past a few thousand, one hand interface across devices, work spread over ticks
  on a budget, a weather field, saves written in parts, mod checks and conflict reports,
  sound for thousands of sources, direction round the head.

## Decision

- **Nineteen packages added**: WLD-9 (terrain tiles), WLD-11 (world cells), WLD-12
  (precision and view scale), WLD-13 (far stand-ins), WLD-14 (weather field), REN-14
  (clouds, rain, snow), NAV-5 (crowds in the thousands), NAV-6 (navigation follows the
  ground), ANI-8 (many characters from baked poses), ANI-9 (hand poses, reacting bodies),
  INP-6 (hands with any device), CORE-10 (slow systems in slices), CORE-11 (time groups,
  speed to 64), SHP-10 (saves in parts), SHP-11 (data packs checked and ordered), AST-15
  (one file layer), NET-10 (long replays, report on demand), AUD-8 (many sources), AUD-9
  (sound round the head).
- **Four packages corrected**: WLD-3 gains run-time edits as hashed state in whole steps
  and the ground seam that fluids and navigation read. XR-3 builds on INP-6, where grab
  now lives. SHP-7 needs the file layer (AST-15), not the whole pack format, and leaves
  checks and conflicts to SHP-11. AST-12 builds on AST-15, which is its first step taken
  out.
- **A page for what crosses packages**: `docs/ai/roadmap/modules.md` holds the rules these
  modules share, the review, the seams (operations, queries, data, needs), the seam with
  the fluid packages as agreed with their thread, the order, and the owner's open
  questions with the defaults the packages are written for.
- **Shared mechanisms are packages of their own**, so no module invents them twice:
  loaded cells and distance bands (WLD-11), slices (CORE-10), saves in parts (SHP-10),
  the file layer (AST-15), `Wind` in core (PHY-7).
- **Modules meet through hook resources in core**, never through each other's crates.
- **Detail by distance is measured from simulation anchors**, not the camera, so it is
  the same on every machine.
- **Decision numbers**: the world area had no spare. Its new packages hold numbers no
  package listed: 0375 to 0379 (never set aside), 0447 and 0448 (2D spares), 0423 and
  0424 (frame spares). Other areas use their own spares. The test that keeps one number
  with one package holds.
- **The queue** gains a table for these packages and their lanes. They take about four
  of the eight places, so kits and templates keep moving (an open question for the owner).

- **Code in mods** (the owner's answer, 2026-12-06): sandboxed scripts and sandboxed
  WebAssembly modules, never native code. SHP-7 and SHP-11 say so.

- **The 2D packages have a page of their own** (`roadmap/two-d.md`), moved unchanged:
  with the new world packages and the fluid surface package the world page reached the
  32 KB page limit.

## Why

- Focus 1: each capability is a crate or a component set behind a feature, with a seam
  another game can use without the rest. The review split mechanisms from game rules in
  every package ("the game gives meaning").
- Focus 2: one page tells an agent how the modules fit; each package still stands alone.
- Focus 3: every package carries a "Cost" paragraph with a target and how it grows, and
  must turn it into a budget line. Work that does not need every tick goes through
  slices; work far from anchors drops to bands.
- Focus 4: far stand-ins, clouds and rain, baked crowd drawing and hand poses are the
  drawn side, each presentation only.

## Rejected

- One large "world" package or one crate for all ten: nothing could land or be used
  alone.
- 64-bit positions in `Transform`: it changes the hash of every scene and the cost of
  every system for the few games that need it. A whole-cell component beside it does not.
- Detail by camera distance in the simulation: two players, or a replay, would compute
  different worlds.
- A budget in milliseconds for slow systems: the work done would depend on the machine.
- Weather that adds water, or fluids that wear ground: both are game rules; the modules
  give the readings and the edit paths.
- Editing the fluid packages or WLD-5 here: their thread owns them; this refresh points
  at them.
- A measured head data set for sound direction: a licence to track for a first version
  that a head model can do.

## Not done yet

- The cost targets are aims, not measurements. Each package measures.
- Round terrain, volume terrain and physics far from every anchor are open questions for
  the owner, with defaults.
- Waves were not renumbered, and the "Start next" table of the second refresh was left
  as it stands (most of it is handed out); the next refresh rewrites the whole queue.
