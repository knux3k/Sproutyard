//! Uploading meshes a game builds in code (decision 0180).
//!
//! A `mesh:<name>` asset becomes an ordinary [`GpuModel`] with one part, so every draw path
//! (instancing, culling, level of detail, shadows, bulk draws) treats it like a glTF model.
//! A mesh is uploaded the first time a frame draws it and again whenever the game stores a
//! new version; a new version of the same size is written into the existing buffers
//! instead of allocating new ones, so a game can rewrite a terrain patch every frame.

use super::{GpuModel, GpuPart, MeshVertex, Renderer, color8};
use crate::assets::MaterialData;
use crate::occlusion::Shape;
use engine_core::mesh::{GameMesh, mesh_name};
use std::collections::BTreeSet;
use wgpu::util::DeviceExt;

impl Renderer {
    /// Uploads the game meshes `frame` draws that are new or changed, records an error for
    /// names that do not exist, and frees GPU copies of meshes the game removed.
    pub(super) fn sync_game_meshes(&mut self, frame: &crate::extract::FrameData) {
        // Versions of models dropped from the cache (trim, level of detail switched on)
        // no longer describe anything on the GPU.
        let models = &self.models;
        self.game_mesh_versions
            .retain(|k, _| matches!(models.get(k), Some(Ok(_))));
        let wanted: BTreeSet<&str> = frame
            .meshes
            .iter()
            .map(|d| &*d.asset)
            .chain(frame.bulk.iter().map(|b| b.asset.as_str()))
            .filter(|a| mesh_name(a).is_some())
            .collect();
        // Only a mesh an entity draws can hide others, and only under occlusion culling: the
        // shape for it is made for no other, since for a mesh stored anew every few ticks it
        // costs more than the upload and the draw together (decision 0964).
        let solid: BTreeSet<&str> = match frame.occlusion {
            Some(_) => frame
                .meshes
                .iter()
                .map(|d| &*d.asset)
                .filter(|a| mesh_name(a).is_some())
                .collect(),
            None => BTreeSet::new(),
        };
        for &asset in &wanted {
            let name = mesh_name(asset).unwrap_or_default();
            match frame.game_meshes.get(name) {
                None => {
                    self.game_mesh_versions.remove(asset);
                    self.models.insert(
                        asset.to_string(),
                        Err(format!(
                            "no game mesh named `{name}` (store one with GameMeshes::set)"
                        )),
                    );
                }
                Some(entry) => {
                    let shaped = solid.contains(asset);
                    if let Some((version, had)) = self.game_mesh_versions.get_mut(asset)
                        && *version == entry.version
                    {
                        // Uploaded before anything asked for its shape: made now, once.
                        if shaped
                            && !*had
                            && let Some(Ok(model)) = self.models.get_mut(asset)
                            && let [part] = model.parts.as_mut_slice()
                        {
                            part.occluder = Shape::from_mesh(&entry.mesh.positions, &entry.mesh.indices);
                            *had = true;
                        }
                        continue;
                    }
                    // Uploaded in a later step of a loading frame (decision 0919).
                    if self.step_spent() {
                        continue;
                    }
                    let previous = match self.models.remove(asset) {
                        Some(Ok(m)) => Some(m),
                        _ => None,
                    };
                    let gpu = self.upload_game_mesh(&entry.mesh, previous, shaped);
                    self.models.insert(asset.to_string(), Ok(gpu));
                    self.game_mesh_versions
                        .insert(asset.to_string(), (entry.version, shaped));
                }
            }
        }
        // Meshes the game removed: free them now rather than at the next trim.
        let meshes = &frame.game_meshes;
        let before = self.models.len();
        self.models.retain(|k, _| match mesh_name(k) {
            Some(n) => meshes.contains_key(n) || wanted.contains(k.as_str()),
            None => true,
        });
        if self.models.len() != before {
            let models = &self.models;
            self.game_mesh_versions.retain(|k, _| models.contains_key(k));
        }
    }

    /// One-part model for `mesh`, reusing `previous`'s buffers when the sizes match.
    /// `shaped`: with the shape it hides others by.
    fn upload_game_mesh(&self, mesh: &GameMesh, previous: Option<GpuModel>, shaped: bool) -> GpuModel {
        let occluder = shaped
            .then(|| Shape::from_mesh(&mesh.positions, &mesh.indices))
            .flatten();
        let normals = if mesh.normals.len() == mesh.positions.len() {
            std::borrow::Cow::Borrowed(&mesh.normals)
        } else {
            // Stored without `GameMeshes::set` (shared): fill in here.
            std::borrow::Cow::Owned(mesh.computed_normals())
        };
        let vertices: Vec<MeshVertex> = (0..mesh.positions.len())
            .map(|i| MeshVertex {
                position: mesh.positions[i],
                normal: normals[i],
                uv: mesh.uvs.get(i).copied().unwrap_or([0.0; 2]),
                color: mesh.colors.get(i).map_or([255; 4], |&c| color8(c)),
            })
            .collect();
        let lods: Vec<Vec<u32>> = if !mesh.lods.is_empty() {
            mesh.lods.clone()
        } else if self.lod_wanted && !mesh.fixed_detail {
            crate::cull::reduced_levels(&mesh.indices, &mesh.positions)
        } else {
            Vec::new()
        };
        let bounds = crate::cull::Sphere::around(&mesh.positions);
        let colors = !mesh.colors.is_empty();
        let vbytes: &[u8] = bytemuck::cast_slice(&vertices);
        let ibytes: &[u8] = bytemuck::cast_slice(&mesh.indices);

        let deform = crate::skinning::Deform::for_game_mesh(&self.shared.device, mesh);
        // Same sizes as before: write in place, no new allocation (rigid meshes only; a
        // skinned one gets its skin buffer anew).
        if let Some(mut model) = previous.filter(|_| deform.is_none())
            && let [part] = model.parts.as_mut_slice()
            && part.deform.is_none()
            && part.vertices.size() == vbytes.len() as u64
            && part.indices.size() == ibytes.len() as u64
            && part.lods.len() == lods.len()
            && part
                .lods
                .iter()
                .zip(&lods)
                .all(|((b, _), l)| b.size() == (l.len() * 4) as u64)
        {
            self.shared.queue.write_buffer(&part.vertices, 0, vbytes);
            self.shared.queue.write_buffer(&part.indices, 0, ibytes);
            for ((buffer, _), list) in part.lods.iter().zip(&lods) {
                self.shared
                    .queue
                    .write_buffer(buffer, 0, bytemuck::cast_slice(list));
            }
            part.bounds = bounds;
            part.extent = crate::occlusion::extent(&mesh.positions);
            part.colors = colors;
            part.occluder = occluder;
            return model;
        }

        let buffer = |label, contents: &[u8], usage: wgpu::BufferUsages| {
            self.shared
                .device
                .create_buffer_init(&wgpu::util::BufferInitDescriptor {
                    label: Some(label),
                    contents,
                    usage: usage | wgpu::BufferUsages::COPY_DST,
                })
        };
        let part = GpuPart {
            vertices: buffer("game mesh vertices", vbytes, wgpu::BufferUsages::VERTEX),
            indices: buffer("game mesh indices", ibytes, wgpu::BufferUsages::INDEX),
            index_count: mesh.indices.len() as u32,
            material: 0,
            transform: glam::Mat4::IDENTITY,
            node: None,
            deform,
            colors,
            bounds,
            extent: crate::occlusion::extent(&mesh.positions),
            lods: lods
                .iter()
                .map(|l| {
                    (
                        buffer(
                            "game mesh lod indices",
                            bytemuck::cast_slice(l),
                            wgpu::BufferUsages::INDEX,
                        ),
                        l.len() as u32,
                    )
                })
                .collect(),
            // Game meshes are not in ray-traced scenes yet (decision 0180).
            rt: None,
            occluder,
        };
        let buffer_bytes =
            part.vertices.size() + part.indices.size() + part.lods.iter().map(|(b, _)| b.size()).sum::<u64>();
        GpuModel {
            buffer_bytes,
            parts: vec![part],
            materials: vec![(self.plain_material.clone(), MaterialData::default())],
            // A skinned mesh has one skin of `joint_count` joints. Its joints name no node and
            // its inverse bind matrices are identity: an entity drawing it shows the bind pose,
            // a bulk draw gives the palettes itself (decision 0185).
            skins: match mesh.joint_count() {
                0 => Vec::new(),
                n => vec![crate::skinning::GpuSkin {
                    joints: vec![usize::MAX; n],
                    inverse_bind: vec![glam::Mat4::IDENTITY; n],
                }],
            },
            rest: Vec::new(),
            rest_morph: Vec::new(),
            bounds: mesh
                .bounds()
                .map(|(lo, hi)| (glam::Vec3::from(lo), glam::Vec3::from(hi))),
            texture_bytes: 0,
            views: Vec::new(),
            serial: super::models::next_serial(),
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::{Gpu, Offscreen, extract};
    use engine_core::mesh::{GameMesh, GameMeshes};
    use engine_core::spatial::{BulkDraw, BulkDrawContext, BulkDrawHooks, LevelOfDetail, OcclusionCulling};
    use engine_core::{Sim, default_registry};

    fn gpu() -> Option<Gpu> {
        match Gpu::headless() {
            Ok(g) => Some(g),
            Err(e) if std::env::var("SPROUTYARD_REQUIRE_GPU").as_deref() != Ok("1") => {
                eprintln!("skipping GPU test: {e}");
                None
            }
            Err(e) => panic!("GPU required but unavailable: {e}"),
        }
    }

    fn placed(id: u32, asset: &str, z: f32) -> String {
        format!(
            r#", {{"id": {id}, "components": {{"Model": {{"asset": "{asset}"}},
            "Transform": {{"translation": {{"x": 0, "y": 0, "z": {z}}}, "rotation": {{"x": 0, "y": 0, "z": 0, "w": 1}},
            "scale": {{"x": 1, "y": 1, "z": 1}}}}}}}}"#
        )
    }

    /// A camera at the origin looking along -Z, and `extra`.
    fn world(extra: &str) -> Sim {
        let text = format!(
            r#"{{"format": "marionette.scene", "version": 1,
            "resources": {{"AmbientLight": {{"color": {{"r": 1, "g": 1, "b": 1, "a": 1}}, "intensity": 0.5}}}}, "entities": [
            {{"id": 1, "name": "camera", "components": {{
                "Camera": {{"clear_color": {{"r": 0, "g": 0, "b": 0, "a": 1}},
                    "projection": {{"Perspective": {{"far": 100.0, "fov_y_degrees": 60.0, "near": 0.1}}}}}}}}}}{extra}]}}"#
        );
        Sim::from_text(&text, None, default_registry(), 1).unwrap()
    }

    /// A wall in the XY plane facing the camera: one square, and just behind it a panel of
    /// 12 x 12 cells, which gives the simplifier something to reduce.
    fn wall() -> GameMesh {
        let mut m = GameMesh::grid(12, 12, 4.0, 4.0, |_, _| 0.0);
        for p in &mut m.positions {
            *p = [p[0], -p[2], -0.1];
        }
        let first = m.positions.len() as u32;
        m.positions.extend([
            [-2.0, -2.0, 0.0],
            [2.0, -2.0, 0.0],
            [2.0, 2.0, 0.0],
            [-2.0, 2.0, 0.0],
        ]);
        m.uvs.resize(m.positions.len(), [0.0; 2]);
        m.normals = vec![[0.0, 0.0, 1.0]; m.positions.len()];
        m.indices.extend([0, 1, 2, 0, 2, 3].map(|i| first + i));
        m
    }

    fn bulk(_: &bevy_ecs::world::World, _: &BulkDrawContext, out: &mut Vec<BulkDraw>) {
        out.push(BulkDraw {
            asset: "mesh:water".into(),
            transforms: vec![[1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, -9.0]],
            ..BulkDraw::default()
        });
    }

    /// Decision 0964: a mesh a module draws in bulk gets no hiding shape and, with
    /// `fixed_detail`, no simplified copies; a mesh an entity draws keeps both, hides the cube
    /// behind it, and gets its shape also when it was uploaded before anything asked for one.
    #[test]
    fn only_meshes_that_can_hide_others_get_a_shape_and_fixed_ones_no_copies() {
        let Some(gpu) = gpu() else { return };
        let scene = placed(2, "mesh:wall", -3.0) + &placed(3, "primitive:cube", -6.0);
        let mut sim = world(&scene);
        let mut meshes = GameMeshes::default();
        meshes.set("wall", wall()).unwrap();
        let water = GameMesh {
            fixed_detail: true,
            ..wall()
        };
        meshes.set("water", water).unwrap();
        sim.world.insert_resource(meshes);
        sim.world
            .get_resource_or_insert_with(BulkDrawHooks::default)
            .0
            .push(bulk);
        sim.world.insert_resource(LevelOfDetail {
            medium_below: 0.2,
            low_below: 0.05,
            hide_below: 0.0,
        });
        let mut off = Offscreen::new(&gpu, 64, 64, 1, std::env::temp_dir());
        let part = |off: &Offscreen, name: &str| {
            let model = off.renderer.models.get(name).unwrap().as_ref().unwrap();
            (model.parts[0].occluder.is_some(), model.parts[0].lods.len())
        };

        let open = off.render(&gpu, &extract(&sim.world), None).unwrap();
        let before = off.read_pixels(&gpu).unwrap();
        assert_eq!(open.occluded, 0);
        assert_eq!(part(&off, "mesh:wall"), (false, 2), "nothing hides yet");
        assert_eq!(part(&off, "mesh:water"), (false, 0));

        sim.world.insert_resource(OcclusionCulling {
            resolution: 128,
            min_size: 0.1,
            max_occluders: 64,
        });
        let hidden = off.render(&gpu, &extract(&sim.world), None).unwrap();
        assert_eq!(part(&off, "mesh:wall"), (true, 2), "shaped later, same version");
        assert_eq!(part(&off, "mesh:water"), (false, 0));
        assert_eq!(hidden.occluded, 2, "the wall hides the cube and the water");
        assert_eq!(off.read_pixels(&gpu).unwrap(), before);

        // Stored anew: the wall is shaped with the upload.
        sim.world
            .resource_mut::<GameMeshes>()
            .set("wall", wall())
            .unwrap();
        off.render(&gpu, &extract(&sim.world), None).unwrap();
        assert_eq!(part(&off, "mesh:wall"), (true, 2));
    }
}
