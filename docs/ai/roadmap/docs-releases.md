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
  `crates/engine-cli/tests/doc_budget.rs`, paths in
  `crates/engine-cli/tests/repo_hygiene.rs`. Generated pages are never edited by hand.
- Docs for people are separate (`README.md`, the pages directly under `docs/`). They may be
  longer, and every command in them is run by a test.
- Tagging, publishing and anything on a store or registry are the owner's steps (RULES.md
  rule 3). Prepare everything, list the exact commands in [owner.md](owner.md), and stop.

## DOC-1 The compatibility promise

- Status (DOC-1): done 2026-12-02, PR 127, level usable
- Proof (DOC-1): `cargo test -p engine-cli --test compat` (planted rename refused,
  passes with a migration row; changelog rows; links; experimental marks),
  `surface_tests` and `compat` unit tests, `docs --check`; Linux cloud container.
- Unchecked (DOC-1): a hand edit of surface.txt is not caught; nested shapes behind a
  `$ref` show only the type name; codes built at run time would be missed (none today).
- Tier: Opus. Size: S. Wave: 0.
- Needs: none. Unlocks: DOC-2, DOC-5, and a clear answer for every package that changes a
  format.
- Decisions: 0695.
- Touches: a new page in the AI docs folder, `crates/engine-agent/src/docs.rs`, a test.

**Why.** Thirty packages are about to change the engine in parallel. Without one written
rule each would make its own choice about old scenes, and games would break quietly.

**Today.** `CHANGELOG.md` says a 0.x version may break things if it says how. Scenes carry
`version: 1` and any other number is refused. Saves have migrations
(`crates/engine-save/src/migrate.rs`). RULES.md rule 11 keeps error codes stable. Nothing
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

- Status (DOC-2): done 2026-12-09, PR 291, level usable
- Proof (DOC-2): `cargo test -p engine-agent --test upgrade` (fixture project with a module's
  renamed component: one warning, runs, upgrades, tests pass, same hash; proof games list
  nothing; init records the version), `migrate::tests`, `upgrade::tests`; Linux container.
- Unchecked (DOC-2): no engine row exists yet (nothing renamed since 0.1.0); prefab warnings
  during a scene load and windowed runs print none; owned-name lists in prefab copies.
- Tier: Opus. Size: M. Wave: 1.
- Needs: DOC-1, TLS-9 (frozen fixtures).
- Decisions: 0696, 0697.
- Touches: `crates/engine-core/src/scene.rs`, `crates/engine-agent/src/project.rs`,
  `crates/engine-starter/src/`.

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

- Status (DOC-3): done 2026-12-13, PR 448, level usable
- Proof (DOC-3): `cargo test -p engine-sdk` (surface, exports and surface.txt equal; three doc tests), `cargo test -p sproutyard-example-rust-module`, `RUSTDOCFLAGS="-D warnings" cargo doc --no-deps -p engine-sdk -p engine-core -p engine-agent` (CI checks job); Linux container.
- Unchecked (DOC-3): docs are required for 9 of core's modules and the engine/root of the agent; the rest stay `allow(missing_docs)` until offered (decision 0698); other `pub` items are not narrowed.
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
- Needs: none. The chat-first window (Sproutyard Studio, decision 0131) is on main since
  2026-12-03: "the first game by talking" is written for it.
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

- Status (DOC-5): done 2026-12-16, PR 475, level usable
- Proof (DOC-5): `cargo test -p engine-cli --test release_check` (planted changelog gap
  fails, an id, number or `Internal:` line covers it; surface added/changed/removed);
  `scripts/release-check.sh --only changelog,surface,semver,publish` on main passes with the
  publish step warning; the `release check` job of `release.yml`. Linux cloud container.
- Unchecked (DOC-5): the starters and packages steps ran only in CI; the crate dry run does
  not pass (path dependencies have no version, `engine-*` names unchecked), so no crate can
  be published yet (decision 0700); the semver step has no baseline until a release after
  0.8.0 holds `engine-sdk`.
- Tier: Sonnet. Size: S. Wave: 2.
- Needs: DOC-1. The owner tags and publishes.
- Decisions: 0700.
- Touches: `.github/workflows/release.yml`, `scripts/release-archive.sh`, `scripts/release-check.sh`, `CHANGELOG.md`.

**Today.** A tag builds archives and opens a draft release (decision 0141). Version 0.1.0
was approved by the owner on 2026-12-06 (pull request 213 dated its changelog). No crate
is published.

**Build.** A release check that runs as one command and in CI on a release branch: the
changelog covers every merged pull request since the last tag or marks it internal; the
surface difference since the last release is printed as added, changed and removed; a
semantic-version check of the Rust surface (a tool installed in CI only); the release
binary makes both starter games and builds every package target; a dry run of crate
publication in dependency order.

**Done when.** The check passes on a trial branch; the owner's commands for tagging and
publishing are in [owner.md](owner.md), in order, with nothing left to work out.

## DOC-6 Docs that stay small and true

- Status (DOC-6): done 2026-12-12, PR 414, level usable
- Proof (DOC-6): `cargo test -p engine-cli --test repo_hygiene` (two links from START-HERE,
  links for people, FOCUSES gaps name packages, decision rows have records, each crate's
  feature in components.md); `-p engine-agent --lib feature_tests`; `--test doc_budget`;
  `docs --check`; each new test fails on a planted fault. Linux cloud container.
- Unchecked (DOC-6): first-plan follow-ups no package names (decision 0701, Not done yet);
  proof-game gaps G5 and G8 stay open.
- Tier: Sonnet. Size: S. Wave: 1.
- Needs: none.
- Decisions: 0701.
- Touches: `docs/history/WORKSTREAMS.md`, `docs/ai/FOCUSES.md`,
  `crates/engine-agent/src/docs.rs`, `crates/engine-cli/tests/repo_hygiene.rs`.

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

## DOC-7 One history clean-up

- Status (DOC-7): done 2026-12-03, PR 162, level usable, OWN-9 pending
- Proof (DOC-7): `scripts/history-cleanup/verify_rewrite.py` over every branch: 882
  commits, each with the tree, parents, dates and subject of the commit it replaces, one
  identity, no signature, clean messages; a fresh clone after the push: all 107 branch
  heads at the ids worked out beforehand; `scripts/check-commit-identities.sh` fails on the
  old main (150 commits) and passes on the new one; suite and drift hash on the new head;
  Linux cloud container.
- Unchecked (DOC-7): that the host removed the old commits (OWN-9); copies made before the
  clean-up; commit ids quoted outside this repository.
- Tier: Opus. Size: S. Wave: 0.
- Needs: none. The owner asked for it on 2026-12-02, ahead of the 1.0 release that the
  first plan refresh named.
- Decisions: 0702.
- Touches: the author, committer and message of every commit, never a tree; commit ids
  cited in tracked files; `scripts/history-cleanup/`, `scripts/check-commit-identities.sh`,
  `.github/workflows/ci.yml`.

**Why.** RULES.md rule 9 (decision 0016) wants no name, address or link in a commit. Merges
made with the host's merge button carried the merging account's address, other commits
carried session links and model names in trailers, and a commit on main cannot be corrected
without rewriting history, which changes every commit id after it.

**What was done.**
1. A script made every commit again with the contributors' identity, no signature and a
   message without the trailers rule 9 forbids, and nothing else. A second script, written
   apart from it, compared every commit with its twin: same tree, parents, dates, subject.
2. Every branch was replaced by its rewritten twin in one all-or-nothing push, each branch
   under a lease, at a time the owner allowed. Open pull requests kept their changes.
3. One ordinary commit changed the commit ids cited in tracked files to the new ids.
4. The check of author and committer joined the CI gate (decision 0702).

**From now on.** A branch or clone from before the clean-up must not be merged with
anything rewritten: fetch the rewritten twin of the branch and reset to it, as the head of
`scripts/check-commit-identities.sh` says. A game that pins the engine by commit id moves
its pin to the new id of the same commit.

**Left for the owner (OWN-9).** Ask the host to remove the old commits, which old pull
request refs keep reachable, and say when that is done.

**Not in this package.** Copies of the repository that others made before the clean-up
keep the old history. Nothing can change that, which is why new commits are checked.

**Later, not planned now.** A documentation site, translated docs, video.
