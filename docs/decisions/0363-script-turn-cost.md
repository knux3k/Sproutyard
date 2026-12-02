# 0363: The script stage keeps its bookkeeping between ticks

Date: 2026-12-02. Status: accepted. Package SCR-3. Focuses 3 (performance), 1
(modularity: no change to any game's scripts or results).

## Context

FOCUSES.md listed "script games allocate 900 to 2,200 times per tick". Measured again first
(`perf_suite`, `only: ["sim/game-"]`, release, 4-core cloud VM, counted Rust heap): the six
proof games made 383 to 646 allocations per tick, idle. A heap profile (valgrind `dhat`, the
release CLI, 1,000 ticks) put 300 to 400 of them in the script stage, all bookkeeping:

- the id and name maps rebuilt every tick, one copied `String` per named entity (150 per tick
  in one game) plus the map nodes, and a second copy of the id map;
- four query states made every tick (about ten allocations each);
- every component name passed to an engine call, and every field name of a component a script
  writes back, copied out of the script engine as a Rust `String`;
- each scripted entity's state, timers and script path copied before its turn;
- the inbox text copied every turn once an entity had received one message.

## Decision

The rule the package fixes holds: whatever reads `ScriptState`, `ScriptTimers` or
`ScriptInbox` outside the stage sees the same bytes as before. Every pinned hash is unchanged
and `perf_compare` reports identical outputs for the six games.

- The id and name maps live in the host and are moved into the bridge for a tick and back
  (moves, no copies). At the start of a tick a check that allocates nothing compares them
  with the world (same entity under every id, the same count, every name mapping to the
  lowest id that has it, no entry left over); only a difference rebuilds them.
- Query states are kept in the host, each with the world it was made for; another world
  makes a new one instead of the panic a mismatched query state would cause.
- Engine calls take names as script strings read in place (`CString`), and the write-back
  path looks fields up by the type's own field names after counting the object's keys.
- A turn's starting texts are made into script strings straight from the components before
  the world is lent; the script returns a state or timers text only when it differs from the
  one it started from, so Rust no longer keeps a copy to compare. The inbox and entity names
  reach the script the same way.
- Turns are ordered with an unstable sort keyed by (id, query position): the same order as
  the stable sort, without its buffer.

## Result

Allocations per tick (proofs/performance.md): lantern-keeper 383 to 101, ember-run 601 to
238, cloudstep 567 to 270, crystal-ward 513 to 278, dust-circuit 646 to 285, signal-yard 635
to 281. 1,000 scripts that read and write their `Transform`: 19,526 to 2,091. The script
stage itself is now about 30 per tick in a proof game; what remains per scripted turn is the
argument list rquickjs allocates for every call and the boxed copy a component write makes.
Tick times moved within this container's noise (`perf_compare` p50 noise 12 to 74 percent).

Crystal-ward falls by 46 percent, not half: its remaining allocations are outside scripts
(physics about 155 per tick, query states made every tick by other stages, the scheduler).
Those are other crates' files; a later package that caches their queries closes the rest.

## Not chosen

- Keeping the parsed `self.state` object between turns instead of parsing the text each
  turn. A script may keep a reference to its state and change it outside its turn; reusing
  the object would carry such changes into the next turn, which today's code drops. It would
  also need a way to see writes without turning the state into text, which is the cost it
  would save.
- Writing a component in place instead of inserting a boxed copy: needs a new call in the
  core registry; the copy is one allocation per write.
