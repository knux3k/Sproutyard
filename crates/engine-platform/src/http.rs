//! [`HttpPlatform`]: achievements, stats, cloud files and leaderboards against a small HTTP
//! interface, for games sold outside stores (decision 0574).
//!
//! Ownership: the platform owns a local [`OfflinePlatform`] folder (the cache the game reads
//! and writes at once) and a worker thread that owns the [`Transport`]. Jobs go to the worker
//! through a bounded queue; answers come back through a channel that [`HttpPlatform::pump`]
//! (and `poll`) empties. In C terms: a producer/consumer ring buffer between the game thread
//! and one I/O thread, and the game never waits on the I/O side. A tick calls only
//! `try_send` and `try_recv`: a dead server, a slow one or a full queue never blocks it.
//!
//! What the server has not confirmed is written down in `<dir>/unsent.json` and sent again by
//! [`HttpPlatform::pull`], in a later run too. A file or stat in that list is this machine's:
//! a pull leaves it alone, and takes everything else from the server as it is there. No clocks
//! are compared (decision 0775).
//!
//! Requests are bounded: each has a timeout (the transport's), at most [`HttpConfig::retries`]
//! retries with doubling back-off up to [`HttpConfig::max_delay`], bodies under
//! [`HttpConfig::max_file`], and at most [`HttpConfig::queue`] jobs wait. Retries happen on
//! transport errors, 429 and 5xx; other 4xx answers are final.
//!
//! The interface (JSON, every request carries `X-Player: <id>` and, when set,
//! `Authorization: Bearer <token>`; names are percent-encoded):
//!
//! | Request | Meaning | Answer |
//! | --- | --- | --- |
//! | `GET /v1/achievements` | the player's state | `{"unlocked":[ids],"stats":{id:number}}` |
//! | `PUT /v1/achievements` | same body; unlocked ids are merged, stats replaced | 2xx |
//! | `GET /v1/files` | the cloud files | `[{"name","size","modified"}]` (seconds since 1970) |
//! | `GET`/`PUT`/`DELETE /v1/files/{name}` | one file's bytes | 2xx; `GET` of a missing file 404 |
//! | `GET /v1/boards/{board}` | does the board exist | 200 or 404 |
//! | `PUT /v1/boards/{board}` | make it: `{"order":"Ascending"\|"Descending","display":"Numeric"\|...}` | 2xx |
//! | `POST /v1/boards/{board}/scores` | `{"name","score","keep_best","details"}` | `{"changed":bool,"rank":n}` |
//! | `GET /v1/boards/{board}/rows?from=1&to=10` or `?around=2,2` or `?friends=1` | rows | `{"rows":[BoardRow]}` |
//!
//! Presence is not sent anywhere (nobody on a bare server sees it): it is kept locally.

use crate::boards::{
    BoardEvent, BoardRequest, BoardRow, Leaderboards, MAX_DETAILS, Presence, RowRange, ScoreDisplay,
    SortOrder, check_board_name,
};
use crate::offline::{OfflinePlatform, State};
use crate::{Achievements, CloudFiles, PlatformError, Result, StatValue, check_name, codes};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicUsize, Ordering};
use std::sync::mpsc::{Receiver, Sender, SyncSender, TryRecvError, TrySendError, channel, sync_channel};
use std::time::Duration;

/// One request to the server. `path` includes the query.
#[derive(Clone, Debug, PartialEq)]
pub struct HttpRequest {
    pub method: &'static str,
    pub path: String,
    pub body: Vec<u8>,
}

/// One answer. Non-2xx answers are data, not errors.
#[derive(Clone, Debug, PartialEq)]
pub struct HttpResponse {
    pub status: u16,
    pub body: Vec<u8>,
}

/// Sends requests. An `Err` is a failure to get any answer (refused, reset, timed out).
/// Implementations must bound their wait: the worker thread has no other timer.
pub trait Transport: Send + 'static {
    fn send(&mut self, request: &HttpRequest) -> std::result::Result<HttpResponse, String>;
}

/// Limits of the HTTP backend.
#[derive(Clone, Debug)]
pub struct HttpConfig {
    /// Retries after the first attempt.
    pub retries: u32,
    /// Wait before the first retry; doubles each time.
    pub base_delay: Duration,
    pub max_delay: Duration,
    /// Jobs that may wait for the worker; more are dropped and counted.
    pub queue: usize,
    /// Largest cloud file in bytes, for writes and downloads.
    pub max_file: usize,
}

impl Default for HttpConfig {
    fn default() -> Self {
        Self {
            retries: 4,
            base_delay: Duration::from_millis(250),
            max_delay: Duration::from_secs(8),
            queue: 64,
            max_file: 4 * 1024 * 1024,
        }
    }
}

/// What the worker did so far.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct HttpStats {
    /// Jobs that got a final answer from the server.
    pub done: u32,
    /// Jobs that gave up (every attempt failed or the server refused).
    pub failed: u32,
    /// Jobs dropped because the queue was full.
    pub dropped: u32,
}

#[derive(Default)]
struct Shared {
    stop: AtomicBool,
    /// Jobs queued or running.
    pending: AtomicUsize,
    done: AtomicU32,
    failed: AtomicU32,
}

enum Job {
    Achievements(Vec<u8>, u64),
    PutFile(String, Vec<u8>, u64),
    DeleteFile(String, u64),
    Pull,
    Find {
        request: BoardRequest,
        board: String,
        create: Option<(SortOrder, ScoreDisplay)>,
    },
    Upload {
        request: BoardRequest,
        board: String,
        body: Vec<u8>,
    },
    Download {
        request: BoardRequest,
        board: String,
        query: String,
    },
}

enum Back {
    Board(BoardEvent),
    State(State),
    File {
        name: String,
        data: Vec<u8>,
    },
    /// How a change went: the file (`None`: the achievements), its number, and whether the
    /// server has it.
    Sent(Option<String>, u64, bool),
}

/// A local change the server has not confirmed.
#[derive(Clone, Copy, Default, Serialize, Deserialize)]
struct Change {
    /// Tells it from an earlier change of the same thing that is still on its way.
    #[serde(skip)]
    number: u64,
    /// The worker has it.
    #[serde(skip)]
    on_its_way: bool,
}

const UNSENT: &str = "unsent.json";

/// Every such change, kept on disk.
#[derive(Default, Serialize, Deserialize)]
struct Unsent {
    #[serde(default)]
    achievements: Option<Change>,
    #[serde(default)]
    files: BTreeMap<String, Change>,
    #[serde(skip)]
    last: u64,
}

impl Unsent {
    /// A damaged list counts as empty: what it named goes up with its next change.
    fn open(dir: &Path) -> Self {
        std::fs::read(dir.join(UNSENT))
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default()
    }

    fn save(&self, local: &mut OfflinePlatform) {
        local.note(UNSENT, &serde_json::to_vec(self).unwrap_or_default());
    }

    /// Notes a change of `name` (`None`: the achievements) and returns its number.
    fn add(&mut self, name: Option<&str>, local: &mut OfflinePlatform) -> u64 {
        self.last += 1;
        let change = Change {
            number: self.last,
            on_its_way: false,
        };
        let known = match name {
            None => self.achievements.replace(change),
            Some(n) => self.files.insert(n.to_string(), change),
        };
        if known.is_none() {
            self.save(local);
        }
        self.last
    }

    fn get_mut(&mut self, name: Option<&str>) -> Option<&mut Change> {
        match name {
            None => self.achievements.as_mut(),
            Some(n) => self.files.get_mut(n),
        }
    }

    /// The worker is done with change `number` of `name`.
    fn sent(&mut self, name: Option<&str>, number: u64, ok: bool, local: &mut OfflinePlatform) {
        let Some(change) = self.get_mut(name).filter(|c| c.number == number) else {
            return; // changed again meanwhile
        };
        change.on_its_way = false;
        if ok {
            match name {
                None => self.achievements = None,
                Some(n) => {
                    self.files.remove(n);
                }
            }
            // Not written down: it is sent once more, no harm.
            self.save(local);
        }
    }
}

/// The HTTP backend. Not `Sync`: one game thread uses it, the worker is its own.
pub struct HttpPlatform {
    local: OfflinePlatform,
    unsent: Unsent,
    jobs: SyncSender<Job>,
    back: Receiver<Back>,
    shared: Arc<Shared>,
    worker: Option<std::thread::JoinHandle<()>>,
    max_file: usize,
    dropped: u32,
    next_request: BoardRequest,
    answers: Vec<BoardEvent>,
    player: (u64, String),
}

impl HttpPlatform {
    /// `dir` is the local cache folder (same layout as [`OfflinePlatform`]); `transport`
    /// moves to the worker thread.
    pub fn new<T: Transport>(
        dir: impl Into<std::path::PathBuf>,
        transport: T,
        config: HttpConfig,
    ) -> Result<Self> {
        let dir = dir.into();
        let unsent = Unsent::open(&dir);
        let mut local = OfflinePlatform::open(dir)?;
        local.set_player(1, "Player");
        let (jobs, rx) = sync_channel(config.queue.max(1));
        let (tx, back) = channel();
        let shared = Arc::new(Shared::default());
        let max_file = config.max_file;
        let w = Worker {
            transport,
            config,
            shared: Arc::clone(&shared),
            tx,
        };
        let worker = std::thread::Builder::new()
            .name("platform-http".into())
            .spawn(move || w.run(rx))
            .map_err(|e| PlatformError::new(codes::IO, format!("worker thread: {e}")))?;
        Ok(Self {
            local,
            unsent,
            jobs,
            back,
            shared,
            worker: Some(worker),
            max_file,
            dropped: 0,
            next_request: 0,
            answers: Vec::new(),
            player: (1, "Player".into()),
        })
    }

    /// The id and name rows are filed under (also sent as `X-Player` by [`Network`]).
    pub fn set_player(&mut self, id: u64, name: &str) {
        self.local.set_player(id, name);
        self.player = (id, name.to_string());
    }

    fn queue(&mut self, job: Job) -> bool {
        self.shared.pending.fetch_add(1, Ordering::SeqCst);
        match self.jobs.try_send(job) {
            Ok(()) => true,
            Err(TrySendError::Full(_) | TrySendError::Disconnected(_)) => {
                self.shared.pending.fetch_sub(1, Ordering::SeqCst);
                self.dropped += 1;
                false
            }
        }
    }

    /// Sends again what the server has not confirmed, then asks it for its achievements and
    /// cloud files, which reach the local cache through [`HttpPlatform::pump`]. Call at
    /// start-up and now and then.
    pub fn pull(&mut self) {
        // What the worker finished since the last pump is not sent twice.
        self.pump();
        let waiting: Vec<String> = self
            .unsent
            .files
            .iter()
            .filter(|(_, c)| !c.on_its_way)
            .map(|(n, _)| n.clone())
            .collect();
        for name in waiting {
            // One that cannot be read now is tried at the next pull.
            if let Ok(data) = self.local.read(&name) {
                let number = self.unsent.add(Some(&name), &mut self.local);
                self.send_file(&name, data, number);
            }
        }
        if self.unsent.achievements.is_some_and(|c| !c.on_its_way) {
            let number = self.unsent.add(None, &mut self.local);
            self.send_achievements(number);
        }
        self.queue(Job::Pull);
    }

    /// Queues change `number` of a file: its bytes, or `None` when it was deleted.
    fn send_file(&mut self, name: &str, data: Option<Vec<u8>>, number: u64) {
        let queued = self.queue(match data {
            Some(data) => Job::PutFile(name.to_string(), data, number),
            None => Job::DeleteFile(name.to_string(), number),
        });
        if let Some(c) = self.unsent.get_mut(Some(name)) {
            c.on_its_way = queued;
        }
    }

    fn send_achievements(&mut self, number: u64) {
        let body = self.local.state_json();
        let queued = self.queue(Job::Achievements(body, number));
        if let Some(c) = self.unsent.get_mut(None) {
            c.on_its_way = queued;
        }
    }

    /// Applies what the worker has brought back (never waits). Called by `poll`; call it
    /// directly when only achievements or files are in use.
    pub fn pump(&mut self) {
        loop {
            match self.back.try_recv() {
                Ok(Back::Board(e)) => self.answers.push(e),
                Ok(Back::State(remote)) => {
                    for id in &remote.unlocked {
                        let _ = self.local.unlock(id);
                    }
                    let ours = self.unsent.achievements.is_some();
                    for (id, v) in remote.stats {
                        if !ours || matches!(self.local.stat(&id), Ok(None)) {
                            let _ = self.local.set_stat(&id, v);
                        }
                    }
                }
                Ok(Back::File { name, data }) => {
                    let same = matches!(self.local.read(&name), Ok(Some(mine)) if mine == data);
                    if !same && !self.unsent.files.contains_key(&name) {
                        let _ = self.local.keep(&name, Some(&data));
                    }
                }
                Ok(Back::Sent(name, number, ok)) => {
                    self.unsent.sent(name.as_deref(), number, ok, &mut self.local);
                }
                Err(TryRecvError::Empty | TryRecvError::Disconnected) => break,
            }
        }
    }

    /// True when the worker has nothing queued or running.
    pub fn idle(&self) -> bool {
        self.shared.pending.load(Ordering::SeqCst) == 0
    }

    /// Waits until idle or `limit` passed (for tests and shutdown, never for a tick).
    pub fn wait_idle(&self, limit: Duration) -> bool {
        let end = std::time::Instant::now() + limit;
        while !self.idle() {
            if std::time::Instant::now() >= end {
                return false;
            }
            std::thread::sleep(Duration::from_millis(2));
        }
        true
    }

    pub fn stats(&self) -> HttpStats {
        HttpStats {
            done: self.shared.done.load(Ordering::SeqCst),
            failed: self.shared.failed.load(Ordering::SeqCst),
            dropped: self.dropped,
        }
    }

    fn request(&mut self) -> BoardRequest {
        self.next_request += 1;
        self.next_request
    }

    /// Answers a board request at once, as a failure.
    fn refuse(&mut self, event: BoardEvent) {
        self.answers.push(event);
    }
}

impl Drop for HttpPlatform {
    fn drop(&mut self) {
        // The worker checks `stop` between attempts, so the join waits for one request.
        self.shared.stop.store(true, Ordering::SeqCst);
        let (dead, _) = sync_channel(1);
        drop(std::mem::replace(&mut self.jobs, dead));
        if let Some(w) = self.worker.take() {
            let _ = w.join();
        }
    }
}

impl Achievements for HttpPlatform {
    fn unlock(&mut self, id: &str) -> Result<bool> {
        self.local.unlock(id)
    }
    fn is_unlocked(&self, id: &str) -> Result<bool> {
        self.local.is_unlocked(id)
    }
    fn clear(&mut self, id: &str) -> Result<()> {
        self.local.clear(id)
    }
    fn set_stat(&mut self, id: &str, value: StatValue) -> Result<()> {
        self.local.set_stat(id, value)
    }
    fn stat(&self, id: &str) -> Result<Option<StatValue>> {
        self.local.stat(id)
    }
    /// Saves locally, then queues the whole state for the server.
    fn store(&mut self) -> Result<()> {
        let number = self.unsent.add(None, &mut self.local);
        // The error may be an earlier write's: the server gets the state either way.
        let kept = self.local.store();
        self.send_achievements(number);
        kept
    }
}

impl CloudFiles for HttpPlatform {
    fn enabled(&self) -> bool {
        self.local.enabled()
    }
    fn write(&mut self, name: &str, data: &[u8]) -> Result<()> {
        check_name(name)?;
        if data.len() > self.max_file {
            return Err(PlatformError::new(
                codes::TOO_BIG,
                format!(
                    "cloud file {name:?} of {} bytes: at most {}",
                    data.len(),
                    self.max_file
                ),
            ));
        }
        self.local.need_cloud()?;
        let number = self.unsent.add(Some(name), &mut self.local);
        self.local.keep(name, Some(data))?;
        self.send_file(name, Some(data.to_vec()), number);
        self.local.file_error()
    }
    fn read(&self, name: &str) -> Result<Option<Vec<u8>>> {
        self.local.read(name)
    }
    fn delete(&mut self, name: &str) -> Result<()> {
        check_name(name)?;
        self.local.need_cloud()?;
        let number = self.unsent.add(Some(name), &mut self.local);
        self.local.keep(name, None)?;
        self.send_file(name, None, number);
        self.local.file_error()
    }
    /// Waits for the local folder, not for the server.
    fn flush(&mut self) -> Result<()> {
        self.local.flush()
    }
    fn list(&self) -> Result<Vec<(String, u64)>> {
        self.local.list()
    }
    fn modified(&self, name: &str) -> Result<Option<u64>> {
        self.local.modified(name)
    }
}

impl Leaderboards for HttpPlatform {
    fn find(&mut self, board: &str, create: Option<(SortOrder, ScoreDisplay)>) -> BoardRequest {
        let request = self.request();
        let job = Job::Find {
            request,
            board: board.to_string(),
            create,
        };
        if check_board_name(board).is_err() || !self.queue(job) {
            self.refuse(BoardEvent::Found {
                request,
                board: board.to_string(),
                found: false,
            });
        }
        request
    }

    fn upload(&mut self, board: &str, score: i32, keep_best: bool, details: &[i32]) -> BoardRequest {
        let request = self.request();
        let details: Vec<i32> = details.iter().take(MAX_DETAILS).copied().collect();
        let body = serde_json::json!({
            "name": self.player.1, "score": score, "keep_best": keep_best, "details": details,
        });
        let job = Job::Upload {
            request,
            board: board.to_string(),
            body: body.to_string().into_bytes(),
        };
        if check_board_name(board).is_err() || !self.queue(job) {
            self.refuse(BoardEvent::Uploaded {
                request,
                board: board.to_string(),
                ok: false,
                changed: false,
                rank: 0,
            });
        }
        request
    }

    fn download(&mut self, board: &str, range: RowRange) -> BoardRequest {
        let request = self.request();
        let query = match range {
            RowRange::Global { from, to } => format!("from={from}&to={to}"),
            RowRange::AroundPlayer { before, after } => format!("around={before},{after}"),
            RowRange::Friends => "friends=1".to_string(),
        };
        let job = Job::Download {
            request,
            board: board.to_string(),
            query,
        };
        if check_board_name(board).is_err() || !self.queue(job) {
            self.refuse(BoardEvent::Rows {
                request,
                board: board.to_string(),
                rows: Vec::new(),
            });
        }
        request
    }

    fn poll(&mut self) -> Vec<BoardEvent> {
        self.pump();
        std::mem::take(&mut self.answers)
    }
}

impl Presence for HttpPlatform {
    fn set_presence(&mut self, key: &str, value: &str) -> Result<()> {
        self.local.set_presence(key, value)
    }
    fn clear_presence(&mut self) {
        self.local.clear_presence();
    }
}

/// Percent-encodes one path segment.
pub(crate) fn encode(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// The reverse of [`encode`]; bytes that are not valid UTF-8 afterwards give `None`.
pub(crate) fn decode(s: &str) -> Option<String> {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' {
            let hex = s.get(i + 1..i + 3)?;
            out.push(u8::from_str_radix(hex, 16).ok()?);
            i += 3;
        } else {
            out.push(b[i]);
            i += 1;
        }
    }
    String::from_utf8(out).ok()
}

#[derive(Deserialize)]
struct RemoteFile {
    name: String,
    size: u64,
}

#[derive(Deserialize)]
struct ScoreAnswer {
    changed: bool,
    rank: i32,
}

#[derive(Deserialize)]
struct RowsAnswer {
    rows: Vec<BoardRow>,
}

struct Worker<T: Transport> {
    transport: T,
    config: HttpConfig,
    shared: Arc<Shared>,
    tx: Sender<Back>,
}

impl<T: Transport> Worker<T> {
    fn run(mut self, rx: Receiver<Job>) {
        while let Ok(job) = rx.recv() {
            if !self.shared.stop.load(Ordering::SeqCst) {
                let ok = self.job(job);
                let counter = if ok {
                    &self.shared.done
                } else {
                    &self.shared.failed
                };
                counter.fetch_add(1, Ordering::SeqCst);
            }
            self.shared.pending.fetch_sub(1, Ordering::SeqCst);
        }
    }

    /// Sends with retries; `None` when every attempt failed or the platform is closing. A
    /// final answer (also a 4xx) is returned as is.
    fn call(&mut self, method: &'static str, path: String, body: Vec<u8>) -> Option<HttpResponse> {
        let req = HttpRequest { method, path, body };
        let mut delay = self.config.base_delay;
        for attempt in 0..=self.config.retries {
            if self.shared.stop.load(Ordering::SeqCst) {
                return None;
            }
            match self.transport.send(&req) {
                Ok(r) if r.status < 500 && r.status != 429 => return Some(r),
                _ => {}
            }
            if attempt < self.config.retries {
                self.sleep(delay);
                delay = (delay * 2).min(self.config.max_delay);
            }
        }
        None
    }

    /// Sleeps in short slices so that closing the platform is not held up by a back-off.
    fn sleep(&self, total: Duration) {
        let end = std::time::Instant::now() + total;
        while std::time::Instant::now() < end && !self.shared.stop.load(Ordering::SeqCst) {
            std::thread::sleep(Duration::from_millis(2).min(total));
        }
    }

    fn json<V: for<'de> Deserialize<'de>>(r: &HttpResponse) -> Option<V> {
        serde_json::from_slice(&r.body).ok()
    }

    fn job(&mut self, job: Job) -> bool {
        match job {
            Job::Achievements(body, number) => {
                let r = self.call("PUT", "/v1/achievements".into(), body);
                self.sent(None, number, r.is_some_and(|r| r.status < 300))
            }
            Job::PutFile(name, data, number) => {
                let r = self.call("PUT", format!("/v1/files/{}", encode(&name)), data);
                self.sent(Some(name), number, r.is_some_and(|r| r.status < 300))
            }
            Job::DeleteFile(name, number) => {
                let r = self.call("DELETE", format!("/v1/files/{}", encode(&name)), Vec::new());
                let gone = r.is_some_and(|r| r.status < 300 || r.status == 404);
                self.sent(Some(name), number, gone)
            }
            Job::Pull => self.pull(),
            Job::Find {
                request,
                board,
                create,
            } => {
                let path = format!("/v1/boards/{}", encode(&board));
                let r = match create {
                    Some((order, display)) => {
                        let body = serde_json::json!({ "order": order, "display": display });
                        self.call("PUT", path, body.to_string().into_bytes())
                    }
                    None => self.call("GET", path, Vec::new()),
                };
                let found = r.is_some_and(|r| r.status < 300);
                let _ = self.tx.send(Back::Board(BoardEvent::Found {
                    request,
                    board,
                    found,
                }));
                found
            }
            Job::Upload { request, board, body } => {
                let r = self.call("POST", format!("/v1/boards/{}/scores", encode(&board)), body);
                let ans = r
                    .filter(|r| r.status < 300)
                    .and_then(|r| Self::json::<ScoreAnswer>(&r));
                let ok = ans.is_some();
                let (changed, rank) = ans.map_or((false, 0), |a| (a.changed, a.rank));
                let _ = self.tx.send(Back::Board(BoardEvent::Uploaded {
                    request,
                    board,
                    ok,
                    changed,
                    rank,
                }));
                ok
            }
            Job::Download {
                request,
                board,
                query,
            } => {
                let r = self.call(
                    "GET",
                    format!("/v1/boards/{}/rows?{query}", encode(&board)),
                    Vec::new(),
                );
                let ans = r
                    .filter(|r| r.status < 300)
                    .and_then(|r| Self::json::<RowsAnswer>(&r));
                let ok = ans.is_some();
                let rows = ans.map(|a| a.rows).unwrap_or_default();
                let _ = self
                    .tx
                    .send(Back::Board(BoardEvent::Rows { request, board, rows }));
                ok
            }
        }
    }

    /// Tells the game thread how a change went.
    fn sent(&self, name: Option<String>, number: u64, ok: bool) -> bool {
        let _ = self.tx.send(Back::Sent(name, number, ok));
        ok
    }

    fn pull(&mut self) -> bool {
        let Some(state) = self
            .call("GET", "/v1/achievements".into(), Vec::new())
            .filter(|r| r.status < 300)
            .and_then(|r| Self::json::<State>(&r))
        else {
            return false;
        };
        let _ = self.tx.send(Back::State(state));
        let Some(files) = self
            .call("GET", "/v1/files".into(), Vec::new())
            .filter(|r| r.status < 300)
            .and_then(|r| Self::json::<Vec<RemoteFile>>(&r))
        else {
            return false;
        };
        for f in files {
            if f.size > self.config.max_file as u64 || check_name(&f.name).is_err() {
                continue;
            }
            let Some(r) = self.call("GET", format!("/v1/files/{}", encode(&f.name)), Vec::new()) else {
                return false;
            };
            if r.status < 300 && r.body.len() <= self.config.max_file {
                let _ = self.tx.send(Back::File {
                    name: f.name,
                    data: r.body,
                });
            }
        }
        true
    }
}

/// HTTPS (or plain HTTP for a local server) through `ureq`; cargo feature `net`.
#[cfg(feature = "net")]
pub struct Network {
    agent: ureq::Agent,
    base: String,
    token: Option<String>,
    player: u64,
    max_body: u64,
}

#[cfg(feature = "net")]
impl Network {
    /// `base` is the server's address without a trailing slash, e.g. `https://scores.example`.
    /// `timeout` bounds each request, connect to last byte.
    pub fn new(base: &str, token: Option<&str>, player: u64, timeout: Duration, max_body: u64) -> Self {
        let config = ureq::Agent::config_builder()
            .http_status_as_error(false)
            .timeout_global(Some(timeout))
            .user_agent("sproutyard-engine")
            .build();
        Self {
            agent: config.into(),
            base: base.trim_end_matches('/').to_string(),
            token: token.map(str::to_string),
            player,
            max_body,
        }
    }
}

#[cfg(feature = "net")]
impl Transport for Network {
    fn send(&mut self, request: &HttpRequest) -> std::result::Result<HttpResponse, String> {
        let mut b = ureq::http::Request::builder()
            .method(request.method)
            .uri(format!("{}{}", self.base, request.path))
            .header("X-Player", self.player.to_string());
        if let Some(t) = &self.token {
            b = b.header("Authorization", format!("Bearer {t}"));
        }
        let req = b
            .body(request.body.clone())
            .map_err(|e| format!("bad request: {e}"))?;
        let mut resp = self.agent.run(req).map_err(|e| e.to_string())?;
        let status = resp.status().as_u16();
        let body = resp
            .body_mut()
            .with_config()
            .limit(self.max_body)
            .read_to_vec()
            .map_err(|e| e.to_string())?;
        Ok(HttpResponse { status, body })
    }
}
