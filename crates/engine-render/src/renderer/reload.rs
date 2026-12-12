//! Asset hot reload in the renderer (decision 0540): GPU copies of changed files are replaced
//! when the frame carries a new [`AssetReloads`] batch.
//!
//! Every cache keeps its old entry until the new file has decoded and uploaded, so a file that
//! fails leaves the old picture on screen and reports the error once. Ownership: the renderer
//! owns every GPU copy; a replaced one is dropped here, which gives its buffers back to wgpu.

use super::models::decode_model;
use super::{Renderer, codes};
use crate::extract::FrameData;
use engine_core::Diagnostic;
use engine_core::reload::{AssetChanges, AssetReloads};

impl Renderer {
    /// Runs the frame's reload batch once (the first frame that carries a new generation).
    pub(super) fn follow_reloads(&mut self, frame: &FrameData) -> Vec<Diagnostic> {
        let Some(batch) = &frame.asset_reloads else {
            return Vec::new();
        };
        if self.reload_generation == Some(batch.generation) {
            return Vec::new();
        }
        self.reload_generation = Some(batch.generation);
        self.reload_assets(batch, frame)
    }

    /// Replaces the GPU copies of the files `batch` names. Returns one diagnostic per file
    /// that failed (its old copy stays in use).
    fn reload_assets(&mut self, batch: &AssetReloads, frame: &FrameData) -> Vec<Diagnostic> {
        let changes = batch.changes();
        let mut errors = Vec::new();
        // A model still decoding in the background was read before the change: take it in now
        // so it is replaced below like the rest.
        self.finish_loading();
        // Decal images that failed load again on their next use (REN-7).
        self.lighting.decal_images.retry_failed();
        let mut touched = self.reload_models(&changes, &mut errors);
        touched |= self.reload_textures(&changes, &mut errors);
        touched |= self.reload_game_shading(&changes, &mut errors);
        touched |= self.sky_dome.forget_file(&changes);
        if let Some(env) = &frame.environment
            && changes.touches(&env.image)
        {
            let old = self.lighting.environment.take();
            match self.ensure_environment(env, frame.sky_dome.as_ref()) {
                Ok(()) => touched = true,
                Err(msg) => {
                    self.lighting.environment = old;
                    errors.push(
                        Diagnostic::error(codes::ASSET, msg)
                            .component("Environment")
                            .fix("fix the image; the old environment stays in use"),
                    );
                }
            }
        }
        if touched {
            // Reflection probes saw the old look: capture them again.
            self.probes.held = Default::default();
        }
        errors
    }

    fn reload_models(&mut self, changes: &AssetChanges, errors: &mut Vec<Diagnostic>) -> bool {
        let keys: Vec<String> = self
            .models
            .keys()
            .filter(|k| !k.starts_with("primitive:") && changes.reloads_model(k))
            .cloned()
            .collect();
        let mut any = false;
        for key in keys {
            match decode_model(&key, &self.base_dir, self.want()) {
                Ok(m) => {
                    let gpu = self.upload_model(&m);
                    self.models.insert(key, Ok(gpu));
                    any = true;
                }
                // A model that never loaded is tried again at its next draw.
                Err(_) if self.models.get(&key).is_some_and(|m| m.is_err()) => {
                    self.models.remove(&key);
                }
                Err(msg) => errors.push(
                    Diagnostic::error(codes::ASSET, msg)
                        .file(&key)
                        .component("Model")
                        .fix("fix the model file; the old model stays in use"),
                ),
            }
        }
        any
    }

    fn reload_textures(&mut self, changes: &AssetChanges, errors: &mut Vec<Diagnostic>) -> bool {
        let keys: Vec<String> = self
            .sprite_textures
            .keys()
            .filter(|k| changes.touches(k))
            .cloned()
            .collect();
        let mut any = false;
        for key in keys {
            let Some(old) = self.sprite_textures.remove(&key) else {
                continue;
            };
            match (self.ensure_texture(&key).cloned(), old) {
                (None, _) => any = true,
                (Some(_), Err(_)) => {} // never loaded: the new error stands
                (Some(msg), Ok(kept)) => {
                    self.sprite_textures.insert(key.clone(), Ok(kept));
                    errors.push(
                        Diagnostic::error(codes::ASSET, msg)
                            .file(&key)
                            .fix("fix the image; the old image stays in use"),
                    );
                }
            }
        }
        any
    }

    fn reload_game_shading(&mut self, changes: &AssetChanges, errors: &mut Vec<Diagnostic>) -> bool {
        let Some(game) = self.game.as_ref() else {
            return false;
        };
        let shaders: Vec<String> = game
            .shaders
            .keys()
            .filter(|k| k.ends_with(".wgsl") && changes.touches(k))
            .cloned()
            .collect();
        let textures: Vec<String> = game
            .textures
            .keys()
            .filter(|k| changes.touches(k))
            .cloned()
            .collect();
        let mut any = false;
        for name in shaders {
            let built = engine_host::files::read_to_string(&self.base_dir.join(&name))
                .map_err(|e| format!("cannot read shader {name}: {e}"))
                .and_then(|source| {
                    let gpu = self.build_game_shader(&source)?;
                    Ok((std::sync::Arc::<str>::from(source), gpu))
                });
            match built {
                Ok((source, gpu)) => {
                    if let Some(g) = self.game.as_mut() {
                        g.replace_shader(&name, source, Ok(gpu));
                    }
                    any = true;
                }
                Err(msg) => errors.push(
                    Diagnostic::error(codes::SHADER, format!("{name}: {msg}"))
                        .file(&name)
                        .component("ShaderMaterial")
                        .fix("fix the shader; the old one stays in use"),
                ),
            }
        }
        let mut images = false;
        for name in textures {
            match crate::assets::load_image(&name, &self.base_dir) {
                Ok(img) => {
                    let view = super::create_texture_view(&self.shared.device, &self.shared.queue, &img);
                    let image = super::game_image::SlotImage {
                        flat: Some(view),
                        array: None,
                        filterable: true,
                    };
                    if let Some(g) = self.game.as_mut() {
                        g.textures.insert(name, Ok(image));
                    }
                    images = true;
                }
                Err(msg) => errors.push(
                    Diagnostic::error(codes::ASSET, msg)
                        .file(&name)
                        .component("ShaderMaterial")
                        .fix("fix the image; the old image stays in use"),
                ),
            }
        }
        if images && let Some(g) = self.game.as_mut() {
            // Material groups hold the old views: they are made again at the next frame.
            g.groups.clear();
            g.materials.clear();
        }
        any || images
    }
}
