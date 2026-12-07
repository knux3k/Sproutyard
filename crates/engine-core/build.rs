//! Turns the repository's `brand.toml` into constants (`brand::NAME` and friends), so code
//! never spells the engine's name itself (decision 0720). The file is plain `key = "value"`
//! lines; the parser is a few lines because a TOML crate would be a build dependency for nothing.

use std::fmt::Write as _;
use std::path::Path;

fn main() {
    let manifest = std::env::var("CARGO_MANIFEST_DIR").unwrap_or_default();
    let file = Path::new(&manifest).join("../../brand.toml");
    println!("cargo:rerun-if-changed={}", file.display());
    let text = std::fs::read_to_string(&file).unwrap_or_default();
    let get = |key: &str| -> String {
        text.lines()
            .filter_map(|l| l.split_once('='))
            .find(|(k, _)| k.trim() == key)
            .map(|(_, v)| v.trim().trim_matches('"').to_string())
            .unwrap_or_default()
    };
    let mut out = String::new();
    for (konst, key) in [
        ("NAME", "name"),
        ("SLUG", "slug"),
        ("ENV_PREFIX", "env_prefix"),
        ("LEGACY_SLUG", "legacy_slug"),
        ("AUTHORS", "authors"),
        ("REPO", "repo"),
    ] {
        let _ = writeln!(out, "pub const {konst}: &str = {:?};", get(key));
    }
    let dest = Path::new(&std::env::var("OUT_DIR").unwrap_or_default()).join("brand_gen.rs");
    if let Err(e) = std::fs::write(&dest, out) {
        println!("cargo:warning=cannot write {}: {e}", dest.display());
    }
}
