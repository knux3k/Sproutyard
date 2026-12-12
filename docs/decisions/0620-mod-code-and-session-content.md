# 0620: Mod code runs only in the sandboxes, and peers must have the same mods

Date: 2026-12-12. Status: accepted (package SHP-7). Focuses 1 (modularity), 2 (safety for
players), 3 (performance), 4 (agent use).

## Context

A mod may carry code. A native library would run with the player's rights, so it must
never load. Two peers with different mods would drift apart in lockstep or disagree in a
hosted session; before this the lockstep handshake carried no content check at all.

## Decision

- **Code a mod may hold.** Scripts (TypeScript in the script sandbox: imports confined to
  the game, 50,000 interrupt checks and 64 MiB per call) and job TypeScript (compiled by the
  engine to WebAssembly and run with a time limit). A prebuilt `.wasm` file may only import
  what the job sandbox offers (`env.trap`, `env.to_int32`, `math.*`, `noise.*`), else
  `mods.wasm_import`; nothing runs prebuilt modules yet.
- **Native code is refused** with `mods.native_code`, by name ending (`.dll`, `.so` and
  `.so.N`, `.dylib`, `.exe` and others) and by the first bytes (ELF, PE, Mach-O), so
  renaming does not help.
- **Sessions.** The content id (decision 0619) is in the handshake. Lockstep: a client with
  mods sends hello kind `0` and the id after the usual bytes; a client without mods sends
  exactly the old bytes. The host answers a different id with a new message, refuse
  (`9`, with the reason), drops the peer and reports `Refused`; the client stops. Hosted
  sessions: an optional third field with the id, refused like a protocol mismatch. The
  CLI's `netplay host` and `join` take `--settings` and fail with `cli.netplay_refused`.

## Rejected

- Checking only at the session level after the first frames: a drift would show as a
  desync, not as a clear refusal.

## Consequences

- Modularity: the net crates see a string, not mods. Safety: no native code, sandboxes as
  for the game's own code. Performance: one string per hello. Agents: refusals carry codes
  and reasons.
- A game without mods sends and accepts the same bytes as before, so its replays, hashes
  and sessions are unchanged.
