//! Listings that keep fitting as the engine grows (package AI-11, decision 0670).
//!
//! An answer that names every type, operation or kit grows with the engine, and every agent
//! in every project pays for it. A listing here has the shape of the orientation answers: a
//! summary first (groups with counts), then one group per call, paged by bytes with the
//! engine's one paging function (`crate::page`, decision 0657: `offset`, `limit`,
//! `next_offset`). The limits are fixed (2 KB per answer, [`SUMMARY_BYTES`] per summary); a
//! test lists twice today's types, operations and kits and holds them.
//!
//! Three listings use the helpers: `project_schema` (here), `kit_list` (`kits.rs`) and the
//! brief operation listing [`brief`] that `sproutyard ops --brief` prints. The template list
//! (the genre choices of `game_interview`) has its own cap in `engine-starter`.
//!
//! Ownership, for readers from C: every answer is built per call and owned by the caller.
//! Rows borrow the names from the registry or the operation table (`&'static str` there, or
//! the caller's strings in tests); a page copies only the pointers of the rows it keeps.

use crate::{Agent, codes};
use engine_core::{Diagnostic, Errors, Kind, schema};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;
use std::path::Path;

/// Bytes a summary (groups with counts) may take. It grows with modules, not with types.
pub const SUMMARY_BYTES: usize = 1024;

/// Rows per group, sorted by group.
pub fn counts<'a>(groups: impl Iterator<Item = &'a str>) -> BTreeMap<String, usize> {
    let mut out = BTreeMap::new();
    for g in groups {
        *out.entry(g.to_string()).or_insert(0) += 1;
    }
    out
}

fn unknown_group(what: &str, group: &str, groups: &BTreeMap<String, usize>) -> Errors {
    let names: Vec<&str> = groups.keys().map(String::as_str).collect();
    Diagnostic::error(codes::NOT_FOUND, format!("no {what} group named `{group}`"))
        .fix(format!("groups: {}", names.join(", ")))
        .into()
}

// ------------------------------------------------------------------------- project_schema

/// One registered type as the listing sees it.
pub struct TypeRow<'a> {
    pub name: &'a str,
    pub kind: Kind,
    /// The module that registers it: the crate of its Rust path without `sproutyard_`.
    pub group: &'a str,
}

/// The group of a type from its Rust path: `engine_physics::Collider` is `physics`, a
/// game's `my_game::parts::Hull` is `my_game`.
pub fn type_group(type_path: &str) -> &str {
    let krate = type_path.split("::").next().unwrap_or(type_path);
    // Crates carry the brand-neutral prefix `engine_` (decision 0720), so a rename leaves this alone.
    krate.strip_prefix("engine_").unwrap_or(krate)
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SchemaInput {
    /// JSON Schemas of these types.
    #[serde(default)]
    pub types: Vec<String>,
    /// The whole scene-file schema.
    #[serde(default)]
    pub full: bool,
    /// One group's names.
    #[serde(default)]
    pub group: Option<String>,
    /// Where the page of names starts (`next_offset` of the page before).
    #[serde(default)]
    pub offset: usize,
    /// Names per page.
    pub limit: Option<usize>,
}

#[derive(Serialize, JsonSchema)]
pub struct SchemaOutput {
    pub components: Vec<String>,
    /// Components the game declares in `components.json` (decision 0366).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub game: Vec<String>,
    pub resources: Vec<String>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub groups: BTreeMap<String, usize>,
    pub total: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub next_offset: Option<usize>,
    #[serde(skip_serializing_if = "serde_json::Map::is_empty")]
    pub defs: serde_json::Map<String, Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub schema: Option<Value>,
}

pub(crate) fn schema_op(agent: &mut Agent, input: SchemaInput) -> Result<SchemaOutput, Errors> {
    let registry = agent.registry_for(Path::new(""))?;
    let rows: Vec<TypeRow> = [Kind::Component, Kind::Resource]
        .into_iter()
        .flat_map(|k| registry.of_kind(k))
        .filter(|e| e.name != engine_core::game_data::STORE)
        .map(|e| TypeRow {
            name: e.name,
            kind: e.kind,
            group: type_group(e.type_path),
        })
        .collect();
    let mut out = schema_names(&rows, &input)?;
    // The game's declared components, listed apart (decision 0366).
    out.game = registry.game().iter().map(|d| d.name.clone()).collect();
    if !input.types.is_empty() || input.full {
        let doc = schema::schema(&registry);
        for t in &input.types {
            match doc["$defs"].get(t) {
                Some(d) => {
                    out.defs.insert(t.clone(), d.clone());
                }
                None => {
                    return Err(
                        Diagnostic::error(codes::NOT_FOUND, format!("no type named `{t}`"))
                            .fix("call project_schema without `types` to list the type names")
                            .into(),
                    );
                }
            }
        }
        out.schema = input.full.then_some(doc);
    }
    Ok(out)
}

/// The names part of a `project_schema` answer over `rows` (components first, then
/// resources, each sorted by name). Split out so a test can list twice today's types.
pub fn schema_names(rows: &[TypeRow], input: &SchemaInput) -> Result<SchemaOutput, Errors> {
    let mut out = SchemaOutput {
        components: Vec::new(),
        game: Vec::new(),
        resources: Vec::new(),
        groups: BTreeMap::new(),
        total: 0,
        next_offset: None,
        defs: serde_json::Map::new(),
        schema: None,
    };
    let mut push = |row: &TypeRow| match row.kind {
        Kind::Component => out.components.push(row.name.to_string()),
        Kind::Resource => out.resources.push(row.name.to_string()),
    };
    if !input.types.is_empty() {
        // Names were asked for: list those, not a page of everything.
        for row in rows.iter().filter(|r| input.types.iter().any(|t| t == r.name)) {
            push(row);
        }
        out.total = out.components.len() + out.resources.len();
        return Ok(out);
    }
    let picked: Vec<&TypeRow> = match input.group.as_deref() {
        Some(g) => rows.iter().filter(|r| r.group == g).collect(),
        None => rows.iter().collect(),
    };
    if picked.is_empty()
        && let Some(g) = input.group.as_deref()
    {
        return Err(unknown_group("type", g, &counts(rows.iter().map(|r| r.group))));
    }
    // Measured by name, as the answer shows them.
    let names: Vec<&str> = picked.iter().map(|r| r.name).collect();
    let (kept, next_offset) = crate::page(&names, input.offset, input.limit);
    // `kept` is a prefix of `names` from `offset`, and `picked` lines up with `names`.
    for row in picked.iter().skip(input.offset).take(kept.len()) {
        push(row);
    }
    out.total = picked.len();
    out.next_offset = next_offset;
    if input.group.is_none() && input.offset == 0 {
        out.groups = counts(rows.iter().map(|r| r.group));
    }
    Ok(out)
}

// ------------------------------------------------------------------------- brief op listing

/// One operation in the brief listing.
#[derive(Clone, Serialize, JsonSchema)]
pub struct BriefRow {
    pub name: &'static str,
    pub mutating: bool,
    /// The first sentence of the description.
    pub description: String,
}

/// What `sproutyard ops --brief` prints: without groups, operations per group; with
/// `--tools`, one line per selected operation, paged.
#[derive(Serialize, JsonSchema)]
pub struct Brief {
    /// Operations per group (the prefix before the first `_`), when no group was named.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub groups: BTreeMap<String, usize>,
    /// The selected operations of this page, one line each.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub operations: Vec<BriefRow>,
    /// Operations in the listing, so a cut page is visible.
    pub total: usize,
    /// Pass as `--offset` for the next page; absent on the last page.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub next_offset: Option<usize>,
    /// What to call next.
    pub hint: &'static str,
}

/// The brief operation listing: `tools` empty gives the summary (groups with counts);
/// otherwise the operations `tools` selects (`--tools` syntax: groups, names, `core`,
/// `all`), one line each, a page from `offset`.
pub fn brief(agent: &Agent, tools: &[String], offset: usize) -> Result<Brief, Errors> {
    if tools.is_empty() {
        let groups = counts(agent.operations().map(|o| crate::mcp::group_of(o.name)));
        return Ok(Brief {
            total: groups.values().sum(),
            groups,
            operations: Vec::new(),
            next_offset: None,
            hint: "one group: --tools <group>; one operation: sproutyard op ops_find '{\"name\":\"<op>\"}'",
        });
    }
    let selected = crate::mcp::select_operations(agent, tools)
        .map_err(|e| Errors::from(Diagnostic::error(codes::BAD_INPUT, e)))?;
    let rows: Vec<BriefRow> = agent
        .operations()
        .filter(|o| selected.contains(&o.name))
        .map(|o| BriefRow {
            name: o.name,
            mutating: o.mutating,
            description: crate::budget::summary(o.description),
        })
        .collect();
    let (operations, next_offset) = crate::page(&rows, offset, None);
    Ok(Brief {
        groups: BTreeMap::new(),
        operations,
        total: rows.len(),
        next_offset,
        hint: "next page: --offset <next_offset>; one operation in full: sproutyard op ops_find '{\"name\":\"<op>\"}'",
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::Engine;

    fn size<T: Serialize>(v: &T) -> usize {
        serde_json::to_string(v).unwrap().len()
    }

    #[test]
    fn a_type_is_grouped_by_its_crate() {
        assert_eq!(type_group("engine_physics::Collider"), "physics");
        assert_eq!(type_group("my_game::parts::Hull"), "my_game");
    }

    /// Twice today's types (each with a twin in its own group) keep every answer of
    /// `project_schema` under 2 KB, the summary under 1 KB, and paging reaches every name.
    #[test]
    fn twice_todays_types_keep_their_limits() {
        let engine = Engine::standard();
        let today: Vec<(String, Kind, String)> = engine
            .registry()
            .entries()
            .map(|e| (e.name.to_string(), e.kind, type_group(e.type_path).to_string()))
            .collect();
        let mut owned = today.clone();
        owned.extend(today.iter().map(|(n, k, g)| (format!("{n}Twin"), *k, g.clone())));
        let rows: Vec<TypeRow> = owned
            .iter()
            .map(|(n, k, g)| TypeRow {
                name: n,
                kind: *k,
                group: g,
            })
            .collect();
        let input = |group: Option<&str>, offset| SchemaInput {
            types: Vec::new(),
            full: false,
            group: group.map(str::to_string),
            offset,
            limit: None,
        };
        let first = schema_names(&rows, &input(None, 0)).unwrap();
        assert!(
            size(&first.groups) <= SUMMARY_BYTES,
            "summary {}",
            size(&first.groups)
        );
        assert_eq!(first.total, rows.len());
        let mut seen = 0;
        let mut offset = Some(0);
        while let Some(o) = offset {
            let p = schema_names(&rows, &input(None, o)).unwrap();
            assert!(size(&p) <= 2048, "page at {o}: {} bytes", size(&p));
            seen += p.components.len() + p.resources.len();
            offset = p.next_offset;
        }
        assert_eq!(seen, rows.len(), "paging reaches every name");
        for g in first.groups.keys() {
            let p = schema_names(&rows, &input(Some(g), 0)).unwrap();
            assert!(size(&p) <= 2048, "group {g}: {} bytes", size(&p));
        }
        let err = schema_names(&rows, &input(Some("nope"), 0)).err().unwrap();
        assert_eq!(err.0[0].code, codes::NOT_FOUND);
    }
}
