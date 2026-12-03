# 0714: A font made ready bakes Latin-1 too

Status: accepted

## Context

Decision 0713 bakes a ready font's Basic Latin block (U+0000 to U+007F). A game's text also
uses common signs from Latin-1 (U+0080 to U+00FF), such as the middle dot, the degree sign
and accented letters. The first such sign drawn in play baked that block in that frame and was
counted as a late font load.

## Choice

`Fonts::ready` bakes both blocks, 0 and 1 (U+0000 to U+00FF). Other blocks still bake on
first use.

## Consequences

Each ready font costs one more block at its first frame (about as long as the first). Text in
Western European languages draws with no late load.
