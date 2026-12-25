//! Asset hot reload (decision 0540): which files changed on disk, told to modules and hosts.
//!
//! The simulation side ([`crate::sim::Sim::reload_assets`]) hands an [`AssetChanges`] to every
//! module's [`crate::module::Module::reload_assets`] (rigs, colliders built from a model,
//! fonts, action maps) and then records the batch in the [`AssetReloads`] resource. Hosts
//! (the renderer, the sound player) keep GPU and device copies outside the world; they read
//! [`AssetReloads`] each frame and replace what they hold for the changed paths. The resource
//! is not registered, so it is never saved, hashed or restored: reloading is presentation
//! plus an explicit, logged edit, never part of what a tick computes.
//!
//! Ownership: `AssetChanges` owns its path strings; `AssetReloads` shares the last batch as
//! one `Arc<[String]>` so a host takes it with a reference count, not a copy.

use bevy_ecs::prelude::*;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

/// Paths most one batch carries; a larger batch is cut (the caller reports the cut).
pub const MAX_PATHS: usize = 4096;

/// Files that changed, relative to the scene directory, with `/` separators, sorted and
/// without duplicates.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AssetChanges {
    pub paths: Vec<String>,
}

impl AssetChanges {
    /// Normalises `paths` (backslashes, a leading `./`), sorts them and drops duplicates and
    /// anything past [`MAX_PATHS`].
    pub fn new(paths: impl IntoIterator<Item = String>) -> Self {
        let mut paths: Vec<String> = paths.into_iter().map(|p| normalize(&p)).collect();
        paths.sort();
        paths.dedup();
        paths.truncate(MAX_PATHS);
        Self { paths }
    }

    pub fn is_empty(&self) -> bool {
        self.paths.is_empty()
    }

    /// The asset string `asset` (as a scene names it) is one of the changed files.
    pub fn touches(&self, asset: &str) -> bool {
        !self.paths.is_empty() && self.paths.binary_search(&normalize(asset)).is_ok()
    }

    /// A changed file could be read by a model file without being named in the scene: a
    /// separate `.gltf` reads its buffers and images by relative path. True when any change
    /// is not itself a model file, so a `.gltf` model is reloaded after it.
    pub fn may_touch_gltf_parts(&self) -> bool {
        self.paths
            .iter()
            .any(|p| !(p.ends_with(".glb") || p.ends_with(".gltf")))
    }

    /// `asset` must be loaded again: it changed, or it is a `.gltf` whose parts may have.
    /// A piece of a file (`file.glb#Name`, decision 0548) follows its file; a model drawn
    /// through a material map (decision 0795) follows its map too.
    pub fn reloads_model(&self, asset: &str) -> bool {
        let asset = match asset.rsplit_once(crate::shader::MAP_MARK) {
            Some((_, map)) if self.touches(map) => return true,
            Some((model, _)) => model,
            None => asset,
        };
        let file = match asset.split_once('#') {
            Some((f, _)) if !asset.starts_with("primitive:") && !asset.starts_with("mesh:") => f,
            _ => asset,
        };
        self.touches(file) || (file.ends_with(".gltf") && self.may_touch_gltf_parts())
    }
}

/// The scene-relative form of a path: `/` separators, no leading `./`.
pub fn normalize(path: &str) -> String {
    let p = path.replace('\\', "/");
    let mut s = p.as_str();
    while let Some(rest) = s.strip_prefix("./") {
        s = rest;
    }
    s.to_string()
}

/// The last asset reload of this world, for hosts that keep copies outside it (decision
/// 0540). `generation` is unique in the process (never repeats, even across worlds), so a
/// renderer that outlives a scene change cannot mistake a new world's reload for one it saw.
#[derive(Resource, Debug, Clone)]
pub struct AssetReloads {
    pub generation: u64,
    pub paths: Arc<[String]>,
}

impl AssetReloads {
    /// A new batch with the next process-wide generation.
    pub fn next(changes: &AssetChanges) -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        Self {
            generation: NEXT.fetch_add(1, Ordering::Relaxed),
            paths: Arc::from(changes.paths.as_slice()),
        }
    }

    /// Rebuilds the changes this batch carries.
    pub fn changes(&self) -> AssetChanges {
        AssetChanges {
            paths: self.paths.to_vec(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths_normalise_and_match() {
        let c = AssetChanges::new(["./a\\b.png".to_string(), "a/b.png".into(), "m.glb".into()]);
        assert_eq!(c.paths, vec!["a/b.png".to_string(), "m.glb".into()]);
        assert!(c.touches("a/b.png") && c.touches(".\\a\\b.png") && !c.touches("b.png"));
        assert!(
            c.reloads_model("other.gltf"),
            "a changed image may be read by a .gltf"
        );
        assert!(!c.reloads_model("other.glb"));
        let models = AssetChanges::new(["m.glb".to_string()]);
        assert!(!models.reloads_model("other.gltf"));
        // A mapped model follows its model and its map.
        let map = AssetChanges::new(["maps/t.materials.json".to_string()]);
        assert!(map.reloads_model("house.step#2_roof?map=maps/t.materials.json"));
        assert!(!map.reloads_model("house.step"));
        assert!(models.reloads_model("m.glb?map=maps/t.materials.json"));
        assert!(!models.reloads_model("other.glb?map=maps/t.materials.json"));
    }

    #[test]
    fn generations_never_repeat() {
        let c = AssetChanges::default();
        let a = AssetReloads::next(&c).generation;
        assert!(AssetReloads::next(&c).generation > a);
    }
}
