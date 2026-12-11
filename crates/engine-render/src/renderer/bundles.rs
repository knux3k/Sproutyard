//! Model draws recorded once and replayed while they stay the same (decision 0417).
//!
//! Off unless `SPROUTYARD_BUNDLES=1`: on the software GPU of the cloud machines it measured no
//! faster than drawing directly (the driver's own per-command work dominates there), and it
//! waits for a run on hardware to show whether it pays (see decision 0417).
//!
//! wgpu checks and translates each recorded command when the command buffer is finished. A
//! render bundle is checked and translated once, when it is made. A pass's static model draws
//! change from frame to frame mostly in how many instances each draw makes and where they
//! start, so the draws are made indirect: the bundle holds pipelines, groups, buffers and one
//! indirect draw per call, and the counts go into a small buffer of draw arguments written
//! every frame. While the commands stay the same (same calls, pipelines, groups and buffers in
//! the same order, empty draws left out as when drawing directly) the same bundle is
//! replayed; any change makes a new one. The commands and the instances they draw are the
//! same as direct draws, so images do not change.
//!
//! Ownership: [`Bundles`] (one per renderer, behind a `RefCell` because passes draw through a
//! shared `&Renderer`) owns every kept bundle, its commands and its argument buffer. A
//! [`Record`] is a pass's commands for this frame, with cloned handles: holding them keeps the
//! objects alive, so equal handles can never mean a freed object's reused address.

use super::shared::Shared;
use std::num::NonZeroU32;
use std::ops::Range;

/// Kept bundles at most (sun maps, local light layers, views; a frame uses about ten).
const KEEP: usize = 24;

/// Bytes of one indexed indirect draw.
const ARGS_SIZE: u64 = size_of::<wgpu::util::DrawIndexedIndirectArgs>() as u64;

/// What a pass draws into, as a bundle must be told up front.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct BundleTarget {
    pub color: Option<wgpu::TextureFormat>,
    pub depth: wgpu::TextureFormat,
    pub depth_read_only: bool,
    pub samples: u32,
    pub multiview: Option<NonZeroU32>,
}

/// Where model draws go: straight into a render pass, or into a [`Record`].
pub(super) trait Sink {
    fn pipeline(&mut self, pipeline: &wgpu::RenderPipeline);
    fn group(&mut self, slot: u32, group: &wgpu::BindGroup, offset: Option<u32>);
    fn vertices(&mut self, slot: u32, buffer: &wgpu::Buffer);
    fn indices(&mut self, buffer: &wgpu::Buffer);
    fn draw(&mut self, index_count: u32, instances: Range<u32>);
}

impl Sink for wgpu::RenderPass<'_> {
    fn pipeline(&mut self, pipeline: &wgpu::RenderPipeline) {
        self.set_pipeline(pipeline);
    }
    fn group(&mut self, slot: u32, group: &wgpu::BindGroup, offset: Option<u32>) {
        match offset {
            Some(o) => self.set_bind_group(slot, group, &[o]),
            None => self.set_bind_group(slot, group, &[]),
        }
    }
    fn vertices(&mut self, slot: u32, buffer: &wgpu::Buffer) {
        self.set_vertex_buffer(slot, buffer.slice(..));
    }
    fn indices(&mut self, buffer: &wgpu::Buffer) {
        self.set_index_buffer(buffer.slice(..), wgpu::IndexFormat::Uint32);
    }
    fn draw(&mut self, index_count: u32, instances: Range<u32>) {
        self.draw_indexed(0..index_count, 0, instances);
    }
}

/// One recorded command; handles are clones (reference counted), compared by identity.
#[derive(Clone, PartialEq)]
enum Cmd {
    Pipeline(wgpu::RenderPipeline),
    Group(u32, wgpu::BindGroup, Option<u32>),
    Vertices(u32, wgpu::Buffer),
    Indices(wgpu::Buffer),
    /// Indirect draw `n` of the pass's arguments.
    Draw,
}

/// A pass's model commands for this frame and their draw arguments. Kept by the caller from
/// frame to frame so its arrays are reused.
#[derive(Default)]
pub(super) struct Record {
    cmds: Vec<Cmd>,
    args: Vec<wgpu::util::DrawIndexedIndirectArgs>,
}

impl Record {
    pub fn clear(&mut self) {
        self.cmds.clear();
        self.args.clear();
    }
}

impl Sink for Record {
    fn pipeline(&mut self, pipeline: &wgpu::RenderPipeline) {
        self.cmds.push(Cmd::Pipeline(pipeline.clone()));
    }
    fn group(&mut self, slot: u32, group: &wgpu::BindGroup, offset: Option<u32>) {
        self.cmds.push(Cmd::Group(slot, group.clone(), offset));
    }
    fn vertices(&mut self, slot: u32, buffer: &wgpu::Buffer) {
        self.cmds.push(Cmd::Vertices(slot, buffer.clone()));
    }
    fn indices(&mut self, buffer: &wgpu::Buffer) {
        self.cmds.push(Cmd::Indices(buffer.clone()));
    }
    fn draw(&mut self, index_count: u32, instances: Range<u32>) {
        self.cmds.push(Cmd::Draw);
        self.args.push(wgpu::util::DrawIndexedIndirectArgs {
            index_count,
            instance_count: instances.end - instances.start,
            first_index: 0,
            base_vertex: 0,
            first_instance: instances.start,
        });
    }
}

/// A kept pass: its commands, and once they have repeated, their bundle.
struct Entry {
    target: BundleTarget,
    cmds: Vec<Cmd>,
    /// Made the second frame the same commands come back: commands that change every frame
    /// would cost a bundle each frame on top of drawing.
    bundle: Option<(wgpu::RenderBundle, wgpu::Buffer)>,
    /// Frame number of the last use, for dropping the oldest.
    used: u64,
}

/// The renderer's kept bundles (see the module docs).
#[derive(Default)]
pub(crate) struct Bundles {
    entries: Vec<Entry>,
    frame: u64,
    /// Scratch record reused by every pass.
    record: Record,
}

impl Bundles {
    /// Starts a frame: entries not used for a while become the first to go.
    pub fn next_frame(&mut self) {
        self.frame += 1;
    }

    /// The scratch record, cleared, for a pass to fill.
    pub fn record(&mut self) -> &mut Record {
        self.record.clear();
        &mut self.record
    }

    /// Draws the record filled since [`Bundles::record`] into `pass`: by a kept bundle when
    /// the same commands came the frame before, otherwise directly. Statistics were counted
    /// while recording.
    pub fn draw(&mut self, shared: &Shared, target: BundleTarget, pass: &mut wgpu::RenderPass) {
        let frame = self.frame;
        let rec = &self.record;
        if rec.cmds.is_empty() {
            return;
        }
        let found = self
            .entries
            .iter_mut()
            .position(|e| e.target == target && e.cmds == rec.cmds);
        let Some(at) = found else {
            replay_direct(&rec.cmds, &rec.args, pass);
            if self.entries.len() >= KEEP
                && let Some(oldest) = (0..self.entries.len()).min_by_key(|&i| self.entries[i].used)
            {
                self.entries.swap_remove(oldest);
            }
            self.entries.push(Entry {
                target,
                cmds: rec.cmds.clone(),
                bundle: None,
                used: frame,
            });
            return;
        };
        let entry = &mut self.entries[at];
        entry.used = frame;
        let (bundle, args) = entry
            .bundle
            .get_or_insert_with(|| make_bundle(shared, target, &entry.cmds, rec.args.len()));
        shared
            .queue
            .write_buffer(args, 0, bytemuck::cast_slice(&rec.args));
        pass.execute_bundles(std::iter::once(&*bundle));
    }
}

/// Draws recorded commands straight into `pass`.
fn replay_direct(cmds: &[Cmd], args: &[wgpu::util::DrawIndexedIndirectArgs], pass: &mut wgpu::RenderPass) {
    let mut n = 0;
    for cmd in cmds {
        match cmd {
            Cmd::Pipeline(p) => pass.pipeline(p),
            Cmd::Group(slot, g, offset) => pass.group(*slot, g, *offset),
            Cmd::Vertices(slot, b) => pass.vertices(*slot, b),
            Cmd::Indices(b) => pass.indices(b),
            Cmd::Draw => {
                let a = &args[n];
                n += 1;
                let range = a.first_instance..a.first_instance + a.instance_count;
                Sink::draw(pass, a.index_count, range);
            }
        }
    }
}

/// A bundle of `cmds` whose `draws` draws read their arguments from the returned buffer.
fn make_bundle(
    shared: &Shared,
    target: BundleTarget,
    cmds: &[Cmd],
    draws: usize,
) -> (wgpu::RenderBundle, wgpu::Buffer) {
    let args = shared.device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("model draw arguments"),
        size: (draws as u64 * ARGS_SIZE).max(ARGS_SIZE),
        usage: wgpu::BufferUsages::INDIRECT | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    let colors = [target.color];
    let mut enc = shared
        .device
        .create_render_bundle_encoder(&wgpu::RenderBundleEncoderDescriptor {
            label: Some("model draws"),
            color_formats: if target.color.is_some() { &colors } else { &[] },
            depth_stencil: Some(wgpu::RenderBundleDepthStencil {
                format: target.depth,
                depth_read_only: target.depth_read_only,
                stencil_read_only: true,
            }),
            sample_count: target.samples,
            multiview: target.multiview,
        });
    let mut n = 0u64;
    for cmd in cmds {
        match cmd {
            Cmd::Pipeline(p) => enc.set_pipeline(p),
            Cmd::Group(slot, g, Some(o)) => enc.set_bind_group(*slot, g, &[*o]),
            Cmd::Group(slot, g, None) => enc.set_bind_group(*slot, g, &[]),
            Cmd::Vertices(slot, b) => enc.set_vertex_buffer(*slot, b.slice(..)),
            Cmd::Indices(b) => enc.set_index_buffer(b.slice(..), wgpu::IndexFormat::Uint32),
            Cmd::Draw => {
                enc.draw_indexed_indirect(&args, n * ARGS_SIZE);
                n += 1;
            }
        }
    }
    let bundle = enc.finish(&wgpu::RenderBundleDescriptor {
        label: Some("model draws"),
    });
    (bundle, args)
}
