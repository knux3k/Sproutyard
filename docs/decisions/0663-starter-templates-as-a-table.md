# 0663: Starter templates as one table entry each, in their own folder

Date: 2026-12-06. Status: accepted (AI-6). Focuses 1 (modularity), 2 (limited context).

## Decision

- A genre template of the game starter (decision 0150) is one folder
  `crates/marionette-starter/src/templates/<name>/`: its game script `game.ts` (with the
  CONFIG markers and the autopilot) and a `mod.rs` holding one `static DEF: TemplateDef`.
- `TemplateDef` is data plus four short functions. Data: name, one-line description (the
  brief schema's text), the genre choice's meaning, the pitch verb, the prompt words that
  pick it, its views, the kits it uses, the goal its proof checks, the README controls line,
  the enemy's map mark, default counts when the brief may set them, the asset slots per view
  (each with where the keyword reader's description comes from) and its own input actions.
  Functions: the level generator, its own CONFIG numbers, its camera and lights, and the
  proof budget (ticks the autopilot may play before the level counts as unwinnable).
- The win rule is shared, not per template: the script records the event `won` and sets
  `result` and `wonTick` in the game entity's `ScriptState` (`templates::WIN_EVENT`).
- Registration is one line, `templates![maze, platformer];` in `src/templates.rs`. The
  interview, the keyword reader, the brief check, the asset lookup, the files and the tests
  read only the table; tests keep every folder registered and keep the shared files free of
  any template's name.
- `Template` in a brief stays the template's name in JSON. Its schema is built from the
  table and is byte for byte the schema before (`marionette ops` output unchanged).
- Maze and platformer moved first with unchanged output: one digest over six made games
  (every view, difficulty and size; files, levels, scripts, scenes, pinned test hashes) and
  over the interview and brief answers is the same before and after (decision 0664).

## Why

- A static array of structs with function pointers is how a C program keeps a fixed set of
  handlers: no allocation, no trait objects, nothing parsed at run time that could fail, and
  the compiler checks every entry. A template author reads one
  file of 250 to 350 lines, not five.
- The parts that differ between templates really are code (level generation, camera
  framing); the rest is data in the same file, next to the code that uses it.

## Consequences

- A new template (packages TPL-1 to TPL-10) adds its folder and one name. Wording in the
  interview that only one template uses takes `{template}`; the list of genres is built from
  the table.
- The keyword reader fills `player`, `enemy`, `pickup` and `goal` only where the template
  has the slot, so a template without enemies needs no special case.

## Rejected

- Templates as JSON files read at run time: every read would need an error path, and the
  level generator and camera would still be code somewhere else.
- A trait with one implementation per template (`Box<dyn Template>`): a vtable the table
  already is, with more indirection and less to read.
- Keeping the enum and matching in each shared file: every new template would touch five
  files, which is what this package removes.
