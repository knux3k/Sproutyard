# 0680: String tables and translated text resolved at draw time

Date: 2026-12-13. Status: accepted (package L10N-1). Focuses 1 (modularity), 2 (agent use),
3 (performance), 4 (graphics).

## Context

Every text in a game was typed into a scene or a script in one language. The area rules of
L10N and UI already said how language must work: a scene or script stores a key
(`{t:key}`), the text is put in when drawn, and the language never enters the state hash.
UI-1 gave real fonts with Latin, Greek and Cyrillic; UI-5 gave tokens resolved at draw from
label resources the host fills; SHP-1 gave the `language` setting.

## Decision

- **Tables.** One file per language, `<dir>/<language>.strings.json`, format
  `marionette.strings`, version 1: `language` and `strings`, key to a text or to an object
  with `text` or `forms` (by CLDR plural category, `other` required), the placeholder
  `count` that picks the form, a `note` for the translator, a length hint `max_chars`, and
  `draft` (a machine draft). Keys are letters, digits, `.`, `_`, `-`. A table written back
  is the same bytes (keys sorted, forms in category order). The folder and base language
  come from `marionette.json` `strings` (`dir`, default `strings`; `base`, default `en`).
  New crate `engine-l10n` (not `sproutyard-l10n`, as the roadmap first said: the crates are
  named `engine-*` since the rename, decision 0720).
- **Token.** `{t:key}` with arguments after `|`: `{t:hud.coins|n={state:coins}}`. Arguments
  may hold any other token; they are resolved first. The chosen text fills its `{name}`
  placeholders and may itself hold other tokens (`{bind:jump}`), resolved after it. The
  `{t:..}` pass runs first in `TextLabels::resolve`, so screen text, canvases and anything
  else that resolves tokens get it with no further change.
- **Fallback.** The player's language (exact tag, then its primary subtag: `fr-CA` draws
  `fr`), then the base language, then `[key]`. An empty text counts as missing.
- **Where the text lives.** `engine_core::strings::Translations`, an unregistered resource
  like the other label sets (decision 0510): never saved, hashed or read by a system. The
  settings host reads the game's tables once when it opens and builds the resource on every
  `attach`, so a language button (`SettingButton` `language`) shows the new language at the
  next frame, without a restart, and the choice is kept in the player's file. Without tables
  nothing is inserted and `{t:..}` is drawn as written, so every existing scene draws and
  hashes as before.
- **Plural rules.** Whole numbers, six rules as a plain enum: one/other (English, German,
  Dutch, Spanish, Italian, Greek and every language not named here), 0 and 1 are one
  (French, Brazilian Portuguese), East Slavic one/few/many (Russian, Ukrainian, Belarusian),
  Polish, Czech and Slovak one/few/other, and none (Japanese, Chinese, Korean, Thai,
  Vietnamese, Indonesian, Malay). A number that is not whole is `other`. French `many`
  (millions) is left out.

## Rejected

- A script call that returns translated text: the text would enter state and the hash would
  differ by language (area rules).
- A registered scene resource naming the language: per-machine data in the hash.
- Translating in a system each tick: work per tick for what changes per frame drawn, and a
  system would read presentation.
- ICU MessageFormat: a parser and rules far larger than what games here show; named
  placeholders and one counted placeholder per text cover the samples.

## Consequences

- Modularity: one new crate, one new file in core, one call in the settings host. No
  component, resource field or system changes; a game without tables is untouched.
- Performance: tables parse once per run; a language change copies the two tables into the
  resource; per frame, texts with a `{t:` token cost one ordered-map lookup and one string.
- Graphics: what the fonts of UI-1 hold (Latin, Greek, Cyrillic) draws; right-to-left and
  joined scripts wait for L10N-2.
- Not done: tokens in widget panel labels (their meshes are cached, UI-5); a table added by a
  mod is read only when it replaces a file the game has.
