# 0741: The card game template

Date: 2026-12-11. Status: accepted (package TPL-9). Focuses 1 (modularity), 2 (limited
context), 3 (performance), 4 (graphics). The number is the first free one after 0740 (the AI
spare 0670 to 0679 is used up).

## Context

TPL-9 asks for a turn-based game with a hand, a board and a simple computer opponent, with a
proof that the level can be won. Its needs are AI-6 (templates), KIT-18 (grid kit) and UI-8
(containers and widgets).

## Options

1. Build on the grid kit (pieces moved on a board, turns, selection) and add hands.
2. A template with its own small script, a rule of ten lines, and a search in the template's
   Rust, drawing the cards with plain screen UI nodes.

## Decision

Option 2, the `cards` template (`crates/engine-starter/src/templates/cards/`).

- The game: each card has a number on four edges. You place one card a turn on an empty cell;
  every enemy card next to it whose facing edge is lower than yours (strictly) turns to your
  side, and turned cards turn nothing more. When the board is full, more cards on your side wins;
  a tie is a loss. Boards: 3x3 (you hold five cards, the computer four), 3x4 (six each) and 4x4
  (eight each). Everything is face up.
- Why not the grid kit: its `Rules` shape moves a piece from a cell to a cell; here a card goes
  from a hand to a cell, and the kit's undo, pointer picking and legal-move highlight are
  not used. The same reasoning as the puzzle (0739). The kit stays right for board games
  with moving pieces.
- Why not UI-8 widgets: a panel with a grid of widgets lays out text, but a card needs four
  numbers at fixed places and a color per side that changes when it turns. Plain `UiNode` with
  `UiRect` and `UiText` (what the HUD uses) does that with five entities a card, patched only
  when a card moves or turns. Panels and containers stay for the menus kit.
- The computer's rule, written in the script and in the search with the same words: `first`
  (easy) plays its first card on the first free cell; `greedy` (normal, hard) plays the move
  that turns most cards, ties to the lower card and then the lower cell.
- The proof: a depth-first search over your moves, most turned first, against that rule. It finds
  a winning line (`plan`: card, cell per turn) or gives up at 150,000 positions; a deal with no
  line is thrown away, up to 24 tries a level. Easy deals lean to you (your edges 3 to 9, the
  computer's 1 to 7), normal is even, hard leans to the computer; easy takes the first deal won,
  normal the first that took at least 8 positions to win, hard the one that took most. The autopilot
  plays `plan`, and a unit test replays it with the Rust copy of the rules on 27 deals.
- The level is the map: one row per card (`*p3718`, `*o5231`), so the README's counts read
  true and the deal is part of CONFIG's `map`.
- Controls: arrows, WASD or stick move the cursor, Q and E (pad shoulders) pick a card, Space,
  Enter or pad South places, R starts again. No pointer picking yet. Sounds: `place`, `flip`,
  `won`, `lost`.
- The table and two figures (slots `player`, `enemy`) are in the world; the camera is fixed.

Fixed generically on the way:

- A script patch on a UI node marks the screen changed, so patching every tick is slow (about
  40 ms a tick in a debug build with 70 nodes); the script patches only when a thing moves.
- The genre lines of the maze and the platformer were shortened again to fit decision 0670's
  800 bytes with an eighth genre; the bound for twelve times today's templates (ninety-six
  names) went from 2,300 to 2,500 bytes (2,443 now).
- The tool listing grows by the template's name and one line in the `Template` choices of the
  `game_*` tools (see the budget files).

## Consequences

A made card game has about five UI entities a card and 22 other entities at the start,
nothing per turn. The starter digest moves because the interview lists an eighth genre and
two meaning lines were shortened.
