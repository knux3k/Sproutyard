//! Bodies drawn as parts (package ANI-14, decision 0834): a crowd with `CrowdParts` draws its
//! near and mid copies from a part library, each place the variant its body names, all in one
//! indirect multi-draw per level and pass.
//!
//! Ownership: [`GpuLibrary`] (in `Crowds::libraries`, by file) owns the library's meshes on the
//! GPU, joined into one vertex, skin and index buffer so every mesh draws from the same
//! bindings. `prepare` (in `crowd.rs`) appends the frame's part instances to the crowd instance
//! list and pushes one [`PartsCall`] per crowd and level; [`write_args`] fills the indirect
//! arguments once per frame.

use crate::skinning::SkinVertex;
use engine_assets::parts::PartLibrary;
use wgpu::util::DeviceExt;

/// One library on the GPU.
pub(crate) struct GpuLibrary {
    pub(super) vertices: wgpu::Buffer,
    pub(super) skin: wgpu::Buffer,
    pub(super) indices: wgpu::Buffer,
    /// Per mesh: first index, index count, base vertex. Meshes are per place its surface
    /// piece, then its variants in name order.
    pub(super) meshes: Vec<[u32; 3]>,
    /// Per place, its surface piece's mesh, and its variant count.
    pub(super) places: Vec<(u32, u32)>,
    /// The bake file the library was made for, as the crowd names bakes.
    pub(super) bake: String,
    /// The part uniform its draws read (one entry: slot 0, no part index for looks).
    pub(super) part_uniform: wgpu::Buffer,
    /// Group 3 of the crowd pipelines for this library: the bake's pose image, its own part
    /// uniform, plain looks and the body palette. Made once the bake is on the GPU.
    pub(super) group: Option<wgpu::BindGroup>,
}

impl GpuLibrary {
    /// Loads library `file` (relative to `base`, as scenes name files).
    pub(super) fn load(device: &wgpu::Device, file: &str, base: &std::path::Path) -> Result<Self, String> {
        let path = base.join(file);
        let bytes = std::fs::read(&path).map_err(|e| format!("`{file}`: {e}"))?;
        let lib = PartLibrary::from_bytes(&bytes).map_err(|e| format!("`{file}`: {e}"))?;
        // The library names its bake from its own folder; crowds name bakes from the scene.
        let bake = match file.rsplit_once('/') {
            Some((dir, _)) if !dir.is_empty() => format!("{dir}/{}", lib.bake),
            _ => lib.bake.clone(),
        };
        let mut vertices: Vec<super::MeshVertex> = Vec::new();
        let mut skin: Vec<SkinVertex> = Vec::new();
        let mut indices: Vec<u32> = Vec::new();
        let mut meshes = Vec::new();
        let mut places = Vec::with_capacity(lib.places.len());
        for place in &lib.places {
            places.push((meshes.len() as u32, place.variants.len() as u32));
            for m in std::iter::once(&place.surface).chain(place.variants.iter().map(|v| &v.mesh)) {
                let base_vertex = vertices.len() as u32;
                let first = indices.len() as u32;
                for i in 0..m.positions.len() {
                    vertices.push(super::MeshVertex {
                        position: m.positions[i],
                        normal: m.normals.get(i).copied().unwrap_or([0.0, 1.0, 0.0]),
                        uv: m.uvs.get(i).copied().unwrap_or_default(),
                        color: [255; 4],
                    });
                    skin.push(SkinVertex {
                        joints: m.joints.get(i).copied().unwrap_or_default(),
                        weights: m.weights.get(i).copied().unwrap_or([1.0, 0.0, 0.0, 0.0]),
                    });
                }
                // The same vertex cache order as models (decision 0301).
                let mut ix = m.indices.clone();
                crate::cull::cache_order(&mut ix, m.positions.len());
                indices.extend_from_slice(&ix);
                meshes.push([first, ix.len() as u32, base_vertex]);
            }
        }
        if vertices.is_empty() || indices.is_empty() {
            return Err(format!("`{file}` has no meshes"));
        }
        let buffer = |label: &str, contents: &[u8], usage| {
            device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some(label),
                contents,
                usage,
            })
        };
        Ok(Self {
            vertices: buffer(
                "part vertices",
                bytemuck::cast_slice(&vertices),
                wgpu::BufferUsages::VERTEX,
            ),
            skin: buffer(
                "part skin",
                bytemuck::cast_slice(&skin),
                wgpu::BufferUsages::VERTEX,
            ),
            indices: buffer(
                "part indices",
                bytemuck::cast_slice(&indices),
                wgpu::BufferUsages::INDEX,
            ),
            meshes,
            places,
            bake,
            part_uniform: device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("part library uniform"),
                size: super::crowd::PART_STRIDE,
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            }),
            group: None,
        })
    }

    /// The mesh place `p` draws for variant byte `v` (0 or past its variants: the surface).
    pub(super) fn mesh(&self, p: usize, v: u8) -> Option<u32> {
        let &(first, count) = self.places.get(p)?;
        Some(if u32::from(v) <= count {
            first + u32::from(v)
        } else {
            first
        })
    }
}

/// One multi-draw: a crowd's part instances at one level, by mesh.
pub(crate) struct PartsCall {
    pub(super) crowd: usize,
    /// First argument entry of this call and how many (one per mesh with instances).
    pub(super) args: std::ops::Range<u32>,
    pub(super) shadow: bool,
}

/// The indirect arguments of every parts call this frame.
#[derive(Default)]
pub(crate) struct PartArgs {
    pub(super) list: Vec<wgpu::util::DrawIndexedIndirectArgs>,
    pub(super) buffer: Option<wgpu::Buffer>,
}

/// Sends this frame's arguments (nothing when there are none).
pub(super) fn write_args(device: &wgpu::Device, queue: &wgpu::Queue, args: &mut PartArgs) {
    if args.list.is_empty() {
        return;
    }
    let bytes: Vec<u8> = args
        .list
        .iter()
        .flat_map(|a| a.as_bytes().iter().copied())
        .collect();
    let fits = args
        .buffer
        .as_ref()
        .is_some_and(|b| b.size() >= bytes.len() as u64);
    if !fits {
        args.buffer = Some(device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("part draw arguments"),
            size: (bytes.len() as u64).next_power_of_two().max(1024),
            usage: wgpu::BufferUsages::INDIRECT | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        }));
    }
    if let Some(b) = &args.buffer {
        queue.write_buffer(b, 0, &bytes);
    }
}

/// Sorts `pairs` (copy instance, mesh) into runs by mesh, each run in copy order, so the image
/// is the same every run; returns per mesh with instances (mesh, first, count) in mesh order.
/// `order` receives the copy instances in run order. A counting sort: two passes over the
/// pairs, no comparisons.
pub(super) fn group_by_mesh(
    pairs: &[(u32, u32)],
    meshes: usize,
    counts: &mut Vec<u32>,
    order: &mut Vec<u32>,
) -> Vec<(u32, u32, u32)> {
    counts.clear();
    counts.resize(meshes + 1, 0);
    for &(_, m) in pairs {
        if let Some(c) = counts.get_mut(m as usize) {
            *c += 1;
        }
    }
    let mut runs = Vec::new();
    let mut at = 0u32;
    for (m, c) in counts.iter_mut().enumerate().take(meshes) {
        let n = *c;
        if n > 0 {
            runs.push((m as u32, at, n));
        }
        *c = at;
        at += n;
    }
    order.clear();
    order.resize(at as usize, 0);
    for &(copy, m) in pairs {
        if let Some(c) = counts.get_mut(m as usize)
            && (m as usize) < meshes
        {
            order[*c as usize] = copy;
            *c += 1;
        }
    }
    runs
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn instances_group_by_mesh_in_copy_order() {
        let pairs = [(0, 2), (0, 0), (1, 2), (1, 1), (2, 2), (2, 0)];
        let (mut counts, mut order) = (Vec::new(), Vec::new());
        let runs = group_by_mesh(&pairs, 3, &mut counts, &mut order);
        assert_eq!(runs, [(0, 0, 2), (1, 2, 1), (2, 3, 3)]);
        assert_eq!(order, [0, 2, 1, 0, 1, 2]);
    }
}
