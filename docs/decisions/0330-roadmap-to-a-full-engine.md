# 0330: A roadmap to a full engine, cut into packages with model tiers

Date: 2026-12-02. Status: accepted. Focuses 1 (modularity), 2 (limited context), 3
(performance), 4 (graphics).

## Context

The first plan (`docs/DESIGN.md`, lines 1 to 10, and WORKSTREAMS.md) has landed. A survey of
main at `f552035`, crate by crate, against what a full game engine offers found gaps in
every area: scripts that cannot set a resource or import each other, no prefab files, no
pause, a capitals-only screen font, no audio mixer, no player settings, no crash reports,
animation without graphs, and more. The owner asked for the missing work to be written down
so that sessions at the two cheaper model tiers can do it in parallel, each in its own
thread, without this conversation.

Two facts shaped how it is written. The always-read docs had 5 bytes left of their budget,
and the session log about 1 KB, so the next few sessions would have failed the doc budget
test. And every session ended by editing the same four files (STATE.md, SESSION-LOG.md,
DECISIONS.md, STATUS.md), so parallel pull requests met in the same lines.

## Options

1. One long plan document. Simple to write; every session would load all of it.
2. An index plus one page per area, each package self-contained, with shared-file edits
   replaced by a status line in the package's own page.
3. Issues on the hosting site. Needs network access to read the plan, is not versioned with
   the code and cannot be checked by a test.

## Decision

Option 2.

- `docs/ai/ROADMAP.md` is the index: how to take a package, the rules every package
  follows, the shared-file rules, tiers, areas, the target and the waves. Pages under
  `docs/ai/roadmap/` hold the packages, 186 when written, on 18 area pages, plus the owner's
  sessions and the first queue.
- A package states why, what exists today with paths, what to build, when it is done, what
  it needs, its size and its model tier. Sonnet where the pattern exists and the checks are
  mechanical; Opus for design inside a subsystem or easily broken invariants. The top tier
  only writes and refreshes the plan.
- Decision numbers are set aside per package (0340 to 0704), so no two threads choose the
  same number. These records get no row in DECISIONS.md; their title lines are the index.
  Numbers 0330 to 0339 are for the plan itself; other new work starts at 0705.
- A package records its end under its own heading: a status line, a proof line and an
  unchecked line. It adds nothing to STATE.md, SESSION-LOG.md, DECISIONS.md, STATUS.md,
  UNVERIFIED.md or the proofs files; the plan refresh folds results in. An open pull
  request whose title starts with the package ID is the claim.
- The UNVERIFIED list moved from STATE.md to `docs/ai/UNVERIFIED.md`, grouped by area. This
  frees about 6.5 KB of the always-read set. Checks only a person or a device can make are
  grouped into owner sessions in the roadmap's owner page.
- Lists that several threads extend are one entry per line (workspace members, default
  cargo features). The two append-only tables merge as a union in local merges
  (`.gitattributes`); a conflict shown by the hosting site is solved by merging main
  locally.
- Tests: the doc budget and the path check cover `docs/ai/roadmap/`; a new test holds every
  package's status line well formed, a proof line on every finished package, record lines
  under their own package, and every decision number with one package.
- Work outside the roadmap goes on (the editor, fixes from game projects). It looks in the
  roadmap first (START-HERE.md), and a package builds on what main already has. The first
  case arrived while this was in review: pull request 120 (decision 0322) builds the
  first part of UI-2, so UI-2 now starts after it.
- Runners and main are shared as well. The package workflow ran twice per push and never
  cancelled an older run; it now follows decision 0260 (see the update there). Step 8 of
  "Take a package" says which run on main a thread reads after its merge and when a red
  main is its to fix.
- A check is as old as the last push, so right before merging a thread tries its branch
  with the newest main on its own machine and runs the test files that read the whole
  repository (skill `engine-finish-change`). The first hour of parallel work showed why:
  DOC-1 added a generated file with a test that it is current, seven pull requests whose
  checks had passed before the file existed merged after it, and main was red until the
  file was written again.
  Asking the hosting site for an up-to-date branch instead would restart every open pull
  request's checks at each merge. A check that fails in a test the thread did not touch is
  looked up on main first and not fixed a second time.

## Why

- Focus 2: a thread loads the index's first five sections (9.8 KB), one area's rules (1.4 KB
  on average) and one package (1 KB on average, 3.1 KB at most): about 12 KB, instead of
  a plan of 250 KB.
- Parallel work is the point of the plan, so the plan removes the places where parallel
  work collides instead of asking threads to be careful.
- A written tier per package follows the owner's rule to use the cheapest model a task
  needs.

## Rejected

- A hand-written index row per decision in area tables: one more shared edit per package
  for what a `grep` of title lines gives. DOC-6 decides whether to generate an index.
- A claim file on main per package: it needs a push to main before work starts.
- Packages adding lines under per-area headings of the shared lists (unchecked, proofs,
  owner sessions): packages of one area still meet at the end of one section, and the
  renderer lane alone runs seven side by side.

## Not done yet

- No fresh thread has taken a package, so the steps are untested (UNVERIFIED.md).
- Sizes and tiers are estimates. The plan is refreshed when most of a wave is done or when
  the agent benchmark (AI-1) has results.
- WORKSTREAMS.md stays as history until DOC-6 retires it.
