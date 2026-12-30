//! What art a project has, and what is wrong with it (package AST-7, decision 0551).
//!
//! `asset_list` pages the project's textures, models, sounds and fonts; `asset_info` goes deep
//! on one; `asset_check` reports problems under stable codes ([`codes`]). `project_validate`
//! runs the cheap checks (`cheap_findings`: file facts only, no decoding of models or
//! sounds). Per-asset import options live in `<file>.import.json` beside the asset
//! (`engine_assets::import_settings`).
//!
//! Ownership, for readers from C: one scan builds a `Vec<Entry>` (a row per file, owned by the
//! call) and an `Index` (map from a path to the files that name it, owned by the call). Nothing
//! is cached between calls, and every answer is paged to the engine's byte budget.

use crate::asset_verdict::Verdict;
use crate::{Agent, Op, op};
use engine_assets::import_settings::{self, ImportSettings};
use engine_core::{Diagnostic, Errors};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

/// The codes `asset_check` returns: stable names, one fixture each in
/// `tests/fixtures/assets/`.
pub mod codes {
    pub const MISSING: &str = "asset.missing";
    pub const UNUSED: &str = "asset.unused";
    pub const TEXTURE_LARGE: &str = "asset.texture_large";
    pub const TEXTURE_BLOCK: &str = "asset.texture_block";
    pub const MESH_NO_NORMALS: &str = "asset.mesh_no_normals";
    pub const SOUND_CLIPS: &str = "asset.sound_clips";
    pub const NO_PROVENANCE: &str = "asset.no_provenance";
    pub const BAD_IMPORT: &str = "asset.bad_import";
}

/// Every code, for the table test and the docs.
pub const CODES: &[&str] = &[
    codes::MISSING,
    codes::UNUSED,
    codes::TEXTURE_LARGE,
    codes::TEXTURE_BLOCK,
    codes::MESH_NO_NORMALS,
    codes::SOUND_CLIPS,
    codes::NO_PROVENANCE,
    codes::BAD_IMPORT,
];

/// Longest side a texture may have before `asset.texture_large`, in pixels.
pub const DEFAULT_MAX_TEXTURE: u32 = 2048;
/// Files a scan looks at; past it the rest are left out and `capped` says so.
const SCAN_FILES: usize = 20_000;
/// Largest text file read for references.
const TEXT_BYTES: u64 = 8 * 1024 * 1024;
/// Largest sound read for clipping.
const SOUND_BYTES: u64 = 64 * 1024 * 1024;
/// Users named for one asset in `asset_info` at most.
const USERS: usize = 8;

pub(crate) fn ops() -> Vec<Op> {
    vec![
        op(
            "asset_list",
            "The project's textures, models, sounds and fonts, paged: size on disk, pixels or triangles, files using it, verdict (filter `verdict`). Read-only.",
            false,
            list,
        ),
        op(
            "asset_info",
            "One asset in depth: size, pixel size or triangle, material, image, skin and clip counts, sound length, who uses it, its import settings (`<file>.import.json`: colour_space, max_size, filter, compression, scale, up_axis, streaming) and its provenance. Read-only.",
            false,
            info,
        ),
        op(
            "asset_material_map",
            "Which material names of a model a material map (`.materials.json`, decision 0795) covers and with which entry, which fall back to their own colour, which entries the model leaves unused, and the parts drawn before and after (parts that share an entry draw as one). Paths relative to the project. A bad map answers with its `material_map.*` code. Read-only.",
            false,
            material_map,
        ),
        op(
            "asset_check",
            "Problems in the project's art under stable `asset.*` codes (skill sproutyard-find-assets): counts, then a page of findings. Read-only.",
            false,
            check,
        ),
    ]
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize, JsonSchema, PartialOrd, Ord)]
#[serde(rename_all = "snake_case")]
pub enum AssetKind {
    Texture,
    Model,
    Sound,
    Font,
}

impl AssetKind {
    fn of(path: &Path) -> Option<Self> {
        let ext = path.extension()?.to_str()?.to_ascii_lowercase();
        Some(match ext.as_str() {
            "png" | "jpg" | "jpeg" | "webp" | "ktx2" | "hdr" | "exr" => Self::Texture,
            "glb" | "gltf" => Self::Model,
            "wav" | "ogg" => Self::Sound,
            "ttf" | "otf" => Self::Font,
            _ => return None,
        })
    }
    fn name(self) -> &'static str {
        match self {
            Self::Texture => "texture",
            Self::Model => "model",
            Self::Sound => "sound",
            Self::Font => "font",
        }
    }
}

/// Extensions a scene string must have to count as an asset reference.
fn is_asset_name(s: &str) -> bool {
    AssetKind::of(Path::new(s)).is_some()
}

/// One art file of the project.
struct Entry {
    /// Relative to the project, with `/`.
    rel: String,
    path: PathBuf,
    kind: AssetKind,
    bytes: u64,
}

/// What a scan found.
struct Scan {
    entries: Vec<Entry>,
    /// Text files that may name an asset: (relative path, is a scene-like file whose strings
    /// are checked for missing files, strings).
    refs: Vec<(String, bool, BTreeSet<String>)>,
    /// Folders that hold provenance texts: relative folder -> text.
    notices: BTreeMap<String, String>,
    /// Every relative file path, for sidecar and record lookups.
    files: BTreeSet<String>,
    capped: bool,
}

const NOTICE_NAMES: &[&str] = &[
    "LICENSE.md",
    "LICENSES.md",
    "CREDITS.md",
    "ATTRIBUTION.md",
    "LICENSE.txt",
];
/// Record files that count as a licence or provenance of the asset beside them.
const RECORD_SUFFIXES: &[&str] = &[".provenance.json", ".license.json", ".cc0.json"];
/// Scene-like files: strings in them naming an asset must exist.
const SCENE_SUFFIXES: &[&str] = &[".scene.json", ".prefab.json", ".animgraph.json", ".test.json"];

fn rel_of(root: &Path, p: &Path) -> String {
    p.strip_prefix(root)
        .unwrap_or(p)
        .to_string_lossy()
        .replace('\\', "/")
}

fn scan(agent: &Agent) -> Scan {
    let root = agent.root().to_path_buf();
    let mut out = Scan {
        entries: Vec::new(),
        refs: Vec::new(),
        notices: BTreeMap::new(),
        files: BTreeSet::new(),
        capped: false,
    };
    let mut stack = vec![root.clone()];
    let mut seen = 0usize;
    while let Some(dir) = stack.pop() {
        let Ok(read) = std::fs::read_dir(&dir) else {
            continue;
        };
        let mut names: Vec<_> = read.flatten().collect();
        names.sort_by_key(|e| e.file_name());
        for e in names {
            let p = e.path();
            let name = e.file_name().to_string_lossy().into_owned();
            let Ok(meta) = e.metadata() else { continue };
            if meta.is_dir() {
                if !name.starts_with('.') && name != "target" && name != "node_modules" {
                    stack.push(p);
                }
                continue;
            }
            seen += 1;
            if seen > SCAN_FILES {
                out.capped = true;
                return finish(out);
            }
            let rel = rel_of(&root, &p);
            if NOTICE_NAMES.contains(&name.as_str())
                && meta.len() <= TEXT_BYTES
                && let Ok(text) = std::fs::read_to_string(&p)
            {
                let dir_rel = rel_of(&root, p.parent().unwrap_or(&root));
                out.notices.insert(dir_rel, text);
            }
            out.files.insert(rel.clone());
            if let Some(kind) = AssetKind::of(&p) {
                // A `.gltf` names its textures and buffers by `uri`.
                if name.ends_with(".gltf")
                    && meta.len() <= TEXT_BYTES
                    && let Ok(text) = std::fs::read_to_string(&p)
                {
                    out.refs.push((rel.clone(), false, strings_of(&name, &text))); // the entry keeps `rel` too
                }
                out.entries.push(Entry {
                    rel,
                    path: p,
                    kind,
                    bytes: meta.len(),
                });
                continue;
            }
            let sidecar = [".import.json", ".recipe.json", ".approval.json", ".verdict.json"]
                .iter()
                .chain(RECORD_SUFFIXES)
                .any(|s| name.ends_with(s));
            let scene_like = SCENE_SUFFIXES.iter().any(|s| name.ends_with(s));
            let readable = name.ends_with(".json") || name.ends_with(".ts") || name.ends_with(".js");
            if !sidecar
                && readable
                && meta.len() <= TEXT_BYTES
                && let Ok(text) = std::fs::read_to_string(&p)
            {
                out.refs.push((rel, scene_like, strings_of(&name, &text)));
            }
        }
    }
    finish(out)
}

fn finish(mut s: Scan) -> Scan {
    s.entries.sort_by(|a, b| a.rel.cmp(&b.rel));
    s
}

/// The quoted strings of a JSON, script or text file that look like a file name.
fn strings_of(name: &str, text: &str) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    if (name.ends_with(".json") || name.ends_with(".gltf"))
        && let Ok(v) = serde_json::from_str::<Value>(text)
    {
        let mut stack = vec![&v];
        while let Some(v) = stack.pop() {
            match v {
                Value::String(s) if s.contains('.') && s.len() < 260 => {
                    out.insert(s.clone());
                }
                Value::Array(a) => stack.extend(a),
                Value::Object(o) => stack.extend(o.values()),
                _ => {}
            }
        }
        return out;
    }
    // Scripts: the text between matching quotes on one line.
    for line in text.lines() {
        let mut quote = None;
        let mut start = 0;
        for (i, c) in line.char_indices() {
            match (quote, c) {
                (None, '"' | '\'' | '`') => {
                    quote = Some(c);
                    start = i + 1;
                }
                (Some(q), c) if c == q => {
                    let s = &line[start..i];
                    if s.contains('.') && s.len() < 260 {
                        out.insert(s.to_string());
                    }
                    quote = None;
                }
                _ => {}
            }
        }
    }
    out
}

/// Joins `rel` onto `dir` (both with `/`), resolving `.` and `..`. `None` when it leaves the
/// project.
fn join(dir: &str, rel: &str) -> Option<String> {
    let mut parts: Vec<&str> = dir.split('/').filter(|p| !p.is_empty()).collect();
    for seg in rel.split('/') {
        match seg {
            "" | "." => {}
            ".." => {
                parts.pop()?;
            }
            s => parts.push(s),
        }
    }
    Some(parts.join("/"))
}

fn parent_of(rel: &str) -> &str {
    rel.rsplit_once('/').map_or("", |(d, _)| d)
}

/// Who names which asset, and the names that point nowhere.
struct Index {
    /// asset path -> files that name it.
    users: BTreeMap<String, Vec<String>>,
    /// (scene-like file, name it uses) that exist nowhere.
    missing: Vec<(String, String)>,
}

fn index(scan: &Scan) -> Index {
    let assets: BTreeSet<&str> = scan.entries.iter().map(|e| e.rel.as_str()).collect();
    let mut users: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let mut missing = Vec::new();
    for (file, scene_like, strings) in &scan.refs {
        let dir = parent_of(file);
        for s in strings {
            // A model piece (`kit.gltf#Floor#only`) uses the file before the `#`.
            let s = engine_assets::piece::file_of(s);
            if !is_asset_name(s) || s.contains(':') || s.contains(' ') || s.contains('{') {
                continue;
            }
            let found = [join(dir, s), join("", s)]
                .into_iter()
                .flatten()
                .find(|c| assets.contains(c.as_str()));
            match found {
                Some(c) => users.entry(c).or_default().push(file.clone()),
                None if *scene_like => missing.push((file.clone(), s.to_string())),
                None => {}
            }
        }
    }
    for v in users.values_mut() {
        v.sort();
        v.dedup();
    }
    Index { users, missing }
}

/// True when a record or notice covers the asset: a `.provenance.json`, `.license.json` or
/// `.cc0.json` named for it (or its stem), or a licence text in its folder or above that
/// names the file.
fn has_provenance(scan: &Scan, e: &Entry) -> bool {
    let stem = e.rel.rsplit_once('.').map_or(e.rel.as_str(), |(s, _)| s);
    for base in [e.rel.as_str(), stem] {
        if RECORD_SUFFIXES
            .iter()
            .any(|s| scan.files.contains(&format!("{base}{s}")))
        {
            return true;
        }
    }
    let file = e.rel.rsplit('/').next().unwrap_or(&e.rel);
    let mut dir = parent_of(&e.rel);
    loop {
        if scan.notices.get(dir).is_some_and(|t| t.contains(file)) {
            return true;
        }
        if dir.is_empty() {
            return false;
        }
        dir = parent_of(dir);
    }
}

/// Facts about a WAV file's samples.
#[derive(Debug, Default, Clone, Copy, PartialEq)]
pub struct WavFacts {
    pub channels: u16,
    pub rate: u32,
    pub frames: u64,
    /// Samples at or past full scale.
    pub clipped: u64,
}

/// Format tag, channels, rate and bits of a WAV `fmt ` chunk.
type WavFormat = (u16, u16, u32, u16);

/// Reads PCM (8, 16, 24, 32 bit) and float32 WAV. `None` for any other file.
pub fn wav_facts(bytes: &[u8]) -> Option<WavFacts> {
    if bytes.len() < 12 || &bytes[..4] != b"RIFF" || &bytes[8..12] != b"WAVE" {
        return None;
    }
    let mut fmt: Option<WavFormat> = None;
    let mut data: Option<&[u8]> = None;
    let mut at = 12usize;
    while at + 8 <= bytes.len() {
        let id = &bytes[at..at + 4];
        let len = u32::from_le_bytes(bytes[at + 4..at + 8].try_into().ok()?) as usize;
        let body = bytes.get(at + 8..(at + 8 + len).min(bytes.len()))?;
        if id == b"fmt " && body.len() >= 16 {
            let tag = u16::from_le_bytes([body[0], body[1]]);
            let ch = u16::from_le_bytes([body[2], body[3]]);
            let rate = u32::from_le_bytes(body[4..8].try_into().ok()?);
            let bits = u16::from_le_bytes([body[14], body[15]]);
            fmt = Some((tag, ch, rate, bits));
        } else if id == b"data" {
            data = Some(body);
        }
        at += 8 + len + (len & 1);
    }
    let (tag, ch, rate, bits) = fmt?;
    let data = data?;
    if ch == 0 {
        return None;
    }
    let width = usize::from(bits / 8);
    let mut clipped = 0u64;
    let samples = match (tag, bits) {
        (1, 8) => {
            clipped = data.iter().filter(|&&b| b == 0 || b == 255).count() as u64;
            data.len()
        }
        (1, 16) => {
            let it = data
                .as_chunks::<2>()
                .0
                .iter()
                .map(|c| i16::from_le_bytes([c[0], c[1]]));
            let mut n = 0;
            for s in it {
                n += 1;
                clipped += u64::from(s == i16::MAX || s == i16::MIN);
            }
            n
        }
        (1, 24) => {
            let mut n = 0;
            for c in data.as_chunks::<3>().0.iter() {
                n += 1;
                let v = i32::from_le_bytes([0, c[0], c[1], c[2]]) >> 8;
                clipped += u64::from(v >= 8_388_607 || v <= -8_388_608);
            }
            n
        }
        (1, 32) => {
            let mut n = 0;
            for c in data.as_chunks::<4>().0.iter() {
                n += 1;
                let v = i32::from_le_bytes([c[0], c[1], c[2], c[3]]);
                clipped += u64::from(v == i32::MAX || v == i32::MIN);
            }
            n
        }
        (3, 32) => {
            let mut n = 0;
            for c in data.as_chunks::<4>().0.iter() {
                n += 1;
                clipped += u64::from(f32::from_le_bytes([c[0], c[1], c[2], c[3]]).abs() >= 1.0);
            }
            n
        }
        _ => return None,
    };
    debug_assert!(width > 0);
    Some(WavFacts {
        channels: ch,
        rate,
        frames: (samples / usize::from(ch)) as u64,
        clipped,
    })
}

fn read_wav(path: &Path) -> Option<WavFacts> {
    if std::fs::metadata(path).ok()?.len() > SOUND_BYTES {
        return None;
    }
    wav_facts(&std::fs::read(path).ok()?)
}

// ------------------------------------------------------------------------------ findings

struct Opts {
    max_texture: u32,
    /// Only checks that need no decoding of models or sounds (for `project_validate`).
    cheap: bool,
}

fn findings(agent: &Agent, opts: &Opts) -> (Vec<Diagnostic>, bool) {
    let scan = scan(agent);
    let idx = index(&scan);
    let mut out: Vec<Diagnostic> = Vec::new();
    for (file, name) in &idx.missing {
        out.push(
            Diagnostic::warning(codes::MISSING, format!("`{name}` is not in the project"))
                .file(file.as_str())
                .fix("add the file or correct the name"),
        );
    }
    for e in &scan.entries {
        let settings = match import_settings::load_for(&e.path) {
            Ok(s) => s,
            Err(m) => {
                // The loader's message names the sidecar by full path: show it by the
                // project's own path.
                let root = format!("{}/", agent.root().display());
                let m = m.replace(root.as_str(), "");
                out.push(Diagnostic::warning(codes::BAD_IMPORT, m).file(e.rel.as_str()));
                ImportSettings::default()
            }
        };
        if !idx.users.contains_key(&e.rel) {
            out.push(
                Diagnostic::warning(codes::UNUSED, "nothing in the project names this file")
                    .file(e.rel.as_str())
                    .fix("delete it, or use it"),
            );
        }
        if !has_provenance(&scan, e) {
            out.push(
                Diagnostic::warning(codes::NO_PROVENANCE, "no licence or provenance record")
                    .file(e.rel.as_str())
                    .fix("list it in a LICENSE.md beside it, or add `<file>.provenance.json`"),
            );
        }
        match e.kind {
            AssetKind::Texture => {
                if let Some((w, h)) = engine_assets::inspect::image_size(&e.path) {
                    if w.max(h) > opts.max_texture && settings.max_size.is_none_or(|m| m > opts.max_texture) {
                        out.push(
                            Diagnostic::warning(
                                codes::TEXTURE_LARGE,
                                format!("{w}x{h} is over {}", opts.max_texture),
                            )
                            .file(e.rel.as_str())
                            .fix("shrink it, or set `max_size` in its .import.json"),
                        );
                    }
                    let packs = settings.compression != Some(import_settings::Compression::None);
                    if packs && (w % 4 != 0 || h % 4 != 0) {
                        out.push(
                            Diagnostic::warning(
                                codes::TEXTURE_BLOCK,
                                format!("{w}x{h}: a side is not a multiple of 4"),
                            )
                            .file(e.rel.as_str())
                            .fix("resize to multiples of 4, or set `compression: none`"),
                        );
                    }
                }
            }
            AssetKind::Model if !opts.cheap => match engine_assets::inspect::inspect_model(&e.path) {
                Ok(s) if s.without_normals > 0 => out.push(
                    Diagnostic::warning(
                        codes::MESH_NO_NORMALS,
                        format!("{} of {} meshes have no normals", s.without_normals, s.meshes),
                    )
                    .file(e.rel.as_str())
                    .fix("export with normals"),
                ),
                _ => {}
            },
            AssetKind::Sound if !opts.cheap => {
                if let Some(f) = read_wav(&e.path)
                    && f.clipped >= 4
                {
                    out.push(
                        Diagnostic::warning(
                            codes::SOUND_CLIPS,
                            format!("{} samples at full scale", f.clipped),
                        )
                        .file(e.rel.as_str())
                        .fix("lower the gain and export again"),
                    );
                }
            }
            _ => {}
        }
    }
    out.sort_by(|a, b| (a.code, &a.file).cmp(&(b.code, &b.file)));
    (out, scan.capped)
}

/// The checks `project_validate` runs: file facts only (no model or sound decoding), and none
/// of the provenance and unused checks, which are the art's housekeeping, not validity.
pub(crate) fn cheap_findings(agent: &Agent) -> Vec<Diagnostic> {
    let (all, _) = findings(
        agent,
        &Opts {
            max_texture: DEFAULT_MAX_TEXTURE,
            cheap: true,
        },
    );
    all.into_iter()
        .filter(|d| {
            matches!(
                d.code,
                codes::TEXTURE_LARGE | codes::TEXTURE_BLOCK | codes::BAD_IMPORT
            )
        })
        .collect()
}

// -------------------------------------------------------------------------------- ops

#[derive(Deserialize, JsonSchema, Default)]
#[serde(deny_unknown_fields)]
pub struct ListInput {
    /// Only this kind: texture, model, sound or font.
    #[serde(default)]
    pub kind: Option<AssetKind>,
    /// Only files nothing refers to.
    #[serde(default)]
    pub unused: bool,
    /// Only assets whose current version has this verdict (`none`: no verdict, or one given
    /// on an older version). Verdicts: `asset_verdict`, `sproutyard view`.
    #[serde(default)]
    pub verdict: Option<VerdictFilter>,
    /// Where the page starts (`next_offset` of the page before).
    #[serde(default)]
    pub offset: usize,
    /// Rows per page.
    pub limit: Option<usize>,
}

/// Which verdict `asset_list` keeps (package AST-16, decision 0628).
#[derive(Clone, Copy, PartialEq, Eq, Debug, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum VerdictFilter {
    Approved,
    Rejected,
    NeedsWork,
    None,
}

impl VerdictFilter {
    fn keeps(self, v: Option<Verdict>) -> bool {
        match self {
            Self::Approved => v == Some(Verdict::Approved),
            Self::Rejected => v == Some(Verdict::Rejected),
            Self::NeedsWork => v == Some(Verdict::NeedsWork),
            Self::None => v.is_none(),
        }
    }
}

/// The verdict that counts for the file now (a stale one does not).
fn verdict_of(e: &Entry) -> Option<Verdict> {
    crate::asset_verdict::current(&e.path)
        .filter(|r| !r.stale)
        .map(|r| r.verdict)
}

#[derive(Serialize, JsonSchema, Clone)]
pub struct Row {
    pub path: String,
    pub kind: AssetKind,
    pub bytes: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub size: Option<String>,
    pub uses: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub verdict: Option<Verdict>,
}

#[derive(Serialize, JsonSchema)]
pub struct ListOutput {
    pub total: usize,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub kinds: BTreeMap<String, usize>,
    pub assets: Vec<Row>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub next_offset: Option<usize>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub capped: bool,
}

fn size_of(e: &Entry) -> Option<String> {
    match e.kind {
        AssetKind::Texture => engine_assets::inspect::image_size(&e.path).map(|(w, h)| format!("{w}x{h}")),
        AssetKind::Model => engine_assets::inspect::inspect_model(&e.path)
            .ok()
            .map(|s| format!("{} tris", s.triangles)),
        _ => None,
    }
}

fn list(agent: &mut Agent, input: ListInput) -> Result<ListOutput, Errors> {
    let scan = scan(agent);
    let idx = index(&scan);
    let mut kinds = BTreeMap::new();
    for e in &scan.entries {
        *kinds.entry(e.kind.name().to_string()).or_insert(0) += 1;
    }
    let picked: Vec<&Entry> = scan
        .entries
        .iter()
        .filter(|e| input.kind.is_none_or(|k| k == e.kind))
        .filter(|e| !input.unused || !idx.users.contains_key(&e.rel))
        .filter(|e| input.verdict.is_none_or(|f| f.keeps(verdict_of(e))))
        .collect();
    // The page is measured by the cheap part of a row; the size (which may open a model) is
    // read only for the rows kept.
    let cheap: Vec<Row> = picked
        .iter()
        .map(|e| Row {
            path: e.rel.clone(),
            kind: e.kind,
            bytes: e.bytes,
            size: None,
            uses: idx.users.get(&e.rel).map_or(0, Vec::len),
            verdict: None,
        })
        .collect();
    let (mut page, next_offset) = crate::page(&cheap, input.offset, input.limit);
    for (row, e) in page.iter_mut().zip(picked.iter().skip(input.offset)) {
        row.size = size_of(e);
        row.verdict = verdict_of(e);
    }
    Ok(ListOutput {
        total: cheap.len(),
        kinds: if input.offset == 0 { kinds } else { BTreeMap::new() },
        assets: page,
        next_offset,
        capped: scan.capped,
    })
}

/// Input of `asset_material_map`.
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct MaterialMapInput {
    /// The model (glTF or STEP, a piece after `#` allowed), relative to the project.
    pub model: String,
    /// The `.materials.json` map, relative to the project.
    pub map: String,
}

/// One material name a map covers.
#[derive(Serialize, JsonSchema)]
pub struct CoveredName {
    pub name: String,
    pub entry: String,
}

#[derive(Serialize, JsonSchema)]
pub struct MaterialMapOutput {
    /// Names with an entry, in the model's material order.
    pub covered: Vec<CoveredName>,
    /// Names the map lacks: they draw in their own colour (`""` for an unnamed material).
    pub fallback: Vec<String>,
    /// Entries no material of this model uses.
    pub unused: Vec<String>,
    /// Parts without the map, and with it.
    pub parts: [usize; 2],
}

fn material_map(agent: &mut Agent, input: MaterialMapInput) -> Result<MaterialMapOutput, Errors> {
    use engine_assets::material_map::{self as mm, MaterialMap};
    agent.resolve(&input.model)?;
    agent.resolve(&input.map)?;
    let root = agent.root().to_path_buf();
    let map = MaterialMap::load(&input.map, &root).map_err(|e| {
        let mut d = Diagnostic::error(e.code, e.to_string()).file(&e.file);
        if let Some(entry) = &e.entry {
            d = d.fix(format!(
                "fix `{entry}` in the map (docs/ai/CAD.md, Material maps)"
            ));
        }
        Errors::from(d)
    })?;
    let model = engine_assets::load_model(&input.model, &root).map_err(|m| {
        Errors::from(
            Diagnostic::error(crate::codes::NOT_FOUND, m)
                .file(&input.model)
                .fix("`asset_list` shows the project's models"),
        )
    })?;
    let c = mm::coverage(&model, &map);
    let before = model.parts.len();
    let after = mm::apply(model, &map).parts.len();
    Ok(MaterialMapOutput {
        covered: c
            .covered
            .into_iter()
            .map(|(name, entry)| CoveredName { name, entry })
            .collect(),
        fallback: c.fallback,
        unused: c.unused,
        parts: [before, after],
    })
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct InfoInput {
    /// The asset's path relative to the project.
    pub path: String,
}

#[derive(Serialize, JsonSchema)]
pub struct InfoOutput {
    pub path: String,
    pub kind: AssetKind,
    pub bytes: u64,
    /// Facts by kind: width and height, or meshes, triangles, materials, images, skins, clips,
    pub facts: BTreeMap<String, u64>,
    pub used_by: Vec<String>,
    pub uses: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub import: Option<Value>,
    pub provenance: bool,
    #[schemars(with = "Vec<Value>")]
    pub findings: Errors,
}

fn info(agent: &mut Agent, input: InfoInput) -> Result<InfoOutput, Errors> {
    let scan = scan(agent);
    let want = input.path.replace('\\', "/");
    let Some(e) = scan.entries.iter().find(|e| e.rel == want) else {
        return Err(Diagnostic::error(
            crate::codes::NOT_FOUND,
            format!("no asset `{}` in the project", input.path),
        )
        .fix("`asset_list` shows the paths")
        .into());
    };
    let idx = index(&scan);
    let mut facts = BTreeMap::new();
    match e.kind {
        AssetKind::Texture => {
            if let Some((w, h)) = engine_assets::inspect::image_size(&e.path) {
                facts.insert("width".to_string(), u64::from(w));
                facts.insert("height".to_string(), u64::from(h));
            }
        }
        AssetKind::Model => {
            if let Ok(s) = engine_assets::inspect::inspect_model(&e.path) {
                for (k, v) in [
                    ("meshes", u64::from(s.meshes)),
                    ("triangles", s.triangles),
                    ("without_normals", u64::from(s.without_normals)),
                    ("materials", u64::from(s.materials)),
                    ("images", u64::from(s.images)),
                    ("skins", u64::from(s.skins)),
                    ("clips", u64::from(s.clips)),
                ] {
                    facts.insert(k.to_string(), v);
                }
            }
        }
        AssetKind::Sound => {
            if let Some(f) = read_wav(&e.path) {
                facts.insert("channels".to_string(), u64::from(f.channels));
                facts.insert("rate".to_string(), u64::from(f.rate));
                facts.insert("frames".to_string(), f.frames);
                facts.insert("clipped".to_string(), f.clipped);
            }
        }
        AssetKind::Font => {}
    }
    let users = idx.users.get(&e.rel).cloned().unwrap_or_default();
    let settings = import_settings::load_for(&e.path);
    let import = match &settings {
        Ok(s) if !s.is_default() => serde_json::to_value(s).ok(),
        _ => None,
    };
    let (all, _) = findings(
        agent,
        &Opts {
            max_texture: DEFAULT_MAX_TEXTURE,
            cheap: false,
        },
    );
    Ok(InfoOutput {
        path: e.rel.clone(),
        kind: e.kind,
        bytes: e.bytes,
        facts,
        uses: users.len(),
        used_by: users.into_iter().take(USERS).collect(),
        import,
        provenance: has_provenance(&scan, e),
        findings: Errors(
            all.into_iter()
                .filter(|d| d.file.as_deref() == Some(e.rel.as_str()))
                .collect(),
        ),
    })
}

#[derive(Deserialize, JsonSchema, Default)]
#[serde(deny_unknown_fields)]
pub struct CheckInput {
    /// Longest side a texture may have, in pixels (default 2048).
    #[serde(default)]
    pub max_texture: Option<u32>,
    /// Only findings with this code, e.g. `asset.unused`.
    #[serde(default)]
    pub code: Option<String>,
    /// Where the page of findings starts.
    #[serde(default)]
    pub offset: usize,
    /// Findings per page.
    pub limit: Option<usize>,
}

#[derive(Serialize, JsonSchema)]
pub struct CheckOutput {
    pub ok: bool,
    pub total: usize,
    pub by_code: BTreeMap<String, usize>,
    #[schemars(with = "Vec<Value>")]
    pub findings: Errors,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub next_offset: Option<usize>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub capped: bool,
}

fn check(agent: &mut Agent, input: CheckInput) -> Result<CheckOutput, Errors> {
    let (all, capped) = findings(
        agent,
        &Opts {
            max_texture: input.max_texture.unwrap_or(DEFAULT_MAX_TEXTURE),
            cheap: false,
        },
    );
    let mut by_code = BTreeMap::new();
    for d in &all {
        *by_code.entry(d.code.to_string()).or_insert(0) += 1;
    }
    let picked: Vec<Diagnostic> = all
        .into_iter()
        .filter(|d| input.code.as_deref().is_none_or(|c| c == d.code))
        .collect();
    let (page, next_offset) = crate::page(&picked, input.offset, input.limit);
    Ok(CheckOutput {
        ok: by_code.is_empty(),
        total: picked.len(),
        by_code,
        findings: Errors(page),
        next_offset,
        capped,
    })
}
