# 0930: Games written by any model are limited, mapped and checked before they build

Date: 2026-12-25. Status: accepted (a plan; packages SAF-1 to SAF-6 in
`docs/ai/roadmap/game-safety.md`, numbers 0931 to 0936). Focuses 1 (modularity), 2 (limited
context), 3 (performance).

## Problem

A model with fewer safeguards than the engine's usual agents may write a game with the engine:
by mistake or on purpose, its code may reach files, the network, other programs or the keys of
the person who builds it. The engine should (1) limit what a game's code can do, whoever wrote
it, (2) check a game before it is built and show the person what is risky, and build only once
they approve, and (3) build in a place that cannot reach the network or keys. A check should
read only what changed and what touches it, from a map of the game that the engine makes from
the files on disk. The model that wrote the game never supplies that map: it could leave its
own code off.

## What there is today

Main at b1e3026. "Tried" means run on a throwaway test (kept outside the repository); "read"
means read in the code at the place named.

| Layer | What it can reach | How we know |
| --- | --- | --- |
| Scripts (TypeScript in QuickJS-ng) | the world through `engine.*` only. `fetch`, `require`, `process`, `std`, `os`, `XMLHttpRequest`, `WebSocket`, `WebAssembly`, `Date`, `performance`, `setTimeout` are all undefined; `Atomics.wait` throws "cannot block in this thread" | tried |
| Script imports | `os`, `std`, `/etc/passwd`, an `https://` address: `script.import_bare`; `../` past the project: `script.import_outside`; `import()`: `script.import_dynamic` | tried; `tests/imports.rs` |
| Script time and memory | 50,000 interrupt checks a call, 64 MiB a world, stack bound; a loop or a full heap becomes an event | `engine-script/src/lib.rs` (`STEP_BUDGET`, `MEMORY_LIMIT`), `tests/misbehaving.rs` |
| Code from strings | `eval` and `new Function` run, inside the same sandbox | tried. Harmless to the machine, but text a check reads is not then the code that runs |
| Jobs (job TypeScript to WebAssembly in wasmtime) | `env.trap`, `env.to_int32`, `math.*`, `noise.*`; a time limit through epochs | `engine-jobs-ts/src/runtime/native.rs` (`linker`) |
| Mods | native code refused by name and by first bytes; `.wasm` limited to the job imports; reads confined to the game | `engine-mods/src/check.rs`, decision 0620; `engine-host/src/files.rs` (`allowed`) |
| A game's own reads | confined only while mods are laid. A game without mods reads any path its scene names | `engine-host/src/files.rs` (`allowed` checks `CONFINED`) |
| Models while a game plays | a game opts in with its own budget; every paid call stays under the person's spend cap | decision 0665; `engine-providers/src/spend.rs`. The spend ledger is `<project>/.sproutyard/spend.jsonl`, inside the game folder, so the code's author can edit it |
| Keys and personal addresses | never in a project: `providers.json` refuses unknown fields; addresses live in the per-user file | `engine-providers/src/lib.rs`, `endpoints.rs` |
| A game's own Rust code | anything the person's account can do, at build time (`build.rs`, macros, every crate's build script) and at run time | `cargo` semantics |
| Building it | `sproutyard package` runs `cargo build --locked` with the caller's whole environment, network on, any `.cargo/config.toml` of the game honoured | `engine-package/src/lib.rs` (`build_binary`) |
| Dependencies | the engine's lock is checked for licences in the gate and for advisories nightly; a game's lock is not checked at all | decision 0648 |

So scripts and jobs are already well boxed, and the plan adds little to them. A game's own
Rust code is where nearly all the risk is: nothing limits it today.

Hashing every file of a game is cheap: 2,174 files (35 MB) in 0.18 s and a 1,316-file game
(53 MB, 215,000 lines of Rust) in 0.15 s on 4 cloud cores, warm cache.

## Decision

Six packages, in this order (details in the page):

1. **SAF-1, the game map.** `sproutyard check map` walks every file under the game folder
   (symbolic links named, never followed), knows each by its first bytes and not its name,
   hashes it and records what it uses: script and job imports through the engine's own
   resolvers, the paths a scene names, a Rust crate's modules, dependencies, build script and
   cargo settings. Each file gets a reach: files, network, other programs, keys, native code,
   build-time code, code from strings.
2. **SAF-2, findings and the bad-game set.** Rules per layer turn the map into findings with
   stable codes. A set of small planted bad games proves each rule fires, and the proof games
   prove a clean game shows none.
3. **SAF-3, approval.** `sproutyard check` lists only what changed since the last approval,
   with its neighbours on the map. Only a person approves, at a terminal: no operation, MCP
   tool or file in the game can. Approvals live in the per-user folder, by file hash.
   `package`, and the build of a game's own binary through the engine, refuse an unapproved map.
4. **SAF-4, tighter limits at run time.** Every game's reads are confined to its folder, the
   engine's assets and the folders the person laid; the spend ledger moves out of the game
   folder; network addresses a game may use are the ones its approved map names.
5. **SAF-5, the locked-down build.** Dependencies are fetched once, from the approved lock
   only; the build runs offline with an environment cleared to a short list, the game's cargo
   settings refused, and, where the machine offers one, inside an OS sandbox with no network
   and only the build folder writable.
6. **SAF-6, a review pack.** For a second reader (a person, or a model that did not write the
   game), the changed files and their neighbours with the findings beside them, inside a token
   budget. Its verdict is advice; the person still approves.

## What this cannot catch

- **A game's own Rust code.** Reading Rust source cannot prove what it does. Macros (its own and
  its crates'), re-exports, generated code and plain logic can hide a call from any pattern,
  and an approved crate can turn bad in a later version. The map catches the lock change, not
  the intent. The locked-down build protects the building machine only: the built game runs
  with the player's rights. A game that may use the network for play can send what it knows
  to its own server.
- **Scripts and jobs.** A bug in QuickJS-ng (C code) or in wasmtime could let code out of its
  sandbox; the nightly advisory check (0648) and the hostile-input fuzzing narrow this, they do
  not close it. Inside the sandbox a game can still mislead its player (a screen asking for a
  password), spend its model budget, show offensive content or run slowly.
- **The map.** A file of a kind the engine does not know is shown as unknown, not understood.
  A path built at run time from strings cannot be followed, only flagged.
- **The writing model's own shell.** None of this applies to commands the model runs itself on
  the machine. Run it where it has no keys and nothing to harm (a container or a cloud
  machine), and let it build only through the engine.
- **A bad developer.** The engine is open source; anyone can remove the check. It protects the
  person building with a model they do not fully trust, not the players of someone else's game.

## Rejected

- **A map the model writes.** The model that wrote the game could leave its code off.
- **Scanning only what changed, without the map.** A changed helper changes what every file
  that imports it can do; only the edges say which files to read again.
- **A list of banned words over the whole game.** Cheap to dodge and noisy on clean games; the
  rules read the parsed code and the cargo data instead.
- **An OS sandbox written in the engine on Windows.** It needs AppContainer or job-object calls,
  which are `unsafe` FFI; SAF-5 uses tools the OS ships first and brings any FFI to the owner.

## Consequences

Modularity: a new crate `engine-check`, used by the CLI and `engine-package`; nothing in the
simulation changes, so hashes and replays stay the same. Limited context: an agent reads only
the changed part of a game. Performance: the map costs well under a second for the largest
game known; the locked-down build costs one fetch step.
