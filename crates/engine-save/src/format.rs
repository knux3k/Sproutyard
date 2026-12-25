//! The `.msave` file.
//!
//! ```text
//! MARIONETTE-SAVE 1\n
//! {"game":"..","version":3,"tick":..,"label":"..","meta":{..},"sha256":"..",...}\n
//! <scene text><module bytes, in header order>
//! ```
//!
//! The header is one line of JSON, so a slot menu reads only the first line. The body is
//! checked against `sha256`, which catches truncated and damaged files.
//!
//! A save in parts (decision 0623) starts `MARIONETTE-SAVE 2`, and its body ends with the
//! part list (JSON, `part_list_bytes` long), by module: `{"cells": [["3_-2", 1, 812,
//! "<16 hex>"], ...]}`, each entry a key, save version, size and the first 16 hex
//! characters of the part's SHA-256 (about 35 bytes a part). The parts themselves are files in the slot's parts folder
//! ([`crate::store`]); this file is then the save's manifest.

use crate::{SaveFormat, SaveInfo, codes};
use engine_core::module::SCENE_FOLDER;
use engine_core::{Diagnostic, Errors, SimSnapshot};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;

/// First line of every save file.
pub const MAGIC: &str = "MARIONETTE-SAVE";
/// Container version of a save without parts: every save before decision 0623, and every
/// save since whose world splits nothing.
pub const FORMAT: u32 = 1;
/// Container version of a save in parts (decision 0623).
pub const FORMAT_PARTS: u32 = 2;
/// Container version of a save, in parts or not, whose header names the scene folder it was
/// taken in (`scene_folder`, decision 0888); the newest this build reads. Written only when
/// that folder is not the start folder, so other saves keep their bytes. An older file names
/// none and loads in the start folder.
pub const FORMAT_FOLDER: u32 = 3;
/// Largest `meta` as JSON text, in bytes. Keeps headers small for slot menus.
pub const META_MAX: usize = 16 * 1024;
/// Largest header line read when only the header is wanted.
pub const HEADER_MAX: usize = META_MAX + 8 * 1024;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ModuleBytes {
    pub name: String,
    pub bytes: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SaveHeader {
    pub format: u32,
    pub game: String,
    pub version: u32,
    pub tick: u64,
    pub rng: u64,
    pub label: String,
    #[serde(default, skip_serializing_if = "serde_json::Value::is_null")]
    pub meta: serde_json::Value,
    /// Seconds since 1970 when written (wall clock, for slot menus; never read by the game).
    pub saved_unix: u64,
    /// Engine version that wrote it.
    pub engine: String,
    pub scene_bytes: u64,
    pub modules: Vec<ModuleBytes>,
    /// SHA-256 (hex) of the body.
    pub sha256: String,
    /// Parts in the part list (0 for a single-file save).
    #[serde(default, skip_serializing_if = "is_zero")]
    pub parts: u64,
    /// Length of the part list at the end of the body.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub part_list_bytes: u64,
    /// The packs (mods) laid when it was written, `id@version` or `id`, in load order
    /// (decision 0625); absent without mods, so such saves are byte for byte as before.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub packs: Vec<String>,
    /// The scene folder the save was taken in, relative to the start folder
    /// (`engine_core::module::SCENE_FOLDER`); only in format [`FORMAT_FOLDER`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scene_folder: Option<String>,
}

fn is_zero(n: &u64) -> bool {
    *n == 0
}

/// One entry of a save's part list.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PartRef {
    /// The module's part name (`PartFns::name`).
    pub module: String,
    pub key: String,
    /// Save version the part's bytes are in.
    pub version: u32,
    pub bytes: u64,
    /// The first 16 hex characters of the SHA-256 of the part's bytes.
    pub sha256: String,
}

/// The part list as stored: entries `[key, version, bytes, sha256]` by module.
type PartList = BTreeMap<String, Vec<(String, u32, u64, String)>>;

impl PartRef {
    /// The part's file name in the slot's parts folder: module, key, version and the first
    /// 16 hex characters of its SHA-256. A part is never overwritten: other content gets
    /// another name.
    pub fn file_name(&self) -> String {
        format!(
            "{}.{}.{}.{}.part",
            self.module, self.key, self.version, self.sha256
        )
    }
}

/// A part and its bytes (empty until the store reads the part's file).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SavePart {
    pub info: PartRef,
    pub bytes: Vec<u8>,
}

impl SavePart {
    /// A part of `module` written at save `version`.
    pub fn new(module: &str, part: engine_core::parts::Part, version: u32) -> Self {
        Self {
            info: PartRef {
                module: module.to_string(),
                key: part.key,
                version,
                bytes: part.bytes.len() as u64,
                sha256: short_hash(&part.bytes),
            },
            bytes: part.bytes,
        }
    }

    /// Whether `bytes` are what the list says (size and checksum).
    pub fn check(&self) -> bool {
        self.bytes.len() as u64 == self.info.bytes && short_hash(&self.bytes) == self.info.sha256
    }
}

/// 16 hex characters of SHA-256: enough to tell a damaged part, short enough for 10,000.
fn short_hash(bytes: &[u8]) -> String {
    hex(&Sha256::digest(bytes)[..8])
}

/// A whole save: header and body, and for a save in parts the parts.
#[derive(Debug, Clone)]
pub struct SaveFile {
    pub header: SaveHeader,
    /// Scene text, module bytes, then the part list.
    pub body: Vec<u8>,
    /// Sorted by (module, key). Bytes are empty in a file decoded by
    /// [`SaveFile::from_bytes`] until the store reads them.
    pub parts: Vec<SavePart>,
}

fn corrupt(what: impl Into<String>) -> Errors {
    Diagnostic::error(codes::CORRUPT, what.into())
        .fix("load the slot's backup or another slot")
        .into()
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

impl SaveFile {
    pub fn new(
        snap: &SimSnapshot,
        format: &SaveFormat,
        info: SaveInfo,
        saved_unix: u64,
    ) -> Result<Self, Errors> {
        Self::with_parts(snap, format, info, saved_unix, Vec::new())
    }

    /// A save whose large state is in `parts` (decision 0623); with no parts, the same file
    /// as [`SaveFile::new`].
    pub fn with_parts(
        snap: &SimSnapshot,
        format: &SaveFormat,
        info: SaveInfo,
        saved_unix: u64,
        mut parts: Vec<SavePart>,
    ) -> Result<Self, Errors> {
        if !info.meta.is_null() && info.meta.to_string().len() > META_MAX {
            return Err(
                Diagnostic::error(codes::META, format!("save meta is larger than {META_MAX} bytes"))
                    .fix("keep slot-menu data small; game state belongs in components")
                    .into(),
            );
        }
        let mut body =
            Vec::with_capacity(snap.scene.len() + snap.modules.values().map(Vec::len).sum::<usize>());
        body.extend_from_slice(snap.scene.as_bytes());
        let mut modules = Vec::new();
        let mut scene_folder = None;
        for (name, bytes) in &snap.modules {
            // The folder goes in the header, where a slot menu and a migration can read it.
            if *name == SCENE_FOLDER {
                scene_folder = Some(String::from_utf8_lossy(bytes).into_owned());
                continue;
            }
            body.extend_from_slice(bytes);
            modules.push(ModuleBytes {
                name: (*name).to_string(),
                bytes: bytes.len() as u64,
            });
        }
        parts.sort_by(|a, b| (&a.info.module, &a.info.key).cmp(&(&b.info.module, &b.info.key)));
        let mut part_list_bytes = 0;
        if !parts.is_empty() {
            let mut list = PartList::new();
            for p in &parts {
                let i = &p.info;
                // Copies of short names into the list that is written; the parts keep theirs.
                list.entry(i.module.clone()).or_default().push((
                    i.key.clone(),
                    i.version,
                    i.bytes,
                    i.sha256.clone(),
                ));
            }
            let text = serde_json::to_vec(&list)
                .map_err(|e| Diagnostic::error(codes::FORMAT, format!("cannot write the part list: {e}")))?;
            part_list_bytes = text.len() as u64;
            body.extend_from_slice(&text);
        }
        let header = SaveHeader {
            format: match (scene_folder.is_some(), parts.is_empty()) {
                (true, _) => FORMAT_FOLDER,
                (false, true) => FORMAT,
                (false, false) => FORMAT_PARTS,
            },
            // The format stays in the world; the header needs its own copy of the name.
            game: format.game.clone(),
            version: format.version,
            tick: snap.tick,
            rng: snap.rng,
            label: info.label,
            meta: info.meta,
            saved_unix,
            engine: env!("CARGO_PKG_VERSION").to_string(),
            scene_bytes: snap.scene.len() as u64,
            modules,
            sha256: hex(&Sha256::digest(&body)),
            parts: parts.len() as u64,
            part_list_bytes,
            packs: engine_host::packs::packs(),
            scene_folder,
        };
        Ok(Self { header, body, parts })
    }

    pub fn to_bytes(&self) -> Result<Vec<u8>, Errors> {
        let head = serde_json::to_string(&self.header)
            .map_err(|e| Diagnostic::error(crate::codes::FORMAT, format!("cannot write the header: {e}")))?;
        let mut out = Vec::with_capacity(MAGIC.len() + head.len() + self.body.len() + 8);
        out.extend_from_slice(format!("{MAGIC} {}\n", self.header.format).as_bytes());
        out.extend_from_slice(head.as_bytes());
        out.push(b'\n');
        out.extend_from_slice(&self.body);
        Ok(out)
    }

    /// Decodes and checks a whole file.
    pub fn from_bytes(bytes: &[u8]) -> Result<Self, Errors> {
        let (header, start) = parse_header(bytes)?;
        let body = &bytes[start..];
        // Checked sums: a crafted header whose lengths wrap around to the body's length passed
        // this check and the slices below then panicked (decision 0881).
        let state_bytes = header
            .modules
            .iter()
            .try_fold(header.scene_bytes, |sum, m| sum.checked_add(m.bytes));
        let expected = state_bytes.and_then(|s| s.checked_add(header.part_list_bytes));
        let (Some(state_bytes), Some(expected)) = (state_bytes, expected) else {
            return Err(corrupt("save header lengths are too large (damaged)"));
        };
        if body.len() as u64 != expected {
            return Err(corrupt(format!(
                "save body is {} bytes, header says {expected} (truncated or damaged)",
                body.len()
            )));
        }
        if hex(&Sha256::digest(body)) != header.sha256 {
            return Err(corrupt("save body does not match its checksum"));
        }
        let mut parts = Vec::new();
        if header.part_list_bytes > 0 {
            let list: PartList = serde_json::from_slice(&body[state_bytes as usize..])
                .map_err(|e| corrupt(format!("save part list is not valid: {e}")))?;
            for (module, entries) in list {
                for (key, version, bytes, sha256) in entries {
                    let info = PartRef {
                        // Each part carries its module's name (a few bytes) so it stands alone.
                        module: module.clone(),
                        key,
                        version,
                        bytes,
                        sha256,
                    };
                    let safe = engine_core::parts::valid_name(&info.module, 32)
                        && engine_core::parts::valid_name(&info.key, 64)
                        && info.sha256.len() == 16
                        && info.sha256.bytes().all(|b| b.is_ascii_hexdigit());
                    if !safe {
                        // Names become file names: never read outside the parts folder.
                        return Err(corrupt(format!(
                            "save part `{}.{}` has a bad name",
                            info.module, info.key
                        )));
                    }
                    parts.push(SavePart {
                        info,
                        bytes: Vec::new(),
                    });
                }
            }
            if parts.len() as u64 != header.parts {
                return Err(corrupt("save part list does not match its header"));
            }
        }
        Ok(Self {
            header,
            body: body.to_vec(),
            parts,
        })
    }

    /// The state as a snapshot. `modules` are the running module names; bytes of modules
    /// not running are dropped and the second value is then false.
    pub fn into_snapshot(self, modules: &[&'static str]) -> Result<(SimSnapshot, bool), Errors> {
        let n = self.header.scene_bytes as usize;
        let scene = String::from_utf8(self.body[..n].to_vec())
            .map_err(|_| corrupt("save scene text is not UTF-8"))?;
        let mut at = n;
        let mut map = BTreeMap::new();
        let mut all = true;
        for m in &self.header.modules {
            let end = at + m.bytes as usize;
            match modules.iter().find(|name| **name == m.name) {
                Some(name) => {
                    map.insert(*name, self.body[at..end].to_vec());
                }
                None => all = false,
            }
            at = end;
        }
        if let Some(folder) = self.header.scene_folder {
            map.insert(SCENE_FOLDER, folder.into_bytes());
        }
        Ok((
            SimSnapshot {
                scene,
                tick: self.header.tick,
                rng: self.header.rng,
                modules: map,
            },
            all,
        ))
    }
}

/// Reads the magic line and header; returns the header and where the body starts. Needs
/// only the first [`HEADER_MAX`] bytes.
pub fn parse_header(bytes: &[u8]) -> Result<(SaveHeader, usize), Errors> {
    let line = |from: usize| {
        bytes[from..]
            .iter()
            .take(HEADER_MAX)
            .position(|b| *b == b'\n')
            .map(|i| from + i)
    };
    let Some(end1) = line(0) else {
        return Err(corrupt("not a save file (no magic line)"));
    };
    let magic = std::str::from_utf8(&bytes[..end1]).unwrap_or("");
    let Some(version) = magic.strip_prefix(MAGIC).map(str::trim) else {
        return Err(corrupt("not a save file (wrong magic line)"));
    };
    let format: u32 = version
        .parse()
        .map_err(|_| corrupt("not a save file (bad format number)"))?;
    if format > FORMAT_FOLDER {
        return Err(Diagnostic::error(
            codes::FORMAT,
            format!("save file format {format} is newer than this engine's {FORMAT_FOLDER}"),
        )
        .fix("update the engine")
        .into());
    }
    let Some(end2) = line(end1 + 1) else {
        return Err(corrupt("save header is cut off"));
    };
    let mut header: SaveHeader = serde_json::from_slice(&bytes[end1 + 1..end2])
        .map_err(|e| corrupt(format!("save header is not valid: {e}")))?;
    // Formats 1 and 2 up to 3 (decision 0888): they name no scene folder, so the save loads
    // in the start folder, as it always did in a fresh process.
    if format < FORMAT_FOLDER {
        header.scene_folder = None;
    }
    Ok((header, end2 + 1))
}
