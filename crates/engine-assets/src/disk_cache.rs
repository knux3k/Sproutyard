//! Folders of converted results on the user's disk, shared by the texture block cache
//! (decision 0283) and the STEP model cache (decision 0793): where a folder is, how a file is
//! written so a crash never leaves half of one, and how a folder is kept under its limit.

use std::path::{Path, PathBuf};

/// The cache folder `name` (such as `textures`): the environment variable `var` if set (`off`
/// turns the cache off), else `sproutyard/<name>` in the user's cache folder (`%LOCALAPPDATA%`
/// on Windows, `$XDG_CACHE_HOME` or `~/.cache` elsewhere).
pub fn user_dir(var: &str, name: &str) -> Option<PathBuf> {
    let get = |k: &str| std::env::var_os(k).filter(|v| !v.is_empty()).map(PathBuf::from);
    if let Some(v) = get(var) {
        return (v != Path::new("off")).then_some(v);
    }
    let base = if cfg!(windows) {
        get("LOCALAPPDATA")
    } else {
        get("XDG_CACHE_HOME").or_else(|| get("HOME").map(|h| h.join(".cache")))
    }?;
    Some(base.join("sproutyard").join(name))
}

/// Reads a cache file and marks it used, so eviction keeps it longest.
pub fn read(path: &Path) -> Option<Vec<u8>> {
    let bytes = std::fs::read(path).ok()?;
    if let Ok(f) = std::fs::File::options().write(true).open(path) {
        let _ = f.set_modified(std::time::SystemTime::now());
    }
    Some(bytes)
}

/// Writes `bytes` to `path` in `dir` through a temporary name, then renames it, so a crash or
/// a second process never sees half a file.
pub fn write(dir: &Path, path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    std::fs::create_dir_all(dir)?;
    let tmp = path.with_extension(format!("tmp{}", std::process::id()));
    std::fs::write(&tmp, bytes)?;
    std::fs::rename(&tmp, path).inspect_err(|_| {
        let _ = std::fs::remove_file(&tmp);
    })
}

/// Deletes the least recently used files ending in `.<ext>` until the folder is under three
/// quarters of `limit`, once they are over `limit`.
pub fn evict(dir: &Path, ext: &str, limit: u64) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    let mut files: Vec<_> = entries
        .flatten()
        .filter(|e| e.path().extension().is_some_and(|x| x == ext))
        .filter_map(|e| {
            let m = e.metadata().ok()?;
            Some((m.modified().ok()?, m.len(), e.path()))
        })
        .collect();
    let mut total: u64 = files.iter().map(|f| f.1).sum();
    if total <= limit {
        return;
    }
    files.sort();
    for (_, len, path) in files {
        if total <= limit / 4 * 3 {
            break;
        }
        if std::fs::remove_file(&path).is_ok() {
            total -= len;
        }
    }
}
