//! Body copies (package ANI-13, decisions 0831 and 0832): a compute pass shapes every near,
//! mid and far mesh copy that names a body, from its bake's local pose image and its body's
//! shape channels, into a palette the crowd vertex stage reads instead of the shared pose image.
//!
//! Ownership: [`GpuBody`] (one per bake with a body section, in its `GpuBake`) owns the
//! bake's packed tables on the GPU. [`Bodies`] (in `Crowds`) owns the frame's jobs, the body
//! records and the palette; `prepare` fills the jobs while it builds instances, and
//! [`dispatch`] records the pass into the frame's encoder before any crowd is drawn.

use engine_assets::body::{BodyBake, MAX_NODE_CHANNELS};
use engine_core::spatial::Body;
use std::sync::Arc;
use wgpu::util::DeviceExt;

/// Palette entries (one per pose image slot of a shaped copy, 64 bytes each) the frame has room
/// for: 131,072 entries are 8 MiB, 2,048 copies of a 64-slot body. Copies past it draw with the
/// bake's own shape (counted in the frame's stats). Made when the first body bake loads.
pub(crate) const PALETTE_ENTRIES: u64 = 1 << 17;
/// Bytes of one palette entry: three matrix rows and the swell.
pub(crate) const ENTRY_BYTES: u64 = 64;
/// Threads per workgroup of the shaping pass (`body.wgsl`).
const GROUP: u32 = 64;
/// u32 words per body record (`body.wgsl`'s `records`).
const RECORD_WORDS: usize = 12;

/// Where each table of a packed bake starts, in vec4s, as `BakeInfo.at`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Layout {
    pub nodes: u32,
    pub slots: u32,
    pub channels: u32,
    pub local: u32,
}

/// Packs a body bake for `body.wgsl` (its comments give the layout).
pub(crate) fn pack(body: &BodyBake) -> (Vec<[u32; 4]>, Layout) {
    let f = |v: f32| v.to_bits();
    let mut out: Vec<[u32; 4]> =
        Vec::with_capacity(body.nodes.len() * 4 + body.slot_node.len() * 4 + body.local.len() * 3);
    let mut lists = vec![[0u32; MAX_NODE_CHANNELS]; body.nodes.len()];
    let mut counts = vec![0usize; body.nodes.len()];
    for (c, ch) in body.channels.iter().enumerate() {
        for &n in &ch.nodes {
            if let (Some(list), Some(k)) = (lists.get_mut(n as usize), counts.get_mut(n as usize))
                && *k < MAX_NODE_CHANNELS
            {
                list[*k] = c as u32 + 1;
                *k += 1;
            }
        }
    }
    let nodes = out.len() as u32;
    for (n, list) in body.nodes.iter().zip(&lists) {
        out.push([n.parent.unwrap_or(u32::MAX), 0, 0, 0]);
        out.push([f(n.axis[0]), f(n.axis[1]), f(n.axis[2]), 0]);
        out.push([list[0], list[1], list[2], list[3]]);
        out.push([list[4], list[5], list[6], list[7]]);
    }
    let slots = out.len() as u32;
    for (s, b) in body.slot_node.iter().zip(&body.slot_bind) {
        out.push([*s, 0, 0, 0]);
        for r in 0..3 {
            out.push([f(b[r]), f(b[4 + r]), f(b[8 + r]), f(b[12 + r])]);
        }
    }
    let channels = out.len() as u32;
    for c in &body.channels {
        out.push([c.kind as u32, f(c.min), f(c.max), u32::from(c.neutral_byte())]);
        out.push([f(c.axis[0]), f(c.axis[1]), f(c.axis[2]), f(c.depth)]);
        out.push([0; 4]);
    }
    let local = out.len() as u32;
    for row in &body.local {
        out.push([f(row[0]), f(row[1]), f(row[2]), f(row[3])]);
        out.push([f(row[4]), f(row[5]), f(row[6]), 0]);
        out.push([f(row[7]), f(row[8]), f(row[9]), 0]);
    }
    (
        out,
        Layout {
            nodes,
            slots,
            channels,
            local,
        },
    )
}

/// One body record as `body.wgsl` reads it.
pub(crate) fn record_words(b: &Body) -> [u32; RECORD_WORDS] {
    let mut w = [0u32; RECORD_WORDS];
    w[0] = b.set;
    for (i, chunk) in b.channels.chunks(4).enumerate() {
        w[1 + i] = u32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]);
    }
    w[9] = u32::from(b.stance);
    w
}

/// A bake's body tables on the GPU.
pub(crate) struct GpuBody {
    data: wgpu::Buffer,
    layout: Layout,
    pub(crate) nodes: u32,
    pub(crate) slots: u32,
}

impl GpuBody {
    pub(crate) fn new(device: &wgpu::Device, body: &BodyBake) -> Self {
        let (packed, layout) = pack(body);
        let data = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("body bake"),
            contents: bytemuck::cast_slice(&packed),
            usage: wgpu::BufferUsages::STORAGE,
        });
        Self {
            data,
            layout,
            nodes: body.nodes.len() as u32,
            slots: body.slot_node.len() as u32,
        }
    }
}

/// One shaped copy this frame: the pose image frames it plays (frame numbers, not slots), its
/// blends, its body and its first palette entry (`body.wgsl`'s `jobs`).
#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable, Default)]
pub(crate) struct Job {
    pub frames: [u32; 4],
    pub blends: [f32; 4],
    pub body: [u32; 4],
}

/// The shaping pass and the frame's body data.
#[derive(Default)]
pub(crate) struct Bodies {
    pipeline: Option<(wgpu::ComputePipeline, wgpu::BindGroupLayout)>,
    /// The palette every shaped copy's vertex stage reads (made with the first body bake).
    pub(crate) palette: Option<wgpu::Buffer>,
    records: Option<wgpu::Buffer>,
    /// The table version the records buffer holds, and how many bodies it has room for.
    records_version: Option<u64>,
    records_len: usize,
    jobs_buffer: Option<wgpu::Buffer>,
    /// This frame's jobs, and per bake (by its file) the jobs that are its.
    pub(crate) jobs: Vec<Job>,
    pub(crate) runs: Vec<(String, std::ops::Range<u32>)>,
    /// Palette entries handed out this frame.
    pub(crate) used: u64,
    /// Copies that wanted a body this frame and drew with the bake's own shape (no room or no
    /// such body).
    pub(crate) unshaped: u32,
}

impl Bodies {
    /// The palette, made on first use (with the first body bake).
    pub(crate) fn palette(&mut self, device: &wgpu::Device) -> &wgpu::Buffer {
        self.palette.get_or_insert_with(|| {
            device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("body palette"),
                size: PALETTE_ENTRIES * ENTRY_BYTES,
                // COPY_SRC lets the tests read it back; it costs nothing on the draw path.
                usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC,
                mapped_at_creation: false,
            })
        })
    }

    pub(crate) fn begin(&mut self) {
        self.jobs.clear();
        self.runs.clear();
        self.used = 0;
        self.unshaped = 0;
    }

    /// Hands out `slots` palette entries for one copy of body `body`, when there is room and
    /// the body exists; the first entry.
    pub(crate) fn take(&mut self, bodies: Option<&Arc<Vec<Body>>>, body: u32, slots: u32) -> Option<u32> {
        let exists = bodies.is_some_and(|b| (body as usize) < b.len());
        if !exists || self.used + u64::from(slots) > PALETTE_ENTRIES {
            self.unshaped += 1;
            return None;
        }
        let first = self.used as u32;
        self.used += u64::from(slots);
        Some(first)
    }

    /// Sends the body table when it changed since the last frame that had one.
    pub(crate) fn upload_records(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        table: Option<&(u64, Arc<Vec<Body>>)>,
    ) {
        let Some((version, list)) = table else {
            return;
        };
        if self.records_version == Some(*version) && self.records.is_some() {
            return;
        }
        let words: Vec<[u32; RECORD_WORDS]> = list.iter().map(record_words).collect();
        let bytes: &[u8] = bytemuck::cast_slice(&words);
        if self.records.is_none() || self.records_len < list.len() {
            // Grow in steps of 1,024 bodies so a growing table reallocates rarely.
            let len = list.len().div_ceil(1024).max(1) * 1024;
            self.records = Some(device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("body records"),
                size: (len * RECORD_WORDS * 4) as u64,
                usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            }));
            self.records_len = len;
        }
        if let Some(buf) = &self.records
            && !bytes.is_empty()
        {
            queue.write_buffer(buf, 0, bytes);
        }
        self.records_version = Some(*version);
    }

    fn pipeline(
        &mut self,
        pipes: &crate::pipeline_maker::PipelineMaker,
    ) -> &(wgpu::ComputePipeline, wgpu::BindGroupLayout) {
        let device = &pipes.device;
        self.pipeline.get_or_insert_with(|| {
            let storage = |binding: u32, read_only: bool| wgpu::BindGroupLayoutEntry {
                binding,
                visibility: wgpu::ShaderStages::COMPUTE,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Storage { read_only },
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            };
            let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some("body shaping"),
                entries: &[
                    wgpu::BindGroupLayoutEntry {
                        binding: 0,
                        visibility: wgpu::ShaderStages::COMPUTE,
                        ty: wgpu::BindingType::Buffer {
                            ty: wgpu::BufferBindingType::Uniform,
                            has_dynamic_offset: false,
                            min_binding_size: std::num::NonZeroU64::new(32),
                        },
                        count: None,
                    },
                    storage(1, true),
                    storage(2, true),
                    storage(3, true),
                    storage(4, false),
                ],
            });
            let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
                label: Some("body shaping"),
                source: wgpu::ShaderSource::Wgsl(include_str!("../shaders/body.wgsl").into()),
            });
            let pl = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("body shaping"),
                bind_group_layouts: &[Some(&layout)],
                immediate_size: 0,
            });
            let pipeline = pipes.compute(&wgpu::ComputePipelineDescriptor {
                label: Some("body shaping"),
                layout: Some(&pl),
                module: &module,
                entry_point: Some("shape"),
                compilation_options: Default::default(),
                cache: None,
            });
            (pipeline, layout)
        })
    }

    /// Records the shaping pass for this frame's jobs (nothing when there are none).
    pub(crate) fn dispatch<'a>(
        &mut self,
        pipes: &crate::pipeline_maker::PipelineMaker,
        queue: &wgpu::Queue,
        bakes: impl Fn(&str) -> Option<&'a GpuBody>,
        encoder: &mut wgpu::CommandEncoder,
    ) {
        let device = &pipes.device;
        if self.jobs.is_empty() {
            return;
        }
        let bytes: &[u8] = bytemuck::cast_slice(&self.jobs);
        let fits = self
            .jobs_buffer
            .as_ref()
            .is_some_and(|b| b.size() >= bytes.len() as u64);
        if !fits {
            let size = (bytes.len() as u64).next_power_of_two().max(4096);
            self.jobs_buffer = Some(device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("body jobs"),
                size,
                usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            }));
        }
        let (Some(jobs), Some(records), Some(palette)) = (&self.jobs_buffer, &self.records, &self.palette)
        else {
            return;
        };
        queue.write_buffer(jobs, 0, bytes);
        let runs = std::mem::take(&mut self.runs);
        let (jobs, records, palette) = (jobs.clone(), records.clone(), palette.clone()); // handles (reference counted), so the pipeline can be borrowed below
        let (pipeline, layout) = self.pipeline(pipes);
        let mut groups = Vec::with_capacity(runs.len());
        for (file, range) in &runs {
            let Some(body) = bakes(file) else {
                continue;
            };
            let l = body.layout;
            let info: [u32; 8] = [
                range.start,
                range.end - range.start,
                body.nodes,
                body.slots,
                l.nodes,
                l.slots,
                l.channels,
                l.local,
            ];
            // One small uniform per run (a run is one crowd), so two crowds of one bake each
            // keep their own job range.
            let info = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("body bake info"),
                contents: bytemuck::cast_slice(&info),
                usage: wgpu::BufferUsages::UNIFORM,
            });
            let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("body shaping"),
                layout,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: info.as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: body.data.as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 2,
                        resource: records.as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 3,
                        resource: jobs.as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 4,
                        resource: palette.as_entire_binding(),
                    },
                ],
            });
            groups.push((group, range.end - range.start));
        }
        let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
            label: Some("body shaping"),
            timestamp_writes: None,
        });
        pass.set_pipeline(pipeline);
        for (group, n) in &groups {
            pass.set_bind_group(0, group, &[]);
            pass.dispatch_workgroups(n.div_ceil(GROUP), 1, 1);
        }
        drop(pass);
        self.runs = runs;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Gpu;
    use engine_assets::body::{BodyNode, BodyRecord, ShapeChannel, ShapeKind, pose};

    fn translate(y: f32) -> [f32; 16] {
        let mut m = [0.0; 16];
        m[0] = 1.0;
        m[5] = 1.0;
        m[10] = 1.0;
        m[15] = 1.0;
        m[13] = y;
        m
    }

    /// A three-bone arm with two frames: rest, then bent and stretched.
    fn arm() -> BodyBake {
        let q = |a: f32| [0.0, 0.0, (0.5 * a).sin(), (0.5 * a).cos()];
        let row = |r: [f32; 4], y: f32, s: f32| [r[0], r[1], r[2], r[3], 0.0, y, 0.0, s, s, s, 0.0, 0.0];
        let channel = |name: &str, kind, min, max, axis, node| ShapeChannel {
            name: name.into(),
            kind,
            min,
            max,
            axis,
            depth: 0.02,
            nodes: vec![node],
        };
        BodyBake {
            nodes: vec![
                BodyNode {
                    parent: None,
                    axis: [0.0, 1.0, 0.0],
                },
                BodyNode {
                    parent: Some(0),
                    axis: [0.0, 1.0, 0.0],
                },
                BodyNode {
                    parent: Some(1),
                    axis: [0.0, 1.0, 0.0],
                },
            ],
            slot_node: vec![0, 1, 2, 1],
            slot_bind: vec![translate(0.0), translate(-1.0), translate(-2.0), translate(-1.5)],
            local: vec![
                row(q(0.0), 0.0, 1.0),
                row(q(0.0), 1.0, 1.0),
                row(q(0.0), 1.0, 1.0),
                row(q(0.3), 0.0, 1.0),
                row(q(-0.8), 1.1, 1.2),
                row(q(0.6), 0.9, 0.9),
            ],
            channels: vec![
                channel("long", ShapeKind::Length, 0.5, 2.0, [0.0; 3], 1),
                channel("thick", ShapeKind::Girth, 0.5, 2.0, [1.0, 0.0, 0.0], 1),
                channel("big", ShapeKind::Size, 0.5, 2.0, [0.0; 3], 2),
                channel("puff", ShapeKind::Swell, -1.0, 1.0, [0.0; 3], 1),
                channel("bend", ShapeKind::Turn, -90.0, 90.0, [0.0, 0.0, 1.0], 2),
                channel("wide", ShapeKind::Girth, 0.5, 2.0, [0.0; 3], 0),
            ],
        }
    }

    #[test]
    fn the_shaping_pass_writes_what_the_cpu_pose_gives() {
        let gpu = match Gpu::headless() {
            Ok(g) => g,
            Err(e) if std::env::var("SPROUTYARD_REQUIRE_GPU").as_deref() != Ok("1") => {
                eprintln!("skipping GPU test: {e}");
                return;
            }
            Err(e) => panic!("GPU required but unavailable: {e}"),
        };
        let (device, queue) = (&gpu.device, &gpu.queue);
        let bake = arm();
        let gbody = GpuBody::new(device, &bake);
        let records = [
            BodyRecord::default(),
            BodyRecord {
                set: 0b11_1111,
                channels: {
                    let mut c = [0u8; 32];
                    c[..6].copy_from_slice(&[200, 40, 230, 255, 30, 180]);
                    c
                },
                stance: 0,
            },
            BodyRecord {
                set: 0b01_0101,
                channels: {
                    let mut c = [0u8; 32];
                    c[..6].copy_from_slice(&[10, 0, 90, 0, 0, 0]);
                    c
                },
                stance: 0,
            },
        ];
        let table: Vec<Body> = records
            .iter()
            .map(|r| Body {
                set: r.set,
                channels: r.channels,
                stance: r.stance,
            })
            .collect();
        let table = (1u64, Arc::new(table));
        let cases: [([u32; 4], [f32; 3], usize); 4] = [
            ([0, 0, 0, 0], [0.0, 0.0, 0.0], 0),
            ([0, 1, 0, 0], [0.4, 0.0, 0.0], 1),
            ([0, 1, 1, 0], [0.25, 0.7, 0.5], 2),
            ([1, 1, 0, 0], [0.0, 0.0, 0.0], 1),
        ];
        let mut bodies = Bodies::default();
        bodies.palette(device);
        bodies.begin();
        bodies.upload_records(device, queue, Some(&table));
        let slots = bake.slot_node.len() as u32;
        let mut firsts = Vec::new();
        for (frames, k, b) in cases {
            let first = bodies.take(Some(&table.1), b as u32, slots).unwrap();
            firsts.push(first);
            bodies.jobs.push(Job {
                frames,
                blends: [k[0], k[1], k[2], 0.0],
                body: [b as u32, first, 0, 0],
            });
        }
        bodies.runs.push(("arm".into(), 0..cases.len() as u32));
        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: None });
        bodies.dispatch(
            &crate::pipeline_maker::PipelineMaker::new(device),
            queue,
            |_| Some(&gbody),
            &mut encoder,
        );
        let bytes = u64::from(slots) * cases.len() as u64 * ENTRY_BYTES;
        let read = device.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size: bytes,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        encoder.copy_buffer_to_buffer(bodies.palette.as_ref().unwrap(), 0, &read, 0, bytes);
        queue.submit([encoder.finish()]);
        read.slice(..).map_async(wgpu::MapMode::Read, |r| r.unwrap());
        device.poll(wgpu::PollType::wait_indefinitely()).unwrap();
        let got: Vec<f32> = bytemuck::cast_slice(&read.slice(..).get_mapped_range().unwrap()).to_vec();
        let mut worst = 0.0f32;
        for (c, (frames, k, b)) in cases.iter().enumerate() {
            let want = pose(&bake, *frames, *k, &records[*b]);
            for (slot, (m, swell)) in want.iter().enumerate() {
                let e = ((firsts[c] + slot as u32) * 16) as usize;
                for r in 0..3 {
                    for col in 0..4 {
                        worst = worst.max((got[e + r * 4 + col] - m[col * 4 + r]).abs());
                    }
                }
                worst = worst.max((got[e + 12] - swell).abs());
            }
        }
        assert!(worst < 1e-4, "GPU and CPU poses differ by {worst}");
        // A body that changes nothing gives the bake's own pose: a shaped case moved something.
        let plain = pose(&bake, [0, 1, 0, 0], [0.4, 0.0, 0.0], &records[0]);
        let shaped = pose(&bake, [0, 1, 0, 0], [0.4, 0.0, 0.0], &records[1]);
        assert!(
            plain
                .iter()
                .zip(&shaped)
                .any(|(a, b)| (a.0[13] - b.0[13]).abs() > 0.05 || (a.1 - b.1).abs() > 0.001)
        );
    }
}
