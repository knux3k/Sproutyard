# 0541: A live session keeps its renderer between screenshots

Date: 2026-12-02. Status: accepted. Focuses 3 (performance), 4 (graphics).

## Context

`observe_screenshot` on a session made a new renderer for every picture. A reload then had
nothing to replace, and a file that failed to reload could not keep drawing its old version:
the next picture read the broken file from disk (AST-1, "a broken file leaves the session
drawing the old asset").

## Decision

A session keeps the offscreen renderer of its first screenshot (`Session::view`) and reuses
it for later ones: resized when the size changes, made again only when the MSAA sample count
changes. It is dropped with the session. Screenshots of a scene file (not a session) and
scenario images still use a fresh renderer.

## Consequences

- Later screenshots of a session skip pipeline creation and model uploads (faster), and
  behave as a window does (for example a camera screen can show its last shot instead of black).
- The renderer has no frame history, so pictures are otherwise the same as with a fresh one.
- A session holds its GPU copies until it stops (bounded by what its scene draws).
