//! One piece of work that finishes in the background while the frames go on
//! ([`Jobs::later`], decision 0716).
//!
//! For work that takes many milliseconds once and whose result only the drawing or a cache
//! needs: growing a mesh, baking a texture, decoding a file. The caller keeps the [`Later`]
//! and takes the result on the first tick it is there, so no tick waits for it.
//!
//! Background work runs on threads of its own, not the job pool's, so the tick's jobs never
//! wait behind it. Inside it, use [`Jobs::inline`] for any jobs of its own: the pool is the
//! tick's.
//!
//! The work only goes to the background while frames are drawn: the windowed and headset
//! runs turn [`set_background_work`] on for their length. Everywhere else (headless runs,
//! tests, pictures) and on an inline pool ([`Jobs::inline`]) it runs during [`Jobs::later`],
//! so the result is there at once and every such run sees the same thing.
//!
//! When a background result arrives depends on the machine, so it must not change the
//! simulation: keep it out of the state hash (meshes, caches), or [`Later::wait`] for it at a
//! tick the data chooses.

use crate::Jobs;
use std::panic::{AssertUnwindSafe, catch_unwind, resume_unwind};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, TryRecvError, channel};
use std::sync::{Mutex, OnceLock};

static BACKGROUND: AtomicBool = AtomicBool::new(false);

/// Lets [`Jobs::later`] work in the background (on while frames are drawn; off by default).
pub fn set_background_work(on: bool) {
    BACKGROUND.store(on, Ordering::Relaxed);
}

/// The threads `later` work runs on: their own, not the job pool's, so a tick's jobs never
/// queue behind it (the system shares the cores between both). `None` if no thread starts.
fn background_pool() -> Option<&'static rayon::ThreadPool> {
    static POOL: OnceLock<Option<rayon::ThreadPool>> = OnceLock::new();
    POOL.get_or_init(|| {
        let cores = std::thread::available_parallelism().map_or(2, |n| n.get());
        rayon::ThreadPoolBuilder::new()
            .num_threads((cores / 2).clamp(1, 8))
            .thread_name(|i| format!("marionette-later-{i}"))
            .build()
            .ok()
    })
    .as_ref()
}

/// Whether [`Jobs::later`] works in the background now.
pub fn background_work() -> bool {
    BACKGROUND.load(Ordering::Relaxed)
}

type Outcome<T> = std::thread::Result<T>;

/// A result still being made; see the module docs. `Send` and `Sync` for any `T: Send`, so
/// it can sit in a resource.
#[derive(Debug)]
pub struct Later<T> {
    // Only ever reached through `&mut self` (`get_mut`, no locking): the mutex is there so a
    // `Later` is `Sync` although a channel's receiver is not.
    state: Mutex<State<T>>,
}

#[derive(Debug)]
enum State<T> {
    Running(Receiver<Outcome<T>>),
    Done(Outcome<T>),
    Taken,
}

impl Jobs {
    /// Runs `work` on the background threads and returns at once while [`background_work`]
    /// is on; otherwise (or on an inline pool) runs it now. A panic in `work` comes back on the thread that
    /// takes or waits for the result.
    pub fn later<T, F>(&self, work: F) -> Later<T>
    where
        T: Send + 'static,
        F: FnOnce() -> T + Send + 'static,
    {
        self.later_if(background_work(), work)
    }

    fn later_if<T, F>(&self, background: bool, work: F) -> Later<T>
    where
        T: Send + 'static,
        F: FnOnce() -> T + Send + 'static,
    {
        let run = move || catch_unwind(AssertUnwindSafe(work));
        let state = match &self.pool {
            Some(_) if background && let Some(pool) = background_pool() => {
                let (send, receive) = channel();
                pool.spawn(move || {
                    // The receiver may be gone (the result was not wanted any more).
                    let _ = send.send(run());
                });
                State::Running(receive)
            }
            _ => State::Done(run()),
        };
        Later {
            state: Mutex::new(state),
        }
    }
}

impl<T> Later<T> {
    /// A result that is already there (for callers that sometimes have it at hand).
    pub fn ready(value: T) -> Self {
        Self {
            state: Mutex::new(State::Done(Ok(value))),
        }
    }

    /// Whether the result is there (or was taken). Never waits.
    pub fn is_done(&mut self) -> bool {
        !matches!(self.poll(), State::Running(_))
    }

    /// The result, once: `None` while it is still being made and after it was taken.
    pub fn take(&mut self) -> Option<T> {
        let state = self.poll();
        match std::mem::replace(state, State::Taken) {
            State::Done(outcome) => Some(unwind(outcome)),
            other => {
                *state = other;
                None
            }
        }
    }

    /// Waits for the result. `None` only when it was already taken.
    pub fn wait(self) -> Option<T> {
        match self.state.into_inner().unwrap_or_else(|e| e.into_inner()) {
            State::Running(receive) => receive.recv().ok().map(unwind),
            State::Done(outcome) => Some(unwind(outcome)),
            State::Taken => None,
        }
    }

    /// The state after looking for a finished result.
    fn poll(&mut self) -> &mut State<T> {
        let state = self.state.get_mut().unwrap_or_else(|e| e.into_inner());
        if let State::Running(receive) = state {
            match receive.try_recv() {
                Ok(outcome) => *state = State::Done(outcome),
                Err(TryRecvError::Empty) => {}
                // The pool dropped the work without an answer: nothing will come.
                Err(TryRecvError::Disconnected) => *state = State::Taken,
            }
        }
        state
    }
}

fn unwind<T>(outcome: Outcome<T>) -> T {
    match outcome {
        Ok(value) => value,
        Err(payload) => resume_unwind(payload),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, Barrier};

    #[test]
    fn an_inline_pool_has_the_result_at_once() {
        let mut later = Jobs::inline().later_if(true, || 6 * 7);
        assert!(later.is_done());
        assert_eq!(later.take(), Some(42));
        assert_eq!(later.take(), None);
    }

    #[test]
    fn a_pool_returns_before_the_work_ends_and_hands_the_result_over_once() {
        let jobs = Jobs::with_threads(2);
        let gate = Arc::new(Barrier::new(2));
        let held = Arc::clone(&gate);
        let mut later = jobs.later_if(true, move || {
            held.wait();
            "grown".to_string()
        });
        // The work is held at the gate, so the call must already have returned.
        assert!(!later.is_done());
        assert_eq!(later.take(), None);
        gate.wait();
        assert_eq!(later.wait().as_deref(), Some("grown"));
    }

    #[test]
    fn without_background_work_a_pool_has_the_result_at_once() {
        let mut later = Jobs::with_threads(2).later_if(false, || std::thread::current().id());
        assert!(later.is_done());
        assert_eq!(later.take(), Some(std::thread::current().id()));
    }

    #[test]
    fn a_panic_comes_back_to_the_caller() {
        for (jobs, background) in [(Jobs::inline(), true), (Jobs::with_threads(2), true)] {
            let later = jobs.later_if(background, || -> u32 { std::panic::panic_any("broken") });
            let caught = catch_unwind(AssertUnwindSafe(|| later.wait()));
            assert!(caught.is_err());
        }
    }

    #[test]
    fn a_later_can_sit_in_a_resource() {
        fn shared<T: Send + Sync>() {}
        shared::<Later<Vec<u8>>>();
    }

    #[test]
    fn a_ready_result_needs_no_pool() {
        assert_eq!(Later::ready(5).wait(), Some(5));
    }
}
