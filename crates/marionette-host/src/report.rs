//! What a shipped game keeps about its runs (decision 0612): a rolling log of bounded size,
//! the newest few report folders, and the scrubbing that keeps names and paths out of both.
//!
//! A report is a file the player may choose to send, so it holds no user name, no machine
//! name and no absolute path ([`scrub`]).

use std::fs::{File, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

/// A log file that never grows past twice its bound: `<name>.log` is renamed to
/// `<name>.1.log` (replacing the older one) when the next line would pass `max_bytes`.
pub struct RollingLog {
    path: PathBuf,
    old: PathBuf,
    /// `None` after a failed open or write: logging never stops the game.
    file: Option<File>,
    bytes: u64,
    max_bytes: u64,
}

impl RollingLog {
    /// The bound packaged games use: 1 MiB per file, two files.
    pub const MAX_BYTES: u64 = 1 << 20;
    /// Longest line kept; longer ones are cut.
    pub const LINE_MAX: usize = 2000;

    /// Opens (appends to) `<dir>/<name>.log`, creating the folder.
    pub fn open(dir: &Path, name: &str, max_bytes: u64) -> io::Result<Self> {
        std::fs::create_dir_all(dir)?;
        let path = dir.join(format!("{name}.log"));
        let mut log = Self {
            old: dir.join(format!("{name}.1.log")),
            file: None,
            bytes: 0,
            max_bytes: max_bytes.max(1024),
            path,
        };
        log.reopen()?;
        Ok(log)
    }

    fn reopen(&mut self) -> io::Result<()> {
        let f = OpenOptions::new().create(true).append(true).open(&self.path)?;
        self.bytes = f.metadata()?.len();
        self.file = Some(f);
        Ok(())
    }

    fn rotate(&mut self) -> io::Result<()> {
        // Close before the rename: Windows does not rename a file that is open.
        self.file = None;
        std::fs::rename(&self.path, &self.old)?;
        self.reopen()
    }

    /// Appends `<unix seconds> <text>` as one line (text cut at [`Self::LINE_MAX`] bytes and
    /// line breaks replaced). Write errors are returned and the log keeps trying later.
    pub fn line(&mut self, text: &str) -> io::Result<()> {
        let secs = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .map_or(0, |d| d.as_secs());
        let mut cut = text.len().min(Self::LINE_MAX);
        while !text.is_char_boundary(cut) {
            cut -= 1;
        }
        let line = format!("{secs} {}\n", text[..cut].replace(['\n', '\r'], " | "));
        if self.bytes > 0 && self.bytes + line.len() as u64 > self.max_bytes {
            self.rotate()?;
        }
        if self.file.is_none() {
            self.reopen()?;
        }
        let Some(f) = self.file.as_mut() else {
            return Ok(());
        };
        let r = f.write_all(line.as_bytes()).and_then(|()| f.flush());
        match r {
            Ok(()) => {
                self.bytes += line.len() as u64;
                Ok(())
            }
            Err(e) => {
                self.file = None;
                Err(e)
            }
        }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }
}

/// Removes the oldest folders in `dir` whose names start with `prefix` until `keep` remain.
/// Names must sort by age (a zero-padded time first). Returns how many were removed.
pub fn keep_newest(dir: &Path, prefix: &str, keep: usize) -> usize {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return 0;
    };
    let mut names: Vec<String> = entries
        .flatten()
        .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
        .filter_map(|e| e.file_name().into_string().ok())
        .filter(|n| n.starts_with(prefix))
        .collect();
    if names.len() <= keep {
        return 0;
    }
    names.sort_unstable();
    let drop = names.len() - keep;
    names[..drop]
        .iter()
        .filter(|n| std::fs::remove_dir_all(dir.join(n)).is_ok())
        .count()
}

/// The words a report must not contain on this machine: home and data folders, the user
/// name, the machine name, the running program's folder and the current folder. Longest
/// first, so a folder is removed before the user name inside it.
pub fn private_words() -> Vec<String> {
    let mut words: Vec<String> = [
        "HOME",
        "USERPROFILE",
        "APPDATA",
        "LOCALAPPDATA",
        "XDG_DATA_HOME",
        "XDG_CONFIG_HOME",
        "TEMP",
        "TMP",
        "USER",
        "USERNAME",
        "LOGNAME",
        "COMPUTERNAME",
        "HOSTNAME",
    ]
    .iter()
    .filter_map(|k| std::env::var(k).ok())
    .collect();
    if let Some(dir) = std::env::current_exe()
        .ok()
        .and_then(|e| e.parent().map(Path::to_path_buf))
    {
        words.push(dir.display().to_string());
    }
    if let Ok(dir) = std::env::current_dir() {
        words.push(dir.display().to_string());
    }
    words.push(std::env::temp_dir().display().to_string());
    // Windows names the machine in `COMPUTERNAME` (above); Linux in these files.
    for file in ["/proc/sys/kernel/hostname", "/etc/hostname"] {
        if let Ok(name) = std::fs::read_to_string(file) {
            words.push(name);
        }
    }
    let mut words: Vec<String> = words
        .into_iter()
        .map(|w| w.trim().trim_end_matches(['/', '\\']).to_string())
        // One or two letters would cut ordinary words apart; such a name is not identifying
        // on its own.
        .filter(|w| w.len() >= 3)
        .collect();
    words.sort_by(|a, b| b.len().cmp(&a.len()).then_with(|| a.cmp(b)));
    words.dedup();
    words
}

/// `text` with every word of [`private_words`] replaced by `<private>` and every absolute
/// path cut to `.../<last two parts>` (a `:line:column` after it is kept).
pub fn scrub(text: &str) -> String {
    scrub_with(text, &private_words())
}

/// [`scrub`] with the words given (tests use their own).
pub fn scrub_with(text: &str, words: &[String]) -> String {
    let mut out = text.to_string();
    for w in words {
        if !w.is_empty() && out.contains(w.as_str()) {
            out = out.replace(w.as_str(), "<private>");
        }
    }
    cut_paths(&out)
}

/// Characters that end a path inside running text.
fn ends_path(c: char) -> bool {
    c.is_whitespace()
        || matches!(
            c,
            '"' | '\'' | '`' | '(' | ')' | '<' | '>' | ',' | ';' | '[' | ']' | '{' | '}' | '|'
        )
}

/// Whether an absolute path starts at byte `i` of `s` (after a boundary).
fn path_starts(s: &str, i: usize) -> bool {
    let rest = &s.as_bytes()[i..];
    let before_ok = s[..i]
        .chars()
        .next_back()
        .is_none_or(|c| ends_path(c) || c == '=' || c == ':');
    if !before_ok {
        return false;
    }
    match rest {
        // `/a/...`: at least two parts, so a lone `/` or a fraction is left alone.
        [b'/', c, ..] if c.is_ascii_alphanumeric() || *c == b'.' || *c == b'_' => rest[1..]
            .iter()
            .take_while(|b| !ends_path(char::from(**b)))
            .any(|b| *b == b'/'),
        // `C:\...` or `C:/...`
        [d, b':', b'\\' | b'/', ..] if d.is_ascii_alphabetic() => true,
        // `\\server\share`
        [b'\\', b'\\', ..] => true,
        _ => false,
    }
}

fn cut_paths(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut i = 0;
    while i < s.len() {
        if s.is_char_boundary(i) && path_starts(s, i) {
            let end = s[i..].find(ends_path).map_or(s.len(), |n| i + n);
            out.push_str(&short_path(&s[i..end]));
            i = end;
            continue;
        }
        let Some(c) = s[i..].chars().next() else { break };
        out.push(c);
        i += c.len_utf8();
    }
    out
}

/// `.../<parent>/<file>` plus any `:line:column` suffix of a path token.
fn short_path(token: &str) -> String {
    // Split off a trailing `:12` or `:12:5` (not the drive colon).
    let mut body = token;
    let mut suffix = "";
    while let Some(at) = body.rfind(':') {
        let tail = &body[at + 1..];
        if at > 1 && !tail.is_empty() && tail.bytes().all(|b| b.is_ascii_digit()) {
            suffix = &token[at..];
            body = &body[..at];
        } else {
            break;
        }
    }
    let parts: Vec<&str> = body
        .split(['/', '\\'])
        .filter(|p| !p.is_empty() && !p.ends_with(':'))
        .collect();
    let keep = parts.len().saturating_sub(2);
    format!(".../{}{suffix}", parts[keep..].join("/"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths_and_names_are_removed() {
        let words = vec![
            "/home/someone".to_string(),
            "someone".to_string(),
            "box-7".to_string(),
        ];
        let text = "panicked at /home/someone/.cargo/registry/src/x/wgpu-30/src/lib.rs:12:5 \
                    on box-7, user someone; C:\\Users\\Someone\\AppData\\Roaming\\game\\saves \
                    and crates/marionette-core/src/sim.rs:40 stay; 3/4 too";
        let s = scrub_with(text, &words);
        assert!(
            !s.contains("someone") && !s.contains("Someone") && !s.contains("box-7"),
            "{s}"
        );
        assert!(s.contains(".../src/lib.rs:12:5"), "{s}");
        assert!(s.contains(".../game/saves"), "{s}");
        assert!(
            s.contains("crates/marionette-core/src/sim.rs:40"),
            "relative kept: {s}"
        );
        assert!(s.contains("3/4"), "{s}");
    }

    #[test]
    fn a_log_rotates_within_its_bound() {
        let dir = crate::temp_dir("rolling-log").unwrap();
        for _ in 0..50 {
            let mut log = RollingLog::open(dir.path(), "game", 4096).unwrap();
            for i in 0..40 {
                log.line(&format!("line {i} {}", "x".repeat(60))).unwrap();
            }
        }
        let size = |n: &str| std::fs::metadata(dir.path().join(n)).map_or(0, |m| m.len());
        assert!(size("game.log") <= 4096, "{}", size("game.log"));
        assert!(size("game.1.log") <= 4096 && size("game.1.log") > 0);
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 2);
    }

    #[test]
    fn only_the_newest_folders_stay() {
        let dir = crate::temp_dir("keep-newest").unwrap();
        for i in 0..9 {
            std::fs::create_dir(dir.path().join(format!("crash-{i:03}"))).unwrap();
        }
        std::fs::create_dir(dir.path().join("rolling")).unwrap();
        assert_eq!(keep_newest(dir.path(), "crash-", 3), 6);
        let mut left: Vec<String> = std::fs::read_dir(dir.path())
            .unwrap()
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .collect();
        left.sort();
        assert_eq!(left, ["crash-006", "crash-007", "crash-008", "rolling"]);
    }
}
