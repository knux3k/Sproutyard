# 0772: Agent calls refuse what they do not understand and keep files they did not make

Status: accepted. Amends 0023 (agent interface), 0377 (world cells) and 0492 (crowds).

## Problem

The critical read of the engine found operations that did something other than what was asked,
and said `ok`:

- An unknown input field was ignored, so a misspelt filter removed every row and a misspelt
  `dry_run` wrote the file.
- `world_cells_bake` run again on a scene that was already cut replaced every cell file with an
  empty one. `crowd_remove` with an empty `rows` list emptied the crowd.
- A read-only server still wrote through operations that open files themselves, and through a
  run's `saves`, `bindings` and `settings`. A client of `sproutyard mcp` could have
  `agent_bench` start any program.
- A kit update replaced the game's own file when the kit had left that file alone at install.
- `state_bisect` against a recorded trace could compare no tick and report no difference.
- `project_validate` returned every finding of every file, hundreds of kilobytes in one answer.

## Decision

- Inputs are checked against the operation's own JSON Schema before it runs: a field the schema
  does not have is `agent.bad_input` and lists the ones there are. A game's own operation that
  takes a serde alias, or a field its schema skips, must name it in the schema. Nested types
  with `deny_unknown_fields` go on checking themselves.
- `world_cells_bake` refuses while its folder holds any cell file, and `terrain_tiles_create`
  while a tile it would cut exists, unless `replace: true`. `crowd_remove` needs `rows`, a filter
  or `all: true`. An empty `rows` is no rows, for `crowd_goal` too.
- A read-only agent writes only under `.sproutyard/`, and not the spending record there.
  `write_atomic` asks `may_write`, and so does what writes in another way: save slots, replay
  snapshots, mod packs, progress reports.
- A server's client may use only the `standin` of `agent_bench`, also from inside a task.
- A kit's manifest marks files it found and left; an update leaves them again. A manifest
  written before this holds no mark, so there an update can still replace such a file: look at
  the update's `written` list.
- `state_bisect` compares at ticks the trace holds and refuses when there is none.
- `project_validate` is paged like other lists (`offset`, `total`, `failed`, `next_offset`), files
  with errors first; `script_check` gives a `next_offset` too. Other lists of diagnostics inside
  an answer are capped as error answers are.
- The core tool listing stays under its old ceiling: longer texts elsewhere were shortened.

## Consequences

- A call that carried a stray field used to work and is now refused. That is the point: the
  field did nothing. The message names the field.
- A caller that read all of `project_validate`'s `files` reads pages now; `ok` and `failed` cover
  the whole project on every page.
- Proof: `safe_calls.rs` in engine-agent, and the unit tests of `input_keys` and `kits`.
