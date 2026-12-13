//! String table operations (decisions 0680, 0681, roadmap L10N-1): `l10n_extract`,
//! `l10n_check`, `l10n_pseudo` and `l10n_translate`. The table work is in `engine-l10n`; this
//! file adds what needs the engine: loading each scene, laying it out in each language with the
//! renderer's own text measure, and the provider call.
//!
//! Ownership: each call opens the game's [`Library`] (owning every table), loads one scene at
//! a time into a `Sim` it owns and drops, and gives each language's `Translations` to that
//! world by value. Reports are plain vectors cut to a fixed length before they leave the call.

use crate::{Agent, Op, op};
use engine_core::scene::SceneId;
use engine_core::ui::UiText;
use engine_core::{Diagnostic, Errors};
use engine_l10n::check::{self, Finding};
use engine_l10n::{Library, Table, extract, pseudo};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

/// A text does not fit its node in a language.
pub const TOO_LONG: &str = "l10n.too_long";
/// A character of a text is in none of the node's fonts.
pub const MISSING_GLYPH: &str = "l10n.missing_glyph";
/// A UI text was typed in directly instead of through `{t:..}` (from `l10n_pseudo`).
pub const DIRECT_TEXT: &str = "l10n.direct_text";
/// The language has no table.
pub const NO_TABLE: &str = "l10n.no_table";

/// Rows returned in full; the rest are only counted.
const MAX_ROWS: usize = 24;
/// Scenes one check lays out when none are named.
const MAX_SCENES: usize = 64;

pub(crate) fn ops() -> Vec<Op> {
    let v = vec![
        op(
            "l10n_extract",
            "Find every {t:key} in the game's scenes, prefabs, scripts, dialogue and kit files: keys used but missing from the base string table, keys in it no file uses; `write` adds the missing ones with empty text (0681).",
            true,
            extract_op,
        ),
        op(
            "l10n_check",
            "Check string tables: every language has every key, placeholders and plural forms match, length hints, and per scene and language that each text fits its node and every character is in its fonts (0681).",
            false,
            check_op,
        ),
        op(
            "l10n_pseudo",
            "Write the pseudo language `qps` (accents, 40% longer, in brackets) from the base table, then list UI texts typed in directly and texts it cuts off (0681).",
            true,
            pseudo_op,
        ),
    ];
    // Drafting needs the provider layer, which a lean build leaves out.
    #[cfg(feature = "generate")]
    let v = {
        let mut v = v;
        v.push(op(
            "l10n_translate",
            "Draft a language's missing texts through the project's language provider (spend cap applies), each marked as a machine draft; drafts with wrong placeholders are refused (0681).",
            true,
            translate_op,
        ));
        v
    };
    v
}

fn open(agent: &Agent) -> Result<Library, Errors> {
    Library::open(agent.root())
}

fn base_of(lib: &Library) -> Result<&Table, Errors> {
    lib.base().ok_or_else(|| {
        Diagnostic::error(
            check::NO_BASE,
            format!(
                "no base table {}/{}.strings.json",
                lib.config.dir, lib.config.base
            ),
        )
        .fix("run l10n_extract with write: true, or set `strings.base` in marionette.json")
        .into()
    })
}

/// The file of `language`'s table, relative to the project.
fn table_file(lib: &Library, language: &str) -> String {
    format!("{}/{language}{}", lib.config.dir, engine_l10n::table::SUFFIX)
}

// ---------------------------------------------------------------- l10n_extract

#[derive(Deserialize, JsonSchema, Default)]
#[serde(deny_unknown_fields)]
pub struct ExtractInput {
    /// Add the missing keys to the base table with empty text (default false: report only).
    #[serde(default)]
    pub write: bool,
}

#[derive(Serialize, JsonSchema)]
pub struct KeyUse {
    pub key: String,
    /// The first file that uses it.
    pub file: String,
}

#[derive(Serialize, JsonSchema)]
pub struct ExtractOutput {
    pub base: String,
    pub files_read: usize,
    /// Distinct keys written in the game's files.
    pub keys_used: usize,
    pub missing_count: usize,
    /// Keys used but not in the base table (first 24).
    pub missing: Vec<KeyUse>,
    pub unused_count: usize,
    /// Keys in the base table no file uses (first 24); keys put together at run time show
    /// here too.
    pub unused: Vec<String>,
    /// Keys added to the base table (`write`).
    pub added: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub file: Option<String>,
}

fn extract_op(agent: &mut Agent, input: ExtractInput) -> Result<ExtractOutput, Errors> {
    let lib = open(agent)?;
    let found = extract::scan(agent.root(), &lib.config.dir);
    let mut base = lib
        .base()
        .cloned()
        .unwrap_or_else(|| Table::new(&lib.config.base));
    let missing: Vec<KeyUse> = found
        .keys
        .iter()
        .filter(|(k, _)| !base.entries.contains_key(*k))
        .map(|(k, f)| KeyUse {
            key: k.clone(),
            file: f.clone(),
        })
        .collect();
    let unused: Vec<String> = base
        .entries
        .keys()
        .filter(|k| !found.keys.contains_key(*k))
        .cloned()
        .collect();
    let mut file = None;
    let mut added = 0;
    if input.write && !missing.is_empty() {
        for m in &missing {
            base.entries.insert(
                m.key.clone(),
                engine_l10n::Entry {
                    note: format!("used in {}", m.file),
                    ..engine_l10n::Entry::default()
                },
            );
        }
        added = missing.len();
        let shown = table_file(&lib, &base.language);
        agent.write_file(&shown, base.to_text().as_bytes())?;
        file = Some(shown);
    }
    Ok(ExtractOutput {
        base: base.language,
        files_read: found.files_read,
        keys_used: found.keys.len(),
        missing_count: missing.len(),
        missing: missing.into_iter().take(MAX_ROWS).collect(),
        unused_count: unused.len(),
        unused: unused.into_iter().take(MAX_ROWS).collect(),
        added,
        file,
    })
}

// ---------------------------------------------------------------- l10n_check

#[derive(Deserialize, JsonSchema, Default)]
#[serde(deny_unknown_fields)]
pub struct CheckInput {
    /// Scenes to lay out, relative to the project (default: every `*.scene.json`, at most 64).
    #[serde(default)]
    pub scenes: Vec<String>,
    /// Languages to check (default: every table).
    #[serde(default)]
    pub languages: Vec<String>,
    /// Ticks each scene runs before it is laid out (default 1), for text a script sets.
    pub ticks: Option<u64>,
}

/// One problem found.
#[derive(Serialize, JsonSchema, Clone, Debug, PartialEq)]
pub struct Row {
    pub code: String,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub warning: bool,
    pub language: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub key: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub scene: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub entity: Option<u64>,
    pub message: String,
}

impl From<Finding> for Row {
    fn from(f: Finding) -> Self {
        Row {
            code: f.code.to_string(),
            warning: f.warning,
            language: f.language,
            key: f.key,
            scene: None,
            entity: None,
            message: f.message,
        }
    }
}

#[derive(Serialize, JsonSchema)]
pub struct CheckOutput {
    pub base: String,
    pub languages: Vec<String>,
    pub keys: usize,
    pub scenes: usize,
    pub error_count: usize,
    pub warning_count: usize,
    /// The first 24 problems: table problems first, then scene problems.
    pub problems: Vec<Row>,
}

/// The scenes a check lays out: those named, else every scene of the project.
fn scenes_of(agent: &Agent, named: &[String]) -> Vec<String> {
    if !named.is_empty() {
        return named.to_vec();
    }
    crate::project::find_files(agent.root(), ".scene.json")
        .iter()
        .take(MAX_SCENES)
        .map(|p| crate::project::rel(agent, p))
        .collect()
}

fn check_op(agent: &mut Agent, input: CheckInput) -> Result<CheckOutput, Errors> {
    let lib = open(agent)?;
    let base = base_of(&lib)?;
    let languages: Vec<String> = if input.languages.is_empty() {
        lib.tables.iter().map(|t| t.language.clone()).collect()
    } else {
        input.languages.clone()
    };
    let mut rows: Vec<Row> = Vec::new();
    for l in &languages {
        if lib.table(l).is_none() {
            rows.push(Row::from(Finding::error(
                NO_TABLE,
                l,
                "",
                format!("no table {}", table_file(&lib, l)),
            )));
        }
    }
    rows.extend(
        check::check_tables(&lib)
            .into_iter()
            .filter(|f| languages.contains(&f.language))
            .map(Row::from),
    );
    let scenes = scenes_of(agent, &input.scenes);
    for scene in &scenes {
        rows.extend(fit_rows(
            agent,
            &lib,
            scene,
            &languages,
            input.ticks.unwrap_or(1),
        )?);
    }
    let warning_count = rows.iter().filter(|r| r.warning).count();
    Ok(CheckOutput {
        base: base.language.clone(),
        keys: base.entries.len(),
        scenes: scenes.len(),
        error_count: rows.len() - warning_count,
        warning_count,
        problems: rows.into_iter().take(MAX_ROWS).collect(),
        languages,
    })
}

/// The `{t:..}` keys each screen text of the world shows, by scene id.
fn keys_by_node(world: &mut bevy_ecs::world::World) -> BTreeMap<u64, Vec<String>> {
    let mut out = BTreeMap::new();
    if let Some(mut q) = world.try_query::<(&SceneId, &UiText)>() {
        for (id, t) in q.iter(world) {
            let keys = extract::keys_in(&t.text);
            if !keys.is_empty() {
                out.insert(id.0, keys.into_iter().map(str::to_string).collect());
            }
        }
    }
    out
}

/// Each text of `scene` that does not fit its node, or has a character no font of it holds,
/// per language. Text and node scale together, so a fit holds at every window size, the
/// smallest one included (decision 0522).
fn fit_rows(
    agent: &Agent,
    lib: &Library,
    scene: &str,
    languages: &[String],
    ticks: u64,
) -> Result<Vec<Row>, Errors> {
    let base_dir = agent
        .resolve(scene)?
        .parent()
        .map(Path::to_path_buf)
        .unwrap_or_default();
    let mut sim = agent.load_sim(scene, 0)?;
    sim.run(ticks);
    let keys = keys_by_node(&mut sim.world);
    if keys.is_empty() {
        return Ok(Vec::new());
    }
    let mut fonts = engine_render::assets::text::Fonts::new();
    let mut rows = Vec::new();
    for language in languages {
        if lib.table(language).is_none() {
            continue;
        }
        sim.world.insert_resource(lib.translations(language));
        let frame = engine_render::extract(&sim.world);
        for u in &frame.ui {
            let Some(node_keys) = keys.get(&u.entity) else {
                continue;
            };
            let row = |code: &str, message: String| Row {
                code: code.to_string(),
                warning: false,
                language: language.clone(),
                key: node_keys.join(","),
                scene: Some(scene.to_string()),
                entity: Some(u.entity),
                message,
            };
            let size = (u.node.size.x, u.node.size.y);
            if let Some((tw, th, true)) = crate::observe::text_extent(&u.look, size, &base_dir, &mut fonts) {
                rows.push(row(
                    TOO_LONG,
                    format!(
                        "node {} needs {tw:.0} x {th:.0} px for its text; it is {:.0} x {:.0}",
                        u.entity, size.0, size.1
                    ),
                ));
            }
            let missing = missing_chars(&u.look, &base_dir, &mut fonts);
            if !missing.is_empty() {
                rows.push(row(
                    MISSING_GLYPH,
                    format!("node {} shows {missing:?}, which its fonts do not have", u.entity),
                ));
            }
        }
    }
    Ok(rows)
}

/// The distinct characters of a text look that its fonts draw as a box or `?`.
fn missing_chars(
    look: &engine_render::extract::UiLook,
    base: &Path,
    fonts: &mut engine_render::assets::text::Fonts,
) -> String {
    use engine_render::extract::UiLook;
    let mut out = BTreeSet::new();
    match look {
        UiLook::Text { text, .. } => {
            for c in text.chars() {
                if c != '?' && !c.is_whitespace() && engine_render::assets::font::shown(c) == '?' {
                    out.insert(c);
                }
            }
        }
        UiLook::FontText {
            text, size, style, ..
        } => {
            let chain = fonts.chain(&style.font, "", base);
            let p = crate::observe::font_params(style, *size, 0.0);
            if fonts.layout(text, &chain, &p).missing > 0 {
                // Only when something is missing: lay out each distinct character to name it.
                let distinct: BTreeSet<char> = text.chars().filter(|c| !c.is_whitespace()).collect();
                for c in distinct {
                    let mut one = [0u8; 4];
                    if fonts.layout(c.encode_utf8(&mut one), &chain, &p).missing > 0 {
                        out.insert(c);
                    }
                }
            }
        }
        _ => {}
    }
    out.into_iter().take(16).collect()
}

// ---------------------------------------------------------------- l10n_pseudo

#[derive(Deserialize, JsonSchema, Default)]
#[serde(deny_unknown_fields)]
pub struct PseudoInput {
    /// Scenes to look at, relative to the project (default: every `*.scene.json`, at most 64).
    #[serde(default)]
    pub scenes: Vec<String>,
}

#[derive(Serialize, JsonSchema)]
pub struct PseudoOutput {
    pub file: String,
    pub entries: usize,
    pub direct_count: usize,
    /// Screen texts with letters outside any token: typed in directly (first 24).
    pub direct: Vec<Row>,
    pub cut_count: usize,
    /// Texts the pseudo language does not fit in their nodes (first 24).
    pub cut: Vec<Row>,
}

/// True when `text` has a letter outside every `{...}` token.
fn typed_directly(text: &str) -> bool {
    let mut rest = text;
    while !rest.is_empty() {
        if rest.starts_with('{')
            && let Some(end) = engine_core::strings::closing(&rest[1..])
        {
            rest = &rest[end + 2..];
            continue;
        }
        let Some(c) = rest.chars().next() else { break };
        if c.is_alphabetic() {
            return true;
        }
        rest = &rest[c.len_utf8()..];
    }
    false
}

fn pseudo_op(agent: &mut Agent, input: PseudoInput) -> Result<PseudoOutput, Errors> {
    let lib = open(agent)?;
    let table = pseudo::pseudo_table(base_of(&lib)?);
    let file = table_file(&lib, pseudo::LANGUAGE);
    agent.write_file(&file, table.to_text().as_bytes())?;
    let entries = table.entries.len();
    let lib = open(agent)?;
    let languages = [pseudo::LANGUAGE.to_string()];
    let mut direct = Vec::new();
    let mut cut = Vec::new();
    for scene in scenes_of(agent, &input.scenes) {
        let mut sim = agent.load_sim(&scene, 0)?;
        sim.run(1);
        if let Some(mut q) = sim.world.try_query::<(&SceneId, &UiText)>() {
            let mut found: Vec<(u64, String)> = q
                .iter(&sim.world)
                .filter(|(_, t)| typed_directly(&t.text))
                .map(|(id, t)| (id.0, t.text.chars().take(60).collect()))
                .collect();
            found.sort();
            direct.extend(found.into_iter().map(|(id, text)| Row {
                code: DIRECT_TEXT.into(),
                warning: true,
                language: pseudo::LANGUAGE.into(),
                key: String::new(),
                scene: Some(scene.clone()),
                entity: Some(id),
                message: format!("node {id} shows \"{text}\" in every language"),
            }));
        }
        cut.extend(
            fit_rows(agent, &lib, &scene, &languages, 1)?
                .into_iter()
                .filter(|r| r.code == TOO_LONG),
        );
    }
    Ok(PseudoOutput {
        file,
        entries,
        direct_count: direct.len(),
        direct: direct.into_iter().take(MAX_ROWS).collect(),
        cut_count: cut.len(),
        cut: cut.into_iter().take(MAX_ROWS).collect(),
    })
}

// ---------------------------------------------------------------- l10n_translate

#[cfg(feature = "generate")]
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct TranslateInput {
    /// The language to draft (a tag such as `fr` or `pt-BR`).
    pub language: String,
    /// Most keys drafted in this call (default 200).
    pub limit: Option<usize>,
}

#[cfg(feature = "generate")]
#[derive(Serialize, JsonSchema)]
pub struct Refused {
    pub key: String,
    pub why: String,
}

#[cfg(feature = "generate")]
#[derive(Serialize, JsonSchema)]
pub struct TranslateOutput {
    pub file: String,
    pub language: String,
    pub requests: usize,
    pub drafted: usize,
    pub refused_count: usize,
    /// Keys whose draft was not taken, with why (first 24).
    pub refused: Vec<Refused>,
    pub cost_usd: f64,
    /// The ledger total after the calls.
    pub spent_usd: f64,
}

#[cfg(feature = "generate")]
fn translate_op(agent: &mut Agent, input: TranslateInput) -> Result<TranslateOutput, Errors> {
    if !engine_l10n::table::language_tag(&input.language) {
        return Err(Diagnostic::error(
            engine_l10n::codes::BAD_FILE,
            format!("`{}` is not a language tag such as fr or pt-BR", input.language),
        )
        .into());
    }
    let lib = open(agent)?;
    let base = base_of(&lib)?;
    let mut target = lib
        .table(&input.language)
        .cloned()
        .unwrap_or_else(|| Table::new(&input.language));
    let (mut cost_usd, mut spent_usd) = (0.0, 0.0);
    let root = agent.root().to_path_buf();
    let drafted =
        engine_l10n::translate::draft(base, &mut target, input.limit.unwrap_or(200), |system, prompt| {
            let reply =
                crate::providers::ask_text(&root, system, prompt, engine_l10n::translate::MAX_TOKENS)?;
            cost_usd += reply.cost_usd;
            spent_usd = reply.spent_usd;
            Ok(reply.text)
        })?;
    let file = table_file(&lib, &input.language);
    if !drafted.drafted.is_empty() {
        agent.write_file(&file, target.to_text().as_bytes())?;
    }
    Ok(TranslateOutput {
        file,
        language: input.language,
        requests: drafted.requests,
        drafted: drafted.drafted.len(),
        refused_count: drafted.refused.len(),
        refused: drafted
            .refused
            .into_iter()
            .take(MAX_ROWS)
            .map(|(key, why)| Refused { key, why })
            .collect(),
        cost_usd,
        spent_usd,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn direct_text_is_letters_outside_tokens() {
        assert!(typed_directly("Start"));
        assert!(typed_directly("{t:a} and {t:b}"));
        assert!(!typed_directly("{t:a} - {state:score|000}: {t:b|n={state:n}}"));
        assert!(!typed_directly("12 / 40"));
    }
}
