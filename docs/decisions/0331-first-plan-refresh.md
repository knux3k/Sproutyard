# 0331: First plan refresh: records stay with their package, pending parts, seven packages

Date: 2026-12-02. Status: accepted. Focuses 1 (modularity), 2 (limited context).

## Context

The roadmap (decision 0330) says to refresh the plan when most of a wave is done. Wave 0
landed on the day the plan was written: by 19:45 UTC twelve of its thirteen packages were
on main, and ten packages of Wave 1 with them, each built by a fresh thread from the
one-sentence brief. No package stopped on an open question and none is blocked or dropped.
What the day showed:

- Results were found through the status board alone. Nobody needed a copy in STATUS.md,
  STATE.md, the proofs files or UNVERIFIED.md, and the copy the plan asked the refresh to
  make would have been out of date within hours.
- Seven status lines carry a `pending` part, and the plan did not say who finishes one.
- The rule for splitting a package (`ID.2`) names a heading that the roadmap test does not
  read as a package, so its status line would fail the test.
- Finished packages left the same things unchecked more than once, and found faults that
  no package covers.
- 26 of the 61 commits that reached main (merge commits aside) carry a session link, a
  model name or an address in the message, against RULES.md rule 9. Nothing checks commit
  messages, and a message on main cannot be corrected.
- One claim stayed open after its thread had ended, and the package was handed out again
  under a second pull request.

## Decision

- **Nothing is copied.** A package's status, proof and unchecked lines stay under its
  package for good. STATUS.md, STATE.md and UNVERIFIED.md point to the status board, and a
  refresh copies no result into them. A finished package's text stays in its area page;
  when a page nears the size limit, moving finished packages to an archive page is a
  mechanical package, not refresh work.
- **Pending parts** are finished like a package ("Take a package", step 10): a pull request
  titled `ID: <part>` once what the part waited for is on main, and then the part comes off
  the status line. Open today: AUD-2 pause (after CORE-1), NAV-1 solid tiles (after TWO-1),
  INP-1 pad glyphs (after AST-10), AI-3 prefab copies (CORE-4 has landed; the status line
  now names the part), and the first scheduled results of TLS-1 and TLS-13.
- **Splitting** a package gives the rest the next free ID of its area, not `ID.2`.
- **Seven packages added**, each from a finished package's unchecked line or from a fault
  of the day: TLS-14 (the script typings are type-checked in the pull request gate), TLS-15
  (commit messages are checked), AST-14 (a porting gap turns over when its package lands,
  and two rows that deny a call that exists), WLD-8 (models measured by their bounds),
  NAV-3 (round worlds see the obstacles in the scene file), NAV-4 (crowds that pass each
  other), SCR-6 (imports in job TypeScript). NAV-3 may change the pinned hashes of scenes
  that have a `NavSurface`, each change listed.
- **Packages corrected** where main overtook them: UI-2 (what it needed is on main) and
  CORE-1 (the mixer exists; joining pause and sound is AUD-2's pending part).
- **The queue page is rewritten** for the state after Wave 0. It also says what whoever
  hands out work does with a claim whose thread has ended.
- The list of gaps under "The target" in ROADMAP.md is rewritten to what is still missing.

## Why

- Focus 2: one home for a fact. A copy costs the top tier's time at every refresh and
  misleads between refreshes; a grep costs nothing and is never stale.
- A leftover part without an owner is never built. Saying how it is claimed costs three
  lines.
- The added packages are small, and each closes something a finished package had to leave
  open or a rule that was being broken unnoticed.

## Rejected

- Copying results as first planned: 8 KB of record lines after one day, on the top tier,
  again at every refresh.
- A generated status page: a generated file that every package must regenerate after
  merging main is what turned main red on the first day (decision 0260, second update).
- Squash merges, so that one message per pull request reaches main: the host writes a
  squash commit in the name of an account, so every commit on main would name that account
  in place of the contributors' identity (rule 9).
- A commit-message hook alone: a thread that never turns the hook on is not checked. The
  pull request test is the backstop (TLS-15).

## Not done yet

- Sizes were not estimated again. On this day a package of size M took one thread one
  sitting; a later refresh with more packages behind it should restate the sizes.
- Which model tier each thread ran on is recorded nowhere in the repository, so the tiers
  are still estimates.
- The messages already on main keep their links. Removing them rewrites history, which is
  the owner's to decide.
- AI-1 has not run. The refresh after it ranks Waves 2 and 3 again.

## Update, 2026-12-02: the history of main

The owner decided the same day what "Not done yet" left open: main's history is cleaned
once, and at once, not at a release. Package DOC-7 (docs and releases page) carried it out
within hours, on 2026-12-03 at 00:39 UTC: every commit brought in line with rule 9 in
author, committer and message, with every tree unchanged (decision 0702). New commits
are kept clean by the checks of TLS-15 and DOC-7.
