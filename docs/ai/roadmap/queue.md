# Roadmap: what to start first

Part of [ROADMAP.md](../ROADMAP.md). Written 2026-12-02 for whoever hands out the work. It is
the most short-lived page of the roadmap: the plan refresh rewrites it. The status board in
ROADMAP.md, "Status board", always wins over this page.

## How to start a thread

One thread takes one package (or one short chain named below). The brief is one sentence,
because the pages carry the rest:

> Take package ID in the engine repository: read `docs/ai/ROADMAP.md`, section "Take a
> package", then your package in the area page it names. Model tier: Sonnet or Opus as the
> package says. Stop and report when the package says to escalate.

Use the tier in the package. A package marked Sonnet that turns out to need design says so
under "Open question" and stops; do not raise the tier in advance.

## How many at once

The hosting plan runs 20 jobs at a time. A push to a pull request starts four jobs of 11 to
15 minutes, and a merge about a dozen on main. By estimate, checks start without a wait
for up to about eight active threads; beyond that they wait in line and nothing breaks.

Main turning red is the other shared cost: the Windows tests, the stability suite and the
budgets run only after a merge. The thread whose merge is in the first red run after a
green one fixes it (ROADMAP.md, "Take a package", step 8). When reports say main is red
and no open pull request is fixing it, send that run's failing job to the thread that
merged in it before handing out more work.

A red main is cheapest when it is short: start no new threads until its next full run is
green. When the failing test is one that pull requests run too, every pull request fails
it once it has merged main, and nothing merges until the fix lands. Answer a thread that
asks about that test with the number of the pull request that fixes it.

## In flight when this was written

- Pull request 118, the chat-first window (decision 0131): a new crate, a new CLI command,
  one line each in the root `Cargo.toml`, DECISIONS.md, SESSION-LOG.md, STATUS.md and
  ARCHITECTURE.md, and the regenerated CLI reference. Nothing in batch 1 depends on it.
  Whichever of it and a batch 1 package merges second merges main first and regenerates the
  reference pages.
- Pull request 120, screen UI scaled from a reference size (decision 0322), from a game
  project: `crates/marionette-core/src/ui.rs`, three renderer files (the window's click test
  among them), one line each in DECISIONS.md, SESSION-LOG.md, STATE.md and STATUS.md, and
  regenerated reference pages. It is the first part of UI-2, which starts after it. Batch 1
  stays out of its files.
- The editor workstream owns the window loop and `overlay.rs`. Batch 1 does not touch them.

## Batch 1: can all run at the same time

These are Wave 0. Each stays inside the files named, and none needs another to merge first.

| Package | Tier | Page | Stays inside | Watch for |
| --- | --- | --- | --- | --- |
| TLS-1 nightly soak that finishes | Sonnet | [tools.md](tools.md) | the soak workflow, the two stability files | CLI reference regenerated |
| SCR-1 script API gaps | Sonnet | [scripting.md](scripting.md) | the script crate, physics queries | same crate as SCR-2 |
| SCR-2 imports between scripts | Opus | [scripting.md](scripting.md) | the script crate (loading and stripping) | same crate as SCR-1: the second to merge merges main first |
| PHY-1 characters on platforms, steps, slopes | Opus | [physics-nav.md](physics-nav.md) | the physics crate | new stability mode |
| NAV-1 navigation on flat worlds and in 2D | Opus | [physics-nav.md](physics-nav.md) | the navigation crate | new stability mode |
| AUD-1 then AUD-2: mixdown, then the mixer | Opus | [audio.md](audio.md) | the audio crate | one thread, two pull requests in order |
| WLD-1 capsule, cylinder, cone; first lint | Sonnet | [world.md](world.md) | the assets crate, a new lint file | `project.rs` is shared with AI-3 |
| AST-11 porting tables up to date | Sonnet | [assets.md](assets.md) | the port crate's data files | porting map regenerated |
| AI-3 know a project in four calls | Sonnet | [ai-first.md](ai-first.md) | `project.rs`, `observe.rs` in the agent crate | `project.rs` is shared with WLD-1 |
| AI-8 skills that scale | Sonnet | [ai-first.md](ai-first.md) | the skills registry and its test | skill bodies others edit: see the package |
| DOC-1 the compatibility promise | Opus | [docs-releases.md](docs-releases.md) | a new page, the docs generator | a new generated file |

Then, as soon as its needs are merged: AUD-3 (Sonnet, after AUD-2 and SCR-1).

If fewer threads are wanted at first, start with TLS-1, SCR-1, SCR-2, PHY-1 and AI-3: a
broken safety net, the two things most other packages wait for, the most visible gameplay
gap, and the cheapest saving in tokens.

## Batch 2: lanes

Wave 1. Packages in one lane touch the same files, so a lane runs one thread at a time, in
the order shown. Different lanes run side by side. Start a package only when its "Needs"
line is satisfied on main.

| Lane | Order | Tier |
| --- | --- | --- |
| Tick | CORE-2, then CORE-1 | Opus |
| Scenes | CORE-4, then CORE-6 | Opus |
| Kits | AI-5 (after CORE-4, SCR-1, SCR-2; it also builds KIT-1 and KIT-2), then AI-6, then UI-6 | Opus, Opus, Sonnet |
| Scripts | SCR-3, then SCR-4 | Opus, Sonnet |
| Small core | CORE-3 (after SCR-1), CORE-9 | Sonnet |
| Renderer | REN-0 first. Then three chains side by side, one thread at a time in each: the lit shader (REN-1, REN-12, REN-3, REN-10), the post chain (REN-5, REN-2), the sky (REN-8) | Opus; REN-3 and REN-10 Sonnet |
| Frame | FRM-1, FRM-2, FRM-3; FRM-7 after REN-0 | Opus; FRM-7 Sonnet |
| Screen UI | UI-1, UI-2 (after pull request 120), UI-3, UI-4, UI-8 | Opus |
| Input and settings | INP-1, then SHP-1; INP-2 (after SCR-1) and INP-4 beside them | Opus; INP-2 and INP-4 Sonnet |
| Shipping | SHP-2; SHP-5 and SHP-8 beside it | Opus; Sonnet |
| Finding faults | TLS-5, then TLS-12; TLS-4 (after WLD-1); TLS-3; TLS-2 (after FRM-7 and AI-3) | TLS-12 and TLS-4 Opus; rest Sonnet |
| Safety nets | TLS-13, TLS-9, TLS-8, TLS-11 | Sonnet |
| Agents | AI-2; AI-1 (after AI-3) | Sonnet; Opus |
| 2D | TWO-1; TWO-2 (after SCR-1) | Opus; Sonnet |
| World | WLD-6 (after WLD-1) | Sonnet |
| Animation | ANI-1, then ANI-2 | Sonnet, Opus |
| Sound | AUD-5 | Sonnet |
| Assets | AST-1, AST-9; AST-2, AST-7, AST-10; AST-6 (after TLS-13) | Opus; Sonnet |
| Network | NET-1; NET-6 (after SHP-2); NET-8 (after TLS-5) | Sonnet |
| Physics | PHY-2 (after PHY-1) | Opus |
| Docs | DOC-2 (after DOC-1 and TLS-9); DOC-6 | Opus; Sonnet |
| Devices | PLT-4 | Sonnet |

Lanes that share a file with the editor workstream (Frame, Input and settings, and TLS-2)
check its open pull requests before they start.

## After that

Waves 2 and 3 are listed in ROADMAP.md, "Waves". Do not queue them from this page: by then
AI-1 will have results, and the plan refresh re-ranks what is left by what those results
show.

## Owner asks to collect during batch 1 and 2

See [owner.md](owner.md). The first sitting is likely OWN-2 (listening, after AUD-2) with
OWN-4 (a real agent client and five minutes of play). OWN-1 (hardware GPU pass) needs only
machine time.
