# 0694: Dialogue and choices kit

Date: 2026-12-11. Status: accepted (KIT-12). Focuses 1 (modularity), 2 (limited context),
3 (performance).

The kits area had no spare number left (0670 to 0679 are all on packages), so this record
takes a spare of the neighbouring block, listed on KIT-12's "Decisions" line, as the grid
kit did with 0684. It first took 0685; the car kit merged with that number while this
package was built, and 0686 and 0690 to 0693 were on open pull requests, so it moved to
0694. It needs no row in DECISIONS.md.

## Decision

- The kit `dialogue` is `dialogue.ts` (a module: `dialogue`, `init`, `open`, `close`,
  `active`, `update`, `onMessage`), two panels to place with `prefab_instantiate`
  (`box.prefab.json`, `choices.prefab.json`), `demo.ts` (a box script to copy),
  `guard.dialogue.ts` (an example with three endings) and `dialogue.actions.json`.
- A dialogue file is a small TypeScript module: two header lines, then the text in one
  template string handed to `dialogue(file, text)`. The text is line based: `== node`,
  `Speaker: words`, `~ set|add|emit|send ...` effects, `-> node` or `-> END`,
  `* words -> node` choices, and `[key op value and not key]` in front of any of them as a
  condition on the game state (`engine.game`). The header of `dialogue.ts` is the reference.
- The text is checked when the script loads. Every problem is listed with a code
  (`dialogue.syntax`, `dialogue.duplicate_node`, `dialogue.bad_link`, `dialogue.empty`),
  the file and the line, sorted by line, and thrown as one error. The engine reports a
  throw at load as `script.load` and refuses the scene, so `run` and `test_run` stop on a
  broken link before the first tick. Lines are counted from the line
  the text opens on (the second, after the usual two header lines); a file laid out
  another way passes that line as the third argument.
- The box script holds a table of its files by name; `open` and the message
  `dialogue_open {file, node}` name a file from it. A game writes its own box script from
  `demo.ts`, so the kit needs no list of files of its own.
- Everything that changes is in `self.state.dialogue` (file, node, position, typed count,
  mode, listed choices, last ending) and in the two panels' components. A save taken at a
  choice list loads into the same list and goes on to the same hash.
- The text panel types `cps` characters a second and writes its `UiContent` only when the
  count changes. `dialogue.next` (Space, pad South, or the panel's NEXT button by pointer)
  shows the whole line, then goes on. The last line of a node brings its choices at once.
- Choices are buttons in a second panel with `UiFocusTrap`, so pad, keys and pointer all
  work through the engine's own focus and pointer rules, and focus returns when it closes.
  Only choices whose condition holds are listed; the panel is sized to their number.
- Effects run when the conversation reaches them. A node that runs out with no choice
  left ends the conversation; 64 jumps in one tick close it with `dialogue.stuck`.
- Events: `dialogue.opened`, `dialogue.line`, `dialogue.choice`, `dialogue.closed`,
  `dialogue.missing`, `dialogue.stuck`. Entities tagged with `notify` are told
  `dialogue_opened` and `dialogue_closed` (a game pauses its player there).

## Why not other ways

- A JSON or plain text file read while the game runs: scripts read no files, and a kit
  never changes the engine (area rules). A module is loaded and checked with the scene, is
  packed with the game like any script, and a broken file fails at the same place and in
  the same shape as any other script error.
- A check as an operation or a validator rule: an engine change. `project_validate` does
  not run scripts, so the check is at load, which every run and every test passes through.
- Choices drawn and steered by the kit's own script: a second focus and pointer model
  beside the engine's. Panel buttons get the engine's pad, key and pointer handling and
  the focus trap for free, and behave like the menus kit.
- Dialogue as scene data in `ScriptInit`: no line numbers to report, and long text in an
  escaped JSON string is hard to write and to review.

## Cost

A temporary scene with 100 boxes, each with its two panels, all typing a line at once and
never idle: 9 ms a tick on average, 21 ms at worst, in a debug build on a 4-core cloud
Linux machine (`observe_profile`). One box as in the demo scene: under 1 ms.
The scene is not kept: a game shows one box. No release build was measured.

## Not done

- Translated lines: waits for L10N-1 (string tables). The file keeps words apart from
  links and effects so a table can replace them by node and line later.
- Values inside a line: the labels of a panel do not resolve text tokens yet (decision
  0528), and the kit adds none of its own. Portraits, voice, a text log, per-letter sound.
- A long line wraps as it is typed, so a word can jump to the next row while it grows;
  long choice texts are not wrapped. The file format has no escape for a line that starts
  with one of its marks (`#`, `~`, `*`, `->`, `==`, `[`) or for a backtick.
