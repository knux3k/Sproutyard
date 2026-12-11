# 0514: The system clipboard belongs to the window host

Date: 2026-12-11. Status: accepted. Roadmap package INP-3. Focuses: modularity checked.

## Decision

1. Copy and cut in a text field write `ClipboardRequest { serial, text }` (a new serial per
   request, never hashed). The window puts the text on the system clipboard once per new
   serial; headless runs, tests and replays never touch the clipboard.
2. Paste is input: on Ctrl+V (Cmd+V on macOS) the window reads the clipboard and queues its
   text as `text` events of at most 1024 bytes each (at most 16, the rest is cut). The
   recording holds the pasted text, so a replay needs no clipboard.
3. The window uses the `arboard` crate (default features off, no image support) behind the
   `engine-render` cargo feature `clipboard`, on by default. The clipboard is opened on first
   use; failures (a desktop without one) are counted and ignored.

## Why

The clipboard is the person's machine, not the game's state: what came from it must be in the
recording like a key press, and nothing a tick computes may depend on reading it.

## Rejected

- A clipboard inside the engine only: copy and paste would not work with other programs.
- Reading the clipboard from the simulation: a replay on another machine would paste other text.
