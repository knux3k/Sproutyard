//! Keeping a local save folder and the platform's cloud files in step.
//!
//! Three-way, per file: the local copy, the cloud copy and the copy both had after the last
//! sync (the "base", kept in `<dir>/.cloud-sync.json`). Whichever side changed since the base
//! wins; if both changed, nothing is overwritten: the cloud copy is saved next to the local
//! one as `<name>.cloud-conflict` and the file is reported, so the game can ask the player.
//! The cloud side keeps a manifest (`cloud-sync.json`) with each file's hash, so checking
//! costs one small read, not a download of every save.
//!
//! A local save goes only when the cloud says that it was deleted: the manifest is the one
//! this folder last synced with (each has an id, which the base remembers) and lists the
//! deletion. Another player's cloud, an empty one or a damaged manifest says nothing, so the
//! local saves stay and are uploaded, or reported as conflicts where the cloud has other
//! data. Even then the local copy is kept beside it as `<name>.cloud-deleted`.
//!
//! Stores with automatic folder sync (Steam Auto-Cloud) need none of this; it is for games
//! that use the cloud file API directly, and it works the same against [`OfflinePlatform`].
//!
//! [`OfflinePlatform`]: crate::OfflinePlatform

use crate::offline::{io, write_atomic};
use crate::{CloudFiles, Result, check_name};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

const BASE_FILE: &str = ".cloud-sync.json";
const MANIFEST: &str = "cloud-sync.json";
const CONFLICT_SUFFIX: &str = ".cloud-conflict";
const DELETED_SUFFIX: &str = ".cloud-deleted";

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct SyncReport {
    pub uploaded: Vec<String>,
    pub downloaded: Vec<String>,
    /// Deleted on another machine; the last local copy is in `<name>.cloud-deleted`.
    pub deleted_local: Vec<String>,
    pub deleted_cloud: Vec<String>,
    /// Changed on both sides; the cloud copy is in `<name>.cloud-conflict`.
    pub conflicts: Vec<String>,
    /// Saves in parts (`<slot>.parts` beside the file), which this does not sync.
    pub in_parts: Vec<String>,
}

/// The cloud's manifest and the local base: the same shape.
#[derive(Default, Serialize, Deserialize)]
struct Hashes {
    /// The manifest's id; in the base, the id of the manifest last synced with.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    id: String,
    files: BTreeMap<String, String>,
    /// Files a machine deleted on purpose, until one is uploaded again (manifest only).
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    deleted: BTreeSet<String>,
    /// The cloud copy put aside for each conflict (base only).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    conflicts: BTreeMap<String, String>,
}

fn hash(data: &[u8]) -> String {
    Sha256::digest(data).iter().map(|b| format!("{b:02x}")).collect()
}

/// The local base. A damaged one counts as none: the files are then compared as if this
/// folder had never been synced, which at worst reports a conflict.
fn read_base(path: &Path) -> Result<Hashes> {
    match std::fs::read(path) {
        Ok(b) => Ok(serde_json::from_slice(&b).unwrap_or_default()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Hashes::default()),
        Err(e) => Err(io(path, e)),
    }
}

/// An id for a new manifest: only has to differ between two clouds, so the time and the
/// process are enough.
fn new_id() -> String {
    let since = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default();
    let mut id = hash(format!("{}-{}", since.as_nanos(), std::process::id()).as_bytes());
    id.truncate(16);
    id
}

/// The cloud's manifest, and whether it is new: a missing or damaged one is made again from
/// the files the cloud holds.
fn read_manifest(cloud: &dyn CloudFiles, wanted: impl Fn(&str) -> bool) -> Result<(Hashes, bool)> {
    let known = cloud
        .read(MANIFEST)?
        .and_then(|b| serde_json::from_slice::<Hashes>(&b).ok());
    if let Some(m) = known {
        return Ok((m, false));
    }
    let mut m = Hashes {
        id: new_id(),
        ..Hashes::default()
    };
    for (name, _) in cloud.list()? {
        if wanted(&name)
            && let Some(data) = cloud.read(&name)?
        {
            m.files.insert(name, hash(&data));
        }
    }
    Ok((m, true))
}

/// The hash of the file at `path` now, `None` when there is none.
fn hash_file(path: &Path) -> Result<Option<String>> {
    match std::fs::read(path) {
        Ok(data) => Ok(Some(hash(&data))),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(io(path, e)),
    }
}

/// Every wanted file in `dir` with its hash. A folder or file that cannot be read is an error:
/// read as "not there" it would be deleted from the cloud.
fn read_local(dir: &Path, wanted: impl Fn(&str) -> bool) -> Result<BTreeMap<String, String>> {
    let mut local = BTreeMap::new();
    let entries = match std::fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(local),
        Err(e) => return Err(io(dir, e)),
    };
    for e in entries {
        let e = e.map_err(|err| io(dir, err))?;
        let name = e.file_name().to_string_lossy().into_owned();
        if wanted(&name)
            && e.path().is_file()
            && let Some(h) = hash_file(&e.path())?
        {
            local.insert(name, h);
        }
    }
    Ok(local)
}

/// Syncs the files in `dir` whose names end with one of `suffixes` (`[".msave"]` for the
/// engine's save slots) with `cloud`. Returns what moved.
///
/// A conflict is settled by the game: rename `<name>.cloud-conflict` over the save to take the
/// cloud's copy, or delete it to keep the local one, then sync again.
pub fn sync_dir(dir: &Path, suffixes: &[&str], cloud: &mut dyn CloudFiles) -> Result<SyncReport> {
    let mut report = SyncReport::default();
    if !cloud.enabled() {
        return Ok(report);
    }
    let wanted = |n: &str| {
        suffixes.iter().any(|s| n.ends_with(s))
            && !n.ends_with(CONFLICT_SUFFIX)
            && !n.ends_with(DELETED_SUFFIX)
    };
    let base_path = dir.join(BASE_FILE);
    let mut base = read_base(&base_path)?;
    let (mut manifest, mut manifest_changed) = read_manifest(cloud, wanted)?;
    if manifest.id.is_empty() {
        // Written before manifests had ids.
        manifest.id = new_id();
        manifest_changed = true;
    }
    if base.id != manifest.id {
        // What was synced with another cloud says nothing about this one.
        base = Hashes::default();
    }
    let local = read_local(dir, wanted)?;
    let names: BTreeSet<String> = local
        .keys()
        .chain(manifest.files.keys().filter(|n| wanted(n)))
        .cloned()
        .collect();
    let mut new_base = Hashes {
        id: manifest.id.clone(),
        ..Hashes::default()
    };
    for name in names {
        check_name(&name)?;
        let path = dir.join(&name);
        // A save in parts (decision 0623) is a small file beside a folder. The file alone would
        // not load on another machine.
        if path.with_extension("parts").is_dir() {
            report.in_parts.push(name);
            continue;
        }
        let aside = dir.join(format!("{name}{CONFLICT_SUFFIX}"));
        let l = local.get(&name);
        let c = manifest.files.get(&name).cloned();
        if l == c.as_ref() {
            if let Some(h) = l {
                new_base.files.insert(name, h.clone());
            }
            continue;
        }
        let mut b = base.files.get(&name);
        if c.is_none() && !manifest.deleted.contains(&name) {
            // Gone from the manifest, but nobody deleted it (an older manifest came back): to
            // the cloud this file is new.
            b = None;
        }
        if l.is_none() && dir.join(format!("{name}.bak")).exists() {
            // Not deleted: a save was cut off, or is being written, between its two renames.
            b = None;
        }
        if c.is_some() && base.conflicts.get(&name) == c.as_ref() && !aside.exists() {
            // The game saw this cloud copy and chose the local one.
            b = c.as_ref();
        }
        match (l, c.as_ref()) {
            // Only the local side changed, or the cloud's was deleted while this one was played
            // on: play beats a deletion.
            (Some(_), _) if c.as_ref() == b || (c.is_none() && l != b) => {
                let data = std::fs::read(&path).map_err(|e| io(&path, e))?;
                cloud.write(&name, &data)?;
                let h = hash(&data);
                manifest.files.insert(name.clone(), h.clone());
                manifest.deleted.remove(&name);
                manifest_changed = true;
                new_base.files.insert(name.clone(), h);
                report.uploaded.push(name);
            }
            // Deleted here.
            (None, _) if c.as_ref() == b => {
                cloud.delete(&name)?;
                manifest.files.remove(&name);
                manifest.deleted.insert(name.clone());
                manifest_changed = true;
                report.deleted_cloud.push(name);
            }
            // Only the cloud's side changed. The local file is read again right before it is
            // replaced: a save written meanwhile waits for the next sync, as does a cloud file
            // that is not what the manifest says (an interrupted upload).
            _ if l == b => {
                let data = match c.as_ref() {
                    Some(h) => cloud.read(&name)?.filter(|d| hash(d) == *h),
                    None => None,
                };
                let unchanged = hash_file(&path)?.as_ref() == l;
                match (c.as_ref(), data) {
                    (Some(h), Some(data)) if unchanged => {
                        write_atomic(&path, &data)?;
                        new_base.files.insert(name.clone(), h.clone());
                        report.downloaded.push(name);
                    }
                    (None, _) if unchanged => {
                        let kept = dir.join(format!("{name}{DELETED_SUFFIX}"));
                        std::fs::rename(&path, kept).map_err(|e| io(&path, e))?;
                        report.deleted_local.push(name);
                    }
                    _ => {
                        if let Some(h) = b {
                            new_base.files.insert(name, h.clone());
                        }
                    }
                }
            }
            // Both changed.
            _ => {
                if let (Some(h), Some(data)) = (c.as_ref(), cloud.read(&name)?) {
                    if hash(&data) == *h {
                        new_base.conflicts.insert(name.clone(), h.clone());
                    }
                    write_atomic(&aside, &data)?;
                }
                if let Some(h) = b {
                    new_base.files.insert(name.clone(), h.clone());
                }
                report.conflicts.push(name);
            }
        }
    }
    if manifest_changed {
        cloud.write(
            MANIFEST,
            &serde_json::to_vec_pretty(&manifest).unwrap_or_default(),
        )?;
    }
    // The base says what the cloud has: it must not reach the disk before the cloud's files do.
    // After a power cut the older cloud copy would count as the newer one.
    cloud.flush()?;
    let text = serde_json::to_vec_pretty(&new_base).unwrap_or_default();
    write_atomic(&base_path, &text)?;
    Ok(report)
}
