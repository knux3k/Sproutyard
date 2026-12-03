# 0131: Marionette Studio: a chat-first window on egui, the AI through MCP, undo through operations

Date: 2026-12-02. Status: accepted.

## Context

The owner wants the engine much friendlier to use for a person, not only for an agent. A design
round picked a chat-first layout: an AI chat column on the left, the live game on the right,
each AI change shown as a card (the values that changed, the test result, Keep and Undo), a
focus mode with only the game and one input bar, a working view with a Stop button, a review
view and a new-project screen, in light and dark themes. The AI must work on a subscription,
not only with API keys. The scene editor (0130) draws its panels as bitmap-font UI draws, which
cannot carry chat text, text input or proportional type. Questions: which UI toolkit, how the
window talks to the AI, how a change is shown and undone, and how it stays optional.

## Decision

- **Crate `marionette-studio`**, included by the CLI's `studio` feature (on by default for the
  `marionette` tool). Game binaries depend on the CLI with default features off, so no game
  links it. The crate does not depend on the agent crate: the caller passes a `StudioHost`
  (load, run an operation, read and restore the scene text, run the checks, start the AI).
- **Toolkit: egui 0.38 with egui-wgpu and egui-winit.** It is pure Rust (MIT OR Apache-2.0), on
  the same wgpu 30 and winit 0.30 the renderer already uses, so the studio shares the device and
  adds no C libraries. Immediate mode keeps the UI a function of plain state (`Studio`), which
  tests drive without a window. Rejected: growing the bitmap-font overlay (no text input or
  proportional text, months of toolkit work); a web view (Tauri, wry: a browser engine per
  platform, a second rendering path for the game view, harder headless shots); Iced or Slint
  (their own renderer stacks to share the wgpu device with; heavier to embed a game texture).
- **The look is data** (`theme.rs`): one token set per theme (tuned neutrals, no pure black or
  white), an 8 point spacing grid, five type sizes in Inter (SIL Open Font License, cut to
  Latin, 56 KB per weight, license in `crates/marionette-studio/fonts/OFL.txt`; the only font, since egui's bundled fonts carry a licence 0648 refuses), flat fills with
  hairline borders as the only elevation, no gradients or glow, 150 ms state fades. Buttons,
  chips, tabs and icons are drawn by hand so hover, pressed, focus ring and disabled are the
  designed ones, not egui's defaults.
- **The game view** is the engine renderer drawing into an sRGB texture each frame; egui shows
  it through a plain-UNORM view of the same texture (egui treats texture values as gamma
  encoded), so the picture is not converted twice.
- **The AI is a coding agent program, never a model API call.** Default: Claude Code
  (`claude -p ... --output-format stream-json`) with `marionette mcp --tools core --lean` as its
  only MCP server, so a subscription works and the agent changes the scene through operations.
  `MARIONETTE_STUDIO_AI` replaces the command (`{prompt}`, `{mcp_config}`, `{scene}` filled in;
  without `{prompt}` the request goes to standard input); lines that are not Claude Code JSON
  are shown as plain text, so other agents work. The child is started with
  `marionette_host::spawn`, read on two threads into a channel, its error output and reply text
  bounded, and it is killed with the window.
- **A change card is a diff of the scene file** before and after the AI turn: rows per changed
  value (vectors and colors stay one row, 24 rows at most), plus the operation calls that undo
  it (`entity_create` for removed entities, `entity_update` with the old components and name,
  `entity_delete` for added ones, `resource_set` and `resource_remove`). Undo runs those calls;
  undoing an older card first undoes every later change still in place, newest first, so each
  undo runs on the scene it was made against. If an undo call is refused part way, the saved
  text is written back whole (`write_replacing`). Keep only marks the card; history stays
  undoable from the list under the header.
- **Saved choices**: theme and live edits are kept in `studio.json` beside the per-user
  engine config (never in `config.json`, which holds approvals). Defaults are dark and live
  (owner's choices); flags (`--dark`, `--light`, `--no-live`) apply to one run and are not
  saved; `--shot` ignores the file so pictures match on every machine.
- **Live edits** (owner's choice, on by default; Settings tab or `--no-live` turns them off):
  while the AI works, the studio reads the scene file about four times a second and reloads
  the game when it changed and parses, so each step shows as it lands. The AI writes from
  another process, so polling a small file is the simplest signal; a half-written file is
  skipped. The card still diffs the text from before the turn, so Keep and Undo cover the
  whole request. Off, the game reloads once when the turn ends.
- **The check on each card** is the project's scenario tests (`test_run` on `tests/`), or, with
  no tests, the scene run for 120 ticks (`scene_run`). A failing check turns Keep into Fix it,
  which asks the AI to repair it with the failure text.
- **Suggestion chips** come from the scene (named characters, lights, particles, physics, fog,
  camera), never fixed examples, and do not repeat the request just made.
- **Offscreen twin**: `marionette studio <scene> --shot out.png [--dark] [--focus] [--demo ...]`
  renders the studio with no window (screenshots, and an agent can look at what a person sees).
  `--demo` plays one scripted turn whose edit is a real operation, so its card, check and undo
  are the real ones.

## Consequences

- This first version has the main screen, focus mode, change cards, the working card with
  Stop, problem cards with Fix it, the history list and both themes. Not done yet: the review
  screen (before and after pictures), the new-project screen over `marionette make`, cost and
  time estimates before paid generation, an asset browser, and editor edits (move, copy,
  delete) inside the studio. The Assets tab says so.
- Changes made outside an AI turn (another program editing the scene) are not tracked as cards.
- egui adds about 15 crates to the CLI build; games are unaffected.
- Focus check: modularity (own crate and feature, host trait, any agent program), tokens (the
  agent gets only the core operation group with lean schemas and a short note; replies are
  plain sentences while the card shows the values), performance (UI is a few hundred shapes;
  the game texture follows the view size), graphics (the game view is the engine renderer with
  MSAA, unchanged).
