# 0681: String table checks, key extraction, a pseudo language and machine drafts

Date: 2026-12-13. Status: accepted (package L10N-1). Focuses 2 (agent use), 1 (modularity).

## Context

Tables (decision 0680) go wrong in a few known ways: a key missing in one language, a
placeholder renamed by a translator, a plural form missing, a text longer than its node, a
character no font has, text typed in directly that no table can reach. An agent must find
each without looking at the screen.

## Decision

- **`l10n_extract`.** Reads every `.json` and `.ts` file of the project (tables, hidden
  folders and `target` left out; at most 20,000 files, each at most 4 MB) for `{t:key` as
  written, and lists keys used but missing from the base table (with the first file) and
  keys in it that no file uses. `write` adds the missing ones with an empty text and a note
  naming the file. Keys put together at run time cannot be found and show as unused.
- **`l10n_check`.** Table half (in `engine-l10n`): `l10n.no_base`, `l10n.missing_key`,
  `l10n.extra_key` (warning), `l10n.empty`, `l10n.placeholder` (the set of placeholder names
  across all forms differs from the base), `l10n.plural_forms` (a form the language's rule
  needs is missing, or the counted placeholder differs), `l10n.length_hint`. Scene half (in
  the agent): each scene is loaded, run one tick, given each language's `Translations`, and
  every screen text that shows a key is measured with the renderer's own text layout, the one
  `ui_layout` uses: `l10n.too_long` when it does not fit its node, `l10n.missing_glyph` naming
  the characters no font of the node holds. Text and node scale by the same factor, so a fit
  holds at every window size, the smallest included (decision 0522), and one measure serves.
- **`l10n_pseudo`.** Writes the language `qps` (the CLDR private-use pseudo tag) from the
  base: letters swapped for accented ones from Latin-1 (every built-in font has them), 40%
  more characters, brackets around; tokens and placeholders kept. Then lists screen texts with
  letters outside any token (`l10n.direct_text`) and pseudo texts that do not fit. A player
  may pick `qps` like any language.
- **`l10n_translate`.** Drafts the keys a language lacks, 40 per request, through the
  project's language provider with the same spend cap, ledger and keys as
  `provider_generate` (so it needs a provider a person set up, and spends only within the
  cap). The reply must be a JSON object of key to text or to `{"forms": ...}`; each taken
  draft is marked `draft: true`. A draft whose placeholders or plural forms are wrong is
  refused and listed, never written, so `l10n_check` keeps reporting the key.

## Rejected

- Checking fit at each window size: the result is the same by construction.
- Taking a provider's reply when it only partly reads: a broken placeholder would show to
  players as raw braces.
- A separate draft file per language: one table per language keeps `l10n_check` simple; the
  `draft` mark says what a person has not read.

## Consequences

- Agents: every finding has a code, a language and a key, a scene and an entity where it
  has them; outputs are cut to 24 rows with counts.
- Planted-fault fixture: `crates/engine-agent/tests/fixtures/l10n-faults`.
- Not done: the replies of real providers are not checked live in tests (the offline
  provider's reply is refused as expected); keys in compiled game Rust code are not found.
