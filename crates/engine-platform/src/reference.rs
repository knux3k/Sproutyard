//! A reference server for the HTTP interface of [`HttpPlatform`](crate::HttpPlatform), for
//! tests and for people writing their own server. It keeps everything in memory, serves one
//! player's data per `X-Player` id, and can be told to fail or stall the next requests.
//!
//! [`ReferenceServer::handle`] is the whole behaviour (plug it in as a [`Transport`] through
//! [`Direct`]); [`ReferenceServer::serve`] puts it behind a real TCP socket on 127.0.0.1.
//! Heap data lives in one `Mutex<Data>` owned by the `Arc`ed server; each connection thread
//! borrows it for the length of one request.

use crate::boards::{OfflineBoard, RowRange};
use crate::http::{HttpRequest, HttpResponse, Transport, decode};
use crate::offline::State;
use crate::{BoardRow, MAX_DETAILS};
use std::collections::BTreeMap;
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

#[derive(Default)]
struct Data {
    players: BTreeMap<u64, Player>,
    boards: BTreeMap<String, OfflineBoard>,
}

#[derive(Default)]
struct Player {
    state: State,
    files: BTreeMap<String, (Vec<u8>, u64)>,
}

/// The in-memory server.
#[derive(Default)]
pub struct ReferenceServer {
    data: Mutex<Data>,
    fail_next: AtomicU32,
    stall_next: AtomicU32,
    stall_ms: AtomicU32,
    seen: AtomicU32,
    clock: AtomicU32,
}

/// Biggest request body the TCP front reads.
const MAX_REQUEST: usize = 8 * 1024 * 1024;

fn reply(status: u16, body: impl Into<Vec<u8>>) -> HttpResponse {
    HttpResponse {
        status,
        body: body.into(),
    }
}

impl ReferenceServer {
    pub fn new() -> Arc<Self> {
        Arc::new(Self::default())
    }

    /// The next `n` requests answer 503.
    pub fn fail_next(&self, n: u32) {
        self.fail_next.store(n, Ordering::SeqCst);
    }

    /// The next `n` requests wait `ms` milliseconds before answering (to test time-outs).
    pub fn stall_next(&self, n: u32, ms: u32) {
        self.stall_ms.store(ms, Ordering::SeqCst);
        self.stall_next.store(n, Ordering::SeqCst);
    }

    /// Requests handled so far, failed ones included.
    pub fn requests(&self) -> u32 {
        self.seen.load(Ordering::SeqCst)
    }

    /// Sets what the server calls "now" for file times (seconds); tests use it to make a file
    /// newer than another without sleeping.
    pub fn set_clock(&self, secs: u32) {
        self.clock.store(secs, Ordering::SeqCst);
    }

    fn lock(&self) -> MutexGuard<'_, Data> {
        // A panic in another request must not take the whole server down.
        self.data.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn take(counter: &AtomicU32) -> bool {
        // A compare-exchange loop: the std helper for this was renamed between toolchains.
        let mut n = counter.load(Ordering::SeqCst);
        while n > 0 {
            match counter.compare_exchange(n, n - 1, Ordering::SeqCst, Ordering::SeqCst) {
                Ok(_) => return true,
                Err(now) => n = now,
            }
        }
        false
    }

    /// Answers one request (`player` is the `X-Player` header; 1 when absent).
    pub fn handle(&self, player: u64, req: &HttpRequest) -> HttpResponse {
        self.seen.fetch_add(1, Ordering::SeqCst);
        if Self::take(&self.stall_next) {
            std::thread::sleep(Duration::from_millis(u64::from(
                self.stall_ms.load(Ordering::SeqCst),
            )));
        }
        if Self::take(&self.fail_next) {
            return reply(503, "unavailable");
        }
        let (path, query) = req.path.split_once('?').unwrap_or((&req.path, ""));
        let parts: Vec<&str> = path.trim_start_matches('/').split('/').collect();
        let mut data = self.lock();
        match (req.method, parts.as_slice()) {
            ("GET", ["v1", "achievements"]) => {
                let p = data.players.entry(player).or_default();
                reply(200, serde_json::to_vec(&p.state).unwrap_or_default())
            }
            ("PUT", ["v1", "achievements"]) => match serde_json::from_slice::<State>(&req.body) {
                Ok(s) => {
                    let p = data.players.entry(player).or_default();
                    p.state.unlocked.extend(s.unlocked);
                    p.state.stats = s.stats;
                    reply(204, "")
                }
                Err(e) => reply(400, e.to_string()),
            },
            ("GET", ["v1", "files"]) => {
                let p = data.players.entry(player).or_default();
                let list: Vec<_> = p
                    .files
                    .iter()
                    .map(|(n, (b, m))| serde_json::json!({ "name": n, "size": b.len(), "modified": m }))
                    .collect();
                reply(200, serde_json::to_vec(&list).unwrap_or_default())
            }
            (m, ["v1", "files", name]) => {
                let Some(name) = decode(name) else {
                    return reply(400, "bad name");
                };
                let now = u64::from(self.clock.load(Ordering::SeqCst));
                let p = data.players.entry(player).or_default();
                match m {
                    "GET" => p
                        .files
                        .get(&name)
                        .map_or_else(|| reply(404, ""), |(b, _)| reply(200, b.clone())),
                    "PUT" => {
                        p.files.insert(name, (req.body.clone(), now));
                        reply(204, "")
                    }
                    "DELETE" => {
                        p.files.remove(&name);
                        reply(204, "")
                    }
                    _ => reply(405, ""),
                }
            }
            ("GET", ["v1", "boards", b]) => {
                let Some(b) = decode(b) else {
                    return reply(400, "bad name");
                };
                reply(if data.boards.contains_key(&b) { 200 } else { 404 }, "")
            }
            ("PUT", ["v1", "boards", b]) => {
                let Some(b) = decode(b) else {
                    return reply(400, "bad name");
                };
                #[derive(serde::Deserialize)]
                struct Make {
                    order: crate::SortOrder,
                    display: crate::ScoreDisplay,
                }
                match serde_json::from_slice::<Make>(&req.body) {
                    Ok(m) => {
                        data.boards.entry(b).or_insert(OfflineBoard {
                            order: Some(m.order),
                            display: Some(m.display),
                            rows: Vec::new(),
                        });
                        reply(204, "")
                    }
                    Err(e) => reply(400, e.to_string()),
                }
            }
            ("POST", ["v1", "boards", b, "scores"]) => {
                let Some(b) = decode(b) else {
                    return reply(400, "bad name");
                };
                #[derive(serde::Deserialize)]
                struct Put {
                    name: String,
                    score: i32,
                    keep_best: bool,
                    #[serde(default)]
                    details: Vec<i32>,
                }
                let Ok(p) = serde_json::from_slice::<Put>(&req.body) else {
                    return reply(400, "bad score");
                };
                let Some(board) = data.boards.get_mut(&b) else {
                    return reply(404, "no such board");
                };
                let me = BoardRow {
                    user: player,
                    name: p.name,
                    score: p.score,
                    rank: 0,
                    details: p.details.into_iter().take(MAX_DETAILS).collect(),
                };
                let (changed, rank) = board.put(&me, p.keep_best);
                reply(
                    200,
                    serde_json::json!({ "changed": changed, "rank": rank }).to_string(),
                )
            }
            ("GET", ["v1", "boards", b, "rows"]) => {
                let Some(b) = decode(b) else {
                    return reply(400, "bad name");
                };
                let Some(board) = data.boards.get(&b) else {
                    return reply(404, "no such board");
                };
                let Some(range) = parse_range(query) else {
                    return reply(400, "bad range");
                };
                let rows = board.range(player, range);
                reply(200, serde_json::json!({ "rows": rows }).to_string())
            }
            _ => reply(404, "no such route"),
        }
    }

    /// Serves on a free 127.0.0.1 port until the returned handle is dropped.
    pub fn serve(self: &Arc<Self>) -> std::io::Result<Serving> {
        let listener = TcpListener::bind("127.0.0.1:0")?;
        listener.set_nonblocking(true)?;
        let addr = listener.local_addr()?;
        let stop = Arc::new(AtomicBool::new(false));
        let (server, flag) = (Arc::clone(self), Arc::clone(&stop));
        let thread = std::thread::spawn(move || {
            while !flag.load(Ordering::SeqCst) {
                match listener.accept() {
                    Ok((conn, _)) => {
                        let server = Arc::clone(&server);
                        std::thread::spawn(move || {
                            let _ = server.connection(conn);
                        });
                    }
                    Err(_) => std::thread::sleep(Duration::from_millis(2)),
                }
            }
        });
        Ok(Serving {
            addr,
            stop,
            thread: Some(thread),
        })
    }

    fn connection(&self, mut conn: TcpStream) -> std::io::Result<()> {
        conn.set_nonblocking(false)?;
        conn.set_read_timeout(Some(Duration::from_secs(5)))?;
        let mut buf = Vec::new();
        let mut chunk = [0u8; 4096];
        let head_end = loop {
            if let Some(i) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                break i;
            }
            let n = conn.read(&mut chunk)?;
            if n == 0 || buf.len() > 64 * 1024 {
                return Ok(());
            }
            buf.extend_from_slice(&chunk[..n]);
        };
        let head = String::from_utf8_lossy(&buf[..head_end]).into_owned();
        let mut lines = head.lines();
        let mut first = lines.next().unwrap_or("").split(' ');
        let (method, path) = (first.next().unwrap_or(""), first.next().unwrap_or("/"));
        let (mut len, mut player) = (0usize, 1u64);
        for l in lines {
            if let Some((k, v)) = l.split_once(':') {
                match k.trim().to_ascii_lowercase().as_str() {
                    "content-length" => len = v.trim().parse().unwrap_or(0),
                    "x-player" => player = v.trim().parse().unwrap_or(1),
                    _ => {}
                }
            }
        }
        if len > MAX_REQUEST {
            return conn.write_all(
                b"HTTP/1.1 413 Payload Too Large\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
            );
        }
        let mut body = buf[head_end + 4..].to_vec();
        while body.len() < len {
            let n = conn.read(&mut chunk)?;
            if n == 0 {
                break;
            }
            body.extend_from_slice(&chunk[..n]);
        }
        body.truncate(len);
        let method = match method {
            "GET" => "GET",
            "PUT" => "PUT",
            "POST" => "POST",
            "DELETE" => "DELETE",
            _ => "OTHER",
        };
        let r = self.handle(
            player,
            &HttpRequest {
                method,
                path: path.to_string(),
                body,
            },
        );
        let head = format!(
            "HTTP/1.1 {} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
            r.status,
            r.body.len()
        );
        conn.write_all(head.as_bytes())?;
        conn.write_all(&r.body)
    }
}

fn parse_range(q: &str) -> Option<RowRange> {
    let get = |k: &str| q.split('&').find_map(|p| p.strip_prefix(k)?.strip_prefix('='));
    if get("friends").is_some() {
        return Some(RowRange::Friends);
    }
    if let Some(a) = get("around") {
        let (b, c) = a.split_once(',')?;
        return Some(RowRange::AroundPlayer {
            before: b.parse().ok()?,
            after: c.parse().ok()?,
        });
    }
    Some(RowRange::Global {
        from: get("from")?.parse().ok()?,
        to: get("to")?.parse().ok()?,
    })
}

/// A running TCP front; the server stops when this is dropped.
pub struct Serving {
    addr: SocketAddr,
    stop: Arc<AtomicBool>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl Serving {
    /// `http://127.0.0.1:<port>`
    pub fn url(&self) -> String {
        format!("http://{}", self.addr)
    }
}

impl Drop for Serving {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

/// A [`Transport`] that calls a [`ReferenceServer`] in the same process, no sockets.
pub struct Direct {
    pub server: Arc<ReferenceServer>,
    pub player: u64,
}

impl Transport for Direct {
    fn send(&mut self, request: &HttpRequest) -> Result<HttpResponse, String> {
        Ok(self.server.handle(self.player, request))
    }
}
