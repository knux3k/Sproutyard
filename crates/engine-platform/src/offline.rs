//! [`OfflinePlatform`]: achievements, stats and cloud files in a local folder.
//!
//! Layout: `<dir>/achievements.json` (unlocked ids and stats, written by `store`) and
//! `<dir>/cloud/<name>` (one file per cloud file). Writes go to a temporary name first and are
//! renamed into place, so a crash leaves the old or the new file, never half of one. A thread of
//! its own writes them (decision 0779); dropping the platform waits for it.
//! Leaderboards live in `<dir>/leaderboards.json` (written on each upload) with the player as
//! the only row-holder; presence is kept in memory only.

use crate::boards::{
    BoardEvent, BoardRequest, BoardRow, Leaderboards, MAX_DETAILS, OfflineBoard, Presence, RowRange,
    ScoreDisplay, SortOrder, check_board_name, check_presence,
};
use crate::writer::Writer;
use crate::{Achievements, CloudFiles, PlatformError, Result, StatValue, check_name, codes};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

#[derive(Default, Serialize, Deserialize)]
pub(crate) struct State {
    pub unlocked: BTreeSet<String>,
    pub stats: BTreeMap<String, StatValue>,
}

pub struct OfflinePlatform {
    dir: PathBuf,
    state: State,
    cloud_enabled: bool,
    boards: Option<BTreeMap<String, OfflineBoard>>,
    found: BTreeSet<String>,
    answers: Vec<BoardEvent>,
    next_request: BoardRequest,
    presence: BTreeMap<String, String>,
    files: Writer,
    player: (u64, String),
}

pub(crate) fn io(path: &Path, e: std::io::Error) -> PlatformError {
    PlatformError::new(codes::IO, format!("{}: {e}", path.display()))
}

pub(crate) fn write_atomic(path: &Path, data: &[u8]) -> Result<()> {
    // The same bytes are there and were flushed. Games store achievements that did not change.
    if std::fs::metadata(path).is_ok_and(|m| m.len() == data.len() as u64)
        && std::fs::read(path).is_ok_and(|old| old == data)
    {
        return Ok(());
    }
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| io(parent, e))?;
    }
    let tmp = path.with_extension("tmp-write");
    // On disk before the rename: a power cut must not leave an empty file under the real name.
    let write = || -> std::io::Result<()> {
        let mut f = std::fs::File::create(&tmp)?;
        std::io::Write::write_all(&mut f, data)?;
        f.sync_all()
    };
    write().map_err(|e| io(&tmp, e))?;
    std::fs::rename(&tmp, path).map_err(|e| io(path, e))
}

impl OfflinePlatform {
    /// Opens (or starts) the platform folder `dir`.
    pub fn open(dir: impl Into<PathBuf>) -> Result<Self> {
        let dir = dir.into();
        let path = dir.join("achievements.json");
        let state = match std::fs::read(&path) {
            Ok(b) => match serde_json::from_slice(&b) {
                Ok(state) => state,
                // A file that does not parse (cut off by a power cut, edited by hand) would
                // fail every start: it is set aside beside the new one, which starts empty.
                Err(_) => {
                    let aside = dir.join("achievements.json.damaged");
                    std::fs::rename(&path, &aside).map_err(|e| io(&aside, e))?;
                    State::default()
                }
            },
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => State::default(),
            Err(e) => return Err(io(&path, e)),
        };
        Ok(Self {
            dir,
            state,
            cloud_enabled: true,
            boards: None,
            found: BTreeSet::new(),
            answers: Vec::new(),
            next_request: 0,
            presence: BTreeMap::new(),
            files: Writer::default(),
            player: (1, "Player".into()),
        })
    }

    /// The id and name the offline leaderboards file the player's rows under.
    pub fn set_player(&mut self, id: u64, name: &str) {
        self.player = (id, name.to_string());
    }

    /// The unlocked ids and stats as the JSON the HTTP backend sends (`PUT /v1/achievements`).
    pub(crate) fn state_json(&self) -> Vec<u8> {
        serde_json::to_vec(&self.state).unwrap_or_default()
    }

    /// What [`Presence`] was last given (offline nobody sees it; tests read it here).
    pub fn presence(&self) -> &BTreeMap<String, String> {
        &self.presence
    }

    fn boards(&mut self) -> &mut BTreeMap<String, OfflineBoard> {
        let dir = &self.dir;
        self.boards.get_or_insert_with(|| {
            // A missing or unreadable file starts empty boards (they are a local stand-in).
            std::fs::read(dir.join("leaderboards.json"))
                .ok()
                .and_then(|b| serde_json::from_slice(&b).ok())
                .unwrap_or_default()
        })
    }

    fn save_boards(&mut self) {
        let text = serde_json::to_vec_pretty(self.boards()).unwrap_or_default();
        self.files.put(self.dir.join("leaderboards.json"), Some(&text));
    }

    /// Puts a cloud file (`None`: its deletion) in line. An error is a refusal of this call;
    /// what went wrong with earlier files is [`OfflinePlatform::file_error`].
    pub(crate) fn keep(&mut self, name: &str, data: Option<&[u8]>) -> Result<()> {
        self.need_cloud()?;
        self.files.put(self.cloud_path(name)?, data);
        Ok(())
    }

    /// Puts the platform's own note `file` in line, no later than an earlier version of it that
    /// still waits: it is on disk before the files put in line after it.
    pub(crate) fn note(&mut self, file: &str, data: &[u8]) {
        self.files.put_in_place(self.dir.join(file), data);
    }

    /// The first file that could not be written since the last call, once.
    pub(crate) fn file_error(&self) -> Result<()> {
        self.files.error()
    }

    fn request(&mut self) -> BoardRequest {
        self.next_request += 1;
        self.next_request
    }

    /// Turns the simulated cloud off (as a player who disabled it).
    pub fn set_cloud_enabled(&mut self, on: bool) {
        self.cloud_enabled = on;
    }

    fn cloud_path(&self, name: &str) -> Result<PathBuf> {
        check_name(name)?;
        Ok(self.dir.join("cloud").join(name))
    }

    pub(crate) fn need_cloud(&self) -> Result<()> {
        if self.cloud_enabled {
            Ok(())
        } else {
            Err(PlatformError::new(codes::UNAVAILABLE, "cloud storage is off"))
        }
    }
}

impl Achievements for OfflinePlatform {
    fn unlock(&mut self, id: &str) -> Result<bool> {
        Ok(self.state.unlocked.insert(id.to_string()))
    }
    fn is_unlocked(&self, id: &str) -> Result<bool> {
        Ok(self.state.unlocked.contains(id))
    }
    fn clear(&mut self, id: &str) -> Result<()> {
        self.state.unlocked.remove(id);
        Ok(())
    }
    fn set_stat(&mut self, id: &str, value: StatValue) -> Result<()> {
        self.state.stats.insert(id.to_string(), value);
        Ok(())
    }
    fn stat(&self, id: &str) -> Result<Option<StatValue>> {
        Ok(self.state.stats.get(id).copied())
    }
    fn store(&mut self) -> Result<()> {
        let text = serde_json::to_vec_pretty(&self.state).unwrap_or_default();
        self.files.put(self.dir.join("achievements.json"), Some(&text));
        self.file_error()
    }
}

impl CloudFiles for OfflinePlatform {
    fn enabled(&self) -> bool {
        self.cloud_enabled
    }
    fn write(&mut self, name: &str, data: &[u8]) -> Result<()> {
        self.keep(name, Some(data))?;
        self.file_error()
    }
    fn read(&self, name: &str) -> Result<Option<Vec<u8>>> {
        self.need_cloud()?;
        let p = self.cloud_path(name)?;
        if let Some(job) = self.files.pending(&p) {
            return Ok(job.data.map(|d| d.to_vec()));
        }
        match std::fs::read(&p) {
            Ok(b) => Ok(Some(b)),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(io(&p, e)),
        }
    }
    fn delete(&mut self, name: &str) -> Result<()> {
        // In line behind the writes: one still running would bring the file back.
        self.keep(name, None)?;
        self.file_error()
    }
    fn flush(&mut self) -> Result<()> {
        self.files.flush()
    }
    fn modified(&self, name: &str) -> Result<Option<u64>> {
        self.need_cloud()?;
        let p = self.cloud_path(name)?;
        let secs =
            |at: std::time::SystemTime| at.duration_since(std::time::UNIX_EPOCH).ok().map(|d| d.as_secs());
        if let Some(job) = self.files.pending(&p) {
            return Ok(job.data.and_then(|_| secs(job.at)));
        }
        let meta = match std::fs::metadata(&p) {
            Ok(m) => m,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(io(&p, e)),
        };
        let at = meta.modified().map_err(|e| io(&p, e))?;
        Ok(secs(at))
    }
    fn list(&self) -> Result<Vec<(String, u64)>> {
        self.need_cloud()?;
        let dir = self.dir.join("cloud");
        let mut out = BTreeMap::new();
        // Asked before the folder is read: a job that ends in between is then in both.
        let pending = self.files.pending_in(&dir);
        let entries = match std::fs::read_dir(&dir) {
            Ok(r) => Some(r),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
            Err(e) => return Err(io(&dir, e)),
        };
        for e in entries.into_iter().flatten().flatten() {
            let name = e.file_name().to_string_lossy().into_owned();
            if name.ends_with(".tmp-write") {
                continue;
            }
            let len = e.metadata().map(|m| m.len()).unwrap_or(0);
            out.insert(name, len);
        }
        for (name, len) in pending {
            match len {
                Some(len) => out.insert(name, len),
                None => out.remove(&name),
            };
        }
        Ok(out.into_iter().collect())
    }
}

impl Leaderboards for OfflinePlatform {
    fn find(&mut self, board: &str, create: Option<(SortOrder, ScoreDisplay)>) -> BoardRequest {
        let request = self.request();
        let found = check_board_name(board).is_ok() && {
            let boards = self.boards();
            match (boards.get_mut(board), create) {
                (Some(_), _) => true,
                (None, Some((order, display))) => {
                    boards.insert(
                        board.to_string(),
                        OfflineBoard {
                            order: Some(order),
                            display: Some(display),
                            rows: Vec::new(),
                        },
                    );
                    true
                }
                (None, None) => false,
            }
        };
        if found {
            self.found.insert(board.to_string());
            if create.is_some() {
                self.save_boards();
            }
        }
        self.answers.push(BoardEvent::Found {
            request,
            board: board.to_string(),
            found,
        });
        request
    }

    fn upload(&mut self, board: &str, score: i32, keep_best: bool, details: &[i32]) -> BoardRequest {
        let request = self.request();
        let me = BoardRow {
            user: self.player.0,
            name: self.player.1.clone(),
            score,
            rank: 0,
            details: details.iter().take(MAX_DETAILS).copied().collect(),
        };
        let known = self.found.contains(board);
        let put = if known {
            self.boards().get_mut(board).map(|b| b.put(&me, keep_best))
        } else {
            None
        };
        if put.is_some() {
            self.save_boards();
        }
        let event = match put {
            // Kept in memory for this run; a file that cannot be written is the next `store`'s
            // error.
            Some((changed, rank)) => BoardEvent::Uploaded {
                request,
                board: board.to_string(),
                ok: true,
                changed,
                rank,
            },
            None => BoardEvent::Uploaded {
                request,
                board: board.to_string(),
                ok: false,
                changed: false,
                rank: 0,
            },
        };
        self.answers.push(event);
        request
    }

    fn download(&mut self, board: &str, range: RowRange) -> BoardRequest {
        let request = self.request();
        let me = self.player.0;
        let rows = if self.found.contains(board) {
            self.boards()
                .get(board)
                .map(|b| b.range(me, range))
                .unwrap_or_default()
        } else {
            Vec::new()
        };
        self.answers.push(BoardEvent::Rows {
            request,
            board: board.to_string(),
            rows,
        });
        request
    }

    fn poll(&mut self) -> Vec<BoardEvent> {
        std::mem::take(&mut self.answers)
    }
}

impl Presence for OfflinePlatform {
    fn set_presence(&mut self, key: &str, value: &str) -> Result<()> {
        check_presence(key, value)?;
        self.presence.insert(key.to_string(), value.to_string());
        Ok(())
    }
    fn clear_presence(&mut self) {
        self.presence.clear();
    }
}
