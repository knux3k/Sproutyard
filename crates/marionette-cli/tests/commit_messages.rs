//! Commit messages are checked like files (decision 0650, RULES.md rule 9): no name, address
//! or chat/session link, and the AI credit is the plain `Co-Authored-By: Claude` trailer.
//!
//! One check, used twice: this test runs it over the branch's own commits, and the
//! `scripts/git-hooks/commit-msg` hook runs it over one message (the hook sets
//! `MARIONETTE_COMMIT_MESSAGE_FILE`, which turns on `hook_message_is_clean`).

use std::path::{Path, PathBuf};
use std::process::Command;

/// Commits made before this time are not judged, so a branch that was open when the check
/// landed is not failed by what it already holds. Committer date, seconds since 1970.
const JUDGED_FROM: i64 = 1_796_244_600;

/// The only credit line allowed.
const CREDIT: &str = "Co-Authored-By: Claude";

/// Links to a chat, a session or the tool that made the commit.
const LINKS: &[&str] = &["claude.ai/", "claude.com/"];

/// Words that name a model; in a trailer they are forbidden (the credit line is exact).
const MODELS: &[&str] = &["opus", "sonnet", "haiku", "fable", "gpt", "gemini"];

const REMEDY: &str = "Do not rewrite a pushed branch. Start a new branch from main, bring the work \
over as one commit with a clean message, open a new pull request under the same title, and close \
the old one with a line that names the new one. Before pushing, turn the hook on once: \
`git config core.hooksPath scripts/git-hooks`.";

fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .unwrap()
}

fn patterns() -> Vec<String> {
    std::fs::read_to_string(repo().join("docs/ai/forbidden-patterns.txt"))
        .unwrap()
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .map(str::to_lowercase)
        .collect()
}

/// Same shape test as `repo_hygiene.rs`: something before an `@`, a dotted domain after it.
fn has_address(line: &str) -> bool {
    let b = line.as_bytes();
    let local = |c: u8| c.is_ascii_alphanumeric() || b"._%+-".contains(&c);
    let domain = |c: u8| c.is_ascii_alphanumeric() || b".-".contains(&c);
    b.iter().enumerate().any(|(at, c)| {
        if *c != b'@' {
            return false;
        }
        let before = b[..at].iter().rev().take_while(|c| local(**c)).count();
        let after: Vec<u8> = b[at + 1..].iter().take_while(|c| domain(**c)).copied().collect();
        let Some(dot) = after.iter().rposition(|c| *c == b'.') else {
            return false;
        };
        let tld = &after[dot + 1..];
        before > 0 && dot > 0 && tld.len() >= 2 && tld.iter().all(u8::is_ascii_alphabetic)
    })
}

/// `Key: value` with a one-word key, the shape of a trailer.
fn trailer(line: &str) -> Option<(&str, &str)> {
    let (key, value) = line.split_once(": ")?;
    let word = !key.is_empty() && key.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'-');
    word.then_some((key, value))
}

/// The problems of one message, each as `line N: what`.
fn check_message(message: &str, patterns: &[String]) -> Vec<String> {
    let mut problems = Vec::new();
    for (n, line) in message.lines().enumerate() {
        let n = n + 1;
        let lower = line.to_lowercase();
        for p in patterns {
            if lower.contains(p.as_str()) {
                problems.push(format!("line {n}: forbidden pattern `{p}`"));
            }
        }
        if has_address(line) {
            problems.push(format!("line {n}: an address"));
        }
        if LINKS.iter().any(|l| lower.contains(l)) {
            problems.push(format!("line {n}: a link to a chat, a session or a tool"));
        }
        let Some((key, value)) = trailer(line) else {
            continue;
        };
        let key = key.to_lowercase();
        if key == "co-authored-by" {
            if line != CREDIT {
                problems.push(format!("line {n}: the credit must be exactly `{CREDIT}`"));
            }
            continue;
        }
        let value = value.to_lowercase();
        let names_model = |t: &str| {
            t.split(|c: char| !c.is_ascii_alphanumeric())
                .any(|w| MODELS.contains(&w))
        };
        if key.contains("session")
            || key.contains("model")
            || value.contains("session")
            || names_model(&key)
            || names_model(&value)
        {
            problems.push(format!("line {n}: a trailer that names a session or a model"));
        }
    }
    problems
}

/// Messages of the commits in `base..HEAD` that are not merges and were made at or after
/// `from`: `(short id, message)`. `None` when the history needed is not there.
fn branch_messages(root: &Path, base: &str, from: i64) -> Option<Vec<(String, String)>> {
    let out = Command::new("git")
        .arg("-C")
        .arg(root)
        .args(["log", "--no-merges", "--format=%h%x1f%ct%x1f%B%x1e"])
        .arg(format!("{base}..HEAD"))
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&out.stdout).into_owned();
    let mut found = Vec::new();
    for entry in text.split('\x1e') {
        let mut parts = entry.trim_start_matches('\n').splitn(3, '\x1f');
        let (Some(id), Some(time), Some(body)) = (parts.next(), parts.next(), parts.next()) else {
            continue;
        };
        if time.parse::<i64>().is_ok_and(|t| t >= from) {
            found.push((id.to_string(), body.to_string()));
        }
    }
    Some(found)
}

/// Every problem of every commit, each naming the commit.
fn history_problems(messages: &[(String, String)], patterns: &[String]) -> Vec<String> {
    messages
        .iter()
        .flat_map(|(id, body)| {
            check_message(body, patterns)
                .into_iter()
                .map(move |p| format!("commit {id}, {p}"))
        })
        .collect()
}

#[test]
fn branch_commit_messages_are_clean() {
    // CI sets this: it must have fetched the history, so a missing base fails there. A copy
    // of the source without git history has nothing to check and passes.
    let required = std::env::var_os("MARIONETTE_REQUIRE_COMMIT_HISTORY").is_some();
    let Some(messages) = branch_messages(&repo(), "origin/main", JUDGED_FROM) else {
        assert!(
            !required,
            "origin/main is not in the checkout: fetch the full history"
        );
        return;
    };
    let problems = history_problems(&messages, &patterns());
    assert!(
        problems.is_empty(),
        "commit messages break RULES.md rule 9:\n{}\n{REMEDY}",
        problems.join("\n")
    );
}

/// Run by the `commit-msg` hook, which passes the message file in the environment.
#[test]
fn hook_message_is_clean() {
    let Some(file) = std::env::var_os("MARIONETTE_COMMIT_MESSAGE_FILE") else {
        return;
    };
    let text = std::fs::read_to_string(file).unwrap();
    // Git drops lines that start with `#` before it saves the message.
    let message: String = text
        .lines()
        .filter(|l| !l.starts_with('#'))
        .collect::<Vec<_>>()
        .join("\n");
    let problems = check_message(&message, &patterns());
    assert!(
        problems.is_empty(),
        "this commit message breaks RULES.md rule 9:\n{}\nFix the message and commit again.",
        problems.join("\n")
    );
}

#[test]
fn bad_messages_fail_and_clean_ones_pass() {
    let p = patterns();
    let clean = "Add the thing\n\nBody text.\n\nCo-Authored-By: Claude";
    assert!(check_message(clean, &p).is_empty());
    assert!(check_message("Plain subject only", &p).is_empty());
    let link = format!("Add\n\nSession: https://claude.ai/{}/abc", "x");
    assert!(!check_message(&link, &p).is_empty());
    let address = format!("Add\n\nContact a{}example.org", char::from(64));
    assert!(!check_message(&address, &p).is_empty());
    for longer in [
        "Co-Authored-By: Claude Sonnet 5.5",
        "Co-Authored-By: Claude <noreply@example.org>",
        "co-authored-by: Claude",
        "Co-Authored-By: Someone",
    ] {
        assert!(
            !check_message(&format!("Add\n\n{longer}"), &p).is_empty(),
            "{longer}"
        );
    }
    assert!(!check_message("Add\n\nModel: big", &p).is_empty());
    assert!(!check_message("Add\n\nReviewed-By: Opus", &p).is_empty());
    assert!(!check_message("Add\n\nClaude-Session: abc", &p).is_empty());
    assert!(!check_message("Add\n\nSee /home/someone/x", &p).is_empty());
    // Prose that merely mentions words is not a trailer.
    assert!(check_message("Fix the poetry haiku test", &p).is_empty());
}

fn git(dir: &Path, args: &[&str]) {
    let status = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(["-c", "user.name=Marionette Contributors"])
        .args(["-c", "user.email=noreply@marionette.invalid"])
        .args(args)
        .output()
        .unwrap();
    assert!(
        status.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&status.stderr)
    );
}

/// Plants commits in a scratch repository and runs the history check over them, merges and
/// commits before the cutoff left out.
#[test]
fn planted_commits_are_named() {
    let dir = marionette_host::temp_dir("commit-messages").unwrap();
    let d = dir.path();
    git(d, &["init", "-q", "-b", "main"]);
    git(d, &["commit", "-q", "--allow-empty", "-m", "Start"]);
    git(d, &["checkout", "-q", "-b", "work"]);
    let planted = [
        format!("Link\n\nSession: https://claude.ai/{}/abc", "x"),
        format!("Address\n\nBy a{}example.org", char::from(64)),
        "Long credit\n\nCo-Authored-By: Claude Sonnet 5.5".to_string(),
        "Clean\n\nCo-Authored-By: Claude".to_string(),
    ];
    for (i, message) in planted.iter().enumerate() {
        std::fs::write(d.join("f.txt"), i.to_string()).unwrap();
        git(d, &["add", "f.txt"]);
        git(d, &["commit", "-q", "-m", message]);
    }
    let p = patterns();
    let all = branch_messages(d, "main", 0).unwrap();
    assert_eq!(all.len(), 4);
    let problems = history_problems(&all, &p);
    assert!(problems.len() >= 3, "{problems:?}");
    for (id, body) in &all {
        let named = problems.iter().any(|x| x.starts_with(&format!("commit {id},")));
        assert_eq!(named, !body.starts_with("Clean"), "{id}");
    }
    // Everything made before the cutoff is not judged.
    assert!(branch_messages(d, "main", i64::MAX).unwrap().is_empty());
    assert!(branch_messages(d, "no-such-ref", 0).is_none());
}
