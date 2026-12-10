# 0484: Gases on fluid fields as built: column totals moved upwind by the wind

Date: 2026-12-10. Status: accepted. Package PHY-12 (design: decision 0719; core: 0477;
wind: PHY-7; weather: 0423, 0424).

## Context

Decision 0719 asked for airborne quantities on the same grid as the liquids: smoke, spores,
a heavy gas, a greenhouse gas a game counts. They must be moved by the wind and spread,
with a heavy gas gathering in low ground. Like the liquids, they must be conserved, saved
in the scene and deterministic, at about 0.2 to 0.4 ms a tick for two gases on a big coarse
grid. It is not an atmosphere.

## Decision

- **Types.** A type with `"phase": "gas"` in the types file is a gas: `diffusion` (m2/s,
  0 to 100) and `settle` (m/s down slopes, 0 to 10; a heavy gas). Gases are kept apart
  from the liquids (`Types::gases`, their own ids), so liquid code never sees them. A gas
  may not have `dissolves_in` or `meet`. A file needs one liquid, and holds at most four
  gases.
- **State.** Component `FluidAir { gases, chunks }` on the field entity: `gases` names the
  ones it carries (empty: every gas of the file). Per coarse cell it keeps the column total
  of each gas in cubic centimetres, the liquids' unit. `chunks` holds one string per chunk
  of 32 x 32 cells that holds any gas (`"<chunk>:<base64>"` of LEB128 amounts, the same
  codec as the liquids), written only for changed chunks.
- **Step.** It runs with the coarse step, every `every` ticks, after the liquids.
  - **Integer and upwind.** Each cell sends a 16-bit fixed-point share of what it holds
    through each face. The shares are: the wind's component along that face times the step
    over the cell; diffusion (capped at a fifth a face); and for a heavy gas, its settling
    speed toward each lower neighbour, full on slopes of 1 in 20 and more. Their sum is
    capped at all of it. Every cell then takes what its neighbours sent.
  - **Conservation.** The total is exact. What crosses an open edge is counted removed; a
    closed edge or a wall (ground at `WALL_UM`) passes nothing. "Lower" is the liquid
    surface where there is liquid, so a heavy gas lies on a lake as on ground.
  - **Threads.** Both passes run in bands of rows on `Jobs`. One pass only reads amounts,
    the other only reads sends, so any thread count gives the same bytes.
- **Wind.** It comes from the weather module's per-cell wind (`WeatherAccess::wind`) where
  the weather covers the point, else from the global `Wind` with its gusts. It is read
  once per 8 m block of cells: gusts and weather cells are far wider, and reading it at
  every cell was most of a step.
- **The rest as for liquids.** `FluidSource`, `FluidSink` (`kind` "" takes gases too), the
  ledger, `fluid_edit` add and remove, `volume` and the scripts' volume, add and remove
  calls all take gas names. `sample` lists gases as cubic metres in the column per square
  metre. `fluid_read` points list them after the liquid layers in that unit, so no schema
  grew. `summary` totals include them.

## Measured (cloud Linux, 4 cores)

`cargo test -p engine-fluid --test air`:
- The ledger is exact over 3,000 ticks of a smoke source, a sink of every type, a
  chlorine fill and a removal.
- A plume's centre moves 59.89 m in 30 s of a 2 m/s wind. Upwind schemes smear a plume but
  move its centre at the wind's speed.
- On a valley a quarter of the area wide between slopes of 1 in 4, chlorine (settle
  0.5 m/s) ends 97% in the valley after 40 s, while smoke stays at 25%.
- The same bytes come out on 1 and 4 threads and after save, load and continue.

The reference size is 256 x 256 cells with two gases everywhere in a 3 m/s wind: 1.8 ms a
step, 0.46 ms a tick stepped every 4 ticks (`--release -- --ignored`). That is a little
over 0719's 0.4 ms; the wind read and the liquid surface heights are a third of it.

Example and stability mode `fluid-gases`: smoke from a chimney blows out of an open
valley, and chlorine leaking upland drains to a scrubber beside a lake.

## Not done

Gases live on the coarse grid only (fine tiles do not carry them). There is no vertical
structure, so a gas does not rise or pool by height above the ground. Liquids do not
dissolve or release gases.
