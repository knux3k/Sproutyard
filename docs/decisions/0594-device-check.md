# 0594: One command that checks a package on a real device

Date: 2026-12-14. Status: accepted. Package PLT-4 (PLT-5 shares the page it edits).
Focuses 2 (tokens), 1 (modularity), 3 (performance), 4 (graphics).

## Context

Packages for Windows, Linux, the Steam Deck and the Steam Frame are built in CI (decision
0140) but none has run on the real device. The owner runs OWN-8 on a handheld PC and on the
ARM64 headset computer and needs one step per device and one file to send back.

## Options

1. A shell or batch script per device. Two languages, two sets of quoting, and nothing
   checks it on CI machines the way a Rust command is.
2. A command inside the engine CLI. A packaged game is the full CLI, so the player runs
   `./<game> device-check` and nothing else is installed.
3. A separate checker binary shipped beside the game. A second thing to build, sign and
   keep in step with the engine.

## Decision

Option 2: `sproutyard device-check [DIR] [--ticks N] [--out FILE]`, in
`crates/engine-cli/src/device_check.rs`. With no folder it uses the folder of its own program
when that holds `game.package.json`, else `--project`. It writes `device-report.json` (format
`sproutyard.device-report`) and exits 1 when any check failed. Checks:

- `files`: every file the manifest lists exists with its listed size (sizes, not hashes, so
  a handheld's slow disk reads nothing twice; the manifest's hashes stay for `package`).
- `run`: the entry scene headless, seed 1, 600 ticks, twice; one hash. The report records it,
  so the person relaying it compares it with the other platforms' (the same scene must give
  the same hash everywhere, area rule of the platforms page).
- `scenario`: the same run as an inline scenario test with the hash as its assertion, so the
  scenario runner is checked on the device too. A package leaves `tests/` out, so it cannot
  run the game's own scenario files.
- `stability`: a short seeded stability run (300 ticks, random input) of the entry scene:
  one `sim` mode, and a `render` mode when the scene has a `Camera` and the package is not a
  server. No GPU skips the render mode, as the stability suite does; the report names the
  adapter when one answered.

The report holds the engine version, the package's game, target and entry, the operating
system, architecture and CPU count, and each check. It holds no host name, user name or path,
and no backtrace (backtraces carry build paths). The package folder is only read, except the
report file.

Not covered, and listed for the owner session: gamepads on the device (needs a person),
high-refresh screens, headset runs. Those stay in OWN-8's text.

## Consequences

- The status line of PLT-4 ends `OWN-8 pending`; reports are recorded in the packaging proof
  file and the `UNVERIFIED.md` lines narrowed by whoever relays them.
- Focus 2: the person's whole task is one command and one file. Focus 3: about 20 s on a CI
  machine, bounded (two 600-tick runs, one 300-tick stability run).
