//! The import pipeline: read a source, apply every license rule, bring in what is allowed and
//! report everything else with a reason (ASSETS-AND-LICENSES.md rules 6 to 13).

use crate::codes;
use crate::fbx;
use crate::library::{AssetKind, AssetRecord, FileRecord, Library, RECORD_FORMAT, SourceRecord, slug};
use crate::license::{self, LicenseRecord, LoadedDeclaration, YesNo};
use crate::prefab::{self, MaterialInfo, PrefabEnv, Resolved};
use crate::sha256_hex;
use crate::tar::Limits;
use crate::unity::{self, BadEntry, MetalLayout, PbrMapping, SourceEntry};
use crate::unity_anim;
use crate::unity_controller::{self, ClipInfo, ClipTable};
use crate::unreal;
use engine_core::{Diagnostic, Errors};
use schemars::JsonSchema;
use serde::Serialize;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// What to import and how.
#[derive(Debug, Clone)]
pub struct ImportOptions {
    /// A `.unitypackage`, a Unity project folder, an Unreal project, plugin or content folder,
    /// or a plain owned file or folder.
    pub source: PathBuf,
    /// Declaration files to use, in addition to `<source>.license.json` next to the source.
    pub declarations: Vec<PathBuf>,
    /// Report what would happen without writing to the library.
    pub dry_run: bool,
    pub limits: Limits,
}

impl ImportOptions {
    pub fn new(source: impl Into<PathBuf>) -> Self {
        Self {
            source: source.into(),
            declarations: Vec::new(),
            dry_run: false,
            limits: Limits::default(),
        }
    }
}

/// A declaration used by an import.
#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct DeclarationSummary {
    pub file: String,
    pub store: String,
    pub product: String,
    pub license_type: String,
    pub other_engines_allowed: bool,
    pub covers: Vec<String>,
}

/// An asset brought into (or already in) the library.
#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct ImportedAsset {
    pub id: String,
    pub kind: AssetKind,
    /// Path inside the source.
    pub path: String,
    pub engine_ready: bool,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub notes: Vec<String>,
}

/// A refused or skipped file, with its reason.
#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct NotImported {
    /// Path inside the source.
    pub path: String,
    /// Stable reason code (`import.*`).
    pub code: String,
    pub reason: String,
}

/// One kind of thing not imported or not converted.
#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct UnsupportedKind {
    pub kind: String,
    pub count: usize,
    /// Path inside the source of the first file it was seen in.
    pub example: String,
}

#[derive(Debug, Clone, Default, Serialize, JsonSchema)]
pub struct Counts {
    pub imported: usize,
    pub already_in_library: usize,
    pub refused: usize,
    pub skipped: usize,
}

/// The import report (rule 12: every refused asset is listed with its reason).
#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct ImportReport {
    /// File or folder name of the source.
    pub source_name: String,
    /// `unitypackage`, `unity_project`, `unreal_project` or `files`.
    pub importer: String,
    pub dry_run: bool,
    pub declarations: Vec<DeclarationSummary>,
    pub counts: Counts,
    pub imported: Vec<ImportedAsset>,
    pub already_in_library: Vec<ImportedAsset>,
    /// Refused for license or engine-content reasons.
    pub refused: Vec<NotImported>,
    /// Not imported for other reasons (unsupported type, binary serialization, ...).
    pub skipped: Vec<NotImported>,
    /// Everything not imported or not converted, once per kind with a count and the first
    /// file it was seen in: skipped files and what converted files left out (decision 0545).
    pub unsupported: Vec<UnsupportedKind>,
}

enum Class {
    Texture,
    Model,
    Material,
    Prefab,
    Scene,
    Clip,
    Controller,
    Sound,
    Companion(&'static str),
    Unsupported(&'static str),
}

fn ext_of(rel: &str) -> String {
    rel.rsplit_once('.')
        .map(|(_, e)| e.to_ascii_lowercase())
        .unwrap_or_default()
}

fn classify(rel: &str) -> Class {
    match ext_of(rel).as_str() {
        "png" | "jpg" | "jpeg" | "tga" | "psd" | "psb" | "tif" | "tiff" | "exr" | "hdr" | "bmp" | "gif" => {
            Class::Texture
        }
        "gltf" | "glb" | "fbx" | "obj" | "blend" | "dae" | "3ds" | "max" => Class::Model,
        "mat" => Class::Material,
        "bin" => Class::Companion("glTF buffer; imported together with the model that uses it"),
        "mask" => Class::Companion("avatar mask; read by the controllers that use it"),
        "cs" | "js" | "dll" | "shader" | "shadergraph" | "hlsl" | "cginc" | "compute" => {
            Class::Unsupported("code and shaders are not imported")
        }
        "prefab" => Class::Prefab,
        "unity" => Class::Scene,
        "anim" => Class::Clip,
        "controller" => Class::Controller,
        "overridecontroller" => {
            Class::Unsupported("override controllers are not imported; import the controller they override")
        }
        "physicmaterial" => {
            Class::Unsupported("physic materials are not imported; colliders get friction 0.6 and no bounce")
        }
        "asset" => Class::Unsupported(
            "Unity data assets (settings, terrain, timelines, scriptable objects) are not imported",
        ),
        "wav" | "ogg" | "mp3" | "flac" | "aif" | "aiff" => Class::Sound,
        _ => Class::Unsupported("file type not imported"),
    }
}

fn stem(rel: &str) -> String {
    let name = rel.rsplit('/').next().unwrap_or(rel);
    name.rsplit_once('.').map(|(s, _)| s).unwrap_or(name).to_string()
}

fn read(path: &Path, rel: &str) -> Result<Vec<u8>, Errors> {
    std::fs::read(path).map_err(|e| {
        Errors::from(Diagnostic::error(codes::IMPORT_SOURCE, format!("cannot read `{rel}`: {e}")).file(rel))
    })
}

/// Files of one asset about to be written.
struct Pending {
    kind: AssetKind,
    name: String,
    rel: String,
    guid: Option<String>,
    original_sha: String,
    files: Vec<(String, Vec<u8>)>,
    main: Option<String>,
    engine_ready: bool,
    notes: Vec<String>,
    uses: Vec<String>,
    /// glTF models are validated after writing.
    validate_gltf: bool,
    /// Unreal object path of the file's place in its project.
    unreal_path: Option<String>,
}

struct Ctx<'a> {
    library: &'a Library,
    importer: &'static str,
    source_name: String,
    dry_run: bool,
    report: ImportReport,
}

impl Ctx<'_> {
    fn id_for(p: &Pending) -> String {
        format!("{}-{}", slug(&p.name), &p.original_sha[..12])
    }

    /// Whether the asset `old` in the library is the one `p` would write: the same files, by
    /// hash. A changed one is written again: its texture, buffer or nested prefab arrived or
    /// changed since, or the converter did (decision 0778).
    fn same_files(old: &AssetRecord, p: &Pending) -> bool {
        old.main == p.main
            && old.uses == p.uses
            && old.files.len() == p.files.len()
            && p.files.iter().all(|(name, bytes)| {
                old.files.iter().any(|f| {
                    f.path == *name && f.bytes == bytes.len() as u64 && f.sha256 == sha256_hex(bytes)
                })
            })
    }

    /// Writes the asset (files first, record last) unless it is already present and unchanged.
    fn put(&mut self, mut p: Pending, decl: &LoadedDeclaration) -> Result<String, Errors> {
        let id = Self::id_for(&p);
        let dir = self.library.asset_dir(&id);
        let mut updated = None;
        if !self.dry_run && dir.join("record.json").is_file() {
            let existing = self.library.get(&id)?;
            let mut notes = Vec::new();
            let same = Self::same_files(&existing, &p);
            if !same && existing.source.path != p.rel {
                // The id comes from the main file alone, so a copy of it elsewhere has the same.
                notes.push(format!(
                    "the same file is in the library from `{}` with other dependencies; that one was kept",
                    existing.source.path
                ));
            } else if !same && existing.engine_ready && !p.engine_ready {
                notes.push(
                    "the copy in the library was kept: this import lacks something that one has".to_string(),
                );
            }
            if same || !notes.is_empty() {
                self.report.already_in_library.push(ImportedAsset {
                    id: id.clone(),
                    kind: existing.kind,
                    path: p.rel,
                    engine_ready: existing.engine_ready,
                    notes,
                });
                return Ok(id);
            }
            updated = Some(existing);
        }
        let mut files = Vec::new();
        for (name, bytes) in &p.files {
            files.push(FileRecord {
                path: name.clone(),
                sha256: sha256_hex(bytes),
                bytes: bytes.len() as u64,
            });
            if !self.dry_run {
                self.library.write(&dir.join(name), bytes)?;
            }
        }
        if p.validate_gltf {
            if self.dry_run {
                p.notes.push("glTF not validated in a dry run".into());
            } else if let Some(main) = &p.main {
                match engine_assets::load_gltf(&dir.join(main)) {
                    Err(e) => {
                        p.engine_ready = false;
                        p.notes.push(format!("the engine could not load the glTF: {e}"));
                    }
                    // What the engine reads but does not draw (decision 0385).
                    Ok(model) => p
                        .notes
                        .extend(model.notes.into_iter().map(|n| format!("glTF: {n}"))),
                }
            }
        }
        let record = AssetRecord {
            format: RECORD_FORMAT.into(),
            id: id.clone(),
            kind: p.kind,
            name: p.name.clone(),
            license: LicenseRecord::from_declaration(decl),
            source: SourceRecord {
                importer: self.importer.into(),
                source_name: self.source_name.clone(),
                path: p.rel.clone(),
                unity_guid: p.guid.clone(),
                unreal_path: p.unreal_path.clone(),
                sha256: p.original_sha.clone(),
            },
            files,
            main: p.main.clone(),
            engine_ready: p.engine_ready,
            private: true,
            pool: "blocked".into(),
            notes: p.notes.clone(),
            uses: p.uses.clone(),
        };
        if !self.dry_run {
            let text = serde_json::to_string_pretty(&record).unwrap_or_default();
            self.library.write(&dir.join("record.json"), text.as_bytes())?;
        }
        // After the new record, so a run cut off in between leaves files too many, not too few.
        if let Some(old) = updated {
            for f in old
                .files
                .iter()
                .filter(|f| !record.files.iter().any(|n| n.path == f.path))
            {
                let inside = Path::new(&f.path)
                    .components()
                    .all(|c| matches!(c, std::path::Component::Normal(_)));
                if inside {
                    let _ = std::fs::remove_file(dir.join(&f.path));
                }
            }
            p.notes
                .push("updated: its files changed since it was imported".into());
        }
        self.report.imported.push(ImportedAsset {
            id: id.clone(),
            kind: p.kind,
            path: p.rel,
            engine_ready: p.engine_ready,
            notes: p.notes,
        });
        Ok(id)
    }

    fn refuse(&mut self, rel: &str, code: &str, reason: impl Into<String>) {
        self.report.refused.push(NotImported {
            path: rel.into(),
            code: code.into(),
            reason: reason.into(),
        });
    }

    fn skip(&mut self, rel: &str, code: &str, reason: impl Into<String>) {
        let ext = ext_of(rel);
        self.unsupported(&format!(".{ext} files not imported ({code})"), 1, rel);
        self.report.skipped.push(NotImported {
            path: rel.into(),
            code: code.into(),
            reason: reason.into(),
        });
    }

    /// Counts `n` things of `kind` that were not converted, remembering the first file.
    fn unsupported(&mut self, kind: &str, n: usize, rel: &str) {
        let list = &mut self.report.unsupported;
        match list.iter_mut().find(|u| u.kind == kind) {
            Some(u) => u.count += n,
            None => list.push(UnsupportedKind {
                kind: kind.to_string(),
                count: n,
                example: rel.to_string(),
            }),
        }
    }
}

/// Pretty JSON for a file. Serializing a `Value` cannot fail; an empty file would be refused
/// by the engine when read, never silently used.
fn pretty(v: &Value) -> Vec<u8> {
    serde_json::to_vec_pretty(v).unwrap_or_default()
}

/// The graph file inside an imported controller's library folder.
pub const GRAPH_FILE: &str = "graph.animgraph.json";
/// The scene file and its sidecar inside an imported scene's library folder.
pub const SCENE_FILE: &str = "unity.scene.json";
pub const SCENE_SIDECAR: &str = "unity.json";
/// The format of an imported sound's `sound.json` (its Unity import settings).
pub const SOUND_FORMAT: &str = "sproutyard.unity-sound";
/// The file id Unity gives the clip of a `.anim` file.
const MAIN_CLIP_ID: i64 = 7_400_000;

/// A sound file, kept as it is, with its Unity import settings in `sound.json`
/// (decision 0545). The engine plays WAV, OGG, MP3 and FLAC.
fn sound(entry: &SourceEntry, bytes: Vec<u8>) -> Pending {
    let ext = ext_of(&entry.rel);
    let ready = matches!(ext.as_str(), "wav" | "ogg" | "mp3" | "flac");
    let mut notes = Vec::new();
    if !ready {
        notes.push(format!(
            ".{ext} is kept as it is; convert it to WAV or OGG before the engine can play it"
        ));
    }
    let meta = entry.meta.as_deref().unwrap_or("");
    let v = |k: &str| unity::meta_value(meta, k).unwrap_or("");
    let flag = |k: &str, d: bool| match v(k) {
        "1" => true,
        "0" => false,
        _ => d,
    };
    let load = match v("loadType") {
        "1" => "compressed_in_memory",
        "2" => "streaming",
        _ => "decompress_on_load",
    };
    if load == "streaming" {
        notes.push(
            "streamed in Unity: long music or ambience; play it as music (Music) rather than as an effect"
                .into(),
        );
    }
    let settings = json!({
        "format": SOUND_FORMAT,
        "version": 1,
        "load": load,
        "compression": match v("compressionFormat") { "0" => "pcm", "2" => "adpcm", _ => "vorbis" },
        "quality": v("quality").parse::<f64>().unwrap_or(1.0),
        "force_mono": flag("forceToMono", false),
        "normalize": flag("normalize", true),
        "preload": flag("preloadAudioData", true),
        "load_in_background": flag("loadInBackground", false),
    });
    if flag("forceToMono", false) {
        notes.push("forced to mono in Unity; the file is kept as recorded".into());
    }
    let main = format!("sound.{ext}");
    Pending {
        kind: AssetKind::Sound,
        name: stem(&entry.rel),
        rel: entry.rel.clone(),
        guid: entry.guid(),
        original_sha: sha256_hex(&bytes),
        files: vec![(main.clone(), bytes), ("sound.json".into(), pretty(&settings))],
        main: Some(main),
        engine_ready: ready,
        notes,
        uses: Vec::new(),
        validate_gltf: false,
        unreal_path: None,
    }
}

fn texture(entry: &SourceEntry, bytes: Vec<u8>) -> Pending {
    let ext = ext_of(&entry.rel);
    let mut notes = Vec::new();
    if let Some(meta) = &entry.meta {
        if unity::meta_value(meta, "textureType") == Some("1") {
            notes.push("usage: normal map".into());
        }
        if unity::meta_value(meta, "sRGBTexture") == Some("0") {
            notes.push("color space: linear (not sRGB)".into());
        }
    }
    let original_sha = sha256_hex(&bytes);
    // Decide by content: files saved with the wrong extension (a JPEG named .png) are common.
    let content = if bytes.starts_with(&[0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a]) {
        "png"
    } else if bytes.starts_with(&[0xff, 0xd8, 0xff]) {
        "jpeg"
    } else if bytes.starts_with(b"BM") && ext == "bmp" {
        "bmp"
    } else {
        ext.as_str()
    };
    let same = content == ext || (content == "jpeg" && ext == "jpg");
    if !same {
        notes.push(format!(
            "file named .{ext} holds {content} data; read as {content}"
        ));
    }
    let ext = if same { ext.clone() } else { content.to_string() };
    let (files, main, ready) = match content {
        "png" => match engine_assets::decode_png(&bytes) {
            Ok(_) => (
                vec![("texture.png".to_string(), bytes)],
                Some("texture.png"),
                true,
            ),
            Err(e) => {
                notes.push(format!("PNG could not be decoded: {e}"));
                (
                    vec![("texture.png".to_string(), bytes)],
                    Some("texture.png"),
                    false,
                )
            }
        },
        "jpg" | "jpeg" | "tga" | "bmp" => {
            let format = match ext.as_str() {
                "tga" => image::ImageFormat::Tga,
                "bmp" => image::ImageFormat::Bmp,
                _ => image::ImageFormat::Jpeg,
            };
            match image::load_from_memory_with_format(&bytes, format) {
                Ok(img) => {
                    let rgba = img.to_rgba8();
                    let png = engine_assets::encode_png(rgba.width(), rgba.height(), rgba.as_raw());
                    notes.push(format!(
                        "converted from {ext} to PNG; original kept as source.{ext}"
                    ));
                    (
                        vec![(format!("source.{ext}"), bytes), ("texture.png".to_string(), png)],
                        Some("texture.png"),
                        true,
                    )
                }
                Err(e) => {
                    notes.push(format!("{ext} could not be decoded: {e}"));
                    (vec![(format!("source.{ext}"), bytes)], None, false)
                }
            }
        }
        "psd" | "psb" => match crate::psd::decode(&bytes) {
            Ok(img) => {
                let png = engine_assets::encode_png(img.width, img.height, &img.rgba);
                notes.push(format!(
                    "the merged picture of the layered file, as Unity reads it; original kept as source.{ext}"
                ));
                if img.uniform {
                    notes.push(
                        "every pixel is the same colour: the file may be saved without \"maximize compatibility\"".into(),
                    );
                }
                (
                    vec![(format!("source.{ext}"), bytes), ("texture.png".to_string(), png)],
                    Some("texture.png"),
                    true,
                )
            }
            Err(e) => {
                notes.push(format!("{ext} could not be read: {e}"));
                (vec![(format!("source.{ext}"), bytes)], None, false)
            }
        },
        "exr" | "hdr" => {
            let decoded = if ext == "exr" {
                engine_assets::hdr::decode_exr(&bytes)
            } else {
                engine_assets::hdr::decode_radiance(&bytes)
            };
            match decoded {
                Ok(img) => {
                    let hdr = engine_assets::hdr::encode_radiance(img.width, img.height, &img.rgb);
                    let png = engine_assets::encode_png(img.width, img.height, &preview_rgba(&img.rgb));
                    notes.push(format!(
                        "floating-point image: `environment.hdr` keeps the full range (skies, environment light); `texture.png` is clamped to 0..1 for materials; original kept as source.{ext}"
                    ));
                    (
                        vec![
                            (format!("source.{ext}"), bytes),
                            ("environment.hdr".to_string(), hdr),
                            ("texture.png".to_string(), png),
                        ],
                        Some("texture.png"),
                        true,
                    )
                }
                Err(e) => {
                    notes.push(format!("{ext} could not be decoded: {e}"));
                    (vec![(format!("source.{ext}"), bytes)], None, false)
                }
            }
        }
        _ => {
            notes.push(format!(
                "{ext} is kept as source.{ext}; convert it to PNG before the engine can use it"
            ));
            (vec![(format!("source.{ext}"), bytes)], None, false)
        }
    };
    Pending {
        kind: AssetKind::Texture,
        name: stem(&entry.rel),
        rel: entry.rel.clone(),
        guid: entry.guid(),
        original_sha,
        files,
        main: main.map(str::to_string),
        engine_ready: ready,
        notes,
        uses: Vec::new(),
        validate_gltf: false,
        unreal_path: None,
    }
}

/// Linear floats to 8-bit sRGB, clamped to 0..1, opaque.
fn preview_rgba(rgb: &[[f32; 3]]) -> Vec<u8> {
    let enc = |v: f32| -> u8 {
        let v = v.clamp(0.0, 1.0);
        let s = if v <= 0.003_130_8 {
            v * 12.92
        } else {
            1.055 * v.powf(1.0 / 2.4) - 0.055
        };
        (s * 255.0 + 0.5) as u8
    };
    rgb.iter()
        .flat_map(|p| [enc(p[0]), enc(p[1]), enc(p[2]), 255])
        .collect()
}

/// Resolves a relative glTF URI against the model's folder inside the source.
fn resolve_uri(model_rel: &str, uri: &str) -> Option<String> {
    if uri.contains(':') || uri.starts_with('/') {
        return None;
    }
    let uri = uri.replace("%20", " ");
    let mut parts: Vec<&str> = model_rel.split('/').collect();
    parts.pop();
    for c in uri.split('/') {
        match c {
            "" | "." => {}
            ".." => {
                parts.pop()?;
            }
            c => parts.push(c),
        }
    }
    Some(parts.join("/"))
}

fn model(
    entry: &SourceEntry,
    bytes: Vec<u8>,
    by_rel: &BTreeMap<String, &SourceEntry>,
    gate: &Gate,
    decl: usize,
    limits: Limits,
) -> Result<Pending, Errors> {
    let ext = ext_of(&entry.rel);
    let original_sha = sha256_hex(&bytes);
    let mut notes = Vec::new();
    let mut p = Pending {
        kind: AssetKind::Model,
        name: stem(&entry.rel),
        rel: entry.rel.clone(),
        guid: entry.guid(),
        original_sha,
        files: Vec::new(),
        main: None,
        engine_ready: false,
        notes: Vec::new(),
        uses: Vec::new(),
        validate_gltf: false,
        unreal_path: None,
    };
    match ext.as_str() {
        "glb" => {
            p.files.push(("model.glb".into(), bytes));
            p.main = Some("model.glb".into());
            p.engine_ready = true;
            p.validate_gltf = true;
        }
        "gltf" => {
            let mut doc: Value = match serde_json::from_slice(&bytes) {
                Ok(v) => v,
                Err(e) => {
                    notes.push(format!("glTF JSON is invalid: {e}"));
                    p.files.push(("source.gltf".into(), bytes));
                    p.notes = notes;
                    return Ok(p);
                }
            };
            let mut ready = true;
            let mut deps: Vec<(String, Vec<u8>)> = Vec::new();
            for list in ["buffers", "images"] {
                let Some(items) = doc.get_mut(list).and_then(Value::as_array_mut) else {
                    continue;
                };
                for item in items {
                    let Some(uri) = item.get("uri").and_then(Value::as_str).map(str::to_string) else {
                        continue;
                    };
                    if uri.starts_with("data:") {
                        continue;
                    }
                    let found = resolve_uri(&entry.rel, &uri)
                        .and_then(|r| by_rel.get(&r.to_ascii_lowercase()).copied());
                    let Some(dep) = found else {
                        ready = false;
                        notes.push(format!("referenced file `{uri}` is not in the source"));
                        continue;
                    };
                    if let Some(why) = gate.dependency_refusal(&dep.rel, decl) {
                        ready = false;
                        notes.push(format!("referenced file `{uri}` not bundled: {why}"));
                        continue;
                    }
                    let file = dep.rel.rsplit('/').next().unwrap_or("file").to_string();
                    let mut name = format!("deps/{file}");
                    if deps.iter().any(|(n, _)| n.eq_ignore_ascii_case(&name)) {
                        name = format!("deps/{}-{file}", deps.len());
                    }
                    deps.push((name.clone(), read(&dep.data, &dep.rel)?));
                    item["uri"] = Value::String(name);
                }
            }
            let text = serde_json::to_vec_pretty(&doc).unwrap_or_default();
            p.files.push(("model.gltf".into(), text));
            p.files.extend(deps);
            p.main = Some("model.gltf".into());
            p.engine_ready = ready;
            p.validate_gltf = ready;
        }
        "fbx" => {
            let tree_limits = fbx::tree::TreeLimits {
                max_array_bytes: limits.max_entry.min(512 << 20) as usize,
                ..Default::default()
            };
            let mut resolve = |req: &fbx::TextureRequest| fbx_texture(entry, req, by_rel, gate, decl);
            match fbx::convert(&bytes, tree_limits, &mut resolve) {
                Ok(c) => {
                    let s = &c.summary;
                    notes.push(format!(
                        "converted from FBX {} ({}) to glTF: {} nodes, {} meshes, {} triangles, {} materials, {} textures, {} skins ({} joints), {} morph targets, {} animations; source axes {} at {} m per unit; original kept as source.fbx",
                        s.fbx_version,
                        if s.binary { "binary" } else { "ASCII" },
                        s.nodes,
                        s.meshes,
                        s.triangles,
                        s.materials,
                        s.images,
                        s.skins,
                        s.joints,
                        s.morph_targets,
                        s.animations,
                        s.axes,
                        s.meters_per_unit,
                    ));
                    notes.extend(c.notes);
                    if s.skins > 0 || s.animations > 0 {
                        notes.push(
                            "skins and animations are in model.glb; the renderer draws the bind pose until skinning is built"
                                .into(),
                        );
                    }
                    p.files.push(("model.glb".into(), c.glb));
                    p.files.push(("source.fbx".into(), bytes));
                    p.main = Some("model.glb".into());
                    p.engine_ready = true;
                    p.validate_gltf = true;
                }
                Err(e) => {
                    notes.push(format!(
                        "FBX could not be converted to glTF: {e}; kept as source.fbx"
                    ));
                    p.files.push(("source.fbx".into(), bytes));
                    p.main = Some("source.fbx".into());
                }
            }
        }
        _ => {
            notes.push(format!(
                "{ext} is kept as source.{ext}; it needs conversion to glTF before the engine can use it (no converter for this format yet; FBX is converted, decision 0027)"
            ));
            p.files.push((format!("source.{ext}"), bytes));
            p.main = Some(format!("source.{ext}"));
        }
    }
    p.notes = notes;
    Ok(p)
}

/// Finds the image an FBX file references: embedded media first, then the file in the source
/// (the written relative path, beside the model, a `Textures` folder beside it or above it, then
/// a unique file of that name anywhere in the source). A file from the source is used only if it
/// passes the license gate under the model's own declaration.
fn fbx_texture(
    model: &SourceEntry,
    req: &fbx::TextureRequest,
    by_rel: &BTreeMap<String, &SourceEntry>,
    gate: &Gate,
    decl: usize,
) -> Result<fbx::ResolvedImage, String> {
    if let Some(bytes) = &req.embedded {
        return image_for_gltf(bytes, &req.file_name()).map(|(bytes, mime)| fbx::ResolvedImage {
            bytes,
            mime,
            origin: "embedded in the FBX file".into(),
        });
    }
    let name = req.file_name();
    if name.is_empty() {
        return Err("the texture names no file".into());
    }
    let dir = model.rel.rsplit_once('/').map_or("", |(d, _)| d).to_string();
    let mut candidates: Vec<String> = Vec::new();
    let relative = req.relative.replace('\\', "/");
    if !relative.is_empty()
        && let Some(r) = resolve_uri(&model.rel, &relative)
    {
        candidates.push(r);
    }
    let mut d = dir;
    loop {
        let join = |a: &str, b: &str| {
            if a.is_empty() {
                b.to_string()
            } else {
                format!("{a}/{b}")
            }
        };
        candidates.push(join(&d, &name));
        candidates.push(join(&d, &format!("Textures/{name}")));
        match d.rsplit_once('/') {
            Some((up, _)) => d = up.to_string(),
            None if !d.is_empty() => d.clear(),
            None => break,
        }
    }
    let mut found = candidates
        .iter()
        .find_map(|c| by_rel.get(&c.to_ascii_lowercase()).copied());
    if found.is_none() {
        let lower = name.to_ascii_lowercase();
        let same: Vec<&SourceEntry> = by_rel
            .values()
            .copied()
            .filter(|e| e.rel.rsplit('/').next().unwrap_or("").to_ascii_lowercase() == lower)
            .collect();
        match same.as_slice() {
            [one] => found = Some(one),
            [] => {}
            many => {
                return Err(format!(
                    "{} files in the source are named `{name}` and none is beside the model",
                    many.len()
                ));
            }
        }
    }
    let Some(e) = found else {
        return Err("not embedded and not found in the source".into());
    };
    if let Some(why) = gate.dependency_refusal(&e.rel, decl) {
        return Err(why);
    }
    let bytes = std::fs::read(&e.data).map_err(|err| format!("cannot read `{}`: {err}", e.rel))?;
    image_for_gltf(&bytes, &e.rel).map(|(bytes, mime)| fbx::ResolvedImage {
        bytes,
        mime,
        origin: format!("bundled from `{}`", e.rel),
    })
}

/// PNG is kept as it is; JPEG, TGA and BMP are converted to PNG; other formats are refused.
fn image_for_gltf(bytes: &[u8], shown: &str) -> Result<(Vec<u8>, &'static str), String> {
    if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        engine_assets::decode_png(bytes).map_err(|e| format!("PNG cannot be decoded: {e}"))?;
        return Ok((bytes.to_vec(), "image/png"));
    }
    let format = if bytes.starts_with(&[0xff, 0xd8, 0xff]) {
        image::ImageFormat::Jpeg
    } else if ext_of(shown) == "tga" {
        image::ImageFormat::Tga
    } else if bytes.starts_with(b"BM") {
        image::ImageFormat::Bmp
    } else {
        return Err(format!(
            "image format of `{shown}` is not supported in glTF (PNG, JPEG, TGA and BMP are)"
        ));
    };
    let img = image::load_from_memory_with_format(bytes, format)
        .map_err(|e| format!("image cannot be decoded: {e}"))?
        .to_rgba8();
    Ok((
        engine_assets::encode_png(img.width(), img.height(), img.as_raw()),
        "image/png",
    ))
}

/// The license rules for one source (ASSETS-AND-LICENSES.md rules 7 to 10), as a pure decision.
struct Gate<'a> {
    importer: &'static str,
    package_reason: Option<String>,
    decls: &'a [LoadedDeclaration],
    /// The scan of an Unreal source (plugins made by Epic are engine content).
    unreal: Option<&'a unreal::Scan>,
}

impl Gate<'_> {
    /// The index of the declaration that allows the asset at `rel`, or the refusal code and
    /// reason.
    fn decide(&self, rel: &str) -> Result<usize, (&'static str, String)> {
        let path_reason = match self.importer {
            "files" => None,
            "unreal_project" => unreal::engine_content_reason(rel)
                .or_else(|| self.unreal.and_then(|s| s.prefix_reason(rel)).map(str::to_string)),
            _ => license::engine_content_reason(rel),
        };
        if let Some(r) = path_reason {
            return Err((
                codes::REFUSED_ENGINE_CONTENT,
                format!("engine content, refused with no override: {r}"),
            ));
        }
        if let Some(r) = &self.package_reason {
            return Err((
                codes::REFUSED_ENGINE_CONTENT,
                format!("engine content, refused with no override: {r}"),
            ));
        }
        let decls = self.decls;
        let best = decls
            .iter()
            .enumerate()
            .filter_map(|(i, d)| d.coverage(rel).map(|c| (c, i)))
            .max_by_key(|(c, i)| (*c, std::cmp::Reverse(*i)))
            .map(|(_, i)| i);
        let Some(i) = best else {
            return Err((
                codes::REFUSED_LICENSE_UNKNOWN,
                "license unknown: no declaration covers this asset; a person must write one (an AI agent may not)".into(),
            ));
        };
        let d = &decls[i].declaration;
        if let Some(p) = d.publisher.as_deref().filter(|p| license::is_engine_publisher(p)) {
            return Err((
                codes::REFUSED_ENGINE_CONTENT,
                format!("engine content, refused with no override: published by `{p}`"),
            ));
        }
        if d.other_engines_allowed == YesNo::No {
            return Err((
                codes::REFUSED_OTHER_ENGINES_NO,
                format!(
                    "declaration `{}` says use in other engines is not allowed",
                    decls[i].file_name
                ),
            ));
        }
        if let Some(text) = &d.license_text {
            let limits = license::engine_limits(text);
            if !limits.is_empty() {
                let phrases: Vec<String> = limits.iter().map(|l| format!("\"{}\"", l.phrase)).collect();
                return Err((
                    codes::REFUSED_ENGINE_LOCKED_LICENSE,
                    format!(
                        "the pasted license text limits use to one engine: {}",
                        phrases.join(", ")
                    ),
                ));
            }
        }
        Ok(i)
    }

    /// Why a file another asset depends on may not be bundled into it, if it may not: it must
    /// pass the gate under the same declaration as the asset that uses it.
    fn dependency_refusal(&self, dep_rel: &str, owner_decl: usize) -> Option<String> {
        match self.decide(dep_rel) {
            Ok(i) if i == owner_decl => None,
            Ok(i) => Some(format!(
                "`{dep_rel}` is covered by a different license declaration (`{}`); it is imported as its own asset",
                self.decls[i].file_name
            )),
            Err((code, reason)) => Some(format!("`{dep_rel}` is refused ({code}): {reason}")),
        }
    }
}

/// Runs an import into `library`.
pub fn import(library: &Library, opts: &ImportOptions) -> Result<ImportReport, Errors> {
    let source = &opts.source;
    let source_name = source
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    if !source.exists() {
        return Err(Diagnostic::error(
            codes::IMPORT_SOURCE,
            format!("source `{source_name}` does not exist"),
        )
        .fix("pass a .unitypackage, a Unity project folder, an Unreal project or content folder, or an owned file or folder")
        .into());
    }
    let importer: &'static str = if source.is_file() && ext_of(&source_name) == "unitypackage" {
        "unitypackage"
    } else if source.is_dir() && unity::is_unity_project(source) {
        "unity_project"
    } else if unreal::is_unreal_source(source) {
        "unreal_project"
    } else {
        "files"
    };

    // Declarations: explicit ones plus `<source>.license.json` beside the source.
    let mut decl_paths = opts.declarations.clone();
    let beside = source.with_file_name(format!("{source_name}.license.json"));
    if beside.is_file() {
        decl_paths.push(beside);
    }
    let mut decls: Vec<LoadedDeclaration> = Vec::new();
    for p in &decl_paths {
        let d = LoadedDeclaration::load(p)?;
        if !decls.iter().any(|x| x.sha256 == d.sha256) {
            decls.push(d);
        }
    }

    if !opts.dry_run {
        library.ensure()?;
    }

    // Unpacked archives go in the process's run folder: removed when `staging` drops, and by
    // the next engine start if this process dies first (decision 0032).
    let mut staging = None;
    let mut unreal_scan: Option<unreal::Scan> = None;
    let (entries, bad): (Vec<SourceEntry>, Vec<BadEntry>) = match importer {
        "unitypackage" => {
            let dir = engine_host::temp_dir("import-stage").map_err(|e| {
                Errors::from(Diagnostic::error(
                    codes::IMPORT_SOURCE,
                    format!("cannot create a staging folder: {e}"),
                ))
            })?;
            let r = unity::stage_package(source, dir.path(), opts.limits)?;
            staging = Some(dir);
            r
        }
        "unity_project" => (unity::scan_project(source), Vec::new()),
        "unreal_project" => {
            let mut scan = unreal::scan(source);
            let entries = std::mem::take(&mut scan.entries);
            unreal_scan = Some(scan);
            (entries, Vec::new())
        }
        _ => (unity::scan_files(source), Vec::new()),
    };

    let mut ctx = Ctx {
        library,
        importer,
        source_name: source_name.clone(),
        dry_run: opts.dry_run,
        report: ImportReport {
            source_name,
            importer: importer.into(),
            dry_run: opts.dry_run,
            declarations: decls
                .iter()
                .map(|d| DeclarationSummary {
                    file: d.file_name.clone(),
                    store: d.declaration.store.clone(),
                    product: d.declaration.product.clone(),
                    license_type: d.declaration.license_type.clone(),
                    other_engines_allowed: d.declaration.other_engines_allowed == YesNo::Yes,
                    covers: d.declaration.covers.clone(),
                })
                .collect(),
            counts: Counts::default(),
            imported: Vec::new(),
            already_in_library: Vec::new(),
            refused: Vec::new(),
            skipped: Vec::new(),
            unsupported: Vec::new(),
        },
    };
    for b in bad {
        ctx.refuse(&b.rel, b.code, b.reason);
    }

    let package_reason: Option<String> = (importer == "unitypackage")
        .then(|| license::package_location_reason(source))
        .flatten();
    let by_rel: BTreeMap<String, &SourceEntry> =
        entries.iter().map(|e| (e.rel.to_ascii_lowercase(), e)).collect();

    let gate = Gate {
        importer,
        package_reason,
        decls: &decls,
        unreal: unreal_scan.as_ref(),
    };
    // License gate for every entry; returns the declaration that allows it.
    let gate_report = |ctx: &mut Ctx, e: &SourceEntry| -> Option<usize> {
        match gate.decide(&e.rel) {
            Ok(i) => Some(i),
            Err((code, reason)) => {
                ctx.refuse(&e.rel, code, reason);
                None
            }
        }
    };

    let mut materials: Vec<(&SourceEntry, usize)> = Vec::new();
    let mut prefabs: Vec<(&SourceEntry, usize)> = Vec::new();
    let mut scenes: Vec<(&SourceEntry, usize)> = Vec::new();
    let mut clips: Vec<(&SourceEntry, usize)> = Vec::new();
    let mut controllers: Vec<(&SourceEntry, usize)> = Vec::new();
    let mut unreal_materials: Vec<(&SourceEntry, usize)> = Vec::new();
    let mut by_guid: BTreeMap<String, String> = BTreeMap::new();
    // Unreal object path (lowercase) to library id, and texture file stem to ids.
    let mut by_unreal_path: BTreeMap<String, String> = BTreeMap::new();
    let mut by_stem: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for e in &entries {
        if unreal_scan.is_some() {
            match unreal::kind(&e.rel) {
                unreal::Kind::Package => {
                    let cooked = by_rel.contains_key(
                        &format!(
                            "{}.uexp",
                            e.rel.rsplit_once('.').map_or(e.rel.as_str(), |(s, _)| s)
                        )
                        .to_ascii_lowercase(),
                    );
                    let info = unreal::inspect_package_file(&e.data).unwrap_or_default();
                    ctx.skip(
                        &e.rel,
                        codes::SKIPPED_UNREAL_PACKAGE,
                        unreal::package_advice(&info, cooked),
                    );
                    continue;
                }
                unreal::Kind::Cooked => {
                    ctx.skip(
                        &e.rel,
                        codes::SKIPPED_UNREAL_COOKED,
                        "part of a cooked Unreal build (built for one engine version and platform, often encrypted); not read; import the editor project's exported files instead",
                    );
                    continue;
                }
                unreal::Kind::Code => {
                    ctx.skip(
                        &e.rel,
                        codes::SKIPPED_UNSUPPORTED,
                        "code and project settings are not imported; port_scan reads Unreal C++ (docs/ai/PORTING.md)",
                    );
                    continue;
                }
                unreal::Kind::ObjectText => {
                    if let Some(i) = gate_report(&mut ctx, e) {
                        unreal_materials.push((e, i));
                    }
                    continue;
                }
                unreal::Kind::Other => {}
            }
        }
        match classify(&e.rel) {
            Class::Unsupported(why) => ctx.skip(&e.rel, codes::SKIPPED_UNSUPPORTED, why),
            Class::Companion(why) => ctx.skip(&e.rel, codes::SKIPPED_COMPANION, why),
            Class::Scene => {
                if let Some(i) = gate_report(&mut ctx, e) {
                    scenes.push((e, i));
                }
            }
            Class::Clip => {
                if let Some(i) = gate_report(&mut ctx, e) {
                    clips.push((e, i));
                }
            }
            Class::Controller => {
                if let Some(i) = gate_report(&mut ctx, e) {
                    controllers.push((e, i));
                }
            }
            Class::Sound => {
                let Some(i) = gate_report(&mut ctx, e) else {
                    continue;
                };
                let p = sound(e, read(&e.data, &e.rel)?);
                let id = ctx.put(p, &decls[i])?;
                if let Some(g) = e.guid() {
                    by_guid.insert(g, id);
                }
            }
            Class::Material => {
                if let Some(i) = gate_report(&mut ctx, e) {
                    materials.push((e, i));
                }
            }
            Class::Prefab => {
                if let Some(i) = gate_report(&mut ctx, e) {
                    prefabs.push((e, i));
                }
            }
            class @ (Class::Texture | Class::Model) => {
                let Some(i) = gate_report(&mut ctx, e) else {
                    continue;
                };
                let bytes = read(&e.data, &e.rel)?;
                let is_texture = matches!(class, Class::Texture);
                let mut p = if is_texture {
                    texture(e, bytes)
                } else {
                    model(e, bytes, &by_rel, &gate, i, opts.limits)?
                };
                if let Some(scan) = &unreal_scan {
                    p.unreal_path = scan.object_path(&e.rel);
                    if is_texture {
                        p.notes.extend(unreal::texture_name_notes(&e.rel));
                    }
                }
                let id = ctx.put(p, &decls[i])?;
                if let Some(g) = e.guid() {
                    by_guid.insert(g, id.clone());
                }
                if is_texture && let Some(scan) = &unreal_scan {
                    if let Some(path) = scan.object_path(&e.rel) {
                        by_unreal_path.insert(path, id.clone());
                    }
                    by_stem
                        .entry(stem(&e.rel).to_ascii_lowercase())
                        .or_default()
                        .push(id);
                }
            }
        }
    }

    // Materials last, so their textures resolve to library ids (this import first, then any
    // earlier import that recorded the same Unity GUID).
    if !materials.is_empty() || !prefabs.is_empty() || !scenes.is_empty() || !controllers.is_empty() {
        for r in library.records() {
            if let Some(g) = r.source.unity_guid {
                by_guid.entry(g).or_insert(r.id);
            }
        }
    }
    for (e, i) in materials {
        let bytes = read(&e.data, &e.rel)?;
        let text = String::from_utf8_lossy(&bytes);
        let m = match unity::parse_material(&text) {
            Ok(m) => m,
            Err(why) => {
                ctx.skip(
                    &e.rel,
                    codes::SKIPPED_BINARY_SERIALIZED,
                    format!("material not read: {why}"),
                );
                continue;
            }
        };
        let pending = material(&ctx, e, &bytes, &m, &by_guid, &entries);
        let id = ctx.put(pending, &decls[i])?;
        if let Some(g) = e.guid() {
            by_guid.insert(g, id);
        }
    }

    // Clips, then the controllers that name them (decision 0544).
    let mut clip_table = ClipTable::new();
    for (e, i) in clips {
        let bytes = read(&e.data, &e.rel)?;
        let c = match unity_anim::convert_clip(&String::from_utf8_lossy(&bytes)) {
            Ok(c) => c,
            Err(why) => {
                ctx.skip(
                    &e.rel,
                    codes::SKIPPED_BINARY_SERIALIZED,
                    format!("clip not read: {why}"),
                );
                continue;
            }
        };
        for (kind, n) in &c.unsupported {
            ctx.unsupported(kind, *n, &e.rel);
        }
        let mut notes = vec![format!(
            "clip `{}`: {:.3} s, {} nodes, {} channels ({} sampled), loop {}",
            c.name, c.duration, c.nodes, c.channels, c.baked, c.looping
        )];
        notes.extend(
            c.unsupported
                .iter()
                .map(|(k, n)| format!("not converted: {n} {k}")),
        );
        let pending = Pending {
            kind: AssetKind::Clip,
            name: c.name.clone(),
            rel: e.rel.clone(),
            guid: e.guid(),
            original_sha: sha256_hex(&bytes),
            files: vec![("clip.glb".into(), c.glb), ("source.anim".into(), bytes)],
            main: Some("clip.glb".into()),
            engine_ready: true,
            notes,
            uses: Vec::new(),
            validate_gltf: false,
            unreal_path: None,
        };
        let id = ctx.put(pending, &decls[i])?;
        if let Some(g) = e.guid() {
            by_guid.insert(g.clone(), id);
            clip_table.insert(
                (g, MAIN_CLIP_ID),
                ClipInfo {
                    name: c.name,
                    looping: c.looping,
                    duration: c.duration,
                },
            );
        }
    }
    if !controllers.is_empty() {
        for e in &entries {
            if let (Some(g), Some(meta), Class::Model) = (e.guid(), &e.meta, classify(&e.rel)) {
                for (id, info) in unity_controller::model_clips(meta) {
                    clip_table.entry((g.clone(), id)).or_insert(info);
                }
            }
        }
    }
    let masks: BTreeMap<String, String> = entries
        .iter()
        .filter(|e| ext_of(&e.rel) == "mask" && !controllers.is_empty())
        .filter_map(|e| {
            Some((
                e.guid()?,
                String::from_utf8_lossy(&std::fs::read(&e.data).ok()?).into_owned(),
            ))
        })
        .collect();
    for (e, i) in controllers {
        let bytes = read(&e.data, &e.rel)?;
        let c =
            match unity_controller::convert_controller(&String::from_utf8_lossy(&bytes), &clip_table, &masks)
            {
                Ok(c) => c,
                Err(why) => {
                    ctx.skip(
                        &e.rel,
                        codes::SKIPPED_BINARY_SERIALIZED,
                        format!("controller not read: {why}"),
                    );
                    continue;
                }
            };
        for (kind, n) in &c.unsupported {
            ctx.unsupported(kind, *n, &e.rel);
        }
        let mut notes = vec![format!(
            "controller `{}`: {} states, {} transitions; the model that runs it needs clips {}",
            c.name,
            c.states,
            c.transitions,
            if c.clips.is_empty() {
                "(none)".to_string()
            } else {
                c.clips.join(", ")
            }
        )];
        notes.extend(c.notes);
        notes.extend(
            c.unsupported
                .iter()
                .map(|(k, n)| format!("not converted: {n} {k}")),
        );
        let pending = Pending {
            kind: AssetKind::Graph,
            name: c.name,
            rel: e.rel.clone(),
            guid: e.guid(),
            original_sha: sha256_hex(&bytes),
            files: vec![
                (GRAPH_FILE.into(), pretty(&c.graph)),
                ("source.controller".into(), bytes),
            ],
            main: Some(GRAPH_FILE.into()),
            engine_ready: true,
            notes,
            uses: Vec::new(),
            validate_gltf: false,
            unreal_path: None,
        };
        let id = ctx.put(pending, &decls[i])?;
        if let Some(g) = e.guid() {
            by_guid.insert(g, id);
        }
    }

    // Prefabs after everything they can refer to (decision 0040).
    for (e, i) in prefabs {
        let bytes = read(&e.data, &e.rel)?;
        let text = String::from_utf8_lossy(&bytes).into_owned();
        let converted = {
            let env = PrefabSources {
                library,
                dry_run: opts.dry_run,
                gate: &gate,
                decl: i,
                entries: &entries,
                by_guid: &by_guid,
                report: &ctx.report,
            };
            prefab::convert(&e.rel, &text, &env)
        };
        match converted {
            Ok(c) => {
                for (kind, n) in &c.unsupported {
                    ctx.unsupported(kind, *n, &e.rel);
                }
                let mut notes = vec![format!("converted from a Unity prefab: {} entities", c.entities)];
                notes.extend(c.notes);
                let pending = Pending {
                    kind: AssetKind::Prefab,
                    name: stem(&e.rel),
                    rel: e.rel.clone(),
                    guid: e.guid(),
                    original_sha: sha256_hex(&bytes),
                    files: vec![
                        ("prefab.json".to_string(), pretty(&c.doc)),
                        (prefab::NATIVE_FILE.to_string(), pretty(&c.native)),
                        ("source.prefab".to_string(), bytes),
                    ],
                    main: Some("prefab.json".into()),
                    engine_ready: true,
                    notes,
                    uses: c.uses,
                    validate_gltf: false,
                    unreal_path: None,
                };
                ctx.put(pending, &decls[i])?;
            }
            Err(why) => ctx.skip(
                &e.rel,
                codes::SKIPPED_BINARY_SERIALIZED,
                format!("prefab not read: {why}"),
            ),
        }
    }

    // Scenes last: they place prefabs, models, sounds and graphs (decision 0543).
    for (e, i) in scenes {
        let bytes = read(&e.data, &e.rel)?;
        let text = String::from_utf8_lossy(&bytes).into_owned();
        let converted = {
            let env = PrefabSources {
                library,
                dry_run: opts.dry_run,
                gate: &gate,
                decl: i,
                entries: &entries,
                by_guid: &by_guid,
                report: &ctx.report,
            };
            prefab::convert_scene(&e.rel, &text, &env)
        };
        let c = match converted {
            Ok(c) => c,
            Err(why) => {
                ctx.skip(
                    &e.rel,
                    codes::SKIPPED_BINARY_SERIALIZED,
                    format!("scene not read: {why}"),
                );
                continue;
            }
        };
        for (kind, n) in &c.unsupported {
            ctx.unsupported(kind, *n, &e.rel);
        }
        let mut notes = vec![format!(
            "converted from a Unity scene: {} entities, {} scripts listed in `{SCENE_SIDECAR}`; write it into a project with library_scene",
            c.entities, c.scripts
        )];
        notes.extend(c.notes);
        let pending = Pending {
            kind: AssetKind::Scene,
            name: stem(&e.rel),
            rel: e.rel.clone(),
            guid: e.guid(),
            original_sha: sha256_hex(&bytes),
            files: vec![
                (SCENE_FILE.into(), pretty(&c.scene)),
                (SCENE_SIDECAR.into(), pretty(&c.sidecar)),
                ("source.unity".into(), bytes),
            ],
            main: Some(SCENE_FILE.into()),
            engine_ready: true,
            notes,
            uses: c.uses,
            validate_gltf: false,
            unreal_path: None,
        };
        ctx.put(pending, &decls[i])?;
    }

    if !unreal_materials.is_empty() {
        for r in library.records() {
            if r.kind == AssetKind::Texture
                && let Some(p) = r.source.unreal_path
            {
                by_unreal_path.entry(p).or_insert(r.id);
            }
        }
    }
    for (e, i) in unreal_materials {
        let bytes = read(&e.data, &e.rel)?;
        let text = String::from_utf8_lossy(&bytes);
        let text = text.trim_start_matches('\u{feff}');
        let m = match unreal::parse_material(text) {
            Ok(m) => m,
            Err(why) => {
                ctx.skip(
                    &e.rel,
                    codes::SKIPPED_UNSUPPORTED,
                    format!("Unreal object text not imported: {why}"),
                );
                continue;
            }
        };
        let mapped = unreal::map_pbr(&m);
        // Object path first (this import, then earlier ones), then a texture file of the same
        // name, if exactly one was imported here (exported files often sit outside Content/).
        let resolve = |path: &str| -> Option<String> {
            by_unreal_path.get(path).cloned().or_else(|| {
                let name = path.rsplit('/').next().unwrap_or(path);
                match by_stem.get(name).map(Vec::as_slice) {
                    Some([one]) => Some(one.clone()),
                    _ => None,
                }
            })
        };
        let mut notes = vec![format!(
            "mapped from an Unreal {} exported as object text",
            if m.class == "Material" {
                "material graph (direct connections only)"
            } else {
                "material instance (by parameter names)"
            }
        )];
        notes.extend(mapped.notes);
        let spec = MaterialSpec {
            name: if m.name.is_empty() {
                stem(&e.rel)
            } else {
                m.name.clone()
            },
            map: mapped.pbr,
            resolve: &resolve,
            flip_normal_green: true,
            double_sided: Some(m.two_sided),
            engine: (
                "unreal",
                json!({ "class": m.class, "parent": m.parent, "unmapped": m.unmapped }),
            ),
            notes,
        };
        let mut pending = material_from(&ctx, e, &bytes, spec);
        pending.unreal_path = unreal_scan.as_ref().and_then(|s| s.object_path(&e.rel));
        ctx.put(pending, &decls[i])?;
    }

    let r = &mut ctx.report;
    r.counts = Counts {
        imported: r.imported.len(),
        already_in_library: r.already_in_library.len(),
        refused: r.refused.len(),
        skipped: r.skipped.len(),
    };
    drop(staging);
    Ok(ctx.report)
}

/// One material to write, from either engine: the PBR mapping with texture keys (Unity GUIDs
/// or Unreal object paths) and how to resolve them to library ids.
struct MaterialSpec<'a> {
    name: String,
    map: PbrMapping,
    resolve: &'a dyn Fn(&str) -> Option<String>,
    /// The normal map is DirectX style (Unreal): write a green-flipped copy for glTF.
    flip_normal_green: bool,
    /// Written as `double_sided` when known.
    double_sided: Option<bool>,
    /// Engine-specific block: key and value (its unmapped and unresolved lists are added).
    engine: (&'static str, Value),
    notes: Vec<String>,
}

fn material(
    ctx: &Ctx,
    e: &SourceEntry,
    bytes: &[u8],
    m: &unity::UnityMaterial,
    by_guid: &BTreeMap<String, String>,
    entries: &[SourceEntry],
) -> Pending {
    let map = unity::map_pbr(m);
    let shader = map.shader.map(str::to_string).or_else(|| {
        entries
            .iter()
            .find(|x| x.guid().as_deref() == Some(m.shader_guid.as_str()))
            .map(|x| format!("{} (from the source)", stem(&x.rel)))
    });
    let note = match &shader {
        Some(s) => format!("mapped from Unity shader `{s}`"),
        None => "shader not recognized; mapped by common property names".into(),
    };
    let resolve = |g: &str| by_guid.get(g).cloned();
    let spec = MaterialSpec {
        name: if m.name.is_empty() {
            stem(&e.rel)
        } else {
            m.name.clone()
        },
        map,
        resolve: &resolve,
        flip_normal_green: false,
        double_sided: None,
        engine: ("unity", json!({ "shader": shader, "shader_guid": m.shader_guid })),
        notes: vec![note],
    };
    material_from(ctx, e, bytes, spec)
}

/// Reads a library texture's PNG, changes its pixels and returns the new PNG.
fn convert_library_png(ctx: &Ctx, id: &str, f: impl FnOnce(&mut [u8])) -> Result<Vec<u8>, String> {
    let png = ctx.library.asset_dir(id).join("texture.png");
    let mut img = std::fs::read(&png)
        .map_err(|e| e.to_string())
        .and_then(|b| engine_assets::decode_png(&b))?;
    f(&mut img.rgba);
    Ok(engine_assets::encode_png(img.width, img.height, &img.rgba))
}

fn material_from(ctx: &Ctx, e: &SourceEntry, bytes: &[u8], spec: MaterialSpec) -> Pending {
    let map = &spec.map;
    let mut uses: Vec<String> = Vec::new();
    let mut unresolved = Vec::new();
    let mut notes = Vec::new();
    let use_id = |uses: &mut Vec<String>, id: &String| {
        if !uses.contains(id) {
            uses.push(id.clone());
        }
    };
    let mut tex_ref = |uses: &mut Vec<String>, slot: &str, key: &Option<String>| -> Value {
        let Some(k) = key else { return Value::Null };
        match (spec.resolve)(k) {
            Some(id) => {
                use_id(uses, &id);
                json!({ "asset": id })
            }
            None => {
                unresolved.push(slot.to_string());
                Value::Null
            }
        }
    };
    let base = tex_ref(&mut uses, "base_color_texture", &map.base_color_texture);
    let mut normal = tex_ref(&mut uses, "normal_texture", &map.normal_texture);
    let mut occlusion = tex_ref(&mut uses, "occlusion_texture", &map.occlusion_texture);
    let emissive = tex_ref(&mut uses, "emissive_texture", &map.emissive_texture);

    let mut files = Vec::new();
    let mut metal_ref = Value::Null;
    if let Some((key, layout)) = &map.metal_texture {
        match (spec.resolve)(key) {
            // Already the glTF packing: reference it as it is.
            Some(id) if *layout == MetalLayout::Gltf => {
                metal_ref = json!({ "asset": id });
                use_id(&mut uses, &id);
                notes.push(
                    "ORM texture used as glTF metallic-roughness (B metallic, G roughness) and occlusion (R)"
                        .into(),
                );
            }
            // Unity packs metallic and smoothness differently from glTF; convert into this folder.
            Some(id) if !ctx.dry_run => {
                match convert_library_png(ctx, &id, |px| {
                    unity::convert_metal_texture(px, *layout, map.smoothness_scale)
                }) {
                    Ok(png) => {
                        files.push(("metallic_roughness.png".to_string(), png));
                        metal_ref = json!({ "file": "metallic_roughness.png" });
                        use_id(&mut uses, &id);
                        if *layout == MetalLayout::HdrpMask && occlusion.is_null() {
                            occlusion = metal_ref.clone();
                        }
                        notes.push(
                            "metallic texture converted to glTF channel layout (B metallic, G roughness)"
                                .into(),
                        );
                    }
                    Err(err) => notes.push(format!("metallic texture not converted: {err}")),
                }
            }
            Some(_) => notes.push("metallic texture conversion skipped in a dry run".into()),
            None => unresolved.push("metallic_roughness_texture".into()),
        }
    }
    // Unreal normal maps are DirectX style (green down); glTF wants green up.
    if spec.flip_normal_green
        && let Some(id) = normal.get("asset").and_then(Value::as_str).map(str::to_string)
    {
        if ctx.dry_run {
            notes.push("normal map flip skipped in a dry run".into());
        } else {
            match convert_library_png(ctx, &id, unreal::flip_green) {
                Ok(png) => {
                    files.push(("normal.png".to_string(), png));
                    normal = json!({ "file": "normal.png" });
                    notes.push(
                        "normal map converted from DirectX (Unreal, green down) to glTF (green up) as normal.png"
                            .into(),
                    );
                }
                Err(err) => notes.push(format!("normal map not converted: {err}")),
            }
        }
    }
    notes.extend(spec.notes);
    if !unresolved.is_empty() {
        notes.push(format!("textures not in the library: {}", unresolved.join(", ")));
    }
    if map.smoothness_in_base_alpha {
        notes.push(
            "smoothness is in the base texture's alpha in Unity, which is not read; the roughness is the material's one value"
                .into(),
        );
    }
    if !map.unmapped_textures.is_empty() {
        notes.push(format!(
            "texture slots with no glTF equivalent: {}",
            map.unmapped_textures.join(", ")
        ));
    }
    notes.push("material.json is mapped data; the renderer does not load it yet".into());
    let (engine_key, mut engine) = spec.engine;
    engine["unmapped_textures"] = json!(map.unmapped_textures);
    engine["unresolved_textures"] = json!(unresolved);
    let mut doc = json!({
        "format": "marionette.material/1",
        "name": spec.name,
        "base_color_factor": map.base_color_factor,
        "base_color_texture": base,
        "metallic_factor": map.metallic_factor,
        "roughness_factor": map.roughness_factor,
        "metallic_roughness_texture": metal_ref,
        "normal_texture": normal,
        "normal_scale": map.normal_scale,
        "occlusion_texture": occlusion,
        "occlusion_strength": map.occlusion_strength,
        "emissive_factor": map.emissive_factor,
        "emissive_texture": emissive,
        "alpha_mode": map.alpha_mode,
        "alpha_cutoff": map.alpha_cutoff,
        "uv_scale": map.uv_scale,
        "uv_offset": map.uv_offset,
    });
    if let Some(d) = spec.double_sided {
        doc["double_sided"] = json!(d);
    }
    doc[engine_key] = engine;
    files.insert(
        0,
        (
            "material.json".to_string(),
            serde_json::to_vec_pretty(&doc).unwrap_or_default(),
        ),
    );
    Pending {
        kind: AssetKind::Material,
        name: stem(&e.rel),
        rel: e.rel.clone(),
        guid: e.guid(),
        original_sha: sha256_hex(bytes),
        files,
        main: Some("material.json".into()),
        engine_ready: false,
        notes,
        uses,
        validate_gltf: false,
        unreal_path: None,
    }
}

/// What a prefab being converted may refer to: files of the same source (nested prefabs only
/// under the prefab's own declaration, rule 12a) and library assets by Unity GUID.
struct PrefabSources<'a> {
    library: &'a Library,
    dry_run: bool,
    gate: &'a Gate<'a>,
    decl: usize,
    entries: &'a [SourceEntry],
    by_guid: &'a BTreeMap<String, String>,
    report: &'a ImportReport,
}

impl PrefabSources<'_> {
    fn entry(&self, guid: &str) -> Option<&SourceEntry> {
        self.entries.iter().find(|e| e.guid().as_deref() == Some(guid))
    }

    /// The record of a library asset, also during a dry run (from the report).
    fn record(&self, id: &str) -> Option<(AssetKind, Option<String>, bool, String)> {
        if let Ok(r) = self.library.get(id) {
            return Some((r.kind, r.main, r.engine_ready, r.name));
        }
        self.report
            .imported
            .iter()
            .find(|a| a.id == id)
            .map(|a| (a.kind, None, a.engine_ready, stem(&a.path)))
    }
}

impl PrefabEnv for PrefabSources<'_> {
    fn resolve(&self, guid: &str) -> Resolved {
        if let Some(e) = self.entry(guid)
            && ext_of(&e.rel) == "prefab"
        {
            if let Some(why) = self.gate.dependency_refusal(&e.rel, self.decl) {
                return Resolved::Refused(format!("nested prefab not expanded: {why}"));
            }
            return match std::fs::read(&e.data) {
                Ok(b) => Resolved::Prefab {
                    rel: e.rel.clone(),
                    text: String::from_utf8_lossy(&b).into_owned(),
                },
                Err(err) => Resolved::Refused(format!("cannot read `{}`: {err}", e.rel)),
            };
        }
        if let Some(id) = self.by_guid.get(guid) {
            return match self.record(id) {
                Some((AssetKind::Model, main, ready, name)) => {
                    let main = main.unwrap_or_else(|| "model.glb".into());
                    if ready || self.dry_run {
                        Resolved::Model {
                            id: id.clone(),
                            main,
                            name,
                        }
                    } else {
                        Resolved::Refused(format!("model `{id}` is not engine-ready (see its record notes)"))
                    }
                }
                Some((kind, ..)) => Resolved::Refused(format!("`{id}` is a {kind:?}, not a model")),
                None => Resolved::Unknown,
            };
        }
        match self.entry(guid) {
            Some(e) => match self.report.refused.iter().find(|r| r.path == e.rel) {
                Some(r) => Resolved::Refused(format!("`{}` was refused ({}): {}", e.rel, r.code, r.reason)),
                None => Resolved::Refused(format!("`{}` was not imported as a model", e.rel)),
            },
            None => Resolved::Unknown,
        }
    }

    fn material(&self, guid: &str) -> Option<MaterialInfo> {
        let id = self.by_guid.get(guid)?;
        let r = self.library.get(id).ok()?;
        if r.kind != AssetKind::Material {
            return None;
        }
        let bytes = std::fs::read(self.library.asset_dir(id).join("material.json")).ok()?;
        let doc: Value = serde_json::from_slice(&bytes).ok()?;
        let f = |k: &str, d: f64| doc[k].as_f64().unwrap_or(d) as f32;
        let c = &doc["base_color_factor"];
        let ci = |i: usize| c.get(i).and_then(Value::as_f64).unwrap_or(1.0) as f32;
        Some(MaterialInfo {
            id: id.clone(),
            name: doc["name"].as_str().unwrap_or(&r.name).to_string(),
            base_color: [ci(0), ci(1), ci(2), ci(3)],
            metallic: f("metallic_factor", 0.0),
            roughness: f("roughness_factor", 0.5),
        })
    }

    fn asset_path(&self, guid: &str) -> Option<String> {
        self.entry(guid).map(|e| e.rel.clone())
    }

    fn library_asset(&self, guid: &str) -> Option<(AssetKind, String, String)> {
        let id = self.by_guid.get(guid)?;
        let (kind, main, ready, _) = self.record(id)?;
        // A dry run has no records yet: the main file is not known, so nothing is placed.
        Some((kind, id.clone(), main.filter(|_| ready)?))
    }
}
