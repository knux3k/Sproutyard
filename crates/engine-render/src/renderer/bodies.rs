//! Body copies (package ANI-13, decisions 0831 and 0832): a compute pass shapes every near,
//! mid and far mesh copy that names a body, from its bake's local pose image and its body's
//! shape channels, into a palette the crowd vertex stage reads instead of the shared pose image.
//!
//! Ownership: [`GpuBody`] (one per bake with a body section, in its `GpuBake`) owns the
//! bake's packed tables on the GPU. [`Bodies`] (in `Crowds`) owns the frame's jobs, the body
//! records and the palette; `prepare` fills the jobs while it builds instances, and
//! [`dispatch`] records the pass into the frame's encoder before any crowd is drawn.

use engine_assets::body::{BodyBake, BodyRecord, MAX_NODE_CHANNELS, own_scale};
use engine_assets::body_walk::WalkStep;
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
    /// Its legs (decision 0838); 0: none (the nodes come first, so no table starts there).
    pub gait: u32,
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
    let gait = body.gait.as_ref().map_or(0, |g| {
        let at = out.len() as u32;
        out.push([
            g.legs.len() as u32,
            g.hips,
            g.spine.unwrap_or(u32::MAX),
            g.front(),
        ]);
        out.push([f(g.forward[0]), f(g.forward[1]), f(g.forward[2]), 0]);
        for l in &g.legs {
            let [a, b, c] = l.nodes;
            out.push([a, b, c, l.behind]);
            let bits = u32::from(l.other) | u32::from(l.on_spine) << 1;
            out.push([bits, f(l.ankle), f(l.rest_scale), 0]);
            out.push([f(l.bend[0]), f(l.bend[1]), f(l.bend[2]), 0]);
        }
        at
    });
    (
        out,
        Layout {
            nodes,
            slots,
            channels,
            local,
            gait,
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
    let [a, c] = [0, 4].map(|i| std::array::from_fn(|k| b.legs[i + k]));
    (w[10], w[11]) = (u32::from_le_bytes(a), u32::from_le_bytes(c));
    w
}

/// A full character's shape as the bytes a copy holds.
pub(crate) fn character_record(body: &BodyBake, c: &engine_core::spatial::BodyCharacter) -> BodyRecord {
    let values = c.shape.iter().map(|s| (s.channel.as_str(), s.value));
    body.record(values, c.stance)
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
/// blends, its body and its first palette entry, and how it walks (`body.wgsl`'s `jobs`).
#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable, Default)]
pub(crate) struct Job {
    pub frames: [u32; 4],
    pub blends: [f32; 4],
    /// Body, first palette entry, 1 when it walks, the bob's bits.
    pub body: [u32; 4],
    /// Cycle, stride, spin, Froude number; duty, shift, lift, crouch; slope along X and Z, arms,
    /// stance.
    pub walk: [[f32; 4]; 3],
}

impl Job {
    /// Steps the copy's legs as `w` says.
    pub(crate) fn walking(mut self, w: &WalkStep) -> Self {
        self.body[2] = 1;
        self.body[3] = w.bob.to_bits();
        self.walk = [
            [w.cycle, w.stride, w.spin, w.froude],
            [w.duty, w.shift, w.lift, w.crouch],
            [w.slope[0], w.slope[1], w.arms, w.stance],
        ];
        self
    }
}

/// The shaping pass and the frame's body data.
#[derive(Default)]
pub(crate) struct Bodies {
    /// The pass for bakes without legs, and for bakes with them, each made when first needed.
    pipelines: [Option<wgpu::ComputePipeline>; 2],
    layout: Option<wgpu::BindGroupLayout>,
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
    /// Entries of the frame's full characters, posed on the CPU (decision 0839); they are the
    /// first of the palette.
    characters: Vec<[[f32; 4]; 4]>,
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
                usage: wgpu::BufferUsages::STORAGE
                    | wgpu::BufferUsages::COPY_SRC
                    | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            })
        })
    }

    pub(crate) fn begin(&mut self) {
        self.jobs.clear();
        self.runs.clear();
        self.characters.clear();
        self.used = 0;
        self.unshaped = 0;
    }

    /// Hands out `slots` palette entries for one copy of body `body`, when there is room and
    /// the body exists; the first entry.
    pub(crate) fn take(&mut self, bodies: Option<&Arc<Vec<Body>>>, body: u32, slots: u32) -> Option<u32> {
        // Body 0 is the bake's own shape, for a copy that only walks.
        let exists = body == 0 || bodies.is_some_and(|b| (body as usize) < b.len());
        if !exists || self.used + u64::from(slots) > PALETTE_ENTRIES {
            self.unshaped += 1;
            return None;
        }
        let first = self.used as u32;
        self.used += u64::from(slots);
        Some(first)
    }

    /// Poses a full character into the palette: `nodes` are its model's nodes in its own axes,
    /// `world` puts them in the world, so its instance stands at the origin. Returns its first
    /// entry. Called before any [`Self::take`] of the frame.
    pub(crate) fn write_character(
        &mut self,
        body: &BodyBake,
        slot_nodes: &[u32],
        record: &BodyRecord,
        world: glam::Mat4,
        nodes: &[[f32; 16]],
    ) -> Option<u32> {
        let slots = body.slot_node.len();
        if slot_nodes.len() != slots || slot_nodes.iter().any(|&n| n as usize >= nodes.len()) {
            return None;
        }
        let first = self.take(None, 0, slots as u32)?;
        let size = world.determinant().abs().cbrt();
        let shapes = body.node_shapes(record);
        for ((&n, &b), bind) in slot_nodes.iter().zip(&body.slot_node).zip(&body.slot_bind) {
            let (shape, node) = (&shapes[b as usize], &body.nodes[b as usize]);
            let own = glam::Mat4::from_cols_array(&own_scale(node, shape));
            let at = glam::Mat4::from_cols_array(&nodes[n as usize]);
            let m = world * at * own * glam::Mat4::from_cols_array(bind);
            self.characters.push([
                m.row(0).to_array(),
                m.row(1).to_array(),
                m.row(2).to_array(),
                [shape.swell * size, 0.0, 0.0, 0.0],
            ]);
        }
        Some(first)
    }

    /// Palette entry `entry` of a character, as a matrix by columns.
    pub(crate) fn character_slot(&self, entry: u32) -> Option<[f32; 16]> {
        let [x, y, z, _] = self.characters.get(entry as usize)?;
        Some(std::array::from_fn(|i| match i % 4 {
            0 => x[i / 4],
            1 => y[i / 4],
            2 => z[i / 4],
            _ => f32::from(i == 15),
        }))
    }

    /// Sends the characters' entries.
    pub(crate) fn upload_characters(&self, queue: &wgpu::Queue) {
        if let Some(palette) = self.palette.as_ref().filter(|_| !self.characters.is_empty()) {
            queue.write_buffer(palette, 0, bytemuck::cast_slice(&self.characters));
        }
    }

    /// Sends the body table when it changed since the last frame that had one.
    pub(crate) fn upload_records(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        table: Option<&(u64, Arc<Vec<Body>>)>,
    ) {
        let blank = (0, Arc::default());
        let (version, list) = table.unwrap_or(&blank);
        if self.records_version == Some(*version) && self.records.is_some() {
            return;
        }
        let mut words: Vec<[u32; RECORD_WORDS]> = list.iter().map(record_words).collect();
        // Entry 0 is read by walking copies without a body, so it is there without a table.
        words.resize(words.len().max(1), [0; RECORD_WORDS]);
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

    /// The pass for bakes with legs (`legs`) or without, made on first use.
    fn pipeline(
        &mut self,
        pipes: &crate::pipeline_maker::PipelineMaker,
        legs: bool,
    ) -> (&wgpu::ComputePipeline, &wgpu::BindGroupLayout) {
        let device = &pipes.device;
        let layout = self.layout.get_or_insert_with(|| {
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
            device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some("body shaping"),
                entries: &[
                    wgpu::BindGroupLayoutEntry {
                        binding: 0,
                        visibility: wgpu::ShaderStages::COMPUTE,
                        ty: wgpu::BindingType::Buffer {
                            ty: wgpu::BufferBindingType::Uniform,
                            has_dynamic_offset: false,
                            min_binding_size: std::num::NonZeroU64::new(48),
                        },
                        count: None,
                    },
                    storage(1, true),
                    storage(2, true),
                    storage(3, true),
                    storage(4, false),
                ],
            })
        });
        let pipeline = self.pipelines[usize::from(legs)].get_or_insert_with(|| {
            let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
                label: Some("body shaping"),
                source: wgpu::ShaderSource::Wgsl(include_str!("../shaders/body.wgsl").into()),
            });
            let pl = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("body shaping"),
                bind_group_layouts: &[Some(layout)],
                immediate_size: 0,
            });
            pipes.compute(&wgpu::ComputePipelineDescriptor {
                label: Some(if legs { "body walking" } else { "body shaping" }),
                layout: Some(&pl),
                module: &module,
                entry_point: Some(if legs { "walk" } else { "shape" }),
                compilation_options: Default::default(),
                cache: None,
            })
        });
        (pipeline, layout)
    }

    /// Records the shaping pass for this frame's jobs (nothing when there are none).
    pub(crate) fn dispatch<'a>(
        &mut self,
        pipes: &crate::pipeline_maker::PipelineMaker,
        queue: &wgpu::Queue,
        bakes: impl Fn(&str) -> Option<&'a GpuBody>,
        timer: Option<&crate::pass_timer::PassTimer>,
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
        let mut groups = Vec::with_capacity(runs.len());
        for (file, range) in &runs {
            let Some(body) = bakes(file) else {
                continue;
            };
            let l = body.layout;
            let (pipeline, layout) = self.pipeline(pipes, l.gait != 0);
            let info: [u32; 12] = [
                range.start,
                range.end - range.start,
                body.nodes,
                body.slots,
                l.nodes,
                l.slots,
                l.channels,
                l.local,
                l.gait,
                0,
                0,
                0,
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
            groups.push((pipeline.clone(), group, range.end - range.start)); // a handle (reference counted)
        }
        let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
            label: Some("body shaping"),
            timestamp_writes: timer.and_then(|t| t.compute_writes("body shaping")),
        });
        for (pipeline, group, n) in &groups {
            pass.set_pipeline(pipeline);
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
            gait: None,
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

    /// A body on four legs with a spine, turned and scaled bones, and a clip of two frames.
    fn four_legs() -> BodyBake {
        use engine_assets::body_walk::{BodyGait, BodyLeg};
        let mut nodes = Vec::new();
        let mut rows: Vec<[f32; 12]> = Vec::new();
        let mut add = |parent: Option<u32>, t: [f32; 3], turn: f32, s: f32| {
            nodes.push(BodyNode {
                parent,
                axis: [0.0, -1.0, 0.0],
            });
            let (sin, cos) = (0.5 * turn).sin_cos();
            rows.push([sin, 0.0, 0.0, cos, t[0], t[1], t[2], s, s, s, 0.0, 0.0]);
            nodes.len() as u32 - 1
        };
        let root = add(None, [0.0; 3], 0.0, 1.1);
        let hips = add(Some(root), [0.0, 0.6, -0.3], 0.1, 1.0);
        let spine = add(Some(hips), [0.0, 0.0, 0.1], -0.2, 1.0);
        let chest = add(Some(spine), [0.0, 0.05, 0.5], 0.1, 0.95);
        let mut legs = Vec::new();
        for (parent, behind, fore) in [(hips, 0u32, 1.0f32), (chest, 1, -1.0)] {
            for (x, other) in [(-0.15f32, false), (0.15, true)] {
                let a = add(Some(parent), [x, 0.0, 0.0], 0.05, 1.0);
                let b = add(Some(a), [0.0, -0.3, 0.02 * fore], -0.1, 1.0);
                let twist = add(Some(b), [0.0, -0.1, 0.0], 0.05, 1.0);
                let c = add(Some(twist), [0.0, -0.2, 0.0], 0.2, 1.0);
                legs.push(BodyLeg {
                    nodes: [a, b, c],
                    behind,
                    other,
                    on_spine: behind == 1,
                    ankle: 0.04,
                    rest_scale: 1.1,
                    bend: [0.0, 0.0, fore],
                });
            }
        }
        let n = nodes.len();
        let mut local = rows.clone();
        local.extend(rows.iter().enumerate().map(|(i, r)| {
            let mut r = *r;
            let (sin, cos) = (0.004 * i as f32).sin_cos();
            (r[0], r[3]) = (sin, cos);
            r
        }));
        let channel = |name: &str, nodes| ShapeChannel {
            name: name.into(),
            kind: ShapeKind::Length,
            min: 0.25,
            max: 4.0,
            axis: [0.0; 3],
            depth: 0.0,
            nodes,
        };
        let long = |from: usize| {
            legs[from..from + 2]
                .iter()
                .flat_map(|l| l.nodes[..2].to_vec())
                .collect()
        };
        BodyBake {
            slot_node: (0..n as u32).collect(),
            slot_bind: vec![translate(-0.5); n],
            local,
            channels: vec![channel("back", long(0)), channel("front", long(2))],
            gait: Some(BodyGait {
                hips,
                spine: Some(spine),
                forward: [0.0, 0.0, 1.0],
                stance: 0.2,
                weight: 0.5,
                legs,
            }),
            nodes,
        }
    }

    /// Runs the pass over `jobs` of `bake` and returns the palette's floats.
    fn shaped(gpu: &Gpu, bake: &BodyBake, table: &(u64, Arc<Vec<Body>>), jobs: Vec<Job>) -> Vec<f32> {
        let (device, queue) = (&gpu.device, &gpu.queue);
        let gbody = GpuBody::new(device, bake);
        let mut bodies = Bodies::default();
        bodies.palette(device);
        bodies.begin();
        bodies.upload_records(device, queue, Some(table));
        let count = jobs.len() as u32;
        bodies.jobs = jobs;
        bodies.runs.push(("it".into(), 0..count));
        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: None });
        let pipes = crate::pipeline_maker::PipelineMaker::new(device);
        bodies.dispatch(&pipes, queue, |_| Some(&gbody), None, &mut encoder);
        let bytes = bake.slot_node.len() as u64 * u64::from(count) * ENTRY_BYTES;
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
        bytemuck::cast_slice(&read.slice(..).get_mapped_range().unwrap()).to_vec()
    }

    #[test]
    fn the_walking_pass_steps_legs_as_the_cpu_walk_does() {
        use engine_assets::body_walk::walk_pose;
        let gpu = match Gpu::headless() {
            Ok(g) => g,
            Err(e) if std::env::var("SPROUTYARD_REQUIRE_GPU").as_deref() != Ok("1") => {
                eprintln!("skipping GPU test: {e}");
                return;
            }
            Err(e) => panic!("GPU required but unavailable: {e}"),
        };
        let bake = four_legs();
        let gait = bake.gait.as_ref().unwrap();
        gait.check(&bake).unwrap();
        let mut long = BodyRecord {
            set: 3,
            ..Default::default()
        };
        long.channels[0] = bake.channels[0].byte(1.6);
        long.channels[1] = bake.channels[1].byte(0.7);
        // Legs by pair, back first: a peg, one gone, both, a pair gone, a body left to hop.
        let states: [[u8; 4]; 7] = [
            [70, 0, 0, 0],
            [0, 255, 0, 0],
            [0, 0, 0, 255],
            [255, 0, 80, 0],
            [255, 255, 0, 0],
            [0, 40, 0, 60],
            [0, 255, 255, 255],
        ];
        let mut records = vec![BodyRecord::default(), long];
        records.extend(states.iter().map(|s| {
            let mut r = long;
            r.legs[..4].copy_from_slice(s);
            r
        }));
        let of = |r: &BodyRecord| Body {
            set: r.set,
            channels: r.channels,
            stance: r.stance,
            legs: r.legs,
        };
        let table = (1u64, Arc::new(records.iter().map(of).collect::<Vec<_>>()));
        let slots = bake.slot_node.len() as u32;
        let (mut jobs, mut want) = (Vec::new(), Vec::new());
        for i in 0..96 * records.len() as u32 {
            let b = i as usize % records.len();
            let f = |k: f32| (i as f32 * k).fract();
            let froude = [0.0f32, 0.01, 0.2, 0.45, 1.0, 3.0][(i / 2 % 6) as usize];
            let c = engine_core::gait::cycle_at(froude, 0.5);
            let w = WalkStep {
                cycle: f(0.618),
                stride: if froude > 0.0 { 0.5 + f(0.37) } else { 0.0 },
                spin: if froude > 0.0 { f(0.77) - 0.5 } else { 0.0 },
                froude,
                duty: c.duty,
                shift: c.shift,
                lift: c.lift,
                crouch: c.crouch,
                bob: c.bob,
                arms: [0.0, 0.0, 0.4, 1.0][(i / 3 % 4) as usize],
                stance: [0.0, 0.3, 0.65, 0.79, 0.9, 1.0][(i / 5 % 6) as usize],
                slope: [f(0.31) * 0.4 - 0.2, f(0.53) * 0.4 - 0.2],
                plan: None,
            };
            let w = WalkStep {
                plan: engine_assets::body_walk::plan_of(gait, &records[b], w.stance),
                ..w
            };
            let job = Job {
                frames: [0, 1, 0, 0],
                blends: [f(0.19), 0.0, 0.0, 0.0],
                body: [b as u32, i * slots, 0, 0],
                ..Default::default()
            };
            // Every eighth copy plays its clip alone, in the same run.
            if i % 8 == 7 {
                jobs.push(job);
                want.push(pose(&bake, [0, 1, 0, 0], [f(0.19), 0.0, 0.0], &records[b]));
            } else {
                jobs.push(job.walking(&w));
                want.push(walk_pose(
                    &bake,
                    gait,
                    [0, 1, 0, 0],
                    [f(0.19), 0.0, 0.0],
                    &records[b],
                    &w,
                ));
            }
        }
        let got = shaped(&gpu, &bake, &table, jobs);
        let mut worst = (0.0f32, 0);
        let mut by = vec![(0.0f32, 0, 0); records.len()];
        for (i, palette) in want.iter().enumerate() {
            for (slot, (m, _)) in palette.iter().enumerate() {
                let e = (i * slots as usize + slot) * 16;
                for (r, col) in (0..3).flat_map(|r| (0..4).map(move |c| (r, c))) {
                    let d = (got[e + r * 4 + col] - m[col * 4 + r]).abs();
                    assert!(d.is_finite(), "copy {i} slot {slot}");
                    let b = &mut by[i % records.len()];
                    if d > b.0 {
                        *b = (d, i, slot);
                    }
                    if d > worst.0 {
                        worst = (d, i);
                    }
                }
            }
        }
        println!(
            "largest difference {} (copy {}); by body {by:?}",
            worst.0, worst.1
        );
        // A nearly straight leg makes centimetres of knee out of micrometres of hip, and a peg's
        // lower bone goes on past its end: the driver's `asin` shows there.
        for (b, (d, i, slot)) in by.iter().enumerate() {
            let most = if b < 2 { 2e-3 } else { 1e-2 };
            assert!(
                *d < most,
                "GPU and CPU walks differ by {d} in copy {i} slot {slot}"
            );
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
                legs: [0; 8],
            },
            BodyRecord {
                set: 0b01_0101,
                channels: {
                    let mut c = [0u8; 32];
                    c[..6].copy_from_slice(&[10, 0, 90, 0, 0, 0]);
                    c
                },
                stance: 0,
                legs: [0; 8],
            },
        ];
        let table: Vec<Body> = records
            .iter()
            .map(|r| Body {
                set: r.set,
                channels: r.channels,
                stance: r.stance,
                legs: r.legs,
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
                ..Default::default()
            });
        }
        bodies.runs.push(("arm".into(), 0..cases.len() as u32));
        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: None });
        bodies.dispatch(
            &crate::pipeline_maker::PipelineMaker::new(device),
            queue,
            |_| Some(&gbody),
            None,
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
