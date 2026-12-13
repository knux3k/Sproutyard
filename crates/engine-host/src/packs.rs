//! The packs (mods) laid in this process, by name and version, and a short report of them for
//! the player's settings screen (decision 0625).
//!
//! Mods are laid process-wide (decision 0619), so the set that is laid is process-wide too.
//! Two readers need it without depending on the mods crate: the save writer, which records
//! the set in a save's header, and the settings host, which shows the report as
//! `{setting:mods.*}` labels. Both read here; only the mods crate writes, when it lays a set
//! and when it takes it off.

use std::sync::RwLock;

#[derive(Default)]
struct Active {
    /// `id` or `id@version`, in load order.
    packs: Vec<String>,
    /// Label key and text, e.g. (`mods.active`, `night-garden 1.0, cool-hud`).
    labels: Vec<(String, String)>,
}

static ACTIVE: RwLock<Active> = RwLock::new(Active {
    packs: Vec::new(),
    labels: Vec::new(),
});

/// Records the laid set: its packs (`id` or `id@version`, load order) and report labels.
/// Empty lists: nothing is laid.
pub fn set(packs: Vec<String>, labels: Vec<(String, String)>) {
    // A writer that panicked leaves whole lists behind; carry on with them.
    let mut a = ACTIVE.write().unwrap_or_else(|e| e.into_inner());
    a.packs = packs;
    a.labels = labels;
}

/// The laid packs, `id` or `id@version`, in load order (empty without mods).
pub fn packs() -> Vec<String> {
    ACTIVE.read().unwrap_or_else(|e| e.into_inner()).packs.clone()
}

/// The report's label keys; each reads `none` while nothing is laid, so a mods screen never
/// shows a raw `{setting:..}` token.
pub const LABEL_KEYS: [&str; 3] = ["mods.active", "mods.conflicts", "mods.refused"];

/// The report labels of the laid set (each key `none` without mods).
pub fn labels() -> Vec<(String, String)> {
    let a = ACTIVE.read().unwrap_or_else(|e| e.into_inner());
    if a.labels.is_empty() {
        return LABEL_KEYS
            .iter()
            .map(|k| (k.to_string(), "none".to_string()))
            .collect();
    }
    a.labels.clone()
}

/// The id of a pack entry (`id@version` or `id`).
pub fn id_of(entry: &str) -> &str {
    entry.split_once('@').map_or(entry, |(id, _)| id)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_come_before_the_version() {
        assert_eq!(id_of("night-garden@1.0"), "night-garden");
        assert_eq!(id_of("plain"), "plain");
    }
}
