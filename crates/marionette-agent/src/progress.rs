//! Progress and cancel for long operations (decision 0668).
//!
//! A host that can show progress or stop a call (the MCP server) hands the [`crate::Agent`] a
//! [`RunControl`] for the length of one call. Long operations (generation, package builds,
//! performance and stability runs) call [`crate::Agent::step`] between units of work: it sends
//! a [`Progress`] report when the share done has moved, and returns a `agent.cancelled` error
//! once the host has raised the cancel flag, so the operation unwinds with `?` like any other
//! error. Without a control (the CLI, tests, budgets) `step` is one branch and allocates
//! nothing.
//!
//! Progress is presentation: it never enters a state hash and no simulation reads it.

use crate::codes;
use marionette_core::{Diagnostic, Errors};
use std::borrow::Cow;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use tokio::sync::mpsc::UnboundedSender;

/// One report: `done` of `total` units (`total` 0 when not known) and what is running.
#[derive(Debug, Clone, PartialEq)]
pub struct Progress {
    pub done: u64,
    pub total: u64,
    /// Static text in hot loops (no allocation per report); owned where it names a mode.
    pub message: Cow<'static, str>,
}

/// The host's side of one call. The cancel flag is an `Arc<AtomicBool>` because the host
/// raises it from its own thread while the operation holds the agent (the MCP server's
/// mutex): a shared atomic, like a `volatile sig_atomic_t` set from a signal handler, needs no
/// lock. The sender is unbounded so a report never blocks the operation; reports are throttled
/// to about one per percent, so the queue stays short.
#[derive(Debug, Default)]
pub struct RunControl {
    cancel: Arc<AtomicBool>,
    progress: Option<UnboundedSender<Progress>>,
    /// Last percent sent, plus one (0 = nothing sent yet). Atomic only so `step` can take
    /// `&Agent`; one thread touches it.
    last: AtomicU64,
}

impl RunControl {
    /// `cancel` stays with the host; `progress` is `None` when nobody asked for reports.
    pub fn new(cancel: Arc<AtomicBool>, progress: Option<UnboundedSender<Progress>>) -> Self {
        Self {
            cancel,
            progress,
            last: AtomicU64::new(0),
        }
    }

    pub fn cancelled(&self) -> bool {
        self.cancel.load(Ordering::Relaxed)
    }

    /// Sends a report when the percent done changed (always when `total` is 0 or the work is
    /// complete), then fails when cancelled.
    pub(crate) fn step(
        &self,
        done: u64,
        total: u64,
        message: impl FnOnce() -> Cow<'static, str>,
    ) -> Result<(), Errors> {
        if let Some(tx) = &self.progress {
            // `None` when the total is not known (0).
            let percent = (done.min(total) * 100).checked_div(total);
            let fresh = match percent {
                None => true,
                Some(p) => self.last.swap(p + 1, Ordering::Relaxed) != p + 1 || done >= total,
            };
            if fresh {
                // A closed receiver means the host stopped listening; the work goes on.
                let _ = tx.send(Progress {
                    done,
                    total,
                    message: message(),
                });
            }
        }
        if self.cancelled() {
            return Err(cancelled());
        }
        Ok(())
    }
}

/// The error a cancelled operation returns.
pub fn cancelled() -> Errors {
    Diagnostic::error(codes::CANCELLED, "the caller cancelled this operation")
        .fix("run it again; work finished before the stop (files written, cached calls) is kept")
        .into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reports_once_per_percent_and_stops_when_cancelled() {
        let cancel = Arc::new(AtomicBool::new(false));
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        let run = RunControl::new(Arc::clone(&cancel), Some(tx));
        for i in 0..1000 {
            run.step(i, 1000, || "ticks".into()).unwrap();
        }
        run.step(1000, 1000, || "ticks".into()).unwrap();
        let mut n = 0;
        let mut last = None;
        while let Ok(p) = rx.try_recv() {
            n += 1;
            last = Some(p);
        }
        assert_eq!(n, 101, "0..=100 percent");
        assert_eq!(last.map(|p| p.done), Some(1000));
        cancel.store(true, Ordering::Relaxed);
        let err = run.step(1, 0, || "x".into()).unwrap_err();
        assert_eq!(err.0[0].code, codes::CANCELLED);
    }
}
