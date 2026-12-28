//! The one place render pipelines are made (decision 0412).
//!
//! Every pipeline of the renderer is created through [`PipelineMaker::render`], which counts
//! it. The renderer reads the count to tell pipelines made while warming up (before and
//! during the first frame, or inside [`crate::Renderer::warm_up`]) from pipelines made during
//! play: the second kind is a frame that stopped for a driver compile, which is what players
//! see as a hitch. A hygiene test keeps every `create_render_pipeline` and `create_compute_pipeline` call in
//! this file.
//!
//! Ownership: the maker holds its own handle of the device (a reference-counted wgpu handle,
//! like a `retain`ed pointer in C) and a shared counter. Lazy pipeline builders keep a clone
//! of the whole maker so the pipelines they make later are counted on the same counter.

use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};

/// Late pipelines named at most (the first ones; the count goes on).
pub(crate) const LATE_NAMED: usize = 32;

#[derive(Clone)]
pub(crate) struct PipelineMaker {
    pub device: wgpu::Device,
    /// Pipelines made since the renderer was created. Atomic because lazy builders make
    /// pipelines through a shared reference (`OnceLock::get_or_init`); only one thread
    /// records a frame, so `Relaxed` is enough.
    made: Arc<AtomicU32>,
    /// Set by the renderer while a pipeline made now is late (after the first frame, outside
    /// warm-up); such pipelines are named in `late`, the first [`LATE_NAMED`] of them.
    late_now: Arc<AtomicBool>,
    late: Arc<Mutex<Vec<String>>>,
    /// Pipelines made on a loading worker (decision 0919): counted apart, never late, since no
    /// frame a player sees waits for them.
    made_ahead: Arc<AtomicU32>,
}

std::thread_local! {
    /// Set on a loading worker's thread (decision 0919).
    static AHEAD: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Marks this thread as a loading worker: pipelines made on it count in
/// [`PipelineMaker::made_ahead`] and are never late.
pub(crate) fn mark_ahead_thread() {
    AHEAD.with(|a| a.set(true));
}

impl PipelineMaker {
    pub fn new(device: &wgpu::Device) -> Self {
        Self {
            device: device.clone(),
            made: Arc::default(),
            late_now: Arc::default(),
            late: Arc::default(),
            made_ahead: Arc::default(),
        }
    }

    /// Pipelines made ahead by loading workers.
    pub fn made_ahead(&self) -> u32 {
        self.made_ahead.load(Ordering::Relaxed)
    }

    /// Makes one render pipeline and counts it.
    pub fn render(&self, desc: &wgpu::RenderPipelineDescriptor<'_>) -> wgpu::RenderPipeline {
        if AHEAD.with(std::cell::Cell::get) {
            self.made_ahead.fetch_add(1, Ordering::Relaxed);
            return self.device.create_render_pipeline(desc);
        }
        self.made.fetch_add(1, Ordering::Relaxed);
        if self.late_now.load(Ordering::Relaxed)
            && let Ok(mut late) = self.late.lock()
            && late.len() < LATE_NAMED
        {
            late.push(describe(desc));
        }
        self.device.create_render_pipeline(desc)
    }

    /// Makes one compute pipeline and counts it, as [`PipelineMaker::render`] does.
    pub fn compute(&self, desc: &wgpu::ComputePipelineDescriptor<'_>) -> wgpu::ComputePipeline {
        self.made.fetch_add(1, Ordering::Relaxed);
        if self.late_now.load(Ordering::Relaxed)
            && let Ok(mut late) = self.late.lock()
            && late.len() < LATE_NAMED
        {
            late.push(format!("{} (compute)", desc.label.unwrap_or("unnamed")));
        }
        self.device.create_compute_pipeline(desc)
    }

    /// Whether pipelines made from now on are late (see [`PipelineMaker::late`]).
    pub fn set_late(&self, on: bool) {
        self.late_now.store(on, Ordering::Relaxed);
    }

    /// Whether pipelines made now are late.
    pub fn is_late(&self) -> bool {
        self.late_now.load(Ordering::Relaxed)
    }

    /// The first [`LATE_NAMED`] late pipelines, in the order made: label, sample count, colour
    /// and depth formats, and the view mask of a stereo pipeline.
    pub fn late(&self) -> Vec<String> {
        self.late.lock().map(|l| l.clone()).unwrap_or_default()
    }

    /// Pipelines made so far through this maker and its clones.
    pub fn made(&self) -> u32 {
        self.made.load(Ordering::Relaxed)
    }
}

/// What tells one pipeline from another of the same label.
fn describe(desc: &wgpu::RenderPipelineDescriptor<'_>) -> String {
    let colour: Vec<String> = desc
        .fragment
        .iter()
        .flat_map(|f| f.targets.iter().flatten())
        .map(|t| format!("{:?}", t.format))
        .collect();
    let depth = desc
        .depth_stencil
        .as_ref()
        .map_or_else(|| "none".to_string(), |d| format!("{:?}", d.format));
    let views = desc
        .multiview_mask
        .map_or_else(String::new, |m| format!(", views {m:#b}"));
    format!(
        "{} ({}x, colour [{}], depth {depth}{views})",
        desc.label.unwrap_or("unlabelled"),
        desc.multisample.count,
        colour.join(", "),
    )
}
