# 0863: A fluid field can step in bands, one each tick

Date: 2026-12-24. Status: accepted. On decisions 0477, 0481, 0468. Focus 3 (performance).

## Problem

A coarse field with `every` 4 works all its moving cells on one tick in four and nothing on
the other three. A large moving sea then costs one long tick in four: a game measured 4.3 ms
on average and 11.8 ms at the 99th percentile, past a headset's frame. Three ways were
measured and offered (bands in turn; the same step spread over the ticks from a frozen copy;
the step on workers beside the next ticks). The game chose bands, needing the water counted
exactly and not today's results.

## Decision

`FluidBands` `{}` on a `FluidField` entity cuts the strip's chunk rows into `every` runs as
even as whole rows allow, and band `tick % every` steps each tick with the usual step length.
Without it nothing changes, hashes included.

- Only the band's cells work out outflows and send. Every cell takes what a band cell sends
  it; a cell outside the band neither sends nor gives its own outflow again (it was sent
  when its band stepped). So each face's flow moves once, from one side, and every cubic
  centimetre is kept, on flat and round fields and under fine tiles (their seam flows count
  only band cells).
- Opposing pipes across a band edge still cancel their momentum as within a band; without
  that a wave piled water against each edge.
- Pass B goes through the band's chunks only. The cells just outside it (the rows beside it,
  and on a round world the cells across face edges) take their share in a small pass of their
  own, from the same old state. Only the band's rows are handed to the job pool, so its few
  pieces spread over the workers.
- Sources, sinks and gases keep their tick (`tick % every == 0`). The band follows from the
  tick, so saves keep their format and a save in the middle of a cycle continues exactly.
- Bands run in the same order every cycle. Alternating the order each cycle doubled the
  bend at the edges under a long wave.

## Measured

Release, 4 cores, a 1 km square sea 2 m deep with eight raised stripes, `every` 4, ms a
tick over 400 ticks (whole step / in bands):

| cells | average | 99th percentile | most |
|---|---|---|---|
| 8 m (128 x 128) | 0.81 / 0.70 | 4.88 / 1.16 | 4.99 / 1.21 |
| 4 m (256 x 256) | 1.36 / 1.61 | 6.67 / 2.43 | 7.28 / 2.74 |
| 2 m (512 x 512) | 4.56 / 5.86 | 26.8 / 8.27 | 29.7 / 8.69 |

The instructions are 8 % more in bands (callgrind, 4 m); the rest of the higher average is
the pool woken four times as often.

Tests (`crates/engine-fluid/tests/bands.rs`): a dam break across the band edges keeps every
cm3 each tick and its front and the water past the dam stay within 10 % of the whole step
(they read 20.5 m and 2.92 m2 against 20.0 m and 2.78 m2 after 8 s); a still sea stays level
and falls asleep; a smooth wave 5 cm high bends at most 3.6 mm at a band edge, less than the
whole step's own ripples (16 mm); fine tiles round a walking focus and a round world's sea
keep every cm3; the same bytes on 1 and 4 threads and after a save mid-cycle.

## Wind in bands

In wind, each tick read the wind over the whole field and woke every wet chunk, so a gusty sea in bands cost twice its whole-step average. In a 1 km field with half of it sea, 0.8 m deep, in a 12 m/s wind at gustiness 0.5, the average was 2.4 ms at 8 m cells and 4.0 ms at 4 m.

Now only the stepping band's rows read the wind, each at this tick, and only its chunks wake. Wind blocks still start every block from row 0, so a band reads the values a whole read gives. The bytes are the same as before (checked at 1.5, 2 and 3 m cells). A field with gases still reads the whole field on phase 0, when its gases step. Read this way, the same sea measured 1.0 / 1.7 ms (average / p99) at 8 m and 2.45 / 3.4 to 4.3 ms at 4 m, against 1.0 to 1.2 / 5.2 to 5.5 ms and 1.75 to 1.84 / 8 to 9.8 ms stepping the whole field every fourth tick.

Test: `a_gusty_sea_in_bands_reads_the_wind_band_by_band_with_the_same_bytes`. It compares against stepping every chunk, on 1 and 4 threads and after a restore mid-cycle.

## Bands across threads

A band steps a quarter of the field each tick, so its jobs are small, and bands gained less from more threads than a whole step did (at 4 m cells on 4 threads, 2.47 ms a tick against 1.74 for the whole step; on one thread 3.11 against 3.00). Two causes were found and fixed:

- The pool gives each worker a run of the pieces it is handed. Pieces with no chunk in the pass's set (dry land, rows outside the band) were handed out too, so some workers got only empty pieces. Each pass now hands out only the pieces with work.
- The wind was read on one thread, a third of a step's time in a gusty wind. Each row of wind blocks is now read on the pool, then copied in row order, so the bytes do not change.

The gusty sea at 4 m now measures 2.31 / 3.5 to 3.8 ms (average / p99). The rest is pass B: it settles the band's rows and the rows next to them, so a band of two chunk rows settles four. That is the price of bands and stays. Splitting pieces into 8, 16 or 32 along X changed little (16 kept). The bytes are the same at 1.5, 2 and 3 m cells, and the band, wind and fluid tests pass.
