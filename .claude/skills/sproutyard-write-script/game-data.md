# A game's own components and events, and code scripts share

Data a script game shares between entities goes in declared components, not `self.state`:
they are checked, `engine.query` and `observe_query` find them, and they show in saves and
typings. Declare them in `components.json` beside `marionette.json`:

```json
{ "version": 1, "components": {
  "Health": { "description": "Hit points.", "fields": {
    "hp": { "type": "integer", "default": 10 },
    "drops": { "type": "entity[]" } } } } }
```

Types: `number`, `integer`, `boolean`, `string`, `vector` (`{x, y, z}`), `entity` (an id or
null), each also as a list (`number[]`). A field left out takes its default (zero, empty,
null). Names start upper-case and may not be an engine type (`components.shadows`).

Scene files and operations (`entity_create`, `component_set`) write them by name like any
component; wrong values get the usual `scene.*` codes. Scripts use `get`, `set`, `has`,
`patch`, `engine.query`, `engine.spawn` and `engine.clone`. A read always has every field.
Run `script_types` after editing the file; `project_schema` lists them under `game`.

Events: `engine.listen(kind)` in `start` (kept in `EventListen`, part of the hash); every
event of that kind, from `engine.emit` or the engine (`collision_started`, `sound`), reaches
`onEvent(self, event)` on the next tick, listeners in id order. `event` has `kind`, `tick`,
`entity`, `other` and `detail`. `engine.unlisten(kind)` stops it.

Values cross as JSON text, slower than engine components: a field read every tick by
thousands of entities belongs in a job.

## Shared code between scripts

Put code several scripts use in a helper file and import it with a relative path:
`import { clamp } from "../lib/math";` (`.ts` optional). Imports stay inside the project
(the folder with `marionette.json`); no packages, no `import()`. Each file loads once per
world, so a top-level `let` in a helper is shared by every script and is not saved: it is
reported as `script.module_state`. Refusals: `script.import_missing`,
`script.import_outside`, `script.import_bare`, `script.import_dynamic`. `script_reload`
lists the `changed` files and the scripts they `reached`.
