# 0683: Numbers and dates per language, and images and sounds per language

Date: 2026-12-14. Status: accepted (package L10N-2). Focuses 1 (modularity), 2 (agent use),
3 (performance), 4 (graphics).

## Context

L10N-1 filled placeholders with their values as given: a score of 1234567 read `1234567`
in every language, a date had to be written by the game. Images with words in them (a logo,
a sign) and spoken lines had one version.

## Decision

- **Formats in the placeholder.** A translated text may write `{n,number}`, `{day,date}` or
  `{at,time}`; the value still comes from the token's argument (`{t:hud.record|n={state:best}}`)
  as plain text: a decimal number, `YYYY-MM-DD`, `HH:MM` or `YYYY-MM-DDTHH:MM`. The format is
  applied when the text is drawn, for the language drawn, so game state keeps plain numbers
  and the hash does not depend on the language. A value that does not parse is drawn as
  given. `placeholders` reports the name without the format, so `l10n_check` still compares
  placeholders across languages.
- **A small table** (`engine_core::local_format`), from CLDR: English (United States; and
  `en-GB`, `en-IE`, `en-AU`, `en-NZ` with day first), French, German, Spanish, Italian,
  Portuguese (`pt`, `pt-BR`), Dutch, Polish, Czech, Russian, Ukrainian, Turkish, Swedish,
  Japanese, Chinese, Korean, Arabic, Hebrew, Persian and Hindi: group and decimal signs, the
  smallest grouped number (5 digits for Spanish and Polish), Indian grouping for Hindi,
  Arabic-Indic digits for Arabic and Persian, day, month and year order and separators, and a
  12-hour clock for English (United States) and Hindi. Dates are Gregorian for every language.
  Any other language writes numbers as English (United States) and dates as year-month-day.
- **Files per language.** `engine_host::files::set_language(game folder, language)`: a read
  of an image or a sound (`png`, `jpg`, `jpeg`, `webp`, `ktx2`, `wav`, `ogg`, `mp3`, `flac`)
  named `name.ext` reads `name.<language>.ext` when it exists in any root (mods included),
  else `name.<primary subtag>.ext`, else the file. The settings host sets it from the language
  `Translations` draws, on every attach. The renderer's image cache and the sound player's
  cache compare `language_serial` and read those files again after a change, so a language
  button swaps them at the next frame. Other kinds of file (scenes, scripts, tables) are never
  swapped: a scene that differs by language would change the hash.

## Rejected

- Formatting every numeric value without being asked: it would change what L10N-1 games
  draw today (`1.5` would read `1,5` in Russian).
- ICU MessageFormat's full `{n, number, ::currency/EUR}` skeletons: far more than games here
  show; the three formats cover scores, counts, dates and clocks.
- Choosing per-language files in the scene (`"image": {"en": .., "ar": ..}`): a new field on
  existing components, and every scene would have to list every language.

## Consequences

- Modularity: one new file in core, one function in the file layer, one call in the
  settings host; games without tables are untouched.
- Performance: formatting is a few string operations per placeholder per frame drawn; a file
  read costs one more existence check while a language is set.
- Not done: currencies, percentages, long dates with month names, non-Gregorian calendars
  (Persian dates are Gregorian), plural rules for Arabic and Hebrew (L10N-1's six rules give
  them `one`/`other`).
