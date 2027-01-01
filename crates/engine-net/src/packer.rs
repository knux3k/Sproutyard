//! Join snapshots packed off the tick (decision 0815).

use crate::sim::pack_snapshot;
use engine_core::Registry;
use engine_core::sim::StateCapture;
use std::sync::Arc;

/// Packs join snapshots on a thread of its own (decision 0815): the host loop hands it a copy
/// of the state taken on the tick and later takes the finished bytes. The loop owns the
/// packer; the thread owns the registry (shared through an `Arc`, a reference count) and each
/// capture it is given, and sends the bytes back by value.
pub struct Packer {
    to: Option<std::sync::mpsc::Sender<(u64, StateCapture)>>,
    from: Option<std::sync::mpsc::Receiver<(u64, Vec<u8>)>>,
    thread: Option<std::thread::JoinHandle<()>>,
    /// For packing on the loop's thread when no thread could start.
    registry: Arc<Registry>,
}

impl Packer {
    pub fn start(registry: Arc<Registry>) -> Self {
        let (to, work) = std::sync::mpsc::channel::<(u64, StateCapture)>();
        let (done, from) = std::sync::mpsc::channel();
        let shared = Arc::clone(&registry);
        let thread = std::thread::Builder::new()
            .name("snapshot-packer".into())
            .spawn(move || {
                // Ends when the loop drops its sender.
                while let Ok((tick, capture)) = work.recv() {
                    if done.send((tick, pack_snapshot(capture, &shared))).is_err() {
                        break;
                    }
                }
            })
            .ok();
        let ok = thread.is_some();
        Self {
            to: ok.then_some(to),
            from: ok.then_some(from),
            thread,
            registry,
        }
    }

    /// Queues a capture; packs it at once and returns the bytes when there is no thread.
    pub fn submit(&mut self, tick: u64, capture: StateCapture) -> Option<Vec<u8>> {
        let capture = match self.to.as_ref() {
            Some(to) => match to.send((tick, capture)) {
                Ok(()) => return None,
                // The thread is gone: the capture comes back in the error.
                Err(std::sync::mpsc::SendError((_, c))) => c,
            },
            None => capture,
        };
        Some(pack_snapshot(capture, &self.registry))
    }

    /// Snapshots finished since the last call.
    pub fn take(&mut self) -> Vec<(u64, Vec<u8>)> {
        self.from
            .as_ref()
            .map_or_else(Vec::new, |f| f.try_iter().collect())
    }
}

impl Drop for Packer {
    fn drop(&mut self) {
        self.to = None; // the thread's `recv` ends
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}
