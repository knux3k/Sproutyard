//! The one place render pipelines are made (decision 0412).
//!
//! Every pipeline of the renderer is created through [`PipelineMaker::render`], which counts
//! it. The renderer reads the count to tell pipelines made while warming up (before and
//! during the first frame, or inside [`crate::Renderer::warm_up`]) from pipelines made during
//! play: the second kind is a frame that stopped for a driver compile, which is what players
//! see as a hitch. A hygiene test keeps every `create_render_pipeline` call in this file.
//!
//! Ownership: the maker holds its own handle of the device (a reference-counted wgpu handle,
//! like a `retain`ed pointer in C) and a shared counter. Lazy pipeline builders keep a clone
//! of the whole maker so the pipelines they make later are counted on the same counter.

use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};

#[derive(Clone)]
pub(crate) struct PipelineMaker {
    pub device: wgpu::Device,
    /// Pipelines made since the renderer was created. Atomic because lazy builders make
    /// pipelines through a shared reference (`OnceLock::get_or_init`); only one thread
    /// records a frame, so `Relaxed` is enough.
    made: Arc<AtomicU32>,
}

impl PipelineMaker {
    pub fn new(device: &wgpu::Device) -> Self {
        Self {
            device: device.clone(),
            made: Arc::default(),
        }
    }

    /// Makes one render pipeline and counts it.
    pub fn render(&self, desc: &wgpu::RenderPipelineDescriptor<'_>) -> wgpu::RenderPipeline {
        self.made.fetch_add(1, Ordering::Relaxed);
        self.device.create_render_pipeline(desc)
    }

    /// Pipelines made so far through this maker and its clones.
    pub fn made(&self) -> u32 {
        self.made.load(Ordering::Relaxed)
    }
}
