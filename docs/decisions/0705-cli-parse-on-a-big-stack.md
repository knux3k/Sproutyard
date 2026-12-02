# 0705: The command line is parsed on a thread with a 16 MB stack

Date: 2026-12-02. Status: accepted.

## Context

In debug builds clap's derived `augment_subcommands` (the `Command` enum in the CLI crate) has
a stack frame of about 900 KB. Windows gives the main thread 1 MB, so the margin was under
100 KB and each new subcommand flag could turn `marionette` into a stack overflow at startup.
Reproduced on Linux with `ulimit -s 1024; marionette --json package --list`.

## Decision

`parse_args` runs `Cli::parse_from` on a named thread with a 16 MB stack and returns the
parsed value through the join handle. Only address space is reserved; pages are used on demand
and returned at join. The rest of the run stays on the main thread, because windowed play must
be there. The test `stack_budget` runs the real binary under a 256 KB main stack limit (Windows allows 1 MB; before the fix the binary failed at 768 KB), so a
change that makes the main thread (not the parser) too large also fails.

## Rejected

| Option | Why not |
| --- | --- |
| Move flags into flattened `Args` structs | Shrinks the frame only by a factor, and every new subcommand would grow it again; a guard test would keep tripping. |
| `/STACK` linker argument for the Windows exe | Fixes only the MSVC exe, not a game's own binary that calls `main_with`, and not tests. |

## Cost

One short thread start per command (microseconds). If the thread cannot start, the tool prints
an error and exits with code 2.
