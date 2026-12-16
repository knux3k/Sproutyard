# 0755: Saves in a page: a save folder in memory, kept in IndexedDB

Date: 2026-12-16. Status: accepted (package PLT-2, part `saves`). Focuses 1 (modularity),
2 (limited context). Its jobs companion is 0759.

## Context

`SaveStore` wrote with `std::fs` (temporary file, flush, rename, backup, parts folders), and
`SaveWriter` wrote on its own thread. A page has neither a disk nor a second thread, and
`std::process::id` and `SystemTime::now` panic there.

## Decision

- `engine-save` gets one seam, `disk::Disk`: a folder on disk (`std::fs`, as before) or a
  `MemoryFolder` (a shared table of file names and bytes, plus the names changed since the page
  last copied them). `SaveStore` does every read, write, rename, removal and listing through
  it, so the crash-safe steps of a write are the same on both. `SaveStore::in_memory` makes a
  store on a memory folder; its paths start with `/saves`.
- `SaveWriter::on_caller` writes each save inside `submit` on the calling thread; on wasm32
  `SaveWriter::new` returns one. `SaveHost::with_store` takes a store already made.
- In memory there is no clock and no other writer: temporary files are all left-overs, and
  their tag is 0 instead of the process id.
- The page (`play.html`, also the web package's `index.html`) puts the stored files back with
  `saves_restore` before `Game.start`, and after every frame copies the names `saves_changed`
  gives (`saves_get`, or a delete) to IndexedDB in one transaction, so a save, its backup and
  its parts land together. Keys are `<pack path>|<file name>`, one space per hosted game.
  Without storage (a private window may refuse it) saves last as long as the page.
- The player runs the save host after every tick like the window does (requests, loads,
  autosave, slot actions); scenario runs with `saves` save into a fresh memory folder and get
  the native hash.
- The migrations file is a game file and is read through the file layer (a packed game has it).

## Limits

- Browsers cap a site's storage and may clear it; the page does not ask for persistent storage
  (Firefox would prompt).
- F5 and F9 are the browser's (reload, nothing): quick save and quick load are not bound in a
  page; games save through `engine.save` and their own menus.

## Rejected

- localStorage: strings only (base64 adds a third), about 5 MB per site, and synchronous.
- Writing each file to IndexedDB from inside the store: IndexedDB is asynchronous, and the
  store's steps must finish before the next tick reads the slot list.
