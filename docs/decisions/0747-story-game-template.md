# 0747: The story game template

Date: 2026-12-13. Status: accepted (package TPL-8). Focuses 1 (modularity), 2 (limited
context), 3 (performance), 4 (graphics). The number was the first free one when the work began (the village template took 0748 beside it); the kits
page's AI spare is used up.

## Context

TPL-8 asks for a starter with scenes, portraits and branching dialogue, with a proof that reaches
every ending. Its package lists the `dialogue` kit (KIT-12) as a need.

## Options

1. A script with its own text box and choice buttons.
2. A template on the `dialogue` kit: the story is a dialogue file, the kit shows lines and
   choices, the script adds the picture, the ending and the autopilot.

## Decision

Option 2. The template is `story` (`crates/engine-starter/src/templates/story/`), 2D, kits
`menus` and `dialogue`.

- The story is the map: the dialogue text, one row per line. `compose` makes it from the seed:
  one of four settings and five guides, three to five scenes by size (small 3, medium 4, large 5),
  three seeded-order choices per scene (kind, bold, wary). A choice's node adds one to its count;
  the last scene jumps by `[kind >= n]` terms, `n` a strict majority, so there are four endings
  (the three manners and `mixed`) and no two can both hold. The seed picks the true ending, written
  in the map's first comment; the hint on easy (plain) and normal (a riddle) names it, hard has none.
- The proof is the text read back. `routes` parses the rows with a small interpreter of the kit's
  rules (nodes, `set` and `add`, conditional jumps, choices) and walks every path depth first,
  keeping the first route to each ending. A unit test checks 351 stories (39 seeds, every size and
  difficulty): the text reads, every link goes somewhere, each of the four endings has a route
  and a route makes one choice a scene.
- The autopilot is the script's. F1 plays the route to the true ending, F2 to F4 the others
  (`routes` in CONFIG, true ending first). It sets the kit's `auto` so lines go on by themselves
  and, after a look at each choice, opens the node the route names, which runs that node's effects
  exactly as taking the choice does. An engine-cli test plays all four keys at three sizes and
  checks the result (`won` for F1, `ended` for the others) and the ending each route names.
- The win is the true ending. The other endings end the story (`result` `ended`, no `lost`); R
  starts again and the HUD counts the endings found. Nobody touching anything does not win (the
  first line waits for a press).
- The kit's two panels are spawned by the script (`PrefabSet` lists them): a scene operation that
  places a prefab takes the next free ids, which are the shared game, HUD and banner entities'.
- The genre choices of the interview keep their 850 bytes by shortening five more means lines (the
  maze's, platformer's, physics toy's, card game's and runner's; the village's merge had shortened
  seven); the bound for twelve times today's templates (144 names) goes to 3,400 bytes (3,330). The
  tool listing grows by the name and a line: the `game` group budget goes to 31,000 and the biggest
  tool (`game_brief`) to 13,500 (12,999). The make-game skill's description names "story" and
  says "tower" for "tower defence" to stay inside its 500-byte listing.

## Consequences

A made story has no per-tick work beyond the kit's typing and one patch when the scene or speaker
changes; its stability modes (`starter-story`, `starter-story-render`) are random input. The
portraits are placeholder shapes until art is generated. Games made before keep their files; the
starter digest moves only because the interview lists an eleventh genre and five lines were
shortened (with the template unregistered and those lines as they were, the old digest comes back; checked).
