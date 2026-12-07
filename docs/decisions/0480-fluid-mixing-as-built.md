# 0480: Fluid mixing as built: fixed places, owed fractions, meetings when they begin

Date: 2026-12-07. Status: accepted. Package PHY-8 (design: decision 0719; core: 0477).

## Context

Decision 0719 let a type dissolve in another (up to two per layer) and let two types report
where they meet. Building it on the PHY-5 grid left four questions: where a dissolved
amount lives in a slot, how it moves without making or losing a cubic centimetre, how faint
traces keep moving when only whole cubic centimetres move, and how often a meeting is told.

## Decision

- **Types file keys.** `dissolves_in` (a list of carriers, first choice first, at most 4)
  and `meet` (other type to an event name, 1 to 64 bytes). Refused with `fluid.types`: an
  unknown or repeated type, a carrier that itself dissolves, a third type dissolving in one
  carrier, the same pair named on both types.
- **Fixed places.** Each carrier's dissolving types get places 0 and 1 in file order
  (`Consts::solutes`); every slot keeps `dis: [u64; 2]` by place. Two cells always agree on
  what place 0 holds, so a flow never needs a free place on the far side and nothing is
  ever refused. A dissolving type in its own layer joins the first carrier present in the
  cell (after a step, and at once when added there).
- **Shares that sender and receiver agree on.** A slot sends of each dissolved amount the
  share `moved / vol` of the whole cubic centimetres it moves, split over the faces in
  proportion (floor, the rest to the last face that moves); a slot that sends all it holds
  sends all that is dissolved in it. Both sides compute this from the state before the
  step, so the dissolved total is exact like the carrier's. Dissolved volume adds no depth.
- **Owed fractions (`drem`, 1/2^32 cm3 per slot and place).** With plain floors, a place
  holding less than `vol / moved` never moved: a trace stuck behind a plume for ever, and in
  a slow pond nothing dissolved moved at all. The fraction is carried to the next step, as
  the carrier's `carry` is, so 1 cm3 in 10,000 moving 10 a step leaves in about 1,000
  steps. An emptied place keeps no owed part, so the saved state stays canonical.
- **Taking.** Taking a carrier takes its dissolved types in proportion (all with the last
  of it) and the ledger counts them removed; taking a dissolving type takes its own layer
  first, then from carriers. Sinks, edits and open edges all go through this.
- **Saved state.** A slot with something dissolved writes its type id plus 256, then its two
  volumes and two owed parts after the carries; a state without any reads and writes as
  before (all PHY-5 bytes unchanged).
- **Meetings are told when they begin.** Telling every meeting cell every step filled the
  event log (16,384 events) within seconds of a flood reaching lava and pushed every other
  event out. Event `fluid_meet` (`name`, `a`, `b`, `cell`, `at`) now comes once, in the
  step a cell's meeting begins, at most 32 a step by cell order. The set of meetings after a
  step is rebuilt from the state when a scene loads, so a loaded run tells what a straight
  run does. `fluid_read` lists the meetings there are now (first 32) instead of a separate
  `fluid_meets` operation (the listing limits of 0477). The two new answer fields still
  took the full listing to 403,530 bytes (405,973 with ANI-8's `anim_bake_crowd`); its limit went to 407,000 (0657).
- **Cost.** A field with no carrier type skips every dissolved array (no copies in the
  step). A field with `meet` rules scans its cells after each step that moved something;
  256 x 256 cells with half of them meeting cost 0.5 ms a scan; a still field skips it.

## Consequences

- Drawing tints by dissolved amounts when WLD-10 draws fields: `sample` and `fluid_read`
  already give each layer's dissolved shares.
- A dissolved type does not settle out when its carrier dries to a film; it stays in the
  last slot until the carrier moves on. Sediment, if a game wants it, is a sink or a script.
