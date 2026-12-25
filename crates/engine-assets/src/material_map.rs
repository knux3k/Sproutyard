//! Material maps (AST-20, decision 0795): one data file says how a model's materials draw,
//! by name, for every model that uses it.
//!
//! A map is a `.materials.json` file of entries and names. An entry is either the engine's
//! own lit material (colour, metallic, roughness) or a game shader with its numbers and
//! images (as `ShaderMaterial` takes them). `names` points a material name at an entry; a
//! name that is also an entry's id needs no line there. A material whose name the map lacks
//! keeps its own look.
//!
//! A scene asks for a map with the `MaterialMap` component; the model asset string then
//! carries it after [`MARK`] (`house.step?map=town.materials.json`), so every cache keyed by
//! the asset (the renderer's, bounds) holds the mapped model apart from the plain one. Loading
//! such an asset applies the map ([`apply`]): parts whose materials share an entry become one
//! part, so the renderer draws one call per entry, not one per part. Each part's own colour
//! goes into its vertex colours where the entry gives none, so parts that share an entry
//! still show their colours.
//!
//! Ownership, for readers from C: [`MaterialMap`] owns its entries (a `Vec`, sorted by id)
//! and a name table (`BTreeMap` from name to entry index); [`apply`] takes the model by value
//! and gives back a new one, moving meshes rather than copying where it can.

use crate::{MaterialData, ModelData, Part};
use glam::Mat4;
use serde::Deserialize;
use std::collections::BTreeMap;
use std::path::Path;

/// The file name suffix of a material map.
pub const SUFFIX: &str = ".materials.json";
/// What joins a model asset and its map in an asset string. `?` is never part of a file name
/// on Windows, so it cannot be mistaken for one. `engine_core::reload` spells the same mark.
pub const MARK: &str = "?map=";
/// Largest map read; a bigger file is an error, not a load.
pub const MAX_BYTES: u64 = 256 * 1024;
/// Most numbers a game shader entry passes (as `ShaderMaterial`).
pub const MAX_PARAMS: usize = 16;
/// Most images a game shader entry binds (as `ShaderMaterial`).
pub const MAX_TEXTURES: usize = 4;

/// The stable codes a map is refused under, each with the file and, where there is one, the
/// entry it is about.
pub mod codes {
    /// The file cannot be read, or is larger than `MAX_BYTES`.
    pub const READ: &str = "material_map.read";
    /// Not JSON of the map's shape: a field the format lacks, a wrong type.
    pub const FORMAT: &str = "material_map.format";
    /// A name points at an entry the file lacks.
    pub const NO_ENTRY: &str = "material_map.no_entry";
    /// A number out of range, too many numbers or images, numbers or images without a shader,
    /// or an empty shader name.
    pub const BAD_VALUE: &str = "material_map.bad_value";
}

/// Every code, for the docs and their test.
pub const CODES: &[&str] = &[codes::READ, codes::FORMAT, codes::NO_ENTRY, codes::BAD_VALUE];

/// Why a map was refused.
#[derive(Debug, Clone, PartialEq)]
pub struct MapError {
    /// One of [`codes`].
    pub code: &'static str,
    /// The map file, as the scene names it.
    pub file: String,
    /// The entry (or name) it is about, when there is one.
    pub entry: Option<String>,
    pub message: String,
}

impl std::fmt::Display for MapError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match &self.entry {
            Some(e) => write!(f, "{}: {}: `{e}`: {}", self.code, self.file, self.message),
            None => write!(f, "{}: {}: {}", self.code, self.file, self.message),
        }
    }
}

/// A game shader and what it is given, as `ShaderMaterial` holds them. Paths are relative to
/// the scene (a map's own relative paths are turned into those when it is read).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct ShaderLook {
    pub shader: String,
    pub params: Vec<f32>,
    pub textures: Vec<String>,
}

/// One way to draw: the engine's lit material, or a game shader starting from it. A value
/// left out keeps the part's own.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Entry {
    /// The entry's id in the file.
    pub id: String,
    /// Linear RGBA.
    pub base_color: Option<[f32; 4]>,
    pub metallic: Option<f32>,
    pub roughness: Option<f32>,
    pub shader: Option<ShaderLook>,
}

/// A read and checked map.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct MaterialMap {
    /// The file, as the scene names it.
    pub file: String,
    /// Sorted by id.
    pub entries: Vec<Entry>,
    /// Material name to index into `entries`, from the file's `names`.
    names: BTreeMap<String, usize>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawMap {
    #[serde(default)]
    entries: BTreeMap<String, RawEntry>,
    #[serde(default)]
    names: BTreeMap<String, String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawEntry {
    base_color: Option<[f32; 4]>,
    metallic: Option<f32>,
    roughness: Option<f32>,
    shader: Option<String>,
    #[serde(default)]
    params: Vec<f32>,
    #[serde(default)]
    textures: Vec<String>,
}

/// Splits a model asset into the model and the map after [`MARK`], if any.
pub fn split(asset: &str) -> (&str, Option<&str>) {
    match asset.rsplit_once(MARK) {
        Some((model, map)) => (model, Some(map)),
        None => (asset, None),
    }
}

/// The model asset without its map.
pub fn strip(asset: &str) -> &str {
    split(asset).0
}

/// The asset string that draws `model` with `map`.
pub fn join(model: &str, map: &str) -> String {
    format!("{model}{MARK}{map}")
}

impl MaterialMap {
    /// Reads the map `file` (relative to `base_dir`, the scene's folder) through the game
    /// file layer.
    pub fn load(file: &str, base_dir: &Path) -> Result<Self, MapError> {
        let path = base_dir.join(file);
        let fail = |message: String| MapError {
            code: codes::READ,
            file: file.to_string(),
            entry: None,
            message,
        };
        let bytes = engine_host::files::read(&path).map_err(|e| fail(format!("cannot read it: {e}")))?;
        if bytes.len() as u64 > MAX_BYTES {
            return Err(fail(format!("larger than {MAX_BYTES} bytes")));
        }
        Self::parse(file, &bytes)
    }

    /// Checks the bytes of map `file`. A relative shader file or image becomes relative to
    /// the scene by the map's folder; `game:` and `builtin:` names and stored shader names
    /// stay as they are.
    pub fn parse(file: &str, bytes: &[u8]) -> Result<Self, MapError> {
        let raw: RawMap = serde_json::from_slice(bytes).map_err(|e| MapError {
            code: codes::FORMAT,
            file: file.to_string(),
            entry: None,
            message: e.to_string(),
        })?;
        let folder = match file.replace('\\', "/").rsplit_once('/') {
            Some((dir, _)) => format!("{dir}/"),
            None => String::new(),
        };
        let mut entries = Vec::with_capacity(raw.entries.len());
        for (id, e) in raw.entries {
            let bad = |message: String| MapError {
                code: codes::BAD_VALUE,
                file: file.to_string(),
                entry: Some(id.clone()),
                message,
            };
            check_entry(&e).map_err(bad)?;
            let shader = e.shader.map(|s| ShaderLook {
                shader: beside(&folder, &s, s.ends_with(".wgsl")),
                params: e.params,
                textures: e
                    .textures
                    .iter()
                    .map(|t| beside(&folder, t, !t.contains(':')))
                    .collect(),
            });
            entries.push(Entry {
                id,
                base_color: e.base_color,
                metallic: e.metallic,
                roughness: e.roughness,
                shader,
            });
        }
        let mut names = BTreeMap::new();
        for (name, id) in raw.names {
            let Ok(i) = entries.binary_search_by(|e| e.id.as_str().cmp(&id)) else {
                return Err(MapError {
                    code: codes::NO_ENTRY,
                    file: file.to_string(),
                    entry: Some(name),
                    message: format!("points at entry `{id}`, which the file lacks"),
                });
            };
            names.insert(name, i);
        }
        Ok(Self {
            file: file.to_string(),
            entries,
            names,
        })
    }

    /// The entry material `name` draws with: its line in `names`, else the entry of that id.
    pub fn entry_of(&self, name: &str) -> Option<usize> {
        if name.is_empty() {
            return None;
        }
        self.names
            .get(name)
            .copied()
            .or_else(|| self.entries.binary_search_by(|e| e.id.as_str().cmp(name)).ok())
    }
}

/// `path` relative to the scene when it is relative to the map's `folder` (`relative`).
fn beside(folder: &str, path: &str, relative: bool) -> String {
    if relative && !path.starts_with('/') {
        format!("{folder}{path}")
    } else {
        path.to_string()
    }
}

fn check_entry(e: &RawEntry) -> Result<(), String> {
    if let Some(c) = e.base_color
        && c.iter().any(|v| !v.is_finite() || *v < 0.0)
    {
        return Err("base_color needs four finite numbers of at least 0".to_string());
    }
    for (what, v) in [("metallic", e.metallic), ("roughness", e.roughness)] {
        if v.is_some_and(|v| !(0.0..=1.0).contains(&v)) {
            return Err(format!("{what} must be from 0 to 1"));
        }
    }
    match &e.shader {
        Some(s) if s.trim().is_empty() => Err("shader is empty".to_string()),
        Some(_) if e.params.len() > MAX_PARAMS => Err(format!(
            "{} params; a shader takes at most {MAX_PARAMS}",
            e.params.len()
        )),
        Some(_) if e.textures.len() > MAX_TEXTURES => Err(format!(
            "{} textures; a shader binds at most {MAX_TEXTURES}",
            e.textures.len()
        )),
        Some(_) if e.params.iter().any(|p| !p.is_finite()) => Err("params must be finite".to_string()),
        Some(_) if e.textures.iter().any(|t| t.trim().is_empty()) => Err("a texture is empty".to_string()),
        None if !e.params.is_empty() || !e.textures.is_empty() => {
            Err("params and textures need a shader".to_string())
        }
        _ => Ok(()),
    }
}

/// Which of a model's material names a map covers, and with what.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Coverage {
    /// (material name, entry id), in the model's material order.
    pub covered: Vec<(String, String)>,
    /// Names the map lacks: drawn in their own colour. An unnamed material shows as `""`.
    pub fallback: Vec<String>,
    /// Entries no material of the model uses.
    pub unused: Vec<String>,
}

/// What `map` does to `model`'s materials.
pub fn coverage(model: &ModelData, map: &MaterialMap) -> Coverage {
    let mut out = Coverage::default();
    let mut used = vec![false; map.entries.len()];
    for m in &model.materials {
        match map.entry_of(&m.name) {
            Some(i) => {
                used[i] = true;
                out.covered.push((m.name.clone(), map.entries[i].id.clone()));
            }
            None => out.fallback.push(m.name.clone()),
        }
    }
    out.unused = map
        .entries
        .iter()
        .zip(used)
        .filter(|(_, u)| !u)
        .map(|(e, _)| e.id.clone())
        .collect();
    out
}

/// How one material of the model draws after the map.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Group {
    /// Map entry index.
    Entry(usize),
    /// Map entry index and the part's own material, for a material whose vertex colours are
    /// data (baked wear, decision 0797): they cannot carry a tint, so its parts merge apart.
    EntryOf(usize, usize),
    /// Its own material, unchanged.
    Own(usize),
}

/// `model` drawn with `map`: one part per entry and per material the map lacks (skinned and
/// morphed parts stay apart, given their entry's material). Merged parts are placed by their
/// rest transforms and hang from no node, so an animated pose does not move them.
pub fn apply(mut model: ModelData, map: &MaterialMap) -> ModelData {
    let groups: Vec<Group> = model
        .materials
        .iter()
        .enumerate()
        .map(|(i, m)| match map.entry_of(&m.name) {
            None => Group::Own(i),
            Some(e) if m.vertex_data => Group::EntryOf(e, i),
            Some(e) => Group::Entry(e),
        })
        .collect();
    let group_of = |material: usize| groups.get(material).copied().unwrap_or(Group::Own(material));
    // New materials in order of first use; `slot` maps a group to its index.
    let old = std::mem::take(&mut model.materials);
    let parts = std::mem::take(&mut model.parts);
    let mut slots: BTreeMap<Group, usize> = BTreeMap::new();
    let mut merged: Vec<(Group, Vec<Part>)> = Vec::new();
    let mut apart: Vec<Part> = Vec::new();
    for p in parts {
        let g = group_of(p.material);
        let slot = *slots.entry(g).or_insert_with(|| {
            model.materials.push(material_for(g, p.material, &old, map));
            model.materials.len() - 1
        });
        if p.skin.is_some() || !p.mesh.morph_targets.is_empty() {
            apart.push(Part { material: slot, ..p });
            continue;
        }
        match merged.iter_mut().find(|(k, _)| *k == g) {
            Some((_, list)) => list.push(p),
            None => merged.push((g, vec![p])),
        }
    }
    for (g, list) in merged {
        // Each part's colour rides in its vertices where an entry gives none, so parts of
        // several colours can share one entry and still look their own.
        let tinted = matches!(g, Group::Entry(e) if map.entries[e].base_color.is_none());
        let coloured = tinted || list.iter().any(|p| !p.mesh.colors.is_empty());
        let placing: Vec<crate::piece::Placing> = list
            .iter()
            .map(|p| {
                let tint = if tinted {
                    old.get(p.material).map_or([1.0; 4], |m| m.base_color)
                } else {
                    [1.0; 4]
                };
                (p, p.transform, coloured.then_some(tint))
            })
            .collect();
        let mesh = crate::piece::merge(&placing);
        model.parts.push(Part {
            mesh,
            material: slots.get(&g).copied().unwrap_or(0),
            transform: Mat4::IDENTITY,
            node: None,
            skin: None,
        });
    }
    model.parts.extend(apart);
    model
}

/// The material group `g` draws with; `first` is the first part's own material, which gives
/// what an entry leaves out.
fn material_for(g: Group, first: usize, old: &[MaterialData], map: &MaterialMap) -> MaterialData {
    let own = old.get(first).cloned().unwrap_or_default();
    match g {
        Group::Own(_) => own,
        Group::Entry(e) | Group::EntryOf(e, _) => {
            let entry = &map.entries[e];
            // Parts that merge apart keep their own colour where the entry gives none.
            let fallback = if own.vertex_data { own.base_color } else { [1.0; 4] };
            MaterialData {
                base_color: entry.base_color.unwrap_or(fallback),
                vertex_data: own.vertex_data,
                metallic: entry.metallic.unwrap_or(own.metallic),
                roughness: entry.roughness.unwrap_or(own.roughness),
                name: entry.id.clone(),
                shader: entry.shader.clone(),
                ..MaterialData::default()
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MAP: &str = r#"{
        "entries": {
            "masonry": {"roughness": 0.9},
            "wood": {"shader": "grain.wgsl", "params": [1, 2], "textures": ["oak.png", "builtin:white"]},
            "cloth": {"base_color": [0.2, 0.3, 0.6, 1], "shader": "cloth"}
        },
        "names": {"stone_grey": "masonry", "clay_red": "masonry", "wood_oak": "wood", "felt_blue": "cloth"}
    }"#;

    fn code(text: &str) -> MapError {
        MaterialMap::parse("maps/t.materials.json", text.as_bytes()).unwrap_err()
    }

    #[test]
    fn a_map_reads_and_its_paths_follow_its_folder() {
        let map = MaterialMap::parse("maps/t.materials.json", MAP.as_bytes()).unwrap();
        assert_eq!(map.entries.len(), 3);
        let wood = &map.entries[map.entry_of("wood_oak").unwrap()];
        let look = wood.shader.as_ref().unwrap();
        assert_eq!(look.shader, "maps/grain.wgsl");
        assert_eq!(look.textures, ["maps/oak.png", "builtin:white"]);
        // A stored shader name is not a path.
        let cloth = &map.entries[map.entry_of("cloth").unwrap()];
        assert_eq!(cloth.shader.as_ref().unwrap().shader, "cloth");
        assert_eq!(map.entry_of("felt_blue"), map.entry_of("cloth"));
        assert_eq!(map.entry_of("iron_dark"), None);
        assert_eq!(map.entry_of(""), None);
    }

    #[test]
    fn a_bad_map_is_refused_with_its_code_file_and_entry() {
        let e = code(r#"{"entries": {}, "colours": {}}"#);
        assert_eq!(e.code, codes::FORMAT);
        assert!(
            e.to_string()
                .starts_with("material_map.format: maps/t.materials.json")
        );
        let e = code(r#"{"names": {"wood_oak": "wod"}}"#);
        assert_eq!((e.code, e.entry.as_deref()), (codes::NO_ENTRY, Some("wood_oak")));
        assert!(e.message.contains("`wod`"), "{e}");
        for (text, entry) in [
            (r#"{"entries": {"a": {"roughness": 2}}}"#, "a"),
            (r#"{"entries": {"b": {"base_color": [1, 1, -1, 1]}}}"#, "b"),
            (r#"{"entries": {"c": {"params": [1]}}}"#, "c"),
            (r#"{"entries": {"d": {"shader": " "}}}"#, "d"),
            (
                r#"{"entries": {"e": {"shader": "s", "textures": ["1", "2", "3", "4", "5"]}}}"#,
                "e",
            ),
            (
                r#"{"entries": {"f": {"shader": "s", "params": [1,2,3,4,5,6,7,8,9,10,11,12,13,14,15,16,17]}}}"#,
                "f",
            ),
        ] {
            let e = code(text);
            assert_eq!(
                (e.code, e.entry.as_deref()),
                (codes::BAD_VALUE, Some(entry)),
                "{text}"
            );
        }
        let missing = MaterialMap::load("none.materials.json", Path::new("/no/such/folder")).unwrap_err();
        assert_eq!(missing.code, codes::READ);
    }

    #[test]
    fn asset_strings_carry_the_map_after_the_mark() {
        let a = join("house.step#2_roof", "maps/t.materials.json");
        assert_eq!(a, "house.step#2_roof?map=maps/t.materials.json");
        assert_eq!(split(&a), ("house.step#2_roof", Some("maps/t.materials.json")));
        assert_eq!(strip("house.step"), "house.step");
        assert_eq!(crate::piece::file_of(&a), "house.step");
    }

    /// The made shed has 12 parts of five materials. Mapped, it is one part per entry and
    /// one for the material the map lacks; every vertex is kept, and the parts that share an
    /// entry without a colour keep theirs in their vertices.
    #[test]
    fn a_mapped_model_is_one_part_per_entry() {
        let tmp = engine_host::temp_dir("material-map-test").unwrap();
        let dir = tmp.path();
        std::fs::copy(
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../engine-step/tests/fixtures/shed.step"),
            dir.join("shed.step"),
        )
        .unwrap();
        std::fs::write(dir.join("t.materials.json"), MAP).unwrap();
        let plain = crate::load_model("shed.step", dir).unwrap();
        assert_eq!((plain.parts.len(), plain.materials.len()), (12, 5));
        let mapped = crate::load_model(&join("shed.step", "t.materials.json"), dir).unwrap();
        assert_eq!(mapped.parts.len(), 4, "masonry, wood, cloth and iron_dark");
        let verts = |m: &ModelData| m.parts.iter().map(|p| p.mesh.positions.len()).sum::<usize>();
        let tris = |m: &ModelData| m.parts.iter().map(|p| p.mesh.indices.len()).sum::<usize>();
        assert_eq!((verts(&mapped), tris(&mapped)), (verts(&plain), tris(&plain)));
        let by_name = |name: &str| {
            let i = mapped.materials.iter().position(|m| m.name == name).unwrap();
            mapped.parts.iter().find(|p| p.material == i).unwrap()
        };
        // Stone and clay share `masonry`, which names no colour: each vertex has its part's.
        let masonry = by_name("masonry");
        assert_eq!(masonry.mesh.colors.len(), masonry.mesh.positions.len());
        let grey = plain
            .materials
            .iter()
            .find(|m| m.name == "stone_grey")
            .unwrap()
            .base_color;
        let red = plain
            .materials
            .iter()
            .find(|m| m.name == "clay_red")
            .unwrap()
            .base_color;
        assert!(masonry.mesh.colors.contains(&grey) && masonry.mesh.colors.contains(&red));
        assert_eq!(mapped.materials[masonry.material].roughness, 0.9);
        // `cloth` names its colour and a stored shader.
        let cloth = &mapped.materials[by_name("cloth").material];
        assert_eq!(cloth.base_color, [0.2, 0.3, 0.6, 1.0]);
        assert_eq!(cloth.shader.as_ref().map(|s| s.shader.as_str()), Some("cloth"));
        // `iron_dark` keeps its own material.
        let iron = &mapped.materials[by_name("iron_dark").material];
        assert_eq!(Some(iron), plain.materials.iter().find(|m| m.name == "iron_dark"));
        // Bounds do not move.
        let b = crate::load_bounds(&join("shed.step", "t.materials.json"), dir).unwrap();
        assert_eq!(b, crate::load_bounds("shed.step", dir).unwrap());
        let c = coverage(
            &plain,
            &MaterialMap::parse("t.materials.json", MAP.as_bytes()).unwrap(),
        );
        assert_eq!(c.fallback, ["iron_dark"]);
        assert_eq!(c.covered.len(), 4);
        assert!(c.unused.is_empty());
    }
}
