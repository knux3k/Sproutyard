# Roadmap: compatibility, documentation and releases (DOC)

Part of [ROADMAP.md](../ROADMAP.md). Read "Take a package" there, then "Area rules" here and
your package only. Decision numbers for this area: 0695 to 0704 (spare: 0703, 0704).

## Area rules

- A game made today must still work after the engine is updated, or nobody can build on
  the engine. Every other package in this roadmap adds or changes formats, operations and
  script calls; DOC-1 is the rule they all follow.
- Adding is free. Renaming or removing needs a migration, a warning for one release and a
  changelog line.
- Docs for agents stay small and checked: budgets in
  `crates/marionette-cli/tests/doc_budget.rs`, paths in
  `crates/marionette-cli/tests/repo_hygiene.rs`. Generated pages are never edited by hand.
- Docs for people are separate (`README.md`, the pages directly under `docs/`). They may be
  longer, and every command in them is run by a test.
- Tagging, publishing and anything on a store or registry are the owner's steps (RULES.md
  rule 3). Prepare everything, list the exact commands in [owner.md](owner.md), and stop.

## DOC-1 The compatibility promise

- Status (DOC-1): done 2026-12-02, PR 127, level usable
- Proof (DOC-1): `cargo test -p marionette-cli --test compat` (planted rename refused,
  passes with a migration row; changelog rows; links; experimental marks),
  `surface_tests` and `compat` unit tests, `docs --check`; Linux cloud container.
- Unchecked (DOC-1): a hand edit of surface.txt is not caught; nested shapes behind a
  `$ref` show only the type name; codes built at run time would be missed (none today).
- Tier: Opus. Size: S. Wave: 0.
- Needs: none. Unlocks: DOC-2, DOC-5, and a clear answer for every package that changes a
  format.
- Decisions: 0695.
- Touches: a new page in the AI docs folder, `crates/marionette-agent/src/docs.rs`, a test.

**Why.** Thirty packages are about to change the engine in parallel. Without one written
rule each would make its own choice about old scenes, and games would break quietly.

**Today.** `CHANGELOG.md` says a 0.x version may break things if it says how. Scenes carry
`version: 1` and any other number is refused. Saves have migrations
(`crates/marionette-save/src/migrate.rs`). RULES.md rule 11 keeps error codes stable. Nothing
checks any of it by machine.

**Build.**
1. A page that says what is promised and to whom: the scene format, component and resource
   names and fields, operation names with their inputs and outputs, error codes, CLI
   flags, the script API, save and package files. For each: stable or experimental, and
   how a change is made.
2. What is promised about hashes: the same engine version gives the same hash on every
   supported machine; a new version may change the hash of a scene that uses a changed
   feature, and never without a note (RULES.md rule 10).
3. A surface file written by the docs command into `docs/ai/reference/`, so the rule for
   generated files in ROADMAP.md covers it: every promised name with its shape. A test
   fails when an entry disappears or changes shape without a matching line in a migrations
   table. Additions update the file in the same pull request.
4. A marker for experimental items in the schema and the reference pages, so an agent can
   tell before building on one.

**Done when.** The page is linked from START-HERE; the surface test fails on a planted
rename and passes when a migration line is added; the roadmap's "Take a package" names the
page in its check list.

## DOC-2 Migrations and upgrading a project

- Status (DOC-2): open
- Tier: Opus. Size: M. Wave: 1.
- Needs: DOC-1, TLS-9 (frozen fixtures).
- Decisions: 0696, 0697.
- Touches: `crates/marionette-core/src/scene.rs`, `crates/marionette-agent/src/project.rs`,
  `crates/marionette-starter/src/`.

**Build.**
1. Migration steps for scenes, prefabs, input maps, tests, settings and package files:
   pure functions from one version of the JSON to the next, in one table. The loader
   applies them in memory and warns once per file.
2. `project_upgrade`: a dry run by default that lists the change per file; with `write`,
   rewrites the files, then runs `project_validate` and the game's tests and reports
   before against after.
3. `engine_changes`: for two engine versions, what changed that this project uses (from
   the surface file and the project's own scenes and scripts), each with what to do.
4. Deprecations are warnings with a code, the replacement and the version of removal.
5. A made game records the engine version that made it in `marionette.json`.

**Done when.** A fixture project one version behind (with a renamed component) upgrades
and its tests pass; loaded without upgrading it warns once and runs; the proof games pass
through `project_upgrade` unchanged.

## DOC-3 Documented Rust surface for game modules

- Status (DOC-3): open
- Tier: Sonnet. Size: M. Wave: 2. Escalate the choice of what is public.
- Needs: DOC-1.
- Decisions: 0698.
- Touches: crate roots, `.github/workflows/ci.yml`.

**Today.** A game adds Rust modules against the core and agent crates (decision 0062). What
it may rely on is whatever happens to be `pub`. No crate requires doc comments and CI does
not build the docs.

**Build.** Decide the supported surface (one facade crate that re-exports it is the likely
answer); require docs on it crate by crate, starting with core; build the docs in CI with
warnings as errors; doc tests for the twenty items games use most; hide or narrow what is
public by accident.

**Done when.** The example module in `examples/rust-module` builds against the supported
surface only; the docs job is green; the surface is listed in DOC-1's file.

## DOC-4 A manual for people

- Status (DOC-4): open
- Tier: Sonnet. Size: M. Wave: 2.
- Needs: none; better after the chat-first window lands.
- Decisions: 0699.
- Touches: `README.md`, `docs/GETTING-STARTED.md`, `docs/CONNECT-YOUR-AI.md`, new pages
  beside them.

**Build.** A short manual for the person who directs agents and may not program: what the
engine is and is not, installing, the first game by talking, how to check an agent's work,
what costs money, packaging, troubleshooting by symptom, terms. Lists that the engine can
print stay generated. Every command block is run by a test.

**Done when.** The command test passes; ten plain questions about the engine can be
answered from the manual alone (a scripted check list of where each answer is).

## DOC-5 Releases

- Status (DOC-5): open
- Tier: Sonnet. Size: S. Wave: 2.
- Needs: DOC-1. The owner tags and publishes.
- Decisions: 0700.
- Touches: `.github/workflows/release.yml`, `scripts/release-archive.sh`, `CHANGELOG.md`.

**Today.** A tag builds archives and opens a draft release (decision 0141). Version 0.1.0
is ready and not tagged: that step is the owner's. No crate is published.

**Build.** A release check that runs as one command and in CI on a release branch: the
changelog covers every merged pull request since the last tag or marks it internal; the
surface difference since the last release is printed as added, changed and removed; a
semantic-version check of the Rust surface (a tool installed in CI only); the release
binary makes both starter games and builds every package target; a dry run of crate
publication in dependency order.

**Done when.** The check passes on a trial branch; the owner's commands for tagging and
publishing are in [owner.md](owner.md), in order, with nothing left to work out.

## DOC-6 Docs that stay small and true

- Status (DOC-6): open
- Tier: Sonnet. Size: S. Wave: 1.
- Needs: none.
- Decisions: 0701.
- Touches: `docs/ai/WORKSTREAMS.md`, `docs/ai/FOCUSES.md`,
  `crates/marionette-agent/src/docs.rs`, `crates/marionette-cli/tests/repo_hygiene.rs`.

**Build.**
1. Retire WORKSTREAMS.md: move what is still open into roadmap packages, keep the rest as
   history outside the read path.
2. The components reference lists the types of optional modules with the cargo feature
   that turns each on (today a module that is off by default, such as world UI, is
   missing from it).
3. Decide whether the decisions index is generated from the records instead of written by
   hand (for roadmap records the title lines are the index today).
4. Tests: every page under `docs/ai` is reachable from START-HERE in two links; links in
   the pages for people resolve; every gap in FOCUSES.md names the package that closes it.
5. Bring the open-gap table in PROOF-SCENES.md up to date: mark a row fixed where a
   decision or a finished package closed it, and keep the line that maps gaps to packages.

**Done when.** Each test exists and passes; the always-read set is no larger than before.

## DOC-7 One history clean-up before 1.0

- Status (DOC-7): open; waits for the 1.0 release
- Tier: Opus. Size: S. Wave: 3. Escalate anything that would need a second rewrite.
- Needs: TLS-15 (its check), DOC-5, and the owner's word that 1.0 is next.
- Decisions: 0702.
- Touches: the author, committer and message of commits on main, never a tree; the tags;
  commit ids cited in tracked files.

**Why.** RULES.md rule 9 (decision 0016) wants no name, address or link in a commit. Some
commits on main do not meet it, and a commit on main cannot be corrected without rewriting
history, which changes every commit id after it. The owner decided on 2026-12-02 that this
is done once, before the 1.0 tag, and not earlier (update in decision 0331).

**Build.**
1. The check: TLS-15's check of messages, and the author and committer of each commit are
   the contributors' identity. Say in the decision what it allows for the merge commits the
   host makes after the clean-up, which it writes in the merging account's no-reply form.
2. A dry run in a scratch clone: a script rewrites the author, committer and message of
   each commit that fails the check, and nothing else. Prove it: every commit has the same
   tree id before and after, in the same order; the full suite and the drift hash pass on
   the new head. Report counts of commits changed by kind, never an old value.
3. On top of the rewritten history, one ordinary commit changes the commit ids cited in
   tracked files to the new ids. Every tag moves to the rewritten commit it named.
4. Stop and ask (OWN-9 in [owner.md](owner.md)). The owner names the time, when no pull
   request is open: a branch made before the clean-up cannot merge after it and is remade
   from the new main. The owner allows the one forced push of main and the tags.
5. After the push: the owner asks the host to remove the old commits, which old pull
   request refs keep reachable; every working copy is cloned again; a game that pins the
   engine by commit id moves its pin to the new id of the same commit. From then on the
   check runs over all of main in CI.

**Done when.** Every commit on main passes the check; tree ids are equal before and after;
the suite is green on the new head; no tracked file cites an old id; tags name rewritten
commits; the owner has confirmed that the host removed the old commits.

**Not in this package.** Copies of the repository that others made before the clean-up
keep the old history. Nothing can change that, which is why new commits are checked from
TLS-15 on.

**Later, not planned now.** A documentation site, translated docs, video.
