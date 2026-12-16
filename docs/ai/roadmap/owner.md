# Roadmap: what only the owner can do (OWN)

Part of [ROADMAP.md](../ROADMAP.md). These are not packages. They are the checks and steps
that need a person, a real device, money or an account (RULES.md rule 3). They are grouped
so the owner is asked rarely and for a short, exact thing.

## Rules

- A package never waits for an owner session. It lands with its headless proof, says what
  is unchecked in its `Unchecked` line, and ends its status line with the session, for
  example `OWN-3 pending`. It adds nothing to this page unless its own text says so.
- Ask in plain words, under ten lines (RULES.md rule 12): what the owner does, how long it
  takes, what they will see, and the one answer wanted back. Prepare everything first: one
  command, one check list with yes or no answers.
- Group the asks. One sitting per wave is the aim; do not send one ask per package.
- Results from private content are recorded as counts and error kinds only. No names,
  paths, contents or hashes of anything private enter the repository.
- Machine time on the owner's computer follows the owner's standing rules for it, which are
  kept outside the repository. Sound and windows on it always need a yes.
- An `unsafe` review brings four things: the exact code, why safe Rust cannot do it, the
  measured gain, and the invariants that keep it sound (CODE-RULES.md).

## Sessions

### OWN-1 Hardware GPU pass
- What: the stability suite (fast, then long), `perf_suite`, the reference images and each
  new look on a hardware GPU. Offscreen: no window, no sound.
- Owner does: nothing beyond allowing machine time.
- Narrows: every line in [UNVERIFIED.md](../UNVERIFIED.md) that says "software GPU only".
  Repeat once per wave. Mostly REN and FRM packages wait for it.
- 2026-12-06: run on one desktop GPU, results in
  [proofs/hardware-gpu.md](../proofs/hardware-gpu.md). Everything passed but REN-12's
  `surfaces` reference (1.6% of pixels over the threshold at texture edges).
- 2026-12-11, main at `9b2176c`: FRM-5 FAIL (CPU frame 0 to 0.4% lower, target 30%), FRM-6
  FAIL on gain (correct, no frame gain); both kept and left for a performance pass. PASS:
  AST-16 view, PHY-16 112 pieces, REN-9, REN-14, WLD-5, WLD-15, a game built and packaged.
  Results in [proofs/hardware-gpu.md](../proofs/hardware-gpu.md).

### OWN-2 Listening
- What: `sproutyard audio-check`, then a two-minute scene per feature: left and right,
  distance, the mixer ducking music under speech (AUD-2), reverb zones (AUD-4), music
  layers.
- Owner does: listens on speakers or headphones and answers a yes or no list. About ten
  minutes.
- Narrows: "never listened to" for audio.

### OWN-3 A worn headset (XR-1)
- What: the headset scene and the VR room: tracking, hands, grab and throw, haptics,
  frame rate, comfort; frame times before and after XR-2.
- Owner does: connects the headset, plays for about twenty minutes, answers the list.
- Narrows: headset support from "simulated only".
- Sound round the head (AUD-9): in the headset scene, give the head entity `SoundHead`
  (`component_set`, defaults) and turn and nod beside a looping source: is it in front,
  behind, above, below where it should be; does it click while turning; is a source at the
  hand close. Then setting `audio.direction` `pan` for comparison.

### OWN-4 A real agent client, and a person playing
- What: connect a real MCP client with the line in `README.md` and do one small task; play
  a game the starter made for five minutes and say what felt wrong.
- Owner does: about fifteen minutes.
- Narrows: the MCP and starter lines; feeds AI-9 and AI-6.
- MCP check list (AI-9), in the same session: the client lists resources and opens
  `sproutyard://skills/sproutyard-build-scene`; it runs the prompt `build_scene` with a task;
  the agent calls `stability_run` with `{"modes": ["core-headless"]}` and the client shows
  progress; the person stops a long `perf_sim` (`"ticks": 3000000`) from the client and the
  next request is answered. Note the client, its version and which of the
  four it showed.

### OWN-5 Agent benchmark runs (AI-1)
- What: the benchmark with real models. It spends model credits.
- Owner does: approves a run after seeing an estimate (tasks, model tiers, a cost cap).
- Gives: the number the roadmap is steered by. Repeat at each plan refresh.
- Commands (from the engine repository): `sproutyard op agent_bench '{"command": ["<agent>",
  "<flags>", "{request}"], "report": "bench-report.json"}'`, once per model tier; the agent
  reads its MCP server from `{mcp_config}` and may report tokens to `SPROUTYARD_BENCH_USAGE`
  (`bench/README.md`). Record date, engine commit, model and the per-task lines in
  `docs/ai/proofs/agent.md`.

### OWN-6 Two machines and a store client
- What: a networked session between two real machines on different networks (NET-1,
  NET-4); the store backend against a logged-in client.
- Owner does: starts the second machine or invites a second player; logs in to the store
  client. About twenty minutes.

### OWN-7 Real content, kept private
- What: the importers and porting tools over real packs and projects the owner holds
  (AST-2, AST-3, AST-4, AST-11).
- Owner does: points at the folders and confirms the licence allows the use.
- Gives: counts of what imported, what was refused and why. Nothing else is recorded.

### OWN-8 Real devices
- What: the one-command report of PLT-4 on a handheld PC and on the ARM64 headset
  computer; gamepads; a high-refresh screen; later a phone (PLT-3) and a standalone
  headset (XR-4).
- Owner does: runs one command per device and sends back the report file: in the package
  folder, `./<game> device-check` (PACKAGING.md), which writes `device-report.json`.
  On a phone: install the APK and run the `adb` device check (PACKAGING.md, Android), which
  writes `files/check-result.json`; also note frame times on one named phone (PLT-3).

### OWN-9 Publishing, accounts and money
- Tagging and publishing releases and crates ("Releasing" below lists the commands).
- After the history clean-up of 2026-12-03 (DOC-7): ask the host to remove the old
  commits, which old pull request refs keep reachable, and say when that is done.
- Store accounts, uploads and signing certificates (SHP-4).
- Paid CI minutes for macOS runners (PLT-1) and developer accounts for phones (PLT-3).
- Any new paid provider. Generation spending follows the caps the owner already set.

### OWN-10 `unsafe` reviews
- Known candidates: process and machine calls on macOS (PLT-1), the Android glue (PLT-3,
  reviewed 2026-12-16, decision 0592),
  changes inside the reviewed OpenXR files (XR-2), a coverage-guided fuzz harness (TLS-8),
  embedding an icon in a Windows executable if no safe crate does it (SHP-3), speech for
  screen readers (later).
- Each is asked once, with the four things from the rules above, before the code lands.

### OWN-11 Choices that change the goal
- Which content packs to bring in through AST-4, and when.
- Whether and when to announce the engine publicly (after DOC-5).
- Anything a package marks as "Open question: owner".

## Releasing

Everything before the tag is prepared by a thread; the owner runs steps 5 to 7 (a cloud
thread cannot push tags or press Publish).

1. A thread bumps `version` in `Cargo.toml` (and `Cargo.lock`), retitles `## [Unreleased]` in
   `CHANGELOG.md` as `## [X.Y.Z] - <date>` with a fresh empty `[Unreleased]` above it, and opens
   a pull request from a branch named `release/X.Y.Z`.
2. `scripts/release-check.sh --expect-targets linux-x64,steamdeck,steam-frame,server-linux-x64,web`
   passes (the `release check` job runs it on the branch). Paste its last lines in the pull request.
3. Take the commit whose whole run on main is green (a release pull request that touches
   `Cargo.lock` runs the full check), merge the pull request.
4. The thread sends the owner the tag command with the merged commit.
5. `git push origin <merged-commit>:refs/tags/vX.Y.Z` (a lightweight tag: no tagger identity).
   The tag run builds Windows and Linux archives and opens a **draft** release.
6. Read the draft: `SHA256SUMS` match, `sproutyard --version` is X.Y.Z, nothing personal in the
   notes. A thread can check it on request.
7. Press Publish: `https://github.com/knux3k/sproutyard/releases/edit/vX.Y.Z` (use the browser:
   the mobile app cannot edit a release).
8. Crates are not published (decision 0700): `scripts/release-check.sh --only publish
   --publish-required` fails until a package gives path dependencies a version and the `engine-*`
   names are claimed. When the owner decides to publish, the command is
   `cargo publish --workspace` after `cargo login`, which orders the crates itself.

## Asking

What waits for a session is every status line that names it:

```bash
grep -rh "^- Status" docs/ai/roadmap/ | grep "OWN-"
```

Whoever hands out the work collects these. When a wave ends, or when a session has five
packages waiting, the owner gets one message for the whole batch. Record the answer under
the session with the date. Then narrow UNVERIFIED.md and the `Unchecked` lines, take
`OWN-n pending` off the status lines the answer settles, and raise the level there (in
STATUS.md for features outside the roadmap) as far as the evidence supports.
