//! Bodies drawn as parts (package ANI-14, decision 0834): a crowd with `CrowdParts` draws its
//! near and mid copies from a part library, each place the variant its body names, all in one
//! indirect multi-draw per level and pass.
//!
//! Ownership: [`GpuLibrary`] (in `Crowds::libraries`, by file) owns the library's meshes on the
//! GPU, joined into one vertex, skin and index buffer so every mesh draws from the same
//! bindings. `prepare` (in `crowd.rs`) lists the frame's part instances, each the index of its
//! copy in the crowd instances (decision 0848), and pushes one [`PartsCall`] per crowd and level; [`write_args`] fills the indirect
//! arguments once per frame.

use crate::skinning::SkinVertex;
use engine_assets::parts::{NOTHING, PartLibrary};
use wgpu::util::DeviceExt;

/// Share of triangles a part keeps at mid, and the simplifier's error bound there (decision
/// 0835). Edges stay locked, so reduced parts still meet the surface and each other.
const MID_SHARE: f32 = 0.5;
const MID_ERROR: f32 = 0.02;

/// One place of a library on the GPU.
pub(super) struct GpuPlace {
    /// Its first mesh: the surface piece, then its variants, under and over parts in order.
    first: u32,
    /// Variants, under parts and over parts.
    counts: [u32; 3],
    /// The groups it belongs to (place indices).
    groups: Vec<u32>,
    /// Whether it is a group (no surface of its own).
    group: bool,
    /// Worn parts (layer 1 under or 2 over, byte) that hide its surface.
    covers: Vec<(usize, u8)>,
}

/// One library on the GPU.
pub(crate) struct GpuLibrary {
    pub(super) vertices: wgpu::Buffer,
    pub(super) skin: wgpu::Buffer,
    pub(super) indices: wgpu::Buffer,
    /// Per mesh: first index, index count, base vertex. Meshes are per place its surface
    /// piece, then its variants and worn parts in name order; reduced mid meshes follow.
    pub(super) meshes: Vec<[u32; 3]>,
    /// Per mesh: the mesh drawn for it at mid (itself when it was not reduced).
    mid: Vec<u32>,
    /// Per mesh: whether it draws at mid (surface pieces and large parts) or leaves it to the
    /// place's surface.
    large: Vec<bool>,
    places: Vec<GpuPlace>,
    /// The bake file the library was made for, as the crowd names bakes.
    pub(super) bake: String,
    /// Per mesh (reduced mid meshes too): its material slot (decision 0849).
    pub(super) slots: Vec<u8>,
    /// The atlas and slots as read, until the renderer makes their materials.
    pub(super) look: Option<engine_assets::part_look::PartLook>,
    /// Per slot: its material group and how it draws; empty draws every part with the bake
    /// model's first material.
    pub(super) materials: Vec<(wgpu::BindGroup, engine_assets::MaterialData)>,
    /// The part uniforms its draws read, one [`super::crowd::PART_STRIDE`] entry per slot
    /// (no part index for looks).
    pub(super) part_uniform: wgpu::Buffer,
    /// Group 3 of the parts pipelines for this library: the bake's pose image, its own part
    /// uniform, plain looks, the body palette and the frame's copies (decision 0848), with the
    /// copies buffer it was made on. Made again when that buffer is replaced.
    pub(super) group: Option<(wgpu::BindGroup, wgpu::Buffer)>,
}

impl GpuLibrary {
    /// Loads library `file` (relative to `base`, as scenes name files).
    pub(super) fn load(device: &wgpu::Device, file: &str, base: &std::path::Path) -> Result<Self, String> {
        let path = base.join(file);
        let bytes = engine_host::files::read(&path).map_err(|e| format!("`{file}`: {e}"))?;
        let mut lib = PartLibrary::from_bytes(&bytes).map_err(|e| format!("`{file}`: {e}"))?;
        // The library names its bake from its own folder; crowds name bakes from the scene.
        let bake = match file.rsplit_once('/') {
            Some((dir, _)) if !dir.is_empty() => format!("{dir}/{}", lib.bake),
            _ => lib.bake.clone(),
        };
        let mut vertices: Vec<super::MeshVertex> = Vec::new();
        let mut skin: Vec<SkinVertex> = Vec::new();
        let mut indices: Vec<u32> = Vec::new();
        let mut meshes = Vec::new();
        let mut large = Vec::new();
        // Reduced mid indices, per mesh with one: (mesh, indices); appended after all meshes.
        let mut reduced: Vec<(usize, Vec<u32>)> = Vec::new();
        let mut places = Vec::with_capacity(lib.places.len());
        for (pi, place) in lib.places.iter().enumerate() {
            let counts = [
                place.variants.len() as u32,
                place.worn[0].len() as u32,
                place.worn[1].len() as u32,
            ];
            let covers = place
                .covers
                .iter()
                .filter_map(|c| {
                    let (layer, thing) = c.split_once('/')?;
                    let l = engine_assets::parts::LAYERS.iter().position(|x| *x == layer)?;
                    let k = place.worn[l].iter().position(|v| v.name == thing)?;
                    Some((l + 1, (k + 1) as u8))
                })
                .collect();
            let groups = lib
                .places
                .iter()
                .enumerate()
                .filter(|(_, g)| g.children.contains(&(pi as u32)))
                .map(|(g, _)| g as u32)
                .collect();
            places.push(GpuPlace {
                first: meshes.len() as u32,
                counts,
                groups,
                group: !place.children.is_empty(),
                covers,
            });
            let all = std::iter::once((&place.surface, true)).chain(
                place
                    .variants
                    .iter()
                    .chain(&place.worn[0])
                    .chain(&place.worn[1])
                    .map(|v| (&v.mesh, v.large || v.name == engine_assets::parts::CAP)),
            );
            for (m, big) in all {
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
                if big && let Some(r) = super::crowd::reduced(&ix, &m.positions, MID_SHARE, MID_ERROR, true) {
                    reduced.push((meshes.len(), r));
                }
                indices.extend_from_slice(&ix);
                meshes.push([first, ix.len() as u32, base_vertex]);
                large.push(big);
            }
        }
        let mut mid: Vec<u32> = (0..meshes.len() as u32).collect();
        let mut slots = match lib.look.as_mut() {
            Some(l) => std::mem::take(&mut l.mesh_slots),
            None => vec![0; meshes.len()],
        };
        for (m, ix) in reduced {
            let base_vertex = meshes[m][2];
            mid[m] = meshes.len() as u32;
            slots.push(slots.get(m).copied().unwrap_or(0));
            meshes.push([indices.len() as u32, ix.len() as u32, base_vertex]);
            indices.extend_from_slice(&ix);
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
            mid,
            large,
            places,
            bake,
            slots,
            look: lib.look,
            materials: Vec::new(),
            part_uniform: device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("part library uniform"),
                size: super::crowd::PART_STRIDE * engine_assets::part_look::MAX_SLOTS as u64,
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            }),
            group: None,
        })
    }

    /// Pushes the meshes one body draws at near (`mid` false) or mid, read from its bytes:
    /// a variant per place (0 the surface, 255 nothing), then a byte per place per worn layer
    /// (decision 0847). A group chosen whole stands for its smaller places; a covering worn
    /// part hides the surface under it; at mid a part not marked large leaves its place's
    /// surface to stand for it, and a worn part not marked large is not drawn (decision 0835).
    pub(super) fn meshes_of(&self, bytes: &[u8], mid: bool, out: &mut Vec<u32>) {
        meshes_of(&self.places, &self.large, &self.mid, bytes, mid, out);
    }
}

/// [`GpuLibrary::meshes_of`] on plain data, so it is tested without a device.
fn meshes_of(places: &[GpuPlace], large: &[bool], mids: &[u32], bytes: &[u8], mid: bool, out: &mut Vec<u32>) {
    let n = places.len();
    let byte = |i: usize| bytes.get(i).copied().unwrap_or(0);
    let push = |out: &mut Vec<u32>, m: u32| {
        out.push(if mid {
            mids.get(m as usize).copied().unwrap_or(m)
        } else {
            m
        });
    };
    let shows = |m: u32| !mid || large.get(m as usize).copied().unwrap_or(true);
    for (i, p) in places.iter().enumerate() {
        let own = byte(i);
        if own == NOTHING {
            continue;
        }
        let surface = p.first;
        // A group chosen whole draws its part (or, at mid, its smaller places' surfaces when
        // that part is small).
        let whole = p
            .groups
            .iter()
            .map(|&g| (g as usize, byte(g as usize)))
            .find(|&(_, b)| b != 0 && b != NOTHING);
        let chosen = match whole {
            Some((g, b)) => {
                let gp = &places[g];
                let part = (u32::from(b) <= gp.counts[0]).then(|| gp.first + u32::from(b));
                if part.is_some_and(shows) {
                    None
                } else {
                    Some(surface)
                }
            }
            None if own != 0 && u32::from(own) <= p.counts[0] => {
                let part = surface + u32::from(own);
                match (shows(part), p.group) {
                    (true, _) => Some(part),
                    // A small group part at mid: its smaller places draw their surfaces.
                    (false, true) => None,
                    (false, false) => Some(surface),
                }
            }
            // A group has no surface of its own; a byte past the variants draws the surface.
            None => (!p.group).then_some(surface),
        };
        let mut worn_drawn = [false; 3];
        let mut first_worn = surface + 1 + p.counts[0];
        for layer in 1..3 {
            let w = byte(i + layer * n);
            if w != 0 && w != NOTHING && u32::from(w) <= p.counts[layer] {
                let m = first_worn + u32::from(w) - 1;
                if shows(m) {
                    push(out, m);
                    worn_drawn[layer] = p.covers.contains(&(layer, w));
                }
            }
            first_worn += p.counts[layer];
        }
        if let Some(m) = chosen {
            if m == surface && (worn_drawn[1] || worn_drawn[2]) {
                continue;
            }
            push(out, m);
        }
    }
}

/// One multi-draw: a crowd's part instances at one level, by mesh.
pub(crate) struct PartsCall {
    pub(super) crowd: usize,
    /// The material slot its meshes draw in.
    pub(super) slot: u8,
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

    /// Places: 0 `a` (2 variants, 1 over part that covers), 1 `b`, 2 group of both (1
    /// variant). Meshes: a 0..=3, b 4, group 5..=6. At mid only `a`'s variant 1 and the group's
    /// part are large.
    fn plan() -> (Vec<GpuPlace>, Vec<bool>, Vec<u32>) {
        let place = |first, counts, groups: Vec<u32>, group, covers| GpuPlace {
            first,
            counts,
            groups,
            group,
            covers,
        };
        let places = vec![
            place(0, [2, 0, 1], vec![2], false, vec![(2, 1)]),
            place(4, [0, 0, 0], vec![2], false, vec![]),
            place(5, [1, 0, 0], vec![], true, vec![]),
        ];
        let large = vec![true, true, false, false, true, true, true];
        let mids = (10..17).collect();
        (places, large, mids)
    }

    #[test]
    fn a_body_picks_its_meshes_by_its_bytes() {
        let (places, large, mids) = plan();
        let mut out = Vec::new();
        let mut at = |bytes: &[u8], mid: bool| {
            out.clear();
            meshes_of(&places, &large, &mids, bytes, mid, &mut out);
            out.clone()
        };
        // Plain surface; a variant; nothing at `b`.
        assert_eq!(at(&[], false), [0, 4]);
        assert_eq!(at(&[2, NOTHING], false), [2]);
        // The group chosen whole stands for both.
        assert_eq!(at(&[1, 0, 1], false), [6]);
        // A covering over part hides the surface; on a variant it does not.
        let mut worn = vec![0u8; 9];
        worn[6] = 1;
        assert_eq!(at(&worn, false), [3, 4]);
        worn[0] = 1;
        assert_eq!(at(&worn, false), [3, 1, 4]);
        // At mid: reduced meshes; a small variant leaves the surface; a small worn part goes.
        assert_eq!(at(&[2], true), [10, 14]);
        assert_eq!(at(&[1], true), [11, 14]);
        assert_eq!(at(&worn, true), [11, 14]);
        assert_eq!(at(&[0, 0, 1], true), [16]);
    }

    #[test]
    fn instances_group_by_mesh_in_copy_order() {
        let pairs = [(0, 2), (0, 0), (1, 2), (1, 1), (2, 2), (2, 0)];
        let (mut counts, mut order) = (Vec::new(), Vec::new());
        let runs = group_by_mesh(&pairs, 3, &mut counts, &mut order);
        assert_eq!(runs, [(0, 0, 2), (1, 2, 1), (2, 3, 3)]);
        assert_eq!(order, [0, 2, 1, 0, 1, 2]);
    }
}
