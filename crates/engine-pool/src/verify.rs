//! Checks a whole pool without changing it: every record readable and CC0 with proof, every
//! listed file present with its hash, no unlisted files, no declarations or provenance records
//! left in an asset, online assets from a known library's domain, and `index.json` current.
//! The assets repository's CI runs this through the `pool_verify` operation.

use crate::admit::{
    LicenseText, classify_license_text, is_dedication_file_name, is_license_file_name, is_note_file_name,
};
use crate::{ASSET_FORMAT, Origin, POOL_FORMAT, Pool, PoolAsset, sha256_hex, sources, valid_id};
use schemars::JsonSchema;
use serde::Serialize;
use std::collections::BTreeSet;
use std::path::Path;

/// One thing wrong with the pool.
#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct Problem {
    /// The asset id (folder name), or empty for the pool as a whole.
    pub asset: String,
    /// A short code: `pool_json`, `record`, `license`, `file_missing`, `file_changed`,
    /// `file_unlisted`, `declaration`, `main`, `origin`, `index`.
    pub code: String,
    pub message: String,
}

/// What `verify` found.
#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct VerifyReport {
    pub assets: usize,
    pub files: usize,
    pub problems: Vec<Problem>,
}

fn problem(out: &mut Vec<Problem>, asset: &str, code: &str, message: String) {
    out.push(Problem {
        asset: asset.into(),
        code: code.into(),
        message,
    });
}

fn walk(dir: &Path, prefix: &str, out: &mut Vec<String>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for e in entries.flatten() {
        let name = e.file_name().to_string_lossy().to_string();
        let rel = if prefix.is_empty() {
            name
        } else {
            format!("{prefix}/{name}")
        };
        match std::fs::symlink_metadata(e.path()) {
            Ok(m) if m.is_dir() => walk(&e.path(), &rel, out),
            Ok(_) => out.push(rel),
            Err(_) => {}
        }
    }
}

/// A relative path with `/` separators and no empty, `.` or `..` part: it stays inside the
/// asset folder.
fn clean_relative(path: &str) -> bool {
    !path.is_empty()
        && !path.contains('\\')
        && !path.contains(':')
        && path.split('/').all(|p| !p.is_empty() && p != "." && p != "..")
}

fn check_asset(dir: &Path, folder: &str, out: &mut Vec<Problem>) -> usize {
    let rec: PoolAsset = match std::fs::read(dir.join("asset.json"))
        .map_err(|e| e.to_string())
        .and_then(|b| serde_json::from_slice(&b).map_err(|e| e.to_string()))
    {
        Ok(r) => r,
        Err(e) => {
            problem(
                out,
                folder,
                "record",
                format!("asset.json is missing or unreadable: {e}"),
            );
            return 0;
        }
    };
    if rec.format != ASSET_FORMAT {
        problem(
            out,
            folder,
            "record",
            format!("format is `{}`, expected `{ASSET_FORMAT}`", rec.format),
        );
    }
    if rec.id != folder || !valid_id(&rec.id) {
        problem(
            out,
            folder,
            "record",
            format!("id `{}` does not match its folder or is not a valid id", rec.id),
        );
    }
    if rec.license.spdx != "CC0-1.0" {
        problem(
            out,
            folder,
            "license",
            format!("license is `{}`, only CC0-1.0 is allowed", rec.license.spdx),
        );
    }
    if rec.license.proof.is_empty() {
        problem(out, folder, "license", "no proof that the asset is CC0".into());
    }
    // The same rules as admission (`admit::add`): records here may be written by hand.
    let mut cc0_license_file = false;
    let mut listed = BTreeSet::new();
    for f in &rec.files {
        listed.insert(f.path.clone());
        if !clean_relative(&f.path) {
            problem(
                out,
                folder,
                "record",
                format!("`{}` is not a plain path inside the asset folder", f.path),
            );
            continue;
        }
        match std::fs::read(dir.join(&f.path)) {
            Err(_) => problem(
                out,
                folder,
                "file_missing",
                format!("`{}` is listed but missing", f.path),
            ),
            Ok(bytes) => {
                if sha256_hex(&bytes) != f.sha256 || bytes.len() as u64 != f.bytes {
                    problem(
                        out,
                        folder,
                        "file_changed",
                        format!("`{}` does not match its recorded hash", f.path),
                    );
                }
                let licence = is_license_file_name(&f.path);
                if licence || is_note_file_name(&f.path) {
                    match classify_license_text(&String::from_utf8_lossy(&bytes)) {
                        LicenseText::Cc0 => cc0_license_file |= licence,
                        LicenseText::Other(m) => problem(
                            out,
                            folder,
                            "license",
                            format!("`{}` names a license other than CC0: {}", f.path, m.join(", ")),
                        ),
                        LicenseText::Unclear if licence => problem(
                            out,
                            folder,
                            "license",
                            format!(
                                "`{}` is a license file that does not say CC0 or public domain",
                                f.path
                            ),
                        ),
                        LicenseText::Unclear => {}
                    }
                }
            }
        }
    }
    match rec.source.origin {
        Origin::Made => {
            if rec.source.method.as_deref().is_none_or(|m| m.trim().is_empty()) {
                problem(out, folder, "origin", "a made asset needs `source.method`".into());
            }
            if rec.source.library.is_some() || rec.source.page.is_some() {
                problem(
                    out,
                    folder,
                    "origin",
                    "a made asset has no library or page".into(),
                );
            }
        }
        Origin::Online => match rec.source.library.as_deref().and_then(sources::library) {
            None => problem(
                out,
                folder,
                "origin",
                "an online asset needs a known CC0 library".into(),
            ),
            Some(lib) => {
                if rec.source.page.is_none() {
                    problem(
                        out,
                        folder,
                        "origin",
                        format!("an online asset needs its page on {}", lib.name),
                    );
                }
                for url in rec.source.downloads.iter().chain(rec.source.page.iter()) {
                    if !lib.owns(url) {
                        problem(
                            out,
                            folder,
                            "origin",
                            format!("`{url}` is not on {}'s domains", lib.name),
                        );
                    }
                }
                if lib.needs_license_file && !cc0_license_file {
                    problem(
                        out,
                        folder,
                        "license",
                        format!("{} assets must carry the library's CC0 license file", lib.name),
                    );
                }
            }
        },
    }
    if let Some(main) = &rec.main
        && !listed.contains(main)
    {
        problem(
            out,
            folder,
            "main",
            format!("main file `{main}` is not one of the asset's files"),
        );
    }
    let mut on_disk = Vec::new();
    walk(dir, "", &mut on_disk);
    on_disk.sort();
    for rel in &on_disk {
        let name = rel.rsplit('/').next().unwrap_or(rel);
        let lower = name.to_ascii_lowercase();
        if engine_import::is_declaration_file_name(name) {
            problem(
                out,
                folder,
                "declaration",
                format!("`{rel}` is an owned-asset license declaration"),
            );
        } else if lower.ends_with(".provenance.json") {
            problem(
                out,
                folder,
                "declaration",
                format!("`{rel}` is a generated asset's provenance record"),
            );
        } else if is_dedication_file_name(name) && !listed.contains(rel) {
            problem(
                out,
                folder,
                "declaration",
                format!("`{rel}` is a dedication left beside the files"),
            );
        } else if rel != "asset.json" && !listed.contains(rel) {
            let hint = if is_license_file_name(rel) {
                " (license files must be listed too)"
            } else {
                ""
            };
            problem(
                out,
                folder,
                "file_unlisted",
                format!("`{rel}` is not listed in asset.json{hint}"),
            );
        }
    }
    rec.files.len()
}

/// Checks the pool at `pool`. Never writes.
pub fn verify(pool: &Pool) -> VerifyReport {
    let mut problems = Vec::new();
    let root = pool.root();
    match std::fs::read(root.join("pool.json"))
        .ok()
        .and_then(|b| serde_json::from_slice::<serde_json::Value>(&b).ok())
    {
        Some(v) if v["format"] == POOL_FORMAT => {}
        _ => problem(
            &mut problems,
            "",
            "pool_json",
            format!("pool.json is missing or not `{POOL_FORMAT}`"),
        ),
    }
    let mut folders: Vec<String> = std::fs::read_dir(root.join("assets"))
        .map(|d| {
            d.flatten()
                .filter(|e| e.path().is_dir())
                .map(|e| e.file_name().to_string_lossy().to_string())
                .collect()
        })
        .unwrap_or_default();
    folders.sort();
    let mut files = 0;
    for f in &folders {
        files += check_asset(&root.join("assets").join(f), f, &mut problems);
    }
    let expected = pool.index_text();
    match std::fs::read_to_string(root.join("index.json")) {
        Ok(t) if t == expected => {}
        Ok(_) => problem(
            &mut problems,
            "",
            "index",
            "index.json is out of date: run pool_index".into(),
        ),
        Err(_) => problem(
            &mut problems,
            "",
            "index",
            "index.json is missing: run pool_index".into(),
        ),
    }
    VerifyReport {
        assets: folders.len(),
        files,
        problems,
    }
}
