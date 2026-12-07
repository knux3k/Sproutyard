//! Repository rules that must hold for every tracked file:
//! - no absolute user paths, links to private chats/artifacts, or other patterns listed in
//!   `docs/ai/forbidden-patterns.txt`;
//! - no email addresses;
//! - every relative link and backticked repo path in `docs/ai/*.md` and in the roadmap pages
//!   exists;
//! - roadmap packages and decision records keep the shape that parallel work relies on
//!   (decision 0330).

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::process::Command;

fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .unwrap()
}

/// Tracked files (via git), or every file outside target/ and .git/ when git is unavailable.
fn files() -> Vec<PathBuf> {
    let root = repo();
    if let Ok(out) = Command::new("git")
        .arg("-C")
        .arg(&root)
        .args(["ls-files", "-z"])
        .output()
        && out.status.success()
    {
        return out
            .stdout
            .split(|b| *b == 0)
            .filter(|s| !s.is_empty())
            .map(|s| root.join(String::from_utf8_lossy(s).as_ref()))
            .collect();
    }
    let mut all = Vec::new();
    let mut stack = vec![root];
    while let Some(d) = stack.pop() {
        for e in std::fs::read_dir(&d).unwrap().flatten() {
            let p = e.path();
            let name = e.file_name().to_string_lossy().into_owned();
            if p.is_dir() {
                if name != "target" && name != ".git" {
                    stack.push(p);
                }
            } else {
                all.push(p);
            }
        }
    }
    all
}

fn is_email_at(line: &[u8], at: usize) -> bool {
    let local = |c: u8| c.is_ascii_alphanumeric() || b"._%+-".contains(&c);
    let domain = |c: u8| c.is_ascii_alphanumeric() || b".-".contains(&c);
    let before = line[..at].iter().rev().take_while(|c| local(**c)).count();
    let after: Vec<u8> = line[at + 1..]
        .iter()
        .take_while(|c| domain(**c))
        .copied()
        .collect();
    let Some(dot) = after.iter().rposition(|c| *c == b'.') else {
        return false;
    };
    let tld = &after[dot + 1..];
    before > 0 && dot > 0 && tld.len() >= 2 && tld.iter().all(u8::is_ascii_alphabetic)
}

#[test]
fn no_identifying_details_in_tracked_files() {
    let root = repo();
    let patterns: Vec<String> = std::fs::read_to_string(root.join("docs/ai/forbidden-patterns.txt"))
        .expect("docs/ai/forbidden-patterns.txt exists")
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .map(str::to_lowercase)
        .collect();
    let mut problems = Vec::new();
    for f in files() {
        let rel = f
            .strip_prefix(&root)
            .unwrap_or(&f)
            .to_string_lossy()
            .replace('\\', "/");
        if rel == "docs/ai/forbidden-patterns.txt" || rel == "Cargo.lock" {
            continue;
        }
        let Ok(text) = std::fs::read_to_string(&f) else {
            continue;
        }; // binary files
        for (n, line) in text.lines().enumerate() {
            let lower = line.to_lowercase();
            for p in &patterns {
                if lower.contains(p.as_str()) {
                    problems.push(format!("{rel}:{}: pattern `{p}`", n + 1));
                }
            }
            let bytes = line.as_bytes();
            for (i, b) in bytes.iter().enumerate() {
                if *b == b'@' && is_email_at(bytes, i) {
                    problems.push(format!("{rel}:{}: email address", n + 1));
                }
            }
        }
    }
    assert!(
        problems.is_empty(),
        "identifying details found:\n{}",
        problems.join("\n")
    );
}

#[test]
fn email_detector_works() {
    let sample = format!("x a.b{}example.org y", char::from(64));
    assert!(is_email_at(sample.as_bytes(), 5));
    assert!(!is_email_at(b"uses: actions/checkout@v4", 22));
    assert!(!is_email_at(b"@group(0) @binding(0)", 0));
}

/// Relative markdown links `](path)` and backticked paths that look like repo files.
#[test]
fn every_path_in_ai_docs_exists() {
    let root = repo();
    let mut pages: Vec<PathBuf> = Vec::new();
    for folder in ["docs/ai", ROADMAP_DIR] {
        pages.extend(markdown_files(&root.join(folder)));
    }
    let mut missing = Vec::new();
    for p in pages {
        let text = std::fs::read_to_string(&p).unwrap();
        let mut candidates: Vec<(String, PathBuf)> = Vec::new();
        for part in text.split("](").skip(1) {
            let target = part
                .split(')')
                .next()
                .unwrap_or("")
                .split('#')
                .next()
                .unwrap_or("");
            if !target.is_empty() && !target.contains("://") {
                candidates.push((target.to_string(), p.parent().unwrap().join(target)));
            }
        }
        for (i, part) in text.split('`').enumerate() {
            let looks_like_path = i % 2 == 1
                && !part.contains(' ')
                && !part.contains('*')
                && !part.contains('<')
                && (part.starts_with("crates/")
                    || part.starts_with("docs/")
                    || part.starts_with("examples/")
                    || part.starts_with(".github/")
                    || ["README.md", "CLAUDE.md", "AGENTS.md", "Cargo.toml"].contains(&part));
            if looks_like_path {
                candidates.push((part.to_string(), root.join(part.trim_end_matches('/'))));
            }
        }
        for (shown, path) in candidates {
            if !path.exists() {
                missing.push(format!("{}: {shown}", p.file_name().unwrap().to_string_lossy()));
            }
        }
    }
    assert!(
        missing.is_empty(),
        "paths in docs/ai that do not exist:\n{}",
        missing.join("\n")
    );
}

/// The roadmap's pages (decision 0330).
const ROADMAP_DIR: &str = "docs/ai/roadmap";
/// Roadmap pages that hold no packages: the owner's sessions and the first queue.
const PAGES_WITHOUT_PACKAGES: &[&str] = &["owner.md", "queue.md"];
/// Headings with an ID that are not packages (a headset check only a person can make).
const NOT_PACKAGES: &[&str] = &["XR-1"];
/// Decision numbers set aside for roadmap packages. Below: earlier work and the plan itself;
/// above: other new work (`docs/ai/DECISIONS.md`).
const PACKAGE_DECISIONS: std::ops::RangeInclusive<u32> = 340..=704;

/// The `.md` files directly in `dir`, sorted so failures list in a stable order.
fn markdown_files(dir: &Path) -> Vec<PathBuf> {
    let mut found: Vec<PathBuf> = std::fs::read_dir(dir)
        .unwrap()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x == "md"))
        .collect();
    found.sort();
    found
}

/// The package ID that starts a `##` or `###` heading: capitals and digits, a dash, a number
/// (`CORE-1`, `A11Y-2`). `None` for any other line.
fn heading_id(line: &str) -> Option<&str> {
    let rest = line.strip_prefix("### ").or_else(|| line.strip_prefix("## "))?;
    let id = rest.split(' ').next()?;
    let (prefix, number) = id.split_once('-')?;
    let shaped = !prefix.is_empty()
        && prefix
            .bytes()
            .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit())
        && !number.is_empty()
        && number.bytes().all(|c| c.is_ascii_digit());
    shaped.then_some(id)
}

/// `YYYY-MM-DD`.
fn is_date(text: &str) -> bool {
    let b = text.as_bytes();
    b.len() == 10
        && b.iter().enumerate().all(|(i, c)| {
            if i == 4 || i == 7 {
                *c == b'-'
            } else {
                c.is_ascii_digit()
            }
        })
}

/// What may follow `- Status (ID): `. The status board is a `grep` over these lines, so only
/// the forms `docs/ai/ROADMAP.md` ("Status board") names are allowed.
fn status_is_well_formed(value: &str) -> bool {
    if value == "open" || value.starts_with("open; ") {
        return true;
    }
    for word in ["blocked: ", "dropped: "] {
        if let Some(reason) = value.strip_prefix(word) {
            return !reason.trim().is_empty();
        }
    }
    let Some(done) = value.strip_prefix("done ") else {
        return false;
    };
    let parts: Vec<&str> = done.split(", ").collect();
    let [date, pr, level, rest @ ..] = parts.as_slice() else {
        return false;
    };
    is_date(date)
        && pr
            .strip_prefix("PR ")
            .is_some_and(|n| !n.is_empty() && n.bytes().all(|c| c.is_ascii_digit()))
        && ["level slice", "level usable", "level proven"].contains(level)
        && rest.iter().all(|r| r.ends_with(" pending"))
}

#[test]
fn status_forms() {
    for good in [
        "open",
        "open; waits for the owner",
        "blocked: needs CORE-4",
        "dropped: covered by REN-1 (decision 0331)",
        "done 2026-12-05, PR 130, level usable",
        "done 2026-12-05, PR 130, level slice, OWN-3 pending",
        "done 2026-12-05, PR 130, level usable, script example pending, OWN-2 pending",
    ] {
        assert!(status_is_well_formed(good), "{good}");
    }
    for bad in [
        "",
        "Open",
        "done",
        "done 2026-12-05",
        "done 2026-12-05, PR x, level slice",
        "done 2026-12-05, PR 130, level slice, and more",
        "blocked: ",
    ] {
        assert!(!status_is_well_formed(bad), "{bad}");
    }
}

/// The package whose lines the scanner is reading, and which record lines it has seen. `id`
/// points into the page text, so a `Package` cannot outlive the page it was read from.
struct Package<'a> {
    id: &'a str,
    /// False for the few headings with an ID that are not packages.
    needs_status: bool,
    statuses: u32,
    done: bool,
    has_proof: bool,
}

/// Called when a package's section ends: reports the record lines it lacks.
fn close_package(package: Option<Package>, page: &str, problems: &mut Vec<String>) {
    let Some(p) = package else { return };
    let id = p.id;
    if p.needs_status && p.statuses != 1 {
        problems.push(format!(
            "{page}: {id} needs exactly one `- Status ({id}): ...` line, found {}",
            p.statuses
        ));
    }
    if p.done && !p.has_proof {
        problems.push(format!(
            "{page}: {id} is done without a `- Proof ({id}): ...` line"
        ));
    }
}

/// `rest` is what follows `- Status (`, `- Proof (` or `- Unchecked (`. Returns the text after
/// `ID): ` when the ID is the package being read. A record line under another package's
/// heading returns `None`, which the caller reports.
fn own_record<'a>(rest: &'a str, current: Option<&str>) -> Option<&'a str> {
    let (id, value) = rest.split_once("): ")?;
    (current == Some(id)).then_some(value)
}

#[test]
fn record_lines_belong_to_their_package() {
    assert_eq!(own_record("CORE-1): open", Some("CORE-1")), Some("open"));
    assert_eq!(own_record("CORE-1): open", Some("CORE-2")), None);
    assert_eq!(own_record("CORE-1) open", Some("CORE-1")), None);
    assert_eq!(own_record("CORE-1): open", None), None);
}

/// Decision 0330: many threads edit the roadmap at once, each only under its own package. This
/// holds what they all rely on: every package has one status line in a known form (the status
/// board is a `grep`), a finished package names its proof, record lines sit under the package
/// they name, IDs are unique, and no decision number is set aside twice.
#[test]
fn roadmap_packages_are_well_formed() {
    let root = repo();
    let mut problems: Vec<String> = Vec::new();
    let mut ids: BTreeSet<String> = BTreeSet::new();
    // Decision number -> the package it is set aside for.
    let mut numbers: BTreeMap<u32, String> = BTreeMap::new();
    for page in markdown_files(&root.join(ROADMAP_DIR)) {
        let name = page.file_name().unwrap().to_string_lossy().into_owned();
        if PAGES_WITHOUT_PACKAGES.contains(&name.as_str()) {
            continue;
        }
        let text = std::fs::read_to_string(&page).unwrap();
        let mut package: Option<Package> = None;
        for line in text.lines() {
            if line.starts_with("## ") || line.starts_with("### ") {
                close_package(package.take(), &name, &mut problems);
                if let Some(id) = heading_id(line) {
                    if !ids.insert(id.to_string()) {
                        problems.push(format!("{name}: {id} is the ID of two packages"));
                    }
                    package = Some(Package {
                        id,
                        needs_status: !NOT_PACKAGES.contains(&id),
                        statuses: 0,
                        done: false,
                        has_proof: false,
                    });
                }
                continue;
            }
            // Copied out of `package` (it is a pointer into `text`), so `package` can be
            // borrowed mutably below.
            let current = package.as_ref().map(|p| p.id);
            if let Some(rest) = line.strip_prefix("- Status (") {
                match (own_record(rest, current), package.as_mut()) {
                    (Some(value), Some(p)) => {
                        p.statuses += 1;
                        p.done = value.starts_with("done ");
                        if !status_is_well_formed(value) {
                            problems.push(format!(
                                "{name}: {} has a status the board cannot read: {value}",
                                p.id
                            ));
                        }
                    }
                    _ => problems.push(format!("{name}: status line not under its own package: {line}")),
                }
            } else if let Some(rest) = line
                .strip_prefix("- Proof (")
                .or_else(|| line.strip_prefix("- Unchecked ("))
            {
                match (own_record(rest, current), package.as_mut()) {
                    (Some(value), Some(p)) if !value.trim().is_empty() => {
                        p.has_proof |= line.starts_with("- Proof (");
                    }
                    _ => problems.push(format!(
                        "{name}: record line empty or not under its own package: {line}"
                    )),
                }
            } else if let Some(rest) = line.strip_prefix("- Decisions: ") {
                let owner = current.unwrap_or("no package");
                for item in rest.trim_end_matches('.').split(", ") {
                    match item.parse::<u32>() {
                        Ok(n) if item.len() == 4 && PACKAGE_DECISIONS.contains(&n) => {
                            if let Some(other) = numbers.insert(n, owner.to_string()) {
                                problems.push(format!(
                                    "{name}: decision {item} is set aside for {other} and {owner}"
                                ));
                            }
                        }
                        _ => problems.push(format!(
                            "{name}: {owner} lists `{item}`, not a roadmap decision number"
                        )),
                    }
                }
            }
        }
        close_package(package.take(), &name, &mut problems);
    }
    assert!(
        ids.len() > 100,
        "found only {} packages under {ROADMAP_DIR}",
        ids.len()
    );

    // Decision records: one per number, titled as the index expects, and inside the roadmap's
    // range only when a package set the number aside.
    let mut seen: BTreeMap<u32, String> = BTreeMap::new();
    for record in markdown_files(&root.join("docs/decisions")) {
        let name = record.file_name().unwrap().to_string_lossy().into_owned();
        let digits = name.get(..4).unwrap_or("");
        let Ok(n) = digits.parse::<u32>() else {
            problems.push(format!(
                "docs/decisions/{name}: the name must start with four digits"
            ));
            continue;
        };
        if let Some(other) = seen.get(&n) {
            problems.push(format!("decision {digits} has two records: {other} and {name}"));
        }
        let text = std::fs::read_to_string(&record).unwrap();
        if !text.starts_with(&format!("# {digits}: ")) {
            problems.push(format!(
                "docs/decisions/{name}: the first line must be `# {digits}: Title`"
            ));
        }
        if PACKAGE_DECISIONS.contains(&n) && !numbers.contains_key(&n) {
            problems.push(format!(
                "docs/decisions/{name}: {digits} is a roadmap number on no package's `- Decisions:` line"
            ));
        }
        seen.insert(n, name);
    }
    assert!(problems.is_empty(), "roadmap problems:\n{}", problems.join("\n"));
}

#[test]
fn generated_reference_docs_are_current() {
    let out = Command::new(env!("CARGO_BIN_EXE_sproutyard"))
        .current_dir(repo())
        .args(["docs", "--check", "--json"])
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "run `sproutyard docs` and commit: {} [{}] stderr: {}",
        String::from_utf8_lossy(&out.stdout),
        out.status,
        String::from_utf8_lossy(&out.stderr)
    );
}

/// Decision 0104: `unsafe` only where the engine calls C libraries or the OS, each file
/// listed here with what it calls. Every other crate denies `unsafe_code` through
/// `[workspace.lints]`. Adding a file needs the owner's review first (`docs/ai/RULES.md`).
const UNSAFE_ALLOWED: &[(&str, &str)] = &[
    (
        "crates/engine-cli/src/packaged.rs",
        "Windows console and message box calls",
    ),
    (
        "crates/engine-host/src/alloc.rs",
        "counting global allocator over the system one",
    ),
    (
        "crates/engine-host/src/child.rs",
        "OS process groups and job objects",
    ),
    (
        "crates/engine-host/src/machine.rs",
        "OS idle and CPU time queries",
    ),
    (
        "crates/engine-openxr/src/gpu.rs",
        "OpenXR and Vulkan device sharing with wgpu",
    ),
    (
        "crates/engine-openxr/src/lib.rs",
        "loading the OpenXR runtime library",
    ),
    (
        "crates/engine-render/src/gpu.rs",
        "wgpu's experimental ray query switch",
    ),
    (
        "crates/engine-script/src/lib.rs",
        "reading and writing QuickJS typed array memory",
    ),
    (
        "crates/engine-steam/src/ffi.rs",
        "loading the Steam library's C functions",
    ),
    (
        "crates/engine-steam/src/lib.rs",
        "calling the Steam library's C functions",
    ),
    (
        "crates/engine-synth/tests/realtime.rs",
        "per-thread counting allocator in a test",
    ),
];

#[test]
fn unsafe_code_only_in_listed_ffi_files() {
    let root = repo();
    let mut found = Vec::new();
    for path in files() {
        // This file names the patterns it looks for.
        if path.extension().is_none_or(|e| e != "rs") || path.ends_with("tests/repo_hygiene.rs") {
            continue;
        }
        let Ok(text) = std::fs::read_to_string(&path) else {
            continue;
        };
        let uses = text.lines().any(|l| {
            let code = l.split("//").next().unwrap_or("");
            [
                "unsafe {",
                "unsafe impl",
                "unsafe fn",
                "unsafe extern",
                "allow(unsafe_code)",
            ]
            .iter()
            .any(|p| code.contains(p))
        });
        if uses {
            let rel = path
                .strip_prefix(&root)
                .unwrap()
                .to_string_lossy()
                .replace('\\', "/");
            found.push(rel);
        }
    }
    let allowed: Vec<&str> = UNSAFE_ALLOWED.iter().map(|(f, _)| *f).collect();
    let extra: Vec<&String> = found.iter().filter(|f| !allowed.contains(&f.as_str())).collect();
    assert!(
        extra.is_empty(),
        "unsafe code outside the FFI list (decision 0104; needs the owner's review): {extra:?}"
    );
    let stale: Vec<&&str> = allowed
        .iter()
        .filter(|f| !found.iter().any(|x| x == *f))
        .collect();
    assert!(
        stale.is_empty(),
        "listed files no longer hold unsafe; remove them: {stale:?}"
    );
}

/// Every library and binary root denies `unwrap`, `expect` and `panic!` outside tests
/// (decision 0105, `clippy.toml` allows them in tests) and `.clone()` on reference counts.
#[test]
fn every_crate_root_denies_panicking_shortcuts() {
    let root = repo();
    let lines = [
        "#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic)]",
        "#![deny(clippy::clone_on_ref_ptr)]",
    ];
    let mut missing = Vec::new();
    for path in files() {
        let rel = path
            .strip_prefix(&root)
            .unwrap()
            .to_string_lossy()
            .replace('\\', "/");
        let is_root = (rel.starts_with("crates/") || rel.starts_with("examples/"))
            && (rel.ends_with("/src/lib.rs") || rel.ends_with("/src/main.rs"))
            && rel.matches('/').count() == 3;
        if is_root && !std::fs::read_to_string(&path).is_ok_and(|t| lines.iter().all(|l| t.contains(l))) {
            missing.push(rel);
        }
    }
    assert!(missing.is_empty(), "add {lines:?} to: {missing:?}");
}
