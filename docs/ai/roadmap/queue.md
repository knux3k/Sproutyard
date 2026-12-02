# Roadmap: what to start next

Part of [ROADMAP.md](../ROADMAP.md). Rewritten 2026-12-02 by the first plan refresh (decision
0331), for whoever hands out the work. It is the most short-lived page of the roadmap: each
refresh rewrites it. The status board in ROADMAP.md, "Status board", always wins over this
page.

## How to start a thread

One thread takes one package (or one short chain named below). The brief is one sentence,
because the pages carry the rest:

> Take package ID in the engine repository: read `docs/ai/ROADMAP.md`, section "Take a
> package", then your package in the area page it names. Model tier: Sonnet or Opus as the
> package says. Stop and report when the package says to escalate.

For a part that a status line calls `pending`, name the part: "Finish the pending part
`<part>` of package ID ...", with the tier the package has.

Use the tier in the package. A package marked Sonnet that turns out to need design says so
under "Open question" and stops; do not raise the tier in advance.

A claim is an open pull request whose title starts with the ID. When its thread has ended
and the pull request is still open, close it with one line before the package goes to
another thread: otherwise the package looks taken for good.

## How many at once

The hosting plan runs 20 jobs at a time. A push to a pull request starts four jobs of 11 to
15 minutes, and a merge about a dozen on main. Checks start without a wait for up to about
eight active threads (measured on the first day: twelve threads and a hand-started soak
made a check wait 28 minutes); beyond that they wait in line and nothing breaks.

Main turning red is the other shared cost: the Windows tests, the stability suite and the
budgets run only after a merge. The thread whose merge is in the first red run after a
green one fixes it (ROADMAP.md, "Take a package", step 8). When reports say main is red
and no open pull request is fixing it, send that run's failing job to the thread that
merged in it before handing out more work.

A red main is cheapest when it is short: start no new threads until its next full run is
green. When the failing test is one that pull requests run too, every pull request fails
it once it has merged main, and nothing merges until the fix lands. Answer a thread that
asks about that test with the number of the pull request that fixes it.

When pushes get no checks at all (no run appears for any new commit), the fault is the
host's, not a branch's: nothing merges unchecked, threads do not push again to try, and
nothing new starts until one push is checked again.

## Where things stand

At 19:45 UTC on 2026-12-02; the status board says how things stand now.

- On main: Wave 0 except AUD-3, and of Wave 1 CORE-2, CORE-3, CORE-4, INP-1, SCR-3, TLS-5,
  TLS-13, UI-1, AST-1 and WLD-6. Twenty-two packages, all landed that day.
- Open pull requests: TWO-1 (145), SHP-2 (148).
- Outside the roadmap: pull request 118, the chat-first window (decision 0131): a new crate,
  a new CLI command, one line each in the root `Cargo.toml`, DECISIONS.md, SESSION-LOG.md,
  STATUS.md and ARCHITECTURE.md, and the regenerated CLI reference. The editor workstream
  owns the window loop and `overlay.rs`.

## Start next, in this order

Every package here has its needs on main. Start them as places come free, top first.

| Package | Tier | Page | Why now | Watch for |
| --- | --- | --- | --- | --- |
| AI-1 agent benchmark | Opus | [ai-first.md](ai-first.md) | the number the next refresh is steered by | real runs are owner session OWN-5 |
| REN-0 one file per pass | Opus | [rendering.md](rendering.md) | opens three renderer chains at once | it moves every pass out of `renderer.rs`: see "Renderer" below |
| UI-2 UI that fits any window | Opus | [input-ui.md](input-ui.md) | head of the chain to menus | keeps out of `renderer.rs` until REN-0 has merged |
| SCR-4 script check before running | Sonnet | [scripting.md](scripting.md) | first gap on the list in ROADMAP.md | none |
| AUD-3 one-shot sounds | Sonnet | [audio.md](audio.md) | last of Wave 0: scripts play a sound | script files are shared |
| CORE-1 time control | Opus | [core.md](core.md) | pause; four packages wait for it | not beside FRM-1 (same function) |
| TLS-15, then TLS-14, then AST-14 | Sonnet | [tools.md](tools.md), [assets.md](assets.md) | checks that stop faults seen on the first day | one thread, three pull requests in order: all three edit the skill `engine-finish-change`, which has about 350 bytes left |
| AI-5 kits | Opus | [ai-first.md](ai-first.md) | every kit and UI-6 wait for it | kits use CORE-3's tags and children, which are on main |
| SHP-1 player settings | Opus | [shipping.md](shipping.md) | six packages wait for it, the settings screens among them | none: INP-1, which shared its files, is on main |
| NAV-3 round worlds see obstacles | Opus | [physics-nav.md](physics-nav.md) | a fault in a feature games already use | changes pinned planet hashes, as its text allows |
| PHY-2 one-way platforms | Opus | [physics-nav.md](physics-nav.md) | small; tile maps use it | none |
| ANI-1 a real rigged character | Sonnet | [animation.md](animation.md) | honest proof for all of animation | none |
| AI-2 output budgets | Sonnet | [ai-first.md](ai-first.md) | bounds every answer an agent reads | touches many operation files lightly |
| TLS-9 old files keep loading | Sonnet | [tools.md](tools.md) | DOC-2 waits for it | none |
| WLD-8 measure models | Sonnet | [world.md](world.md) | agents place models by these numbers | none |

## Lanes

Packages in one lane touch the same files, so a lane runs one thread at a time, in the
order shown. Different lanes run side by side. Start a package only when its "Needs" line
is satisfied on main.

| Lane | Order | Tier |
| --- | --- | --- |
| Tick | CORE-1 | Opus |
| Scenes | CORE-6 | Opus |
| Kits | AI-5 (it also builds KIT-1 and KIT-2), then AI-6, then UI-6 | Opus, Opus, Sonnet |
| Scripts | SCR-4; SCR-6 later (Wave 2) | Sonnet; Opus |
| Small core | CORE-9 | Sonnet |
| Renderer | REN-0 first. While it is open, no other package edits `crates/marionette-render/src/renderer.rs`. Then three chains side by side, one thread at a time in each: the lit shader (REN-1, REN-12, REN-3, REN-10), the post chain (REN-5, REN-2), the sky (REN-8) | Opus; REN-3 and REN-10 Sonnet |
| Frame | FRM-1 (after CORE-1: both edit the window loop's `advance`), FRM-2, FRM-3; FRM-7 after REN-0 | Opus; FRM-7 Sonnet |
| Screen UI | UI-2, UI-3, UI-4, UI-8 | Opus |
| Input and settings | SHP-1; INP-2 and INP-4 beside it | Opus; INP-2 and INP-4 Sonnet |
| Shipping | SHP-2 (open); SHP-5 and SHP-8 beside it | Opus; Sonnet |
| Finding faults | TLS-12; TLS-4; TLS-3; TLS-2 (after FRM-7) | TLS-12 and TLS-4 Opus; rest Sonnet |
| Safety nets | TLS-9, TLS-8, TLS-11 | Sonnet |
| Gate | TLS-15, TLS-14, AST-14 (one thread) | Sonnet |
| Agents | AI-1; AI-2 | Opus; Sonnet |
| 2D | TWO-1 (open), then TWO-2 | Opus; Sonnet |
| World | WLD-8 | Sonnet |
| Animation | ANI-1, then ANI-2 | Sonnet, Opus |
| Sound | AUD-3, then AUD-5 | Sonnet |
| Assets | AST-9; AST-2, AST-7, AST-10; AST-6 | Opus; Sonnet |
| Network | NET-1; NET-8; NET-6 (after SHP-2) | Sonnet |
| Physics and navigation | PHY-2; NAV-3 | Opus |
| Docs | DOC-6; DOC-2 (after TLS-9) | Sonnet; Opus |
| Devices | PLT-4 | Sonnet |

Lanes that share a file with the editor workstream (Frame, Input and settings, and TLS-2)
check its open pull requests before they start.

## Pending parts

Small leftovers of finished packages (ROADMAP.md, "Take a package", step 10). Hand one out
when what it waits for is on main.

| Part | Waits for | Tier |
| --- | --- | --- |
| AI-3: prefab copies (one line with a count in the orientation answers) | nothing | Sonnet |
| NAV-1: TWO-1 tiles (solid tiles block cells) | TWO-1 | Opus |
| AUD-2: pause (buses marked `pause_with_game` follow `TimeControl`) | CORE-1 | Opus |
| INP-1: AST-10 pad glyphs (a `{bind:...}` prompt draws the pad button's picture) | AST-10 | Opus |
| TLS-1 and TLS-13: first scheduled result | the nightly runs; the threads that built them look | Sonnet |

## After that

Waves 2 and 3 are listed in ROADMAP.md, "Waves". Do not queue them from this page: by then
AI-1 will have results, and the next refresh ranks what is left by what those results
show.

## Owner asks to collect

See [owner.md](owner.md). Ready now: OWN-2 (listening: AUD-1 and AUD-2 are on main) with
OWN-4 (a real agent client, five minutes of play, AST-1's `--watch` in a real window, and
INP-1's rebinding in a packaged game). The pad and key-capture part of OWN-8 can be asked
with them (INP-1); its device report waits for PLT-4. OWN-1 (hardware GPU pass, which UI-1
and WLD-1 wait for) needs only machine time. OWN-5 (benchmark runs) follows AI-1.
