# 0751: Shader snippets are pasted by a `// @include` option line

Date: 2026-12-13. Status: accepted. Focuses 2 (tokens), 1 (modularity, custom code),
4 (graphics), 3 (performance). Roadmap package REN-17.

## Context

A game shader (decision 0181), post shader (0389) or sky shader (0394) is one WGSL source.
Shaders that want the same toon ramp, hash or colour maths each carry a copy, and an agent
writes those lines again every time, which costs tokens and invites small differences. WGSL
has no include of its own. The REN-18 and REN-19 packages add noise, shape and look snippets
and need a way to be named.

## Options

1. A preprocessor in the C style (`#include "x"`, `#define`, `#ifdef`). Familiar, but not
   valid WGSL: editors and naga reject the file until it is processed, and defines invite
   per-pixel switches that the engine's pipeline variants already do better.
2. An option line, `// @include <name>`, the same comment form as `// @blend` and the other
   options. The file stays valid WGSL. Each snippet is pasted once, before the game's source.
3. A list of snippets in `ShaderMaterial`. Scene data about the shader rather than the
   entity, repeated on every entity, and the post and sky shaders have no such component.

## Decision

Option 2.

- Names: a bare name is the engine's library (`crates/engine-render/src/shader_lib.rs`, files
  in `crates/engine-render/src/shaders/lib/`); `game:<name>` is a source stored in
  `GameShaders`; a name ending in `.wgsl` is a file relative to the scene. Library names
  cannot be shadowed by a game, so a library snippet always means the same code.
- Order: each snippet once, its own includes first, in the order first named. A loop, an
  unknown name, an empty name or any other `// @` option inside a snippet is a
  `render.shader` diagnostic: options belong to the shader that includes it.
- Place: between the engine's code and the game's source. The game's lines keep their
  numbers ("the game source starts at line N" stays true), and a compile error whose
  marked line falls in the block names the snippet and its line.
- Library rules, checked by a unit test: first lines `// snippet: <name>`, `// cost: ...`,
  `// use: ...`; every top-level name starts with `<name>_`; no bindings and no module
  variables; under 8 KiB; listed in the table of `docs/ai/SHADERS.md`; compiles inside a
  surface shader alone and with all the others (naga on the CPU, no GPU needed).
- Caching: a changed `game:` snippet rebuilds each shader that includes it (a short list of
  the stored snippets is checked each frame, empty for shaders without `game:` includes); a
  changed `.wgsl` snippet file reloads like the shader file itself. Library snippets are
  compiled into the engine.
- Licences: snippets are written from the technique, not copied from Shadertoy, The Book of
  Shaders or LYGIA (non-commercial terms); lines may be copied only from MIT, Apache-2.0 or
  CC0 files, with a row in `docs/ai/ASSETS-AND-LICENSES.md`.

## Consequences

- Focus 2: one comment line and a one-table index replace dozens of lines of WGSL in an
  agent's context. Focus 1: a game ships its own snippets the same way. Focus 3: nothing
  changes for a shader without includes (the composed text is identical); a snippet costs
  only what its functions cost where they are called. Focus 4: the look packages (REN-19 and
  later) become named effects.
- A shader that includes nothing composes to the same text as before.
