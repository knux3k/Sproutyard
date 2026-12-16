//! What the pool covers, per category a game asks for, against a target (decision 0561).
//!
//! Every asset falls in at most one category, decided from its kind and tags only, so the
//! report is a pure function of the records and the same on every machine. The rules, in
//! order (the first that matches wins):
//!
//! | category            | rule                                                                 |
//! |---------------------|----------------------------------------------------------------------|
//! | `sky_images`        | texture tagged `sky` or `hdri`                                        |
//! | `textures`          | any other texture or material                                        |
//! | `rigged_characters` | model tagged `rigged`                                                |
//! | `environment_kits`  | model with a tag in [`KIT_TAGS`] (pieces a level is built from)      |
//! | `props`             | any other model not tagged `animation`                               |
//! | `music`             | sound tagged `music`                                                 |
//! | `sounds`            | any other sound                                                      |
//! | `fonts`             | font                                                                 |
//!
//! Icons, input prompts, animation clip sets and `other` are counted as `uncounted`.

use crate::{Pool, PoolAsset, PoolKind};
use schemars::JsonSchema;
use serde::Serialize;

/// Tags that make a model a level piece rather than a prop.
pub const KIT_TAGS: &[&str] = &[
    "wall",
    "floor",
    "road",
    "building",
    "tile",
    "hex",
    "stairs",
    "doorway",
    "pillar",
    "column",
    "corner",
    "platform",
    "platformer",
    "blockout",
    "fence",
    "bridge",
    "gate",
    "terrain",
    "nature",
    "tree",
    "trees",
    "rock",
    "roof",
    "window",
    "door",
    "modular",
    "dungeon",
];

/// The categories, in report order, with their targets (asset counts, decision 0561).
pub const CATEGORIES: &[(&str, usize)] = &[
    ("rigged_characters", 20),
    ("environment_kits", 100),
    ("props", 30),
    ("textures", 30),
    ("sky_images", 6),
    ("sounds", 25),
    ("music", 6),
    ("fonts", 8),
];

/// The category of one asset, or `None` when it is not counted.
pub fn category(a: &PoolAsset) -> Option<&'static str> {
    let has = |t: &str| a.tags.iter().any(|x| x == t);
    match a.kind {
        PoolKind::Texture | PoolKind::Material if has("sky") || has("hdri") => Some("sky_images"),
        PoolKind::Texture | PoolKind::Material => Some("textures"),
        PoolKind::Model if has("rigged") => Some("rigged_characters"),
        PoolKind::Model if KIT_TAGS.iter().any(|t| has(t)) => Some("environment_kits"),
        PoolKind::Model if has("animation") => None,
        PoolKind::Model => Some("props"),
        PoolKind::Sound if has("music") => Some("music"),
        PoolKind::Sound => Some("sounds"),
        PoolKind::Font => Some("fonts"),
        PoolKind::Icon | PoolKind::Prompt | PoolKind::Other => None,
    }
}

/// One line of the report.
#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct CategoryCoverage {
    pub category: String,
    pub count: usize,
    pub target: usize,
    /// How many more the category needs (0 when the target is met).
    pub missing: usize,
    /// How many of them load in the engine today (`engine_ready`).
    pub engine_ready: usize,
    /// Count by source: the library id, or `made`.
    pub by_source: Vec<(String, usize)>,
}

/// The whole report.
#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct CoverageReport {
    pub assets: usize,
    pub categories: Vec<CategoryCoverage>,
    /// Assets in no category (icons, prompts, clip sets, other).
    pub uncounted: usize,
    /// True when every category meets its target.
    pub all_met: bool,
    /// The categories below target, thinnest first (by share of the target).
    pub thinnest: Vec<String>,
}

/// Coverage of a list of records (the pool's, or any other).
pub fn report_of(records: &[PoolAsset]) -> CoverageReport {
    let mut categories: Vec<CategoryCoverage> = CATEGORIES
        .iter()
        .map(|(c, target)| CategoryCoverage {
            category: (*c).to_string(),
            count: 0,
            target: *target,
            missing: 0,
            engine_ready: 0,
            by_source: Vec::new(),
        })
        .collect();
    let mut uncounted = 0;
    for a in records {
        let Some(line) = category(a).and_then(|c| categories.iter_mut().find(|l| l.category == c)) else {
            uncounted += 1;
            continue;
        };
        line.count += 1;
        line.engine_ready += usize::from(a.engine_ready);
        let src = a.source.library.as_deref().unwrap_or("made");
        match line.by_source.iter_mut().find(|(s, _)| s == src) {
            Some((_, n)) => *n += 1,
            None => line.by_source.push((src.to_string(), 1)),
        }
    }
    for l in &mut categories {
        l.missing = l.target.saturating_sub(l.count);
        l.by_source.sort();
    }
    let mut short: Vec<&CategoryCoverage> = categories.iter().filter(|l| l.missing > 0).collect();
    // Thinnest first: the smallest share of its target (count / target), compared as
    // count_a * target_b < count_b * target_a so no float rounding decides the order.
    short.sort_by(|a, b| (a.count * b.target).cmp(&(b.count * a.target)));
    let thinnest = short.iter().map(|l| l.category.clone()).collect();
    CoverageReport {
        assets: records.len(),
        all_met: categories.iter().all(|l| l.missing == 0),
        categories,
        uncounted,
        thinnest,
    }
}

/// Coverage of a pool.
pub fn report(pool: &Pool) -> CoverageReport {
    report_of(&pool.records())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Origin, PoolLicense, Provenance};

    fn asset(kind: PoolKind, tags: &[&str], library: Option<&str>) -> PoolAsset {
        PoolAsset {
            format: crate::ASSET_FORMAT.into(),
            id: "x".into(),
            kind,
            name: "x".into(),
            tags: tags.iter().map(|t| (*t).to_string()).collect(),
            license: PoolLicense {
                spdx: "CC0-1.0".into(),
                proof: Vec::new(),
            },
            source: Provenance {
                origin: if library.is_some() {
                    Origin::Online
                } else {
                    Origin::Made
                },
                library: library.map(str::to_string),
                page: None,
                source_id: None,
                author: None,
                retrieved: None,
                downloads: Vec::new(),
                method: None,
                generator: None,
            },
            files: Vec::new(),
            main: None,
            engine_ready: true,
            notes: Vec::new(),
        }
    }

    #[test]
    fn categories_follow_the_rules_in_order() {
        use PoolKind::*;
        assert_eq!(
            category(&asset(Texture, &["sky", "hdri"], None)),
            Some("sky_images")
        );
        assert_eq!(category(&asset(Texture, &["brick"], None)), Some("textures"));
        assert_eq!(
            category(&asset(Model, &["rigged", "dungeon"], None)),
            Some("rigged_characters")
        );
        assert_eq!(category(&asset(Model, &["wall"], None)), Some("environment_kits"));
        assert_eq!(category(&asset(Model, &["crate"], None)), Some("props"));
        assert_eq!(category(&asset(Model, &["animation", "clips"], None)), None);
        assert_eq!(category(&asset(Sound, &["music", "loop"], None)), Some("music"));
        assert_eq!(category(&asset(Sound, &["sfx"], None)), Some("sounds"));
        assert_eq!(category(&asset(Font, &[], None)), Some("fonts"));
        assert_eq!(category(&asset(Icon, &[], None)), None);
    }

    #[test]
    fn report_counts_sources_and_orders_the_thinnest_first() {
        let mut recs = vec![asset(PoolKind::Font, &[], Some("kenney")); 8];
        recs.push(asset(PoolKind::Sound, &["music"], None));
        recs.push(asset(PoolKind::Prompt, &[], Some("kenney")));
        for _ in 0..20 {
            recs.push(asset(PoolKind::Model, &["rigged"], Some("kaykit")));
        }
        let r = report_of(&recs);
        assert_eq!(r.assets, 30);
        assert_eq!(r.uncounted, 1);
        assert!(!r.all_met);
        let fonts = r.categories.iter().find(|l| l.category == "fonts").unwrap();
        assert_eq!((fonts.count, fonts.missing), (8, 0));
        assert_eq!(fonts.by_source, vec![("kenney".to_string(), 8)]);
        let music = r.categories.iter().find(|l| l.category == "music").unwrap();
        assert_eq!((music.count, music.missing), (1, 5));
        // Empty categories first (in table order), then music at 1 of 6.
        assert_eq!(r.thinnest.last().map(String::as_str), Some("music"));
        assert!(!r.thinnest.contains(&"fonts".to_string()));
        assert!(!r.thinnest.contains(&"rigged_characters".to_string()));
    }
}
