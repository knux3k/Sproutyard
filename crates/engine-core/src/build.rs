//! Building a world off the thread that ticks (decision 0909).
//!
//! A scene change or a save load builds a whole new world: the scene is parsed, every
//! module's [`crate::Module::init`] runs, and only then does the world replace the running
//! one. That can take far longer than a frame. A host that keeps drawing (a window, a
//! headset) asks the [`Sim`](crate::Sim) to build on a worker instead
//! ([`Sim::begin_scene_change`](crate::Sim::begin_scene_change),
//! [`Sim::begin_restore`](crate::Sim::begin_restore)), keeps submitting frames, and runs no
//! tick until [`Sim::poll_build`](crate::Sim::poll_build) has put the new world in place.
//!
//! The build also sets up the new world's schedule (decision 1005): each module's systems,
//! their queries and the run order. Left to the world's first tick, that made it the longest.
//!
//! Two halves, as in C a worker that fills a struct and a main loop that swaps a pointer:
//! - [`SceneBuild`]: everything the build reads, owned and `Send` (a shared registry and
//!   module list, the new scene folder, the tick and random state, the scene text or the
//!   snapshot). `SceneBuild::run` makes the new world and runs every init; nothing in it
//!   touches the running world.
//! - The commit, on the thread that ticks (`Sim::poll_build`): what reads the old world
//!   (each module's `carry_over`, the event log, the game state and adds of the tick that
//!   asked, the rest of that tick).
//!
//! The promise to games, kept by this split: one world's inits run one at a time, in
//! registration order, on one thread, with that world to themselves. That thread may be
//! neither the one that ticks nor the one that draws, so an init leaves nothing bound to its
//! thread. On the web (`wasm32`) the build runs on the page's thread, inside the call.
//!
//! What a thread notes for itself crosses with the build through [`ThreadCarrier`]s: a
//! crate that keeps a thread-local a build must see (or must hand back, such as the note a
//! panic hook takes) registers one.
//!
//! Ownership: the `Sim` owns at most one `BuildThread`; dropping it (a closed window) tells
//! the build to stop after the init it is in, waits for that, and drops the half-built world,
//! so no thread outlives the `Sim`.

use crate::builtin::SimClock;
use crate::error::Errors;
use crate::module::{Modules, SimSnapshot};
use crate::registry::Registry;
use crate::rng::SimRng;
use crate::sim::NewWorld;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

/// The build thread's stack: as large as a stability soak's (decision 0909), since inits
/// run scripts, bakes and deep scene loads the frame thread's stack was sized for.
pub const BUILD_STACK: usize = 64 << 20;
/// The build thread's name, as panics and profilers show it.
pub const BUILD_THREAD: &str = "sproutyard-world-build";

/// Work that moves a thread's note to another thread: made on one thread, run on the other.
pub type Carry = Box<dyn FnOnce() + Send>;

/// A thread-local that a world build must carry across its thread (decision 0909).
/// `into_build` runs on the thread that asks for the build and returns what the build thread
/// then runs first; `out_of_build` runs on the build thread after the build (also after a
/// panic in it) and returns what the asking thread runs when it takes the result.
#[derive(Clone, Copy)]
pub struct ThreadCarrier {
    /// Names the carrier: adding one of the same name again replaces it.
    pub name: &'static str,
    /// On the asking thread: what the build thread runs before the build.
    pub into_build: fn() -> Option<Carry>,
    /// On the build thread, after the build: what the asking thread runs on taking it.
    pub out_of_build: fn() -> Option<Carry>,
}

static CARRIERS: Mutex<Vec<ThreadCarrier>> = Mutex::new(Vec::new());

/// Registers `carrier` for every later world build (once per process is enough).
pub fn add_thread_carrier(carrier: ThreadCarrier) {
    let mut list = CARRIERS.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    list.retain(|c| c.name != carrier.name);
    list.push(carrier);
}

/// The carriers now registered (a short copy, so no lock is held while they run).
fn carriers() -> Vec<ThreadCarrier> {
    CARRIERS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .to_vec()
}

/// What a build makes its world from.
pub(crate) enum Source {
    /// A changed-to scene: its file's text, or why it could not be read.
    Text(Result<String, String>),
    /// A changed-to scene's file, read on the build thread.
    File(PathBuf),
    /// A save or snapshot to restore. Shared, so a step that must finish the restore itself
    /// still has it.
    Snapshot(Arc<SimSnapshot>),
    /// A snapshot still to be read (a save file read and migrated, decision 0919), then
    /// restored; its scene folder is found from it against `start`, the start folder.
    Read { read: ReadParsed, start: PathBuf },
}

/// Reads the snapshot a restore builds from, on the build thread (decision 0919): a save
/// host reads and migrates its file here. Owned and `Send`; it reads nothing of the running
/// world.
pub type ReadSnapshot = Box<dyn FnOnce() -> crate::error::Result<SimSnapshot> + Send>;

/// [`ReadSnapshot`] that may hand over the scene parsed (decision 1004); with it, the
/// snapshot's scene text is not read.
pub type ReadParsed =
    Box<dyn FnOnce() -> crate::error::Result<(SimSnapshot, Option<crate::scene::Scene>)> + Send>;

/// Everything a world build reads, owned; see the module docs. `Send`.
pub struct SceneBuild {
    pub(crate) registry: Arc<Registry>,
    pub(crate) modules: Modules,
    /// The new world's scene folder (its `SceneDir`).
    pub(crate) dir: PathBuf,
    pub(crate) rng: SimRng,
    pub(crate) clock: SimClock,
    pub(crate) source: Source,
    /// Set when the build is no longer wanted: no more inits start.
    pub(crate) cancel: Arc<AtomicBool>,
}

/// What a build gives back to the commit.
pub(crate) enum Outcome {
    /// Boxed: a world is large and the outcome moves between threads.
    Built(Box<NewWorld>),
    /// The scene file could not be read (the `error` of `scene_change_failed` as it was).
    ReadFailed(String),
    Failed(Errors),
    /// Told to stop; the half-built world was dropped.
    Cancelled,
    /// A world restored from a snapshot read on the build thread, with the snapshot's tick and
    /// scene folder, which the commit needs.
    Restored {
        world: Box<NewWorld>,
        tick: u64,
        dir: PathBuf,
    },
}

impl SceneBuild {
    /// Builds the world: the scene, then every module's init in registration order (and, for
    /// a snapshot, each module's saved bytes). Runs on whatever thread calls it.
    pub(crate) fn run(self) -> Outcome {
        if let Source::Read { .. } = &self.source {
            return self.run_read();
        }
        let cancel = Some(self.cancel.as_ref());
        let parts = crate::sim::BuildParts {
            registry: &self.registry,
            modules: &self.modules,
            dir: &self.dir,
            cancel,
        };
        let read;
        let text = match &self.source {
            Source::Text(text) => text,
            Source::File(file) => {
                read = crate::sim::read_scene(file);
                &read
            }
            Source::Snapshot(snap) => {
                let built = crate::sim::snapshot_world(&parts, snap, None);
                return self.outcome(built);
            }
            Source::Read { .. } => return Outcome::Cancelled,
        };
        let built = match text {
            // A copy of a failed read's short message (rare).
            Err(e) => return Outcome::ReadFailed(e.to_string()),
            Ok(text) => crate::sim::world_from(&parts, None, self.rng, self.clock, |world| {
                crate::scene::load(text, None, &self.registry, world)
            })
            .map(|world| NewWorld::new(&parts, world)),
        };
        self.outcome(built)
    }

    /// Reads the snapshot, then builds its world in its own scene folder.
    fn run_read(self) -> Outcome {
        let Source::Read { read, start } = self.source else {
            return Outcome::Cancelled;
        };
        let (snap, scene) = match read() {
            Ok(read) => read,
            Err(e) => return Outcome::Failed(e),
        };
        if self.cancel.load(Ordering::Relaxed) {
            return Outcome::Cancelled;
        }
        let dir = crate::sim::snapshot_dir(&start, &snap);
        let parts = crate::sim::BuildParts {
            registry: &self.registry,
            modules: &self.modules,
            dir: &dir,
            cancel: Some(self.cancel.as_ref()),
        };
        let built = crate::sim::snapshot_world(&parts, &snap, scene);
        if self.cancel.load(Ordering::Relaxed) {
            return Outcome::Cancelled;
        }
        match built {
            Ok(world) => Outcome::Restored {
                world: Box::new(world),
                tick: snap.tick,
                dir,
            },
            Err(e) => Outcome::Failed(e),
        }
    }

    fn outcome(&self, built: crate::error::Result<NewWorld>) -> Outcome {
        if self.cancel.load(Ordering::Relaxed) {
            return Outcome::Cancelled;
        }
        match built {
            Ok(world) => Outcome::Built(Box::new(world)),
            Err(e) => Outcome::Failed(e),
        }
    }
}

/// What the build thread hands back: the outcome (or the panic in it) and the notes to put
/// on the asking thread.
struct Finished {
    outcome: std::thread::Result<Outcome>,
    notes: Vec<Carry>,
}

/// A world build under way on its own thread (inline on the web); see the module docs.
pub(crate) struct BuildThread {
    #[cfg(not(target_arch = "wasm32"))]
    handle: Option<std::thread::JoinHandle<Finished>>,
    /// The result when the build ran inside the call (the web, or no thread could start).
    ready: Option<Finished>,
    cancel: Arc<AtomicBool>,
}

/// Runs `build` with the carriers' notes in place, catching a panic, and collects the notes
/// to carry back.
fn run_carried(build: SceneBuild, into: Vec<Carry>) -> Finished {
    for c in into {
        c();
    }
    let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| build.run()));
    let notes = carriers().iter().filter_map(|c| (c.out_of_build)()).collect();
    Finished { outcome, notes }
}

impl BuildThread {
    /// Starts `build` on a named thread with a `BUILD_STACK` stack. On the web, or when no
    /// thread can start, it runs here and now.
    pub(crate) fn start(build: SceneBuild) -> Self {
        let cancel = Arc::clone(&build.cancel); // shared with the build, to stop it
        let into: Vec<Carry> = carriers().iter().filter_map(|c| (c.into_build)()).collect();
        #[cfg(not(target_arch = "wasm32"))]
        {
            // The build and its notes go into the thread; if it cannot start they come back.
            let slot = Arc::new(Mutex::new(Some((build, into))));
            let inside = Arc::clone(&slot); // the thread's half of the hand-over
            let spawned = std::thread::Builder::new()
                .name(BUILD_THREAD.into())
                .stack_size(BUILD_STACK)
                .spawn(move || {
                    let taken = inside
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner)
                        .take();
                    match taken {
                        Some((build, into)) => run_carried(build, into),
                        None => Finished {
                            outcome: Ok(Outcome::Cancelled),
                            notes: Vec::new(),
                        },
                    }
                });
            match spawned {
                Ok(handle) => Self {
                    handle: Some(handle),
                    ready: None,
                    cancel,
                },
                Err(_) => {
                    let taken = slot
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner)
                        .take();
                    let ready = taken.map(|(build, into)| run_carried(build, into));
                    Self {
                        handle: None,
                        ready,
                        cancel,
                    }
                }
            }
        }
        #[cfg(target_arch = "wasm32")]
        {
            Self {
                ready: Some(run_carried(build, into)),
                cancel,
            }
        }
    }

    /// Whether the build has ended (its result can be taken without waiting).
    pub(crate) fn is_done(&self) -> bool {
        #[cfg(not(target_arch = "wasm32"))]
        if let Some(h) = &self.handle {
            return h.is_finished();
        }
        true
    }

    /// Waits for the build, puts its notes on this thread and gives its outcome. A panic in
    /// the build panics again here, after the notes (a crash keeper reads them).
    pub(crate) fn join(mut self) -> Outcome {
        let finished = self.wait();
        match finished {
            Some(f) => {
                for note in f.notes {
                    note();
                }
                match f.outcome {
                    Ok(outcome) => outcome,
                    Err(payload) => std::panic::resume_unwind(payload),
                }
            }
            None => Outcome::Cancelled,
        }
    }

    /// Tells the build to stop after the init it is in, waits for it and drops what it made.
    /// A panic in it is dropped too: nobody wants that world any more.
    pub(crate) fn cancel(mut self) {
        self.cancel.store(true, Ordering::Relaxed);
        drop(self.wait());
    }

    fn wait(&mut self) -> Option<Finished> {
        if let Some(f) = self.ready.take() {
            return Some(f);
        }
        #[cfg(not(target_arch = "wasm32"))]
        if let Some(h) = self.handle.take() {
            return match h.join() {
                Ok(f) => Some(f),
                // The thread itself panicked outside the build (a carrier): pass it on.
                Err(payload) => Some(Finished {
                    outcome: Err(payload),
                    notes: Vec::new(),
                }),
            };
        }
        None
    }
}

impl Drop for BuildThread {
    /// A build nobody takes is stopped and waited for, so no thread outlives its `Sim`.
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
        drop(self.wait());
    }
}

/// Compile-time checks that the parts that cross threads can (decision 0909).
#[allow(dead_code)]
fn sendable() {
    fn send<T: Send>() {}
    send::<SceneBuild>();
    send::<Outcome>();
    send::<crate::Sim>();
}
