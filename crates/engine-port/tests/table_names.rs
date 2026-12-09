//! The porting tables must not drift from the reference docs (decision 0557): a name in a
//! `sproutyard` field (component, resource, `engine` call, entity method, operation) must be
//! listed in `docs/ai/reference/`, and a remaining gap must say who closes it.

use engine_port::map::{Engine, Section, Status, table};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

fn repo(path: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..").join(path)
}

fn read(path: &str) -> String {
    std::fs::read_to_string(repo(path)).unwrap_or_default()
}

/// Text between backticks right after `prefix` on each line, e.g. "### `" -> component names.
fn after_prefix(text: &str, prefix: &str) -> BTreeSet<String> {
    text.lines()
        .filter_map(|l| l.strip_prefix(prefix))
        .filter_map(|l| l.split('`').next())
        .map(str::to_string)
        .collect()
}

/// Members of `declare const engine: {` or `interface Entity {` in the generated typings:
/// the first identifier of each two-space-indented line.
fn members(dts: &str, header: &str) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    let mut inside = false;
    for line in dts.lines() {
        if line.starts_with(header) {
            inside = true;
            continue;
        }
        if inside && line.starts_with('}') {
            break;
        }
        if inside
            && line.starts_with("  ")
            && !line.starts_with("   ")
            && !line.starts_with("  /")
            && !line.starts_with("  *")
        {
            let t = line.trim_start().trim_start_matches("readonly ");
            let id: String = t
                .chars()
                .take_while(|c| c.is_alphanumeric() || *c == '_')
                .collect();
            if !id.is_empty() {
                out.insert(id);
            }
        }
    }
    out
}

/// Words of a `sproutyard` field: identifiers with dots, backticks and punctuation removed.
fn words(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    for c in text.chars().chain(std::iter::once(' ')) {
        if c.is_alphanumeric() || c == '_' || c == '.' || c == '-' {
            cur.push(c);
        } else {
            if !cur.is_empty() {
                out.push(cur.trim_matches(['.', '-']).to_string());
            }
            cur.clear();
        }
    }
    out
}

/// Capitalised words that are not engine components or calls: Rust types, TypeScript
/// globals, enum variants of a component field, placeholders and words of a sentence.
const ALLOWED: &[&str] = &[
    "Vec",
    "Map",
    "Set",
    "BTreeMap",
    "VecDeque",
    "Quat",
    "Vec2",
    "Vec3",
    "Vec4",
    "Mat4",
    "JobData",
    "JobHandle",
    "Jobs",
    "JobDraw",
    "BulkDrawHooks",
    "Rust",
    "TypeScript",
    "Math",
    "Component",
    "MarkerComponent",
    "FunctionName",
    "Per",
    "Execute",
    "Add",
    "The",
    "Plain",
    "Sproutyard",
    "Editor",
    "Capsule",
    "Kinematic",
    "Dynamic",
    "Cuboid",
    "Ball",
    "TriMesh",
    "ConvexHull",
    "Constants",
    "OnJump",
    "OnCollision",
    "OnAction",
];

#[test]
fn sproutyard_fields_name_things_the_reference_lists() {
    let components = read("docs/ai/reference/components.md");
    let names = after_prefix(&components, "### `");
    // Operation rows read `| `name` | yes |` or `| `name` | no |`; parameter rows do not.
    let ops: BTreeSet<String> = read("docs/ai/reference/operations.md")
        .lines()
        .filter(|l| l.contains("` | yes |") || l.contains("` | no |"))
        .filter_map(|l| l.strip_prefix("| `"))
        .filter_map(|l| l.split('`').next())
        .map(str::to_string)
        .collect();
    let dts = read("docs/ai/reference/sproutyard.d.ts");
    let op_prefixes: BTreeSet<&str> = ops.iter().filter_map(|o| o.split('_').next()).collect();
    let engine = members(&dts, "declare const engine");
    let entity = members(&dts, "interface Entity");
    assert!(names.len() > 40 && !engine.is_empty() && !entity.is_empty() && ops.len() > 40);

    let mut bad = Vec::new();
    for which in [Engine::Unity, Engine::Unreal] {
        let t = table(which);
        for s in Section::ALL {
            for e in t.section(s) {
                for w in words(&e.sproutyard) {
                    let first = w.split(['.', '-']).next().unwrap_or("");
                    let second = w.split('.').nth(1).unwrap_or("");
                    let ok = if first == "engine" && !second.is_empty() {
                        engine.contains(second)
                    } else if first == "self" && !second.is_empty() {
                        entity.contains(second) || second == "state"
                    } else if first.starts_with("engine_")
                        && repo(&format!("crates/{}", first.replace('_', "-"))).is_dir()
                    {
                        // A crate name (`engine_jobs`), not an operation of the `engine_` group.
                        true
                    } else if first.contains('_')
                        && first.split('_').next().is_some_and(|p| op_prefixes.contains(p))
                    {
                        // Looks like an operation name (`observe_raycast`): it must exist.
                        ops.contains(first)
                    } else if first.chars().next().is_some_and(|c| c.is_uppercase())
                        && first.chars().any(|c| c.is_lowercase())
                        && first.len() > 2
                    {
                        names.contains(first) || ALLOWED.contains(&first)
                    } else {
                        true
                    };
                    if !ok {
                        bad.push(format!("{} {}: {w}", which.as_str(), e.name));
                    }
                }
            }
        }
    }
    assert!(
        bad.is_empty(),
        "names the reference docs do not list:\n{}",
        bad.join("\n")
    );
}

/// Package ids that are headings in the roadmap pages.
fn packages() -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    let Ok(dir) = std::fs::read_dir(repo("docs/ai/roadmap")) else {
        return out;
    };
    for f in dir.flatten() {
        let text = std::fs::read_to_string(f.path()).unwrap_or_default();
        for l in text.lines().filter_map(|l| l.strip_prefix("## ")) {
            if let Some(id) = l.split_whitespace().next() {
                out.insert(id.to_string());
            }
        }
    }
    out
}

/// Package ids whose status line on the roadmap pages says `done`.
fn done_packages() -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    let Ok(dir) = std::fs::read_dir(repo("docs/ai/roadmap")) else {
        return out;
    };
    for f in dir.flatten() {
        let text = std::fs::read_to_string(f.path()).unwrap_or_default();
        for l in text.lines().filter_map(|l| l.strip_prefix("- Status (")) {
            if let Some((id, rest)) = l.split_once("): ")
                && rest.starts_with("done ")
            {
                out.insert(id.to_string());
            }
        }
    }
    out
}

/// Packages named by a gap's note that exist on the roadmap pages, and the ones among them
/// that are done (decision 0562).
fn named_packages<'a>(
    note: &str,
    known: &'a BTreeSet<String>,
    done: &BTreeSet<String>,
) -> (Vec<&'a str>, Vec<&'a str>) {
    let named: Vec<&str> = known
        .iter()
        .map(String::as_str)
        .filter(|id| words(note).iter().any(|w| w == id))
        .collect();
    let finished = named.iter().copied().filter(|id| done.contains(*id)).collect();
    (named, finished)
}

#[test]
fn a_gap_whose_packages_are_all_done_is_flagged() {
    let known: BTreeSet<String> = ["CORE-2", "NAV-1"].map(String::from).into();
    let done: BTreeSet<String> = ["CORE-2"].map(String::from).into();
    let (named, finished) = named_packages("Inactive entities: CORE-2. Until then ...", &known, &done);
    assert_eq!((named.len(), finished.len()), (1, 1));
    let (named, finished) = named_packages("CORE-2 and NAV-1 close this", &known, &done);
    assert_eq!((named.len(), finished.len()), (2, 1));
}

#[test]
fn every_gap_names_a_package_or_says_not_planned() {
    let known = packages();
    let done = done_packages();
    assert!(known.contains("AST-11"), "roadmap pages not found");
    let mut bad = Vec::new();
    let mut stale = Vec::new();
    for which in [Engine::Unity, Engine::Unreal] {
        for s in Section::ALL {
            for e in table(which).section(s) {
                if e.status != Status::Gap {
                    continue;
                }
                let named = words(&e.note).iter().any(|w| known.contains(w.as_str()))
                    || e.note.contains("Not planned");
                if !named {
                    bad.push(format!("{} {}", which.as_str(), e.name));
                }
                // A package that landed turns its rows over in its own pull request.
                let (listed, finished) = named_packages(&e.note, &known, &done);
                if !listed.is_empty() && listed.len() == finished.len() {
                    stale.push(format!(
                        "{} {}: {} done",
                        which.as_str(),
                        e.name,
                        finished.join(", ")
                    ));
                }
            }
        }
    }
    assert!(
        bad.is_empty(),
        "gaps with no package and no 'Not planned':\n{}",
        bad.join("\n")
    );
    assert!(
        stale.is_empty(),
        "gaps whose packages are all done: turn the row over (status, note, names from the \
         reference docs) and run `sproutyard docs`:\n{}",
        stale.join("\n")
    );
}
