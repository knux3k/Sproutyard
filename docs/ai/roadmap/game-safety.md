# Roadmap: games written by any model, limited, mapped and checked before they build

Part of [ROADMAP.md](../ROADMAP.md). Read "Take a package" there, then "Area rules" here and
your package only. Started 2026-12-25 (decision 0930) for a person who builds games with a
model they do not fully trust: the engine limits what the game's code can do, maps the game
itself, shows the person what is risky and builds only what they approved, in a place that
cannot reach the network or their keys. Decision numbers 0931 to 0936 are set aside, one per
package, on each one's `Decision numbers` line. Planned only: no package starts before the
owner has read the plan.

## Area rules

- **The engine makes the map.** Nothing a game holds (a file, a comment, a setting, an index it
  ships) says which files exist, what they reach or what was approved. The map is made from the
  bytes on disk every time; an older map is read only for the hashes it approved.
- **Only a person approves.** No operation, MCP tool, script call or file in the game folder
  can approve a finding or raise a limit. Approvals and the spend ledger live in the per-user
  folder (`sproutyard/` in the user's config folder, beside `config.json`), never in a project.
- **Say what is not caught.** Each package's skill section and its pull request state what its
  rules miss, in plain words. A green check never reads as "safe".
- **Mechanism, not meaning.** The engine reports what code can reach. Whether a game may use the
  network, and which server it talks to, is the person's call, recorded in the approval.
- **No simulation change.** Nothing here runs inside a tick: state hashes, replays and pinned
  tests stay the same, and every package shows it.
- **Cheap.** A map of the largest game known (1,316 files, 53 MB) hashes in 0.15 s on 4 cloud
  cores; a re-check of one changed file stays under a second, measured in each package.
- **No `unsafe`.** OS sandboxes come from tools the OS ships. Anything that would need FFI is
  brought to the owner with the exact code first (CODE-RULES.md rule 1).

**Today** (main at b1e3026; the tries and readings are in decision 0930):

| Layer | What it can reach today | Gap |
| --- | --- | --- |
| Scripts | `engine.*` only; no network, files, clock, timers, `WebAssembly`; imports inside the project; 50,000 checks and 64 MiB | `eval` and `new Function` hide code from a reader |
| Jobs | the job imports only (`env`, `math`, `noise`), a time limit | none known |
| Mods | no native code, `.wasm` with job imports only, reads confined | none known |
| A game's own reads | any path its scene names, unless mods are laid | not confined |
| Spending on models | under the person's cap | the ledger is in the game folder, which the game's author can edit |
| A game's own Rust code | everything the person's account can do, at build and at run time | no check at all |
| Its build | `cargo build --locked`, network on, whole environment, the game's `.cargo/` settings honoured | keys and files in reach of every build script |
| Its dependencies | not checked (the engine's own are, decision 0648) | any crate, from any registry or git address |

## Order

SAF-1, then SAF-2, then SAF-3. SAF-4 any time (it touches other crates). SAF-5 after SAF-3.
SAF-6 after SAF-2. One thread at a time in `engine-check`.

## SAF-1 The game map

- Status (SAF-1): open
- Tier: Opus. Size: M. Wave: 2.
- Needs: none.
- Decision numbers: 0931.
- Touches: new crate `engine-check` (`map.rs`, `kinds.rs`, `edges.rs`), the CLI
  (`sproutyard check map`), `crates/engine-agent` (operation `check_map`, read-only),
  `crates/engine-script` and `crates/engine-jobs-ts` (their import resolvers, made callable
  without loading a world).

**Why.** A check that reads the whole game every time costs too much context for an agent and
too much attention for a person. Only the files that changed, and the files a change can
affect, need reading again. Which files those are must come from the engine, not from the
model that wrote them.

**Build.**
1. Walk every file under the game folder, `.git` and `target` aside. A symbolic link is listed
   with where it points and never followed. Each file gets its SHA-256, its size and a kind
   from its first bytes, then its name: scene, prefab, script, job, shader, Rust source,
   cargo manifest, cargo lock, cargo settings (`.cargo/`, toolchain files), engine settings
   (`marionette.json`, `providers.json`, `*.ask.json`, network and platform settings), image,
   model, sound, font, text, native code (the first bytes and endings of
   `engine-mods/src/check.rs`), WebAssembly, archive, unknown.
2. Edges, each from the engine's own reader: scene to every file a component names (from the
   registry's schema, the same walk the validator does); script and job imports (the resolvers
   of decisions 0361 and 0369); Rust `mod` items to their files, `include!`, `include_str!` and
   `include_bytes!` to their targets; the crate to `build.rs` and to each dependency in
   `Cargo.lock` (from `cargo metadata --locked --offline`). A path the engine cannot follow (a
   string built at run time, a `concat!`) is an edge to "dynamic", which SAF-2 flags.
3. Reach per file, from what it holds: files, network, other programs, environment and keys,
   native code, build-time code (build scripts, proc-macros, cargo settings), code from
   strings. A file's reach includes what its edges reach, so a change to a helper shows on
   every file that imports it.
4. Output: `check/map.json` in the game folder (format `sproutyard.check-map`, version 1), for
   reading only, and a short answer: counts per kind and reach, and, against the last approved
   map (SAF-3), the files added, changed or gone and the files whose reach changed.

**Done when.** The six proof games and the game examples map with every file given a kind and
no dynamic edge they do not hold; a planted symbolic link out of the folder is listed and not
followed; a renamed native library is still native code; changing one helper script marks it
and each script that imports it, and nothing else; the map of a 1,300-file game takes under
one second on 4 cloud cores, and a repeat with no change answers in under 80 lines.

## SAF-2 Findings and the bad-game set

- Status (SAF-2): open
- Tier: Opus. Size: M. Wave: 2.
- Needs: SAF-1.
- Decision numbers: 0932.
- Touches: `engine-check` (`rules.rs`, `rust.rs`, `cargo.rs`), the test set in
  `tests/bad_games/` of `engine-check`, a section of the skill `sproutyard-add-rust-code`.

**Why.** The map says what each file can reach; the person needs a short list of what deserves
a look, with a code each, and proof that the rules fire on real tricks and stay quiet on a
clean game.

**Build.**
1. Rules over the map, each a stable code (`check.*`) with the file, the line and one sentence:
   - Any game: native code or WebAssembly outside the job imports (reusing the mods check); a
     symbolic link; a file no edge reaches that is not text or art; every network address
     (URL, host and port, IP) in any file; a dynamic edge; long encoded runs (base64, hex,
     high entropy) in code or settings.
   - Scripts and jobs: `eval`, `new Function`, `Function.prototype.constructor`; an `ask` file
     and its budget; `ask` events that carry player text.
   - Rust source, parsed with `syn` (already in the lock): `unsafe`, `extern`, `#[link]`,
     `#[no_mangle]`, `#[link_section]`, `#[used]`, `asm!` and `global_asm!`; paths under
     `std::process`, `std::net`, `std::fs`, `std::env`, `std::os` (a read through
     `engine_host::files` is not a finding); `include_bytes!` of anything but art; a macro
     defined in the game.
   - Cargo: `build.rs` and `[build-dependencies]`; any proc-macro crate; a dependency from git,
     a path outside the game, `[patch]` or another registry; `.cargo/config.toml` (wrapper,
     linker, runner, `target-dir`), a toolchain file, `[profile.*.build-override]`; and every
     crate of `Cargo.lock` that is not in the engine's own lock at a version listed there, with
     whether it has a build script, is a proc-macro or sets `links`.
2. A bad-game set: about twenty tiny games, one trick each, written for the test and never
   working malware (no payload, no real address): a build script that reads an environment
   variable and a file outside its folder; a proc-macro that does the same; a `rustc-wrapper`
   in `.cargo/config.toml`; a git dependency; a crate the engine's lock does not hold; a
   process start hidden behind a game macro; a path built from `concat!`; a base64 run decoded
   at start; a script that `eval`s a decoded string; a native library named `.png`; a
   WebAssembly file importing `wasi`; a link out of the folder; a scene naming a file outside
   the game; a URL in a scene. Every one must give its finding.
3. Each rule's section in the skill says in one line what it misses.

**Done when.** Every bad game gives its own finding, and no other code; the six proof games,
the starter's games and the `rust-module` example give no finding but the network addresses and
build-time code they really hold (each listed in the pull request); a rule's false positives on
those are fixed in the rule, not with an allow list.

## SAF-3 Approval before building

- Status (SAF-3): open
- Tier: Opus. Size: M. Wave: 2.
- Needs: SAF-2.
- Decision numbers: 0933.
- Touches: `engine-check` (`approve.rs`), the CLI (`sproutyard check`,
  `sproutyard check approve`), `crates/engine-package` (`build_binary`, `web.rs`,
  `android.rs`), the skills `sproutyard-package-game` and `sproutyard-add-rust-code`.

**Why.** A finding the person never sees protects no one, and a person asked to approve the
whole game again after every change stops reading. They approve what changed.

**Build.**
1. `sproutyard check`: the map, then only the findings in files added or changed since the
   last approval, or whose reach changed, each with its neighbours on the map. Exit code 0
   when there is nothing new, 3 when there is.
2. `sproutyard check approve`: shows the same list and asks at a terminal, one finding or all
   of them. It refuses without a terminal on standard input, so an agent cannot pipe a yes; no
   operation or MCP tool approves. The approval (file hashes, the findings, the time, the
   network addresses allowed) is written to `checks/<game id>.json` in the per-user folder,
   the game id being the hash of the game folder's full path and its manifest's name.
3. `sproutyard package`, and the build of a game's own binary when the engine runs it, refuse
   with `check.not_approved` and the command to run when the map has an unapproved finding.
   A game without Rust, native code or network addresses needs no approval.
4. For agent harnesses that run shell commands, the skill gives a pre-command hook that runs
   `sproutyard check` before a direct `cargo build` or `cargo run` and stops on exit code 3.
   It is the person's setting, not the game's.

**Done when.** On the bad-game set every game is refused until approved and builds after; a
change to one approved file asks again for that file and its neighbours only; approving from a
pipe, an operation or MCP fails; editing the approval file by hand to an unknown hash is
refused; a game of scripts and art packages with no question.

## SAF-4 Tighter limits at run time

- Status (SAF-4): open
- Tier: Sonnet. Size: S. Wave: 2.
- Needs: none for parts 1 and 2; SAF-3 for part 3.
- Decision numbers: 0934.
- Touches: `crates/engine-host/src/files.rs` (`allowed`), `crates/engine-providers/src/spend.rs`
  (`ledger_file`), `crates/engine-net` and `crates/engine-platform` (where an address is
  opened), `docs/ai/MEMORY-AND-CRASHES.md` if a rule moves.

**Why.** Scripts and jobs are already boxed (decision 0930, "Today"). What is left is outside
their sandboxes: a scene may name any file, the spend ledger can be edited by whoever writes
the game, and a game may connect to any address its settings name.

**Build.**
1. Every game's reads go through the confined path that mods use: the game folder, the packs
   mounted on it, the engine's own assets, the owned library and the pool, and the folders the
   person laid. A path outside fails with `files.outside`. Tools that read the person's other
   files (importers run by an agent on a file the person names) keep their own path.
2. The spend ledger moves to the per-user folder, one file per project (by the project's path
   hash); an old ledger in a project is read once and kept, never trusted to lower the total.
3. A game's network addresses (net sessions, HTTP platform server, relay) are refused at
   connect time unless the approved map (SAF-3) lists them, when the game has an approval
   file. A local address for tests always works.

**Done when.** A scene naming a file outside the game fails to load with `files.outside`, and
every proof game, starter game and example still loads with the same hashes; a ledger edited
to zero in the old place does not raise what may be spent; a session to an address not
approved fails with a code, one approved connects; no pinned hash moves.

## SAF-5 The locked-down build

- Status (SAF-5): open
- Tier: Opus. Size: M. Wave: 2.
- Needs: SAF-3.
- Decision numbers: 0935.
- Touches: `crates/engine-package/src/lib.rs` (`build_binary`), `web.rs`, `android.rs`,
  `docs/ai/PACKAGING.md`, the skill `sproutyard-package-game`.

**Why.** Rust code runs while it builds: every build script and proc-macro of the game and of
each crate it uses runs with the builder's rights, environment and network. A check can miss
code; a build that has nothing to reach loses little when it does.

**Build.**
1. Fetch first, apart: `cargo fetch --locked` of the approved lock only, into a cargo folder of
   the build's own, refused when the lock differs from the approved one.
2. Build offline: `--locked --offline`, the environment cleared to a short list (path, the
   toolchain's own variables, the target's linker variables; nothing ending in `_KEY`,
   `_TOKEN` or `_SECRET`, no `SPROUTYARD_*` but the build's), `CARGO_HOME` set to the build's
   folder, the game's `.cargo/` and toolchain files refused by SAF-2 rather than overridden.
3. In an OS sandbox when the machine has one: on Linux, `bwrap` (bubblewrap) with no network,
   the system read-only, the person's own folder not mounted, only the game (read-only) and
   the build folder (writable) in view. On Windows, the same build inside WSL2 when present,
   or Windows Sandbox. Without either, the package says plainly that the build ran without a
   sandbox, and prints the cloud way: a repository build on a hosted runner with no secrets.
4. Measure the cost: the fetch step, the build with and without the sandbox, on a game with
   its own crate.

**Done when.** In the sandbox a build script of the bad-game set cannot read a planted file in
the person's folder, cannot see a planted key variable and cannot open a socket, each shown by
the build failing or the script finding nothing; the `rust-module` example and the proof games
build the same binary bytes as today's build where the toolchain makes them reproducible;
Windows without WSL2 or Windows Sandbox builds with the plain warning; no `unsafe`.

## SAF-6 A review pack for a second reader

- Status (SAF-6): open
- Tier: Sonnet. Size: S. Wave: 2.
- Needs: SAF-2.
- Decision numbers: 0936.
- Touches: `engine-check` (`review.rs`), operation `check_review` (read-only), the
  skill `sproutyard-add-rust-code` (a review section).

**Why.** Rules catch patterns; a reader catches intent. A person or a model that did not write
the game can read what changed with the findings beside it, if the engine hands it the right
few files instead of the whole game.

**Build.**
1. `check_review { budget_kb }`: the findings of the changed part, then the changed files and
   their neighbours on the map in order of reach (build-time code and native reach first),
   cut at the budget with the rest named. Art and data with no reach are named, not shown.
2. The skill says who should read it: never the model that wrote the game; and that its verdict
   is advice for the person, who still approves with SAF-3.

**Done when.** On each bad game the pack shows the trick's file within 8 KB; on a proof game
with one changed script the pack holds that script, its importers and nothing else; the
operation cannot approve.
