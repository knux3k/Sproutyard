# 0371: Translated dialogue lines type out to the same fraction in every language

Date: 2026-12-16. Status: accepted (package KIT-12, its pending part). Focuses 1 (modularity),
2 (token use). The number is the scripting area's spare, lent because the AI spare for kits is
used up.

## Context

The dialogue kit (0694) kept a line's words apart from its links so a string table could replace
them. L10N-1 (0680) now draws `{t:key}`, and UI-5's second part (0539) resolves tokens in panel
labels. A line is typed out character by character, but the characters a player sees depend on
the language, and the simulation must not: the count of typed characters is script state, which
is saved and hashed.

## Decision

- A line or a choice may end with a key: `Guard: Halt! {t:guard.halt}`, `* Pay. {t:guard.pay} ->
  pay`. The words before it are the base language. They set the line's length and so its typing
  time, and they are what tests read. The speaker may be a key (`{t:who.guard}: ...`; the colon
  that ends a speaker is the first one outside braces).
- The text panel shows `{reveal:<permille>|{t:key}}` while a translated line is typed, and the
  bare key when it is whole. The engine token `{reveal:<permille>|<text>}` (new, in
  `TextLabels::resolve`, last of all passes) draws the first `permille` thousandths of the
  resolved text, rounded up, and never cuts a token that stays unresolved. The script keeps only
  `shown` (counted in base characters) and derives `permille`, so every language has the same
  state, saves, replays and hash.
- A line with another token and no key (`{state:gold}`) is typed the same way, so a token is
  never cut in the middle. A plain line (no `{`) is typed exactly as before: the state of every
  existing dialogue, and its pinned hashes, do not change. `d.key` exists only while a
  translated line is shown.
- Choices: a choice's button shows its key when it has one. A key without base words before it
  is refused at load (`dialogue.syntax`, file and line).
- A game with keys ships its base table (`l10n_extract` finds the keys of a dialogue file as
  it does for scenes). Without tables the keys are drawn as written, whole, like any `{t:..}`.

## Rejected

- Typing by the translated text's own length in the script: scripts do not read the tables
  (presentation) and the state would differ by language.
- Keys made up by the kit from file, node and line number: tools could not find them
  (`l10n_extract` reads keys as written) and they would break when a line moves.
- Showing translated lines whole, with no typing: loses the kit's feel in every language but
  the first.

## Not done

- Long translated lines still wrap while they grow; choices do not wrap (unchanged from 0694).
- The reveal counts Unicode scalars, so a combining mark can show a frame after its letter.
