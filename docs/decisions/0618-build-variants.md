# 0618: Build variants

Date: 2026-12-12. Status: accepted. Focuses 1 (modularity), 3 (performance).

## Context

One game ships in more than one form: a full release, a demo with fewer levels, a development
build. Before this, each form was a copy of the game folder (roadmap SHP-6).

## Decision

- `package.variants` in `marionette.json` names variants. Each may set `entry` (its own entry
  scene), `exclude` (globs, added to `package.exclude`) and `constant` (a number). A game without
  `variants` packages exactly as before.
- `sproutyard package --variant <name>` (operation `package_build`, field `variant`) builds one
  variant. Its folder and zip are `<game>-<target>-<variant>`, so variants never overwrite each
  other. An unknown name is refused with the names the game has.
- The manifest `game.package.json` gets `variant: {name, constant}` only for a variant build.
  The packaged host reads it and puts the resource `BuildVariant {name, constant}` in the
  world before the first tick (and again after a scene change). A script reads it with
  `engine.resource("BuildVariant")`. The resource is registered, so it is part of the state
  hash: peers of different variants never hash the same.
- Session peers carry a build tag. `LockstepConfig.build` is the variant name (the CLI takes it
  from `BuildVariant`); a `HELLO` ends with it when it is not empty. A host answers a join, a
  rejoin or a watch with another tag with `REFUSE` (its own tag) and no slot, and both sides see
  `SessionEvent::Refused`; the joining CLI says which build each side runs. No tag on either
  side means the same as before. Older builds read the tag as trailing bytes and ignore it, so
  no wire version changes; an older host takes a tagged client as plain.

## Not done

- The in-game console is another package (its release builds leave it out unless a variant opts
  in); this one only supplies the variant it will read.
- Peers that only agree by hash, not by tag, are still told apart by the desync check.
