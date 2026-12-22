//! The baked light probe grid on the GPU (REN-11, decision 0398), and the bake.
//!
//! The grid is one 3D half-float texture (binding 19 of group 1): probes along y and z as
//! they stand, and along x three blocks side by side, one per colour, each texel holding
//! that colour's `[a, bx, by, bz]`. The lit shader clamps its coordinate inside a block, so
//! hardware trilinear filtering never mixes colours. 24 bytes per probe on the GPU: a full
//! grid of 8192 probes is 192 KB. With no grid the texture is a 1x1x1 stand-in.
//!
//! The renderer owns the texture (`Lighting::light_grid`); `prepare` reads the bake file
//! when the frame's grid changes, and a file that is missing, damaged or made for other
//! probes leaves the scene lit as without the grid. That is not an error (a scene is drawn
//! before its first bake): [`Renderer::light_grid_note`] says why, and `light_bake` with
//! `check` reports it.

use super::Renderer;
use crate::extract::FrameData;
use crate::light_grid::{Bake, FACE, LightGridData, VALUES};

/// The grid texture and what it holds.
pub(crate) struct GridGpu {
    pub view: wgpu::TextureView,
    /// The grid the texture holds (`None`: the stand-in).
    pub held: Option<LightGridData>,
    /// Why the frame's grid is not in use, and for which grid (read once per change).
    note: Option<(LightGridData, String)>,
}

impl GridGpu {
    /// The 1x1x1 stand-in.
    pub fn new(device: &wgpu::Device, queue: &wgpu::Queue) -> Self {
        Self {
            view: upload(device, queue, [1, 1, 1], &[0; VALUES]),
            held: None,
            note: None,
        }
    }

    /// True while the texture holds `grid`'s probes from `grid`'s file. Positions are not
    /// compared: the shader places the probes where the frame says the grid stands.
    pub fn holds(&self, grid: &LightGridData) -> bool {
        self.held
            .as_ref()
            .is_some_and(|h| h.file == grid.file && h.counts == grid.counts && h.spacing == grid.spacing)
    }
}

/// Uploads `values` ([`VALUES`] half floats per probe, x fastest) as the grid texture.
fn upload(device: &wgpu::Device, queue: &wgpu::Queue, counts: [u32; 3], values: &[u16]) -> wgpu::TextureView {
    let [nx, ny, nz] = counts.map(|c| c.max(1));
    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("light probe grid"),
        size: wgpu::Extent3d {
            width: nx * 3,
            height: ny,
            depth_or_array_layers: nz,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D3,
        format: wgpu::TextureFormat::Rgba16Float,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    });
    // Rows of the texture: for each z and y, the red block's x run, then green's, then blue's.
    let (nx, ny, nz) = (nx as usize, ny as usize, nz as usize);
    let mut texels: Vec<u16> = Vec::with_capacity(nx * 3 * ny * nz * 4);
    for z in 0..nz {
        for y in 0..ny {
            for block in 0..3 {
                for x in 0..nx {
                    let at = (x + nx * (y + ny * z)) * VALUES + block * 4;
                    texels.extend_from_slice(values.get(at..at + 4).unwrap_or(&[0; 4]));
                }
            }
        }
    }
    queue.write_texture(
        texture.as_image_copy(),
        bytemuck::cast_slice(&texels),
        wgpu::TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(nx as u32 * 3 * 8),
            rows_per_image: Some(ny as u32),
        },
        texture.size(),
    );
    texture.create_view(&wgpu::TextureViewDescriptor {
        dimension: Some(wgpu::TextureViewDimension::D3),
        ..Default::default()
    })
}

impl Renderer {
    /// Follows the frame's grid (from `prepare`): reads its bake file when the grid or file
    /// changed, gives the texture back when the grid is gone.
    pub(super) fn prepare_light_grid(&mut self, frame: &FrameData) {
        let Some(grid) = &frame.light_grid else {
            self.lighting.light_grid.note = None;
            if self.lighting.light_grid.held.is_some() {
                self.lighting.light_grid = GridGpu::new(&self.shared.device, &self.shared.queue);
                self.rebuild_lights_group();
            }
            return;
        };
        let gpu = &self.lighting.light_grid;
        if gpu.holds(grid) || gpu.note.as_ref().is_some_and(|(g, _)| g == grid) {
            return;
        }
        let path = self.base_dir.join(&grid.file);
        // Through the file layer (decision 0563): a mod folder may replace the bake.
        let read = engine_host::files::read(&path)
            .map_err(|e| format!("{}: {e}; run `light_bake`", grid.file))
            .and_then(|bytes| Bake::decode(&bytes).map_err(|e| format!("{}: {e}", grid.file)))
            .and_then(|bake| {
                if bake.grid.counts == grid.counts && bake.grid.spacing == grid.spacing {
                    Ok(bake)
                } else {
                    Err(format!(
                        "{} holds {:?} probes {} m apart, the scene asks for {:?} {} m apart; run `light_bake`",
                        grid.file, bake.grid.counts, bake.grid.spacing, grid.counts, grid.spacing
                    ))
                }
            });
        match read {
            Ok(bake) => self.set_light_grid(grid, &bake.values),
            Err(why) => {
                if self.lighting.light_grid.held.is_some() {
                    self.lighting.light_grid = GridGpu::new(&self.shared.device, &self.shared.queue);
                    self.rebuild_lights_group();
                }
                self.lighting.light_grid.note = Some((grid.clone(), why));
            }
        }
    }

    /// Puts `values` on the GPU as `grid`'s probes.
    fn set_light_grid(&mut self, grid: &LightGridData, values: &[u16]) {
        let view = upload(&self.shared.device, &self.shared.queue, grid.counts, values);
        self.lighting.light_grid = GridGpu {
            view,
            held: Some(grid.clone()),
            note: None,
        };
        self.rebuild_lights_group();
    }

    /// Why the frame's light probe grid is not drawn (a missing, damaged or out-of-date bake
    /// file); `None` while it is drawn or the scene has none.
    pub fn light_grid_note(&self) -> Option<&str> {
        self.lighting
            .light_grid
            .note
            .as_ref()
            .map(|(_, why)| why.as_str())
    }

    /// Bakes the frame's light probe grid (REN-11, decisions 0398 and 0399): draws the still
    /// scene ([`crate::light_grid::still_frame`]) from every probe into six 32-texel faces,
    /// as reflection probes are captured, and projects each onto four numbers per colour.
    /// Each bounce after the first draws the scene lit by the grid of the bounce before.
    /// Blocks for the GPU once per probe and bounce; the renderer holds the new grid after.
    pub fn bake_light_grid(&mut self, frame: &FrameData) -> Result<Bake, String> {
        let grid = frame
            .light_grid
            .clone()
            .ok_or("the scene has no `LightProbes` entity (or it is off)")?;
        let mut still = crate::light_grid::still_frame(frame);
        let source = crate::light_grid::source_key(&still);
        // The first bounce is lit as the scene is without a grid.
        still.light_grid = None;
        for _ in 0..2 {
            // Twice: models that were still loading are in after `finish_loading`.
            let found = self.prepare(&still);
            if let Some(d) = found.iter().find(|d| d.severity == engine_core::Severity::Error) {
                return Err(d.message.clone());
            }
            self.finish_loading();
        }
        let far = frame
            .cameras
            .first()
            .map_or(200.0, |c| match c.camera.projection {
                engine_core::spatial::Projection::Perspective { far, .. } => far,
                _ => 200.0,
            });
        let mut values = vec![0u16; grid.len() * VALUES];
        for _ in 0..grid.bounces.max(1) {
            for i in 0..grid.len() {
                let views = crate::probes::face_views(grid.position(i), far);
                let mut encoder =
                    self.shared
                        .device
                        .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                            label: Some("light probe bake"),
                        });
                let t = self.probes.targets(&self.shared.device, FACE, self.sample_count);
                // Handles (wgpu counts references): the targets stay put while `record`
                // borrows the renderer mutably.
                let (msaa, depth, faces) = (t.msaa.clone(), t.depth.clone(), t.face_views.clone());
                let targets: Vec<super::Target> = faces
                    .iter()
                    .map(|f| super::Target {
                        color: msaa.as_ref().unwrap_or(f),
                        resolve: msaa.as_ref().map(|_| f),
                        depth: &depth,
                        width: FACE,
                        height: FACE,
                    })
                    .collect();
                let pairs: Vec<(super::View, &super::Target)> =
                    views.iter().copied().zip(targets.iter()).collect();
                self.capturing = true;
                self.render_views(&still, &pairs, &mut encoder);
                self.capturing = false;
                let (faces, size) =
                    self.probes
                        .read_faces(&self.shared.device, &self.shared.queue, encoder)?;
                let probe = crate::light_grid::project_faces(&faces, size, &views);
                values[i * VALUES..(i + 1) * VALUES].copy_from_slice(&probe);
            }
            // The next bounce, and the frames after the bake, are lit by this grid.
            self.set_light_grid(&grid, &values);
            still.light_grid = Some(grid.clone());
        }
        Ok(Bake { grid, source, values })
    }
}
