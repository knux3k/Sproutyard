# Languages: string tables and translated text

A scene or script stores a key, never the text: `{t:menu.start}` in any `UiText` is drawn as
the player's language's text (decisions 0680, 0681). Language is presentation: it never
enters the state hash, so players with different languages stay in step.

## Tables

One file per language in `strings/` (or `marionette.json` `"strings": {"dir": ..., "base":
"en"}`), named `<language>.strings.json`:

```json
{ "format": "marionette.strings", "version": 1, "language": "fr",
  "strings": {
    "menu.start": "Commencer",
    "hud.coins": { "count": "n", "forms": { "one": "{n} pièce", "other": "{n} pièces" },
                   "note": "coins held", "max_chars": 14 } } }
```

`forms` take the categories the language needs (`one`/`other` for English and French;
`one`/`few`/`many`/`other` for Russian and Polish; only `other` for Japanese or Chinese).
`note` and `max_chars` (read from the base table) are for translators. `draft: true` marks a
machine draft nobody has read yet.

## In text

- `{t:menu.start}`; arguments after `|`: `{t:hud.coins|n={state:coins}}`. An argument may hold
  any token; `count` picks the plural form from its number.
- A translation may hold other tokens: `"Appuyez sur {bind:jump}"`.
- Fallback: the player's language (`fr-CA` draws `fr`), then the base language, then `[key]`.
  A game with no tables draws `{t:..}` as written.
- Language names on language buttons are keys too (`{t:lang.fr}` = `Français` in every
  table), so `l10n_pseudo` does not flag them.

## Switching

The player's language is the setting `language`. A button with `UiButton` and
`SettingButton { key: "language", value: "fr" }` switches at the next frame, no restart, and
the player's settings file keeps it. Headless: `scene_run` with `settings` (a file whose
`language` is set).

## Checks (agents)

1. `l10n_extract` lists keys the scenes, prefabs, scripts and kit files use that the base
   table lacks, and unused ones; `write: true` adds the missing with empty text. Keys built at
   run time (`"{t:item." + id + "}"`) are not found.
2. `l10n_check` per language: missing keys, placeholders and plural forms that differ from the
   base, length hints, and per scene each text that does not fit its node (`l10n.too_long`)
   or has a character no font has (`l10n.missing_glyph`). Fit is the same at every window size.
3. `l10n_pseudo` writes the language `qps` (accents, 40% longer, in brackets) and lists text
   typed in directly (`l10n.direct_text`) and pseudo text that is cut off. Pick `qps` as the
   language to look at it.
4. `l10n_translate {"language": "de"}` drafts missing texts through the project's language
   provider (a person sets it up; the spend cap applies). Drafts with wrong placeholders are
   refused. Have a person read drafts, then remove `draft`.

## Captions

Sounds as text for players who cannot hear: page `access.md`.

## Scripts, formats, files per language

- Arabic, Hebrew (joined, right to left) and Chinese, Japanese (no spaces) draw when the
  node's font chain has them: `"font": "builtin:sans, fonts/arabic.ttf, fonts/chinese.ttf"`
  (page `fonts.md`); list those fonts in `UiFontsReady`. Align `"Left"` and `"Right"` mean the
  start and end of the text's own direction.
- A right-to-left language mirrors the screen UI, drawn and clicked; `"strings": {"mirror":
  false}` in `marionette.json` keeps it as built.
- `{n,number}`, `{day,date}`, `{at,time}` in a translation write the argument the language's
  way: `1234567` as `1 234 567`, `2026-12-04` as `04.12.2026`, `21:07` as `9:07 PM`.
- An image or sound `logo.png` is read as `logo.ar.png` while the language is Arabic, when
  that file exists.

Example games in the engine repository: `l10n` (English, French, Russian) and `l10n-scripts`
(English, Arabic, Chinese).
