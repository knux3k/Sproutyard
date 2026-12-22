//! One paid call and its line in the spend ledger (decision 0771).
//!
//! The price is reserved before anything is sent and settled afterwards, so a call that fails,
//! or a process that dies, still counts what the service may have billed. A job that was
//! started and not finished keeps its id in the ledger: the same request made again within a
//! day goes on with that job instead of paying for a new one.

use crate::spend::{self, Entry, Job};
use crate::{ProviderCaps, Request, SpendCap, codes};
use engine_core::{Diagnostic, Errors};
use std::cell::RefCell;
use std::path::{Path, PathBuf};

/// How long an unfinished job is taken up again, in seconds. Qwen forgets a job after 24 hours,
/// Tripo after seven days.
pub const RESUME_SECONDS: u64 = 24 * 3600;

/// A call in progress. Providers tell it what was started and what it cost; the ledger line
/// follows. Free calls have no ledger and keep nothing.
pub struct Call<'a> {
    ledger: Option<&'a Path>,
    /// This call's ledger line. A `RefCell` because the provider holds `&Ctx`, a shared
    /// pointer, while it reports progress.
    entry: RefCell<Entry>,
    /// Held while the call runs, so no other run takes up its jobs. Last: dropping the call
    /// lets go of it.
    _running: Option<Running>,
}

/// The claim on one request: a locked file beside the ledger, removed at the end. Taken and
/// removed under the ledger's lock, so nobody can hold a file that is already gone.
struct Running {
    ledger: PathBuf,
    path: PathBuf,
    file: Option<std::fs::File>,
}

impl Running {
    /// `None` when another run is making the same request. The caller holds the ledger's lock.
    fn claim(ledger: &Path, hash: &str) -> Result<Option<Self>, Errors> {
        let mut name = ledger.as_os_str().to_os_string();
        name.push(format!(".{}.run", &hash[..16]));
        let path = PathBuf::from(name);
        let file = spend::open_lock_file(ledger, &path)?;
        match file.try_lock() {
            Ok(()) => Ok(Some(Self {
                ledger: ledger.to_path_buf(),
                path,
                file: Some(file),
            })),
            Err(std::fs::TryLockError::WouldBlock) => Ok(None),
            Err(std::fs::TryLockError::Error(e)) => Err(spend::lock_error(ledger, &e)),
        }
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        // Without the ledger's lock the file stays; the next run of the request reuses it.
        if let Ok(_held) = spend::lock(&self.ledger) {
            self.file = None;
            let _ = std::fs::remove_file(&self.path);
        }
    }
}

/// Step name of a job that was billed, or may have been, and whose id never arrived. It
/// cannot be collected; it only counts.
const LOST: &str = "lost";

impl<'a> Call<'a> {
    /// A call that costs nothing and writes nothing.
    pub fn free() -> Self {
        Self {
            ledger: None,
            entry: RefCell::new(Entry::default()),
            _running: None,
        }
    }

    /// Reserves `estimate_usd` in the ledger, or takes up the unfinished call for the same
    /// request. The cap is checked and the line written under the ledger's lock, so two runs
    /// cannot both take the last of it. A request whose job another run is waiting for is
    /// refused as [`codes::BUSY`]; text requests have no job and never wait.
    pub fn reserve(
        ledger: &'a Path,
        cap: &SpendCap,
        caps: &ProviderCaps,
        provider: &str,
        model: &str,
        request: &Request,
        estimate_usd: f64,
    ) -> Result<Self, Errors> {
        // Declared before the lock, so an early return lets go of the lock first: dropping a
        // claim takes that lock itself.
        let mut running = None;
        let _held = spend::lock(ledger)?;
        let entries = spend::entries(ledger)?;
        let hash = request_hash(provider, model, request);
        if !matches!(request, Request::Text(_)) {
            running = Running::claim(ledger, &hash)?;
            if running.is_none() {
                return Err(
                    Diagnostic::error(codes::BUSY, "another run is making this same request")
                        .fix("wait for it, or change the request")
                        .into(),
                );
            }
        }
        let now = now();
        let entry = match find_unfinished(&entries, &hash, now) {
            Some(e) => {
                // Copied: the ledger's lines are dropped here.
                let mut e = e.clone();
                // A step whose answer was lost is asked for again, so its price is counted
                // beside the reservation.
                let mut lost = 0.0;
                for j in e.jobs.iter_mut().filter(|j| j.id.is_empty()) {
                    j.step = LOST.into();
                    lost += j.usd;
                }
                let more = e.estimate_usd + lost - e.cost_usd;
                if more > 0.0 {
                    spend::check_for(cap, caps, provider, &entries, 0.0, more)?;
                    e.cost_usd += more;
                    spend::append(ledger, &e)?;
                }
                e
            }
            None => {
                spend::check_for(cap, caps, provider, &entries, 0.0, estimate_usd)?;
                let e = Entry {
                    provider: provider.into(),
                    model: model.into(),
                    kind: request.kind(),
                    cost_usd: estimate_usd,
                    estimate_usd,
                    call: call_id(&hash),
                    request: hash,
                    open: true,
                    at: now,
                    jobs: Vec::new(),
                };
                spend::append(ledger, &e)?;
                e
            }
        };
        Ok(Self {
            ledger: Some(ledger),
            entry: RefCell::new(entry),
            _running: running,
        })
    }

    /// The id of a job of an earlier try that is still to be collected.
    pub fn job(&self, step: &str) -> Option<String> {
        let e = self.entry.borrow();
        e.jobs
            .iter()
            .find(|j| j.step == step && !j.id.is_empty())
            .map(|j| j.id.clone()) // the line stays borrowed only here
    }

    /// The service took `step`, or may have: it costs `usd` unless the job fails.
    pub fn billed(&self, step: &str, usd: f64) {
        self.set(step, "", usd);
    }

    /// The service named the job of `step`. Written at once, so a crash loses nothing.
    pub fn started(&self, step: &str, id: &str, usd: f64) -> Result<(), Errors> {
        self.set(step, id, usd);
        self.save()
    }

    /// The service says the job of `step` failed: it bills nothing for it.
    pub fn failed(&self, step: &str) {
        self.set(step, "", 0.0);
    }

    fn set(&self, step: &str, id: &str, usd: f64) {
        let mut e = self.entry.borrow_mut();
        let job = Job {
            step: step.into(),
            id: id.into(),
            usd,
        };
        match e.jobs.iter_mut().find(|j| j.step == step) {
            Some(j) => *j = job,
            None => e.jobs.push(job),
        }
    }

    fn save(&self) -> Result<(), Errors> {
        let Some(ledger) = self.ledger else {
            return Ok(());
        };
        let _held = spend::lock(ledger)?;
        spend::append(ledger, &self.entry.borrow())
    }

    fn billed_so_far(&self) -> f64 {
        self.entry.borrow().jobs.iter().fold(0.0, |sum, j| sum + j.usd)
    }

    /// The call returned its file or text. Lost jobs of earlier tries count on top.
    pub fn settle(&self, cost_usd: f64) -> Result<(), Errors> {
        self.close(cost_usd.max(self.billed_so_far()))
    }

    /// The call failed. A job that may still finish keeps the line open for the next try; in
    /// every other case the line ends at what the started jobs cost. Returns whether the job
    /// was kept.
    pub fn fail(&self, why: &Errors) -> Result<bool, Errors> {
        let may_finish = why
            .0
            .iter()
            .any(|d| d.code == codes::HTTP || d.code == codes::JOB_TIMEOUT);
        let kept = may_finish && self.entry.borrow().jobs.iter().any(|j| !j.id.is_empty());
        if kept {
            self.save()?;
        } else {
            self.close(self.billed_so_far())?;
        }
        Ok(kept && self.ledger.is_some())
    }

    fn close(&self, cost_usd: f64) -> Result<(), Errors> {
        {
            let mut e = self.entry.borrow_mut();
            e.open = false;
            e.cost_usd = cost_usd;
        }
        self.save()
    }
}

fn find_unfinished<'e>(entries: &'e [Entry], hash: &str, now: u64) -> Option<&'e Entry> {
    entries.iter().rev().find(|e| {
        e.open
            && e.request == hash
            && e.jobs.iter().any(|j| !j.id.is_empty())
            && now.saturating_sub(e.at) < RESUME_SECONDS
    })
}

/// Whether making this request goes on with a job that is already paid for, so it needs no
/// room under the cap.
pub fn is_unfinished(entries: &[Entry], provider: &str, model: &str, request: &Request) -> bool {
    find_unfinished(entries, &request_hash(provider, model, request), now()).is_some()
}

fn now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

/// A name no other call in this ledger has.
fn call_id(hash: &str) -> String {
    use std::sync::atomic::{AtomicU64, Ordering};
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    let n = NEXT.fetch_add(1, Ordering::Relaxed);
    let seed = format!("{hash} {nanos} {} {n}", std::process::id());
    crate::sha256_hex(seed.as_bytes())[..16].to_string()
}

/// Everything that reaches the service, as one hash: the ledger holds no prompt.
fn request_hash(provider: &str, model: &str, request: &Request) -> String {
    let what = match request {
        Request::Text(t) => serde_json::json!([t.system, t.prompt, t.max_tokens, t.answer]),
        Request::Image(i) => serde_json::json!([i.prompt, i.width, i.height]),
        Request::Model(m) => serde_json::json!([
            m.prompt,
            m.image_url,
            m.image_png.as_deref().map(crate::sha256_hex),
            m.rig
        ]),
    };
    let all = serde_json::json!([provider, model, request.kind().as_str(), what]);
    crate::sha256_hex(all.to_string().as_bytes())
}
