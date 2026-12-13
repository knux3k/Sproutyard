# 0748: The tile-map village template

Date: 2026-12-13. Status: accepted (package TPL-10). Focuses 1 (modularity), 2 (limited
context), 3 (performance), 4 (graphics). The kits area's spare (0670 to 0679) is used up, so the
number is a free one after the roadmap's blocks.

## Context

TPL-10 asks for a top-down town and field on tile maps with talk, fetch and return, built on
tile maps (TWO-1), pickups (KIT-2), dialogue (KIT-12) and quests (KIT-13), proven by an
autopilot like every template.

## Options

1. A script that draws one sprite per tile and writes its own dialogue and objective code.
2. A template that spawns two `TileMap` entities and uses the `dialogue` and `quests` kits'
   scripts; its own script keeps the walk, the level and the autopilot.

## Decision

Option 2. The template is `village` (`crates/engine-starter/src/templates/village/`), 2D top
down, kits `menus`, `dialogue`, `quests`.

- The level is a town (9 columns, three of four houses, the start and the villager `V`) inside
  a fence with a two-tile gate, and a field of trees (6, 9 or 12 in 100 tiles by difficulty)
  with the herbs (`*`: 3, 5 or 7 by difficulty, one more when large, or the brief's
  `pickup_count`). Trees are kept only where every open tile stays reachable; herbs keep three
  tiles apart (the gap shrinks on a small field). A test checks 540 levels for one piece of
  floor, a free tile beside the villager and every herb in the field.
- The ground and the hedges are two `TileMap` entities, one symbol each. A tile slot's image is
  the tileset (256 pixels a tile, as its recipe resizes); a placeholder uses `builtin:white`
  tinted. Walls need no collision: the player moves tile by tile in the script, as the maze's.
- Walking into the villager talks. The text is in `game.ts` (`TALK`, the kit's format) and
  branches on the game state `accepted`, `herbs` and `handed`, so it reads the same after a save
  and load. The quest's three steps (talk, gather, return) are the `quests` kit's, unordered
  so herbs picked before the request still count; the win is the quest's end.
- The panels of the conversation are the kit's `box` and `choices` as plain entities 7 and 8
  (a prefab would take the ids the shared HUD and banner use).
- The kit gets `choose(self, files, k)`, the body of what a pressed choice button does, so a
  script that plays for the person (the autopilot, a test) takes an answer without faking a
  key. `update` calls it; nothing else of the kit changed. The autopilot reads lines at once
  (`cps` 0, `auto` 0.05) and takes the first answer.
- Shared limits, each raised by one template: the genre choices of the interview, 12 times the
  templates, 3,124 bytes (bound 3,200), so seven older meaning lines were shortened; the
  `game` tool group 30,000 (29,881; lean 18,500), `game_brief` 12,800 (12,729); the
  make-game skill's description lost two words to stay inside 500 bytes.
- The starter digest moved from `bd7535907e7bca20` to `fa9538d96ac1f674` because the interview
  lists an eleventh genre and shorter lines; with the template unregistered and the lines as
  they were, the old digest comes back.

## Consequences

A made village has two tile entities, one sprite per herb and one each for the villager and
the player, two hidden panels and nothing made per tick. Games made before keep their files.
Not done: moving villagers, several quests, shops, an inventory screen, pointer picking of
the answers beyond the kit's own, and the tileset's pixel size read from the image (a tile
image is assumed to be 256 pixels).
