# 0733: A script turn parses its own state on first use; other entities' state is parsed once per text

Status: accepted

## Problem

`kit-enemies-crowd` (200 enemies with the enemies kit, four players) was over its 20 ms
tick budget on a desktop CPU in every run (p99 about 23 ms). The script stage was 95% of
the tick, and two thirds of that was JSON: every turn parsed its own `self.state` and
stringified it again, even the four turns in five where an enemy only checks whether it is
its thinking tick and returns; and every enemy that looked at the players parsed each
player's state (the component's JSON, then the text inside it) through a fresh handle,
about 200 parses a tick of the same four texts.

## Decision

- `self.state` of the entity whose turn it is is an accessor until first used: reading or
  setting it parses the text then. A turn that never touches it keeps the text as it was,
  with no parse and no stringify. The first turn always goes through, so the first saved
  text is the stringified one as before.
- `Entity.state` of another entity reads the bare text through a new host call
  (`h.state`) and keeps one read-only view per entity id with the text it came from. Every
  reader of the same text shares the view; a changed text is parsed again. The map is
  cleared when it reaches 4,096 ids, so ids of removed entities cannot pile up. A handle
  still keeps the view it first saw, as before.
- The enemies kit keeps each enemy's `think_every` in a module map by id, so an enemy off
  its beat returns before reading its state. The map is only a copy refreshed on every
  read: a loaded save starts it empty and the turns come out the same.

## Consequences

- Results are unchanged: every scenario and kit test hash, the drift hash and the crowd's
  state hash over 600 ticks are the same before and after.
- Release build, cloud VM, three alternating runs each: the crowd's stability tick p99 went
  from 9.3 to 11.6 ms to 4.5 to 5.9 ms; `perf_sim` average 7.5 to 8.0 ms to 3.5 to 3.6 ms;
  allocations per tick 3,211 to 1,131. The desktop CPU number waits for the next owner
  pass; from the same ratio it should be about 11 to 12 ms, under the 20 ms budget, which
  stays as it was.
- A script that wants this saving checks its cheap conditions before touching
  `self.state`. Thinking turns still pay one parse and one stringify of their state; a
  smaller state costs less.
- Test: `engine-script` `state_reads` (readers see the last finished turn and follow a
  changed text; an untouched state keeps its text; a restored snapshot continues the same).
