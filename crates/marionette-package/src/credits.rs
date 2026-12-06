//! The credits of a package (decision 0621): every asset file it holds, named with the licence
//! record that says where the file came from, plus the engine, its fonts and its Rust crates.
//! A package with an asset that no record covers is refused, with the asset's path.
//!
//! Records, in the order they are tried for an asset at `<dir>/<stem>.<ext>`:
//!
//! | Record | Where | Written by |
//! | --- | --- | --- |
//! | `marionette.generated_asset/1` | `<dir>/<stem>.provenance.json`, `file` = the asset | `generate_run` |
//! | `marionette.pool_asset/1` | `asset.json` in the asset's folder or a folder above, listing the file | `pool_fetch` |
//! | `marionette.owned_asset/1` | `record.json` in the asset's folder or a folder above, listing the file | `prefab_instantiate` |
//! | `marionette.license_declaration/1` | any `*.license.json` among the game's files, covering the file | a person only |
//!
//! A declaration's `covers` are prefixes relative to the declaration's own folder (empty: all
//! of that folder); the longest match wins, as in the owned-library importer.

use crate::{Errors, codes, io};
use marionette_core::Diagnostic;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::path::Path;

/// File extensions that make a packaged file an asset that needs a licence record: images,
/// models (and glTF buffers), sounds and fonts. Scenes, scripts, shaders and other text are
/// the game's own work.
pub const ASSET_EXTENSIONS: &[&str] = &[
    "png", "jpg", "jpeg", "webp", "ktx2", "dds", "hdr", "exr", "tga", "bmp", "glb", "gltf", "bin", "fbx",
    "obj", "wav", "ogg", "mp3", "flac", "opus", "ttf", "otf",
];

/// The credits file written into the package root, for people.
pub const CREDITS_TXT: &str = "CREDITS.txt";
/// The same credits as data (format `marionette.credits/1`), for a credits screen.
pub const CREDITS_JSON: &str = "credits.json";

/// Which kind of record covers an asset.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Source {
    /// From the CC0 pool (`asset.json`).
    Pool,
    /// Made by a provider (`<stem>.provenance.json`).
    Generated,
    /// Imported from the owned library (`record.json`).
    Owned,
    /// Covered by a person's declaration (`*.license.json`).
    Declared,
}

/// One credited asset.
#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct Credit {
    /// Path in the package (relative to the game folder).
    pub path: String,
    pub source: Source,
    /// Who made it or where it is from, in words.
    pub by: String,
    /// Licence name (`CC0-1.0`, the declared licence, or the provider's terms).
    pub license: String,
    /// The record that says so, relative to the game folder.
    pub record: String,
}

/// Every asset file of a game, credited or not.
#[derive(Debug, Clone, Default, Serialize, JsonSchema)]
pub struct Credits {
    pub assets: Vec<Credit>,
    /// Asset files no record covers, as `path: why`.
    pub missing: Vec<String>,
}

impl Credits {
    /// Refuses the package when an asset has no record: one error per asset, each naming it.
    pub fn check(&self) -> Result<(), Errors> {
        if self.missing.is_empty() {
            return Ok(());
        }
        Err(Errors(
            self.missing
                .iter()
                .map(|m| {
                    let path = m.split_once(": ").map_or(m.as_str(), |(p, _)| p);
                    Diagnostic::error(codes::NO_LICENSE_RECORD, format!("no license record for {m}"))
                        .file(path.to_string())
                        .fix(
                            "bring it with its record (pool_fetch for pool assets, generate_run for \
                             generated ones, prefab_instantiate for owned ones), have a person write a \
                             *.license.json declaration covering it, or leave it out with package.exclude",
                        )
                })
                .collect(),
        ))
    }
}

/// A file with a `files` list (pool and owned records).
#[derive(Deserialize)]
struct Listed {
    #[serde(default)]
    path: String,
}

/// The fields of the four record formats the credits read; unknown fields are ignored so a
/// newer record still credits.
#[derive(Deserialize)]
struct Record {
    #[serde(default)]
    format: String,
    #[serde(default)]
    name: String,
    #[serde(default)]
    file: Option<String>,
    #[serde(default)]
    files: Vec<Listed>,
    #[serde(default)]
    source: serde_json::Value,
    #[serde(default)]
    license: serde_json::Value,
    // Declaration fields.
    #[serde(default)]
    store: String,
    #[serde(default)]
    product: String,
    #[serde(default)]
    license_type: String,
    #[serde(default)]
    other_engines_allowed: String,
    #[serde(default)]
    publisher: Option<String>,
    #[serde(default)]
    covers: Vec<String>,
}

const GENERATED: &str = "marionette.generated_asset/1";
const POOL: &str = "marionette.pool_asset/1";
const OWNED: &str = "marionette.owned_asset/1";
const DECLARATION: &str = "marionette.license_declaration/1";

/// Whether a packaged file is an asset that needs a record.
pub fn is_asset(path: &str) -> bool {
    path.rsplit_once('.')
        .is_some_and(|(_, ext)| ASSET_EXTENSIONS.contains(&ext.to_ascii_lowercase().as_str()))
}

fn read_record(path: &Path) -> Option<Record> {
    let bytes = std::fs::read(path).ok()?;
    serde_json::from_slice(&bytes).ok()
}

/// `folder/name`, or `name` at the top.
fn join(folder: &str, name: &str) -> String {
    if folder.is_empty() {
        name.to_string()
    } else {
        format!("{folder}/{name}")
    }
}

/// `"Product" by publisher, from store` or `"Product" from store`.
fn declared_by(product: &str, store: &str, publisher: Option<&str>) -> String {
    match publisher {
        Some(p) if !p.is_empty() => format!("\"{product}\" by {p}, from {store}"),
        _ => format!("\"{product}\" from {store}"),
    }
}

/// Reads the credits of the game in `dir` whose packaged files are `files` (relative, `/`).
pub fn collect(dir: &Path, files: &[String]) -> Credits {
    // Folder records read once each; `None` caches "no usable record here". The map owns the
    // parsed records and lends them out per asset.
    let mut folders: BTreeMap<String, Option<Record>> = BTreeMap::new();
    // Declarations: (folder of the declaration, its path, the record).
    let declarations: Vec<(String, &str, Record)> = files
        .iter()
        .filter(|f| f.ends_with(".license.json"))
        .filter_map(|f| {
            let r = read_record(&dir.join(f)).filter(|r| r.format == DECLARATION)?;
            let folder = f.rsplit_once('/').map_or("", |(d, _)| d).to_string();
            Some((folder, f.as_str(), r))
        })
        .collect();
    let mut out = Credits::default();
    for path in files.iter().filter(|f| is_asset(f)) {
        let (folder, name) = path.rsplit_once('/').unwrap_or(("", path.as_str()));
        let stem = name.rsplit_once('.').map_or(name, |(s, _)| s);

        // 1. Generated: the provenance file beside it.
        let prov = join(folder, &format!("{stem}.provenance.json"));
        if let Some(r) = read_record(&dir.join(&prov))
            .filter(|r| r.format == GENERATED && r.file.as_deref().is_none_or(|f| f == name))
        {
            let provider = r.source["provider"].as_str().unwrap_or("a provider");
            let by = match r.source["model"].as_str() {
                Some(m) => format!("made with {provider} (model {m})"),
                None => format!("made with {provider}"),
            };
            out.assets.push(Credit {
                path: path.clone(),
                source: Source::Generated,
                by,
                license: format!("generated: {provider}'s terms apply"),
                record: prov,
            });
            continue;
        }

        // 2 and 3. A pool or owned record in this folder or one above that lists the file.
        let mut found = None;
        let mut at = folder;
        loop {
            for record_name in ["asset.json", "record.json"] {
                let rec_path = join(at, record_name);
                if !folders.contains_key(&rec_path) {
                    let r =
                        read_record(&dir.join(&rec_path)).filter(|r| r.format == POOL || r.format == OWNED);
                    folders.insert(rec_path.clone(), r);
                }
                let Some(Some(r)) = folders.get(&rec_path) else {
                    continue;
                };
                let inner = if at.is_empty() {
                    path.as_str()
                } else {
                    &path[at.len() + 1..]
                };
                if r.files.iter().any(|f| f.path == inner) {
                    found = Some(credit_from_folder(path, &rec_path, r));
                    break;
                }
            }
            if found.is_some() || at.is_empty() {
                break;
            }
            at = at.rsplit_once('/').map_or("", |(d, _)| d);
        }
        if let Some(c) = found {
            out.assets.push(c);
            continue;
        }

        // 4. The most specific declaration that covers it.
        let mut best: Option<(usize, &str, &Record)> = None;
        for (dfolder, dpath, r) in &declarations {
            let rel = if dfolder.is_empty() {
                Some(path.as_str())
            } else {
                path.strip_prefix(dfolder.as_str())
                    .and_then(|rest| rest.strip_prefix('/'))
            };
            let Some(rel) = rel else { continue };
            let score = if r.covers.is_empty() {
                Some(dfolder.len())
            } else {
                r.covers
                    .iter()
                    .map(|c| c.trim_start_matches("./"))
                    .filter(|c| rel.starts_with(c))
                    .map(|c| dfolder.len() + 1 + c.len())
                    .max()
            };
            if let Some(s) = score
                && best.is_none_or(|(b, _, _)| s > b)
            {
                best = Some((s, dpath, r));
            }
        }
        match best {
            Some((_, dpath, r)) if r.other_engines_allowed == "yes" => out.assets.push(Credit {
                path: path.clone(),
                source: Source::Declared,
                by: declared_by(&r.product, &r.store, r.publisher.as_deref()),
                license: r.license_type.clone(),
                record: dpath.to_string(),
            }),
            Some((_, dpath, _)) => out
                .missing
                .push(format!("{path}: {dpath} does not allow use in other engines")),
            None => out.missing.push(format!(
                "{path}: no {stem}.provenance.json, no asset.json or record.json listing it, no *.license.json covering it"
            )),
        }
    }
    out
}

fn credit_from_folder(path: &str, rec_path: &str, r: &Record) -> Credit {
    let (source, by, license) = if r.format == POOL {
        let field = |k: &str| r.source[k].as_str();
        let mut by = format!("\"{}\"", r.name);
        if let Some(a) = field("author") {
            let _ = write!(by, " by {a}");
        }
        match (field("library"), field("page")) {
            (Some(l), Some(p)) => {
                let _ = write!(by, ", from {l} ({p})");
            }
            (Some(l), None) => {
                let _ = write!(by, ", from {l}");
            }
            _ => {}
        }
        (Source::Pool, by, "CC0-1.0".to_string())
    } else {
        let field = |k: &str| r.license[k].as_str().unwrap_or("");
        let by = format!(
            "{} (\"{}\")",
            declared_by(field("product"), field("store"), r.license["publisher"].as_str()),
            r.name
        );
        (Source::Owned, by, field("license_type").to_string())
    };
    Credit {
        path: path.to_string(),
        source,
        by,
        license,
        record: rec_path.to_string(),
    }
}

/// Writes [`CREDITS_TXT`] and [`CREDITS_JSON`] into the package folder `dir`. `crates` is the
/// number of third-party Rust crates in `licenses/THIRD-PARTY.txt`; the embedded fonts are
/// named when their licence was copied into `licenses/`.
pub fn write(credits: &Credits, title: &str, crates: usize, dir: &Path) -> Result<(), Errors> {
    let fonts = dir.join("licenses").join("fonts-LICENSE.txt").is_file();
    let mut t = format!(
        "Credits for {title}\n\n{title} is made with the Marionette engine (MIT OR Apache-2.0), \
         licenses in licenses/.\n"
    );
    let sections = [
        (
            Source::Pool,
            "Assets from the Marionette CC0 pool (public domain under CC0-1.0; credit given as a courtesy)",
        ),
        (
            Source::Generated,
            "Generated assets (the provider's terms of service apply)",
        ),
        (Source::Owned, "Assets used under a license (owned library)"),
        (Source::Declared, "Assets used under a license"),
    ];
    for (source, heading) in sections {
        let mut rows = credits.assets.iter().filter(|c| c.source == source).peekable();
        if rows.peek().is_none() {
            continue;
        }
        let _ = writeln!(t, "\n{heading}:");
        for c in rows {
            if source == Source::Owned || source == Source::Declared {
                let _ = writeln!(t, "- {}: {}, license: {}", c.path, c.by, c.license);
            } else {
                let _ = writeln!(t, "- {}: {}", c.path, c.by);
            }
        }
    }
    if fonts {
        t.push_str(
            "\nFonts: builtin:sans (a subset of Inter) and builtin:mono (a subset of JetBrains Mono), \
             OFL-1.1, licenses/fonts-LICENSE.txt.\n",
        );
    }
    let _ = writeln!(
        t,
        "\nSoftware: {crates} third-party Rust crates, each with its license in licenses/THIRD-PARTY.txt."
    );
    let path = dir.join(CREDITS_TXT);
    std::fs::write(&path, t).map_err(|e| io(&path, e))?;
    let data = json!({
        "format": "marionette.credits/1",
        "title": title,
        "engine": {"name": "Marionette", "license": "MIT OR Apache-2.0"},
        "fonts": fonts,
        "rust_crates": crates,
        "assets": credits.assets,
    });
    let text = serde_json::to_string_pretty(&data).unwrap_or_default() + "\n";
    let path = dir.join(CREDITS_JSON);
    std::fs::write(&path, text).map_err(|e| io(&path, e))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn put(dir: &Path, rel: &str, text: &str) {
        let p = dir.join(rel);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, text).unwrap();
    }

    /// Each of the four records credits its asset; a planted asset is missing with its path.
    #[test]
    fn every_record_kind_credits_and_a_bare_asset_is_refused() {
        let tmp = marionette_host::temp_dir("credits").unwrap();
        let d = tmp.path();
        put(d, "assets/generated/hero.glb", "x");
        put(
            d,
            "assets/generated/hero.provenance.json",
            r#"{"format":"marionette.generated_asset/1","file":"hero.glb","source":{"provider":"tripo","model":"default"}}"#,
        );
        put(d, "assets/pool/blip/sound.wav", "x");
        put(
            d,
            "assets/pool/blip/asset.json",
            r#"{"format":"marionette.pool_asset/1","name":"Blip","source":{"origin":"made","author":"Marionette Contributors"},"files":[{"path":"sound.wav"}]}"#,
        );
        put(d, "scenes/library/gem-1/model.glb", "x");
        put(
            d,
            "scenes/library/gem-1/record.json",
            r#"{"format":"marionette.owned_asset/1","name":"Gem","license":{"store":"A Store","product":"Gem Pack","license_type":"Standard"},"files":[{"path":"model.glb"}]}"#,
        );
        put(d, "assets/bought/rock.png", "x");
        put(d, "assets/bought/deep/no.png", "x");
        put(
            d,
            "assets/rocks.license.json",
            r#"{"format":"marionette.license_declaration/1","store":"B Store","product":"Rocks","license_type":"Royalty free","other_engines_allowed":"yes","covers":["bought/"]}"#,
        );
        put(
            d,
            "assets/bought/deep/locked.license.json",
            r#"{"format":"marionette.license_declaration/1","store":"C","product":"Locked","license_type":"X","other_engines_allowed":"no"}"#,
        );
        put(d, "assets/planted.png", "x");
        let files: Vec<String> = [
            "assets/bought/deep/locked.license.json",
            "assets/bought/deep/no.png",
            "assets/bought/rock.png",
            "assets/generated/hero.glb",
            "assets/generated/hero.provenance.json",
            "assets/planted.png",
            "assets/pool/blip/asset.json",
            "assets/pool/blip/sound.wav",
            "assets/rocks.license.json",
            "scenes/library/gem-1/model.glb",
            "scenes/library/gem-1/record.json",
            "scenes/main.scene.json",
        ]
        .map(String::from)
        .to_vec();
        let c = collect(d, &files);
        let by: BTreeMap<&str, (Source, &str)> = c
            .assets
            .iter()
            .map(|a| (a.path.as_str(), (a.source, a.license.as_str())))
            .collect();
        assert_eq!(by["assets/generated/hero.glb"].0, Source::Generated);
        assert_eq!(by["assets/pool/blip/sound.wav"], (Source::Pool, "CC0-1.0"));
        assert_eq!(by["scenes/library/gem-1/model.glb"], (Source::Owned, "Standard"));
        assert_eq!(by["assets/bought/rock.png"], (Source::Declared, "Royalty free"));
        assert_eq!(c.assets.len(), 4, "{:?}", c.assets);
        assert_eq!(c.missing.len(), 2, "{:?}", c.missing);
        assert!(c.missing[0].starts_with("assets/bought/deep/no.png: "));
        assert!(c.missing[0].contains("other engines"));
        assert!(c.missing[1].starts_with("assets/planted.png: "));
        let e = c.check().unwrap_err();
        assert_eq!(e.0.len(), 2);
        assert_eq!(e.0[1].code, codes::NO_LICENSE_RECORD);
        assert_eq!(e.0[1].file.as_deref(), Some("assets/planted.png"));

        let out = d.join("pkg");
        std::fs::create_dir_all(&out).unwrap();
        write(&c, "Test Game", 3, &out).unwrap();
        let txt = std::fs::read_to_string(out.join(CREDITS_TXT)).unwrap();
        assert!(txt.contains("- assets/pool/blip/sound.wav: \"Blip\" by Marionette Contributors"));
        assert!(txt.contains("- assets/generated/hero.glb: made with tripo (model default)"));
        assert!(txt.contains("\"Gem Pack\" from A Store (\"Gem\"), license: Standard"));
        assert!(txt.contains("3 third-party Rust crates"));
        let v: serde_json::Value =
            serde_json::from_slice(&std::fs::read(out.join(CREDITS_JSON)).unwrap()).unwrap();
        assert_eq!(v["assets"].as_array().unwrap().len(), 4);
    }

    #[test]
    fn only_media_files_are_assets() {
        assert!(is_asset("a/b.PNG") && is_asset("x.glb") && is_asset("f.ttf"));
        assert!(!is_asset("scenes/main.scene.json") && !is_asset("s.ts") && !is_asset("openxr_loader.dll"));
    }
}
