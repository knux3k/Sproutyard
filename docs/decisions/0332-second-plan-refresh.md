# 0332: Second plan refresh: the queue is ranked without benchmark results, four packages

Date: 2026-12-06. Status: accepted. Focuses 1 (modularity), 2 (limited context), 3
(performance), 4 (graphics).

## Context

The first refresh (decision 0331) queued fifteen packages and said the next refresh would
rank Waves 2 and 3 by the results of the agent benchmark (AI-1). Four days later:

- 58 of 194 packages are on main: all 14 of Wave 0, 43 of the 72 of Wave 1, one of Wave 2.
  None stopped on an open question; none is blocked or dropped.
- The "Start next" table was used up on 2026-12-03. Work went on from the heads of the
  lanes table, and six more packages were handed out that way on 2026-12-06 (INP-2, INP-4,
  REN-10, FRM-7, SHP-8, TLS-12).
- The benchmark harness exists, and no run with a real model has been made: it spends
  credits and is the owner's to approve (OWN-5). Nothing had asked for it.
- Two owner sessions have eight packages waiting each (OWN-1, OWN-4). The owner page says
  to ask at five.
- Most kits and templates, which move the first measure of the target (kinds of game a
  starter can make), are Wave 2 and wait for Wave 2 packages (CORE-5, CORE-7) that were
  not queued.
- Finished packages left things that no package owns, and the first scheduled nights of
  the soak and the dependency audit have happened.
- Five merges turned main red (a budget twice, a Windows image, a Windows path, a collider
  size the physics library refuses). The rule held each time: the thread that merged fixed
  it before anything else.

## Decision

- **The queue no longer waits for the benchmark.** The order is set by the measures in
  ROADMAP.md, "The target", by what unlocks the most, and by the four focuses. When real
  runs exist, the next refresh reads their failed tasks first, as before.
- **Waves 1 and 2 are queued as one list.** The wave on a package stays as a rough
  importance; the queue page gives the order. Wave 3, and what needs a person or a device,
  is listed there as not queued.
- **The order**, first to last in groups: what every game needs and lacks (menus and
  loading a save: UI-6, SCR-7); what many packages wait for (CORE-7, CORE-5, ANI-2); what
  an agent needs to work alone (AI-11, TLS-4, AI-9, TLS-7); kits and the first new
  template (KIT-7, KIT-3, KIT-5, KIT-14, TPL-11, KIT-10, KIT-11); graphics (REN-8, REN-2,
  TWO-2); generation (AST-9); then trust and performance tools (TLS-16, TLS-3, DOC-2,
  TLS-11) and reach (AUD-5, PHY-4, NET-1, WLD-2).
- **Kits and templates run side by side**: two kit lanes (rules on Sonnet, feel on Opus)
  and, after the first, two templates at a time. Each is its own folder and adds one block
  or line in alphabetical place, which AI-5 and AI-6 were built for.
- **An empty "Start next" table** now has a rule (go on with the lane heads, in the order
  of the lanes table) and is a reason for a refresh.
- **Four packages added**, each from a finished package's record or from a fault seen:
  - AI-11: listing answers stay inside their limits as the engine grows. `project_schema`
    had its limit raised by hand by three packages in four days; `ops --brief` has about
    200 bytes left.
  - SCR-7: a script loads a save and reads the slot list. Scripts could only ask for a
    save, so a save slot screen or "Continue" could not be a kit.
  - UI-9: world canvases catch up with the screen (panels drawn on a canvas, focus, hover,
    running while paused). UI-2, UI-3, UI-4 and CORE-1 each left this unchecked.
  - TLS-16: the nightly issue closes on a green night, each nightly job has its own
    title, and a skipped schedule is noticed.
- **Packages corrected**: TLS-1 and TLS-13 (their first scheduled results are recorded,
  and the pending part is off both status lines); UI-6 (needs SCR-7 for the save slot
  screen; carries UI-2's leftover); TWO-4 (script queries see solid tiles, which TWO-1 left
  out); AST-8 (builds on the background work that landed outside the roadmap); DOC-4 and
  DOC-5 (the chat-first window is on main; release 0.1.0 is approved).
- **Tiers stay as they are.** Fifty-eight packages finished on the tier their text names
  and none escalated, so there is no evidence for raising one. Lowering one would need to
  know which model each thread ran on, which the repository still does not record.
- **Pull requests are still checked on Linux only.** Windows, the budgets and the
  stability suite run on main, as the owner chose (decision 0260). Five red runs in about
  sixty merges, each fixed at once, do not change that.

## Why

- Focus 2 is the reason for AI-11 and for keeping one list: an agent, and whoever hands
  out work, reads one table.
- The target's first measure (kinds of game) had no queued work behind it: the seventeen
  open kits and every template are Wave 2, and five of the kits wait for two core packages
  of Wave 2 (CORE-5, CORE-7).
- The benchmark number is still the best steer. Waiting for it stopped the queue; asking
  for it is one line in the owner batch.
- Focus 4: REN-8 and REN-2 keep the two renderer chains moving that have no thread now.
- Focus 3: the lead is held by budgets today. TLS-3 and TLS-11 make drift visible before
  FRM-5 and FRM-6 spend Opus time on cost.

## Rejected

- Renumbering waves on about forty packages: every area page edited for no change in what
  is built, while six threads are writing in those pages.
- A package that runs Windows or the budgets on every pull request: the owner decided the
  split (0260), and the cost is runner minutes on every push against five red runs.
- One kit lane, as before: seventeen kits one after another.
- Waiting for OWN-5 before queueing: the queue was already empty.

## Not done yet

- Sizes were not estimated again. A package of size M has taken one thread one sitting;
  TLS-1 (size S) took more than seven pull requests over four days, because its proof is a nightly
  run. No package of size L has been built yet; ANI-2 and TLS-7 will be the first.
- The owner batch (OWN-1, OWN-4, OWN-5 and the small ones with them) is listed on the
  queue page and has not been asked.
- Which model tier each thread ran on is still recorded nowhere in the repository.
