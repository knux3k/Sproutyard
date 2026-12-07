//! The engine's names, read from the repository's `brand.toml` at build time (decision 0720).
//!
//! In C terms these are `#define`s generated from one config file: a rename edits the file
//! (through `tools/rename-brand.sh`) and every user of a name here follows. Nothing here owns
//! heap data; every value is a `&'static str` baked into the binary.

include!(concat!(env!("OUT_DIR"), "/brand_gen.rs"));

use std::path::{Path, PathBuf};

/// The engine's repository name (the part of `repo` after the `/`; `repo` is changed by hand
/// after the repository is renamed). A game's lock file names the engine by this address.
#[must_use]
pub fn repo_name() -> &'static str {
    REPO.rsplit('/').next().unwrap_or(REPO)
}

/// Picks `new` unless only the folder of the name before the last rename exists, so a user's
/// settings, spend ledger and caches are found after a rename instead of silently reset.
#[must_use]
pub fn pick(new: PathBuf, legacy: PathBuf) -> PathBuf {
    if !new.exists() && legacy.exists() {
        legacy
    } else {
        new
    }
}

/// `base/<slug>`, or `base/<legacy slug>` when only that one exists (per-user config folders).
#[must_use]
pub fn user_dir(base: &Path) -> PathBuf {
    let new = base.join(SLUG);
    if LEGACY_SLUG.is_empty() {
        return new;
    }
    pick(new, base.join(LEGACY_SLUG))
}

/// `root/.<slug>/<rel>`, or the same under `.<legacy slug>` when only that file exists
/// (per-project data such as the spend ledger).
#[must_use]
pub fn project_file(root: &Path, rel: &str) -> PathBuf {
    let new = root.join(format!(".{SLUG}")).join(rel);
    if LEGACY_SLUG.is_empty() {
        return new;
    }
    pick(new, root.join(format!(".{LEGACY_SLUG}")).join(rel))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_are_set() {
        assert!(!NAME.is_empty() && !SLUG.is_empty() && !ENV_PREFIX.is_empty());
        assert_eq!(ENV_PREFIX, SLUG.to_uppercase());
    }

    #[test]
    fn legacy_folder_is_used_only_when_alone() {
        let tmp = std::env::temp_dir().join(format!("brand-test-{}", std::process::id()));
        let (new, old) = (tmp.join("new"), tmp.join("old"));
        std::fs::create_dir_all(&old).unwrap();
        assert_eq!(pick(new.clone(), old.clone()), old);
        std::fs::create_dir_all(&new).unwrap();
        assert_eq!(pick(new.clone(), old), new);
        std::fs::remove_dir_all(&tmp).unwrap();
    }
}
