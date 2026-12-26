//! Pipelines built on a loading worker while a loading card shows (decision 0919).
//!
//! A pipeline compile is the one unit of a loading frame's step that a time budget cannot
//! cut: the driver compiles inside the call, from a few milliseconds on a desktop GPU to a
//! sixth of a second on a software one. So during a step ([`Renderer::prepare_step`]) the next
//! pipeline is handed to a worker thread, and the frame goes on with the uploads that fit its
//! budget and draws the card; a later step takes the pipeline back and hands over the next.
//! wgpu's device may be used from several threads, and the driver compiles on the calling
//! one, so the frame thread never waits for a compile.
//!
//! One job is out at a time, and each job is one pipeline (or one shader module): the order
//! pipelines are made in stays the order a frame without steps makes them. Decision 0904's
//! warm-up on several threads fits here: its list is the order the jobs go out in, and
//! several workers would each take the next job.
//!
//! Ownership: the `Renderer` owns at most one [`Ahead`], started by the first step that hands
//! out a job. Dropping it closes the job queue and joins the thread after the job it is in,
//! so the thread never outlives the renderer. The queue holds at most one job and one result.

use super::game_shader::ShaderSteps;
use super::variants::SharedMake;
use super::{Renderer, variants};
use crate::shader_lib::Stamp;
use std::sync::Arc;
use std::sync::mpsc;

/// The thread's name, as panics and profilers show it.
pub const AHEAD_THREAD: &str = "sproutyard-pipelines";

/// Which set of variant pipelines a job's pipeline belongs to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Set {
    Lit,
    Skinned,
    /// The ray tracing twins.
    TracedLit,
    TracedSkinned,
}

/// One pipeline or shader module to make off the frame thread.
pub(super) enum Job {
    Variant {
        set: Set,
        variant: usize,
        target: usize,
        make: SharedMake,
    },
    Particle {
        blend: usize,
        target: usize,
        make: crate::particles::Make,
    },
    /// The next step of a game shader: its name, source and stamp go with it and come back.
    Shader {
        name: String,
        source: Arc<str>,
        stamp: Stamp,
        steps: Box<ShaderSteps>,
        device: wgpu::Device,
        pipes: crate::pipeline_maker::PipelineMaker,
    },
}

/// A job done.
pub(super) enum Done {
    Variant {
        set: Set,
        variant: usize,
        target: usize,
        pipeline: wgpu::RenderPipeline,
    },
    Particle {
        blend: usize,
        target: usize,
        pipeline: wgpu::RenderPipeline,
    },
    Shader {
        name: String,
        source: Arc<str>,
        stamp: Stamp,
        steps: Box<ShaderSteps>,
    },
}

impl Job {
    fn run(self) -> Done {
        match self {
            Job::Variant {
                set,
                variant,
                target,
                make,
            } => Done::Variant {
                set,
                variant,
                target,
                pipeline: make(variant, target),
            },
            Job::Particle { blend, target, make } => Done::Particle {
                blend,
                target,
                pipeline: make(blend, target, false),
            },
            Job::Shader {
                name,
                source,
                stamp,
                mut steps,
                device,
                pipes,
            } => {
                steps.step(&device, &pipes);
                Done::Shader {
                    name,
                    source,
                    stamp,
                    steps,
                }
            }
        }
    }
}

/// The loading worker: a thread, a one-job queue and a one-result queue.
pub(super) struct Ahead {
    ask: Option<mpsc::SyncSender<Job>>,
    done: mpsc::Receiver<Done>,
    thread: Option<std::thread::JoinHandle<()>>,
    /// A job is out (handed over and not taken back).
    out: bool,
}

impl Ahead {
    /// Starts the worker; `None` where no thread can start (the web).
    fn start() -> Option<Self> {
        #[cfg(target_arch = "wasm32")]
        {
            None
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            let (ask, jobs) = mpsc::sync_channel::<Job>(1);
            let (give, done) = mpsc::sync_channel::<Done>(1);
            let thread = std::thread::Builder::new()
                .name(AHEAD_THREAD.into())
                .spawn(move || {
                    crate::pipeline_maker::mark_ahead_thread();
                    while let Ok(job) = jobs.recv() {
                        if give.send(job.run()).is_err() {
                            return;
                        }
                    }
                })
                .ok()?;
            Some(Self {
                ask: Some(ask),
                done,
                thread: Some(thread),
                out: false,
            })
        }
    }
}

impl Drop for Ahead {
    /// Closes the queue, so the thread ends after the job it is in, and waits for it.
    fn drop(&mut self) {
        self.ask = None;
        if let Some(t) = self.thread.take() {
            // A panic in a job ends only its thread; the renderer goes on without it.
            let _ = t.join();
        }
    }
}

impl Renderer {
    /// During a step: hands `job` to the worker (started on first use) when none is out, and
    /// counts it as left either way. `Err(job)` when it was not taken: the worker has a job
    /// out (the caller leaves this one for a later step) or cannot start (the caller makes it
    /// here).
    pub(super) fn hand_off(&mut self, job: Job) -> Result<(), Job> {
        if self.step.is_none() {
            return Err(job);
        }
        if self.ahead.is_none() && !self.ahead_failed {
            self.ahead = Ahead::start();
            self.ahead_failed = self.ahead.is_none();
        }
        let Some(a) = self.ahead.as_mut() else {
            return Err(job);
        };
        if a.out {
            return Err(job);
        }
        let Some(ask) = a.ask.as_ref() else {
            return Err(job);
        };
        match ask.try_send(job) {
            Ok(()) => {
                a.out = true;
                self.step_wait();
                Ok(())
            }
            // Not taken yet (never while no job is out): later.
            Err(mpsc::TrySendError::Full(job)) => Err(job),
            Err(mpsc::TrySendError::Disconnected(job)) => {
                // The thread is gone: make them here from now on.
                self.ahead = None;
                self.ahead_failed = true;
                Err(job)
            }
        }
    }

    /// Whether a step can hand pipelines to the worker: a step is under way and the worker is
    /// (or can be) there. False outside steps.
    pub(super) fn ahead_usable(&self) -> bool {
        self.step.is_some() && !self.ahead_failed
    }

    /// Whether the worker has a job out.
    pub(super) fn ahead_busy(&self) -> bool {
        self.ahead.as_ref().is_some_and(|a| a.out)
    }

    /// Takes back the worker's finished job and puts it in place; `wait` waits for one that
    /// is out (a prepare that must finish what a step began).
    pub(super) fn take_ahead(&mut self, wait: bool) {
        let Some(a) = self.ahead.as_mut() else {
            return;
        };
        if !a.out {
            return;
        }
        let done = if wait {
            a.done.recv().ok()
        } else {
            match a.done.try_recv() {
                Ok(d) => Some(d),
                Err(mpsc::TryRecvError::Empty) => return,
                Err(mpsc::TryRecvError::Disconnected) => None,
            }
        };
        a.out = false;
        let Some(done) = done else {
            // The worker ended inside the job (a panic): what it held is made here again.
            self.ahead = None;
            self.ahead_failed = true;
            return;
        };
        match done {
            Done::Variant {
                set,
                variant,
                target,
                pipeline,
            } => {
                if let Some(v) = self.variant_set(set) {
                    v.put(variant, target, pipeline);
                }
            }
            Done::Particle {
                blend,
                target,
                pipeline,
            } => self.particles.put(blend, target, pipeline),
            Done::Shader {
                name,
                source,
                stamp,
                steps,
            } => self.shader_back(name, source, stamp, steps),
        }
    }

    /// The variant pipelines of `set` (`None`: ray tracing is off now).
    pub(super) fn variant_set(&self, set: Set) -> Option<&variants::VariantPipelines> {
        match set {
            Set::Lit => Some(&self.lit.pbr),
            Set::Skinned => Some(&self.skinning.lit),
            Set::TracedLit => self.rt.as_ref().map(|rt| &rt.lit.pbr),
            Set::TracedSkinned => self.rt.as_ref().map(|rt| &rt.skinned),
        }
    }
}
