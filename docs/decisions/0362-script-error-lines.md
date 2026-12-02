# 0362: Script errors name the TypeScript line through a line table from stripping

Date: 2026-12-02. Status: accepted. Package SCR-2. Focuses 2 (limited context).

## Context

SCR-2 asks that an error inside a helper names the helper's file and line. QuickJS reports
positions in the JavaScript that oxc prints after removing types, which drops types,
comments and blank lines: a throw on TypeScript line 11 was reported as line 4. This was
true of entry scripts too.

## Options

1. Keep line numbers by printing JavaScript with blank lines in place of removed code. oxc's
   printer does not offer it.
2. Ask oxc's printer for a source map, keep a compact table (JavaScript line and column to
   TypeScript line and column) per module, and rewrite `file:line:column` frames in error
   texts before they become `script_error` events or load errors.

## Decision

Option 2. `strip::strip_module` returns the table; `strip::strip` (used by job TypeScript)
does not build it. Frames of files the host did not load are left as they are.

## Consequences

Every script error, entry or helper, now points at the line the author wrote: fewer reads to
find a fault. Error texts are events, not part of the state hash, so no pinned hash
changes. The table costs a few kilobytes per loaded file.
