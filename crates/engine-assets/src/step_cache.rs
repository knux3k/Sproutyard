//! STEP models converted once (decision 0793, roadmap AST-18).
//!
//! Reading a STEP file takes seconds for a building, so its result is kept as a blob: the
//! model's meshes (positions, normals, texture coordinates, triangles), frames, materials, rig nodes and notes in little-endian bytes. The blob's
//! key is the SHA-256 of [`VERSION`], the engine version, the file's bytes and its import
//! settings sidecar, so changing any of them makes a new blob and nothing goes stale.
//!
//! [`load`] looks in three places, in order: a mounted pack (the blob is prepared entry
//! `step/<key>`, made at build time by [`prepare`]), the disk cache folder ([`cache_dir`]),
//! and last the STEP reader, whose result is written to the disk cache. The reader is the
//! `step` feature: a packaged game is built without it, so a blob missing from its pack is an
//! error that says so instead of a slow read.
//!
//! The model a blob gives is the model the reader gives, value for value: it holds only what
//! the reader fills in, and every float is stored as its bits.
//!
//! Ownership: [`load`] owns the file's bytes while it hashes them and drops them before the
//! reader runs (the reader reads them again: the bytes of a 60 MB file are not kept twice).
//! [`to_bytes`] borrows the model; [`from_bytes`] borrows the blob and returns an owned model.

use crate::rig::{Rig, RigNode};
use crate::{MaterialData, MeshData, ModelData, Part};
use glam::Mat4;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

/// What a pack names a prepared STEP model (`step/<key>`).
pub const PREPARED: &str = "step";
/// The blob layout and the reader's output. Bump it when either changes: the pinned blob test
/// in this module fails when the reader's output does.
pub const VERSION: u32 = 4;
const MAGIC: &[u8; 4] = b"SYCM";
/// Default size limit of the model cache folder.
pub const CACHE_LIMIT: u64 = 1 << 30;
/// Extension of cache files.
const EXT: &str = "sycm";

/// STEP reads since the process started: a load that a blob answered does not count.
static READS: AtomicUsize = AtomicUsize::new(0);

/// How many STEP files were read (converted) since the process started.
pub fn reads() -> usize {
    READS.load(Ordering::Relaxed)
}

/// Whether `path` names a STEP file by its extension.
pub fn is_step(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("step") || e.eq_ignore_ascii_case("stp"))
}

/// The model cache folder: `SPROUTYARD_MODEL_CACHE` if set (`off` turns it off), else
/// `sproutyard/models` in the user's cache folder.
pub fn cache_dir() -> Option<PathBuf> {
    crate::disk_cache::user_dir("SPROUTYARD_MODEL_CACHE", "models")
}

/// Whether this build holds the STEP reader.
pub const READER: bool = cfg!(feature = "step");

/// Loads a STEP file as a model: from a pack's blob, the disk cache, or the reader.
pub fn load(path: &Path) -> Result<ModelData, String> {
    load_in(path, cache_dir().as_deref(), READER)
}

/// [`load`] with the cache folder `dir` (none: no disk cache) and, with `reader` false, as a
/// build without the reader behaves.
pub fn load_in(path: &Path, dir: Option<&Path>, reader: bool) -> Result<ModelData, String> {
    load_keyed(path, &key(path)?, dir, reader)
}

fn load_keyed(path: &Path, key: &str, dir: Option<&Path>, reader: bool) -> Result<ModelData, String> {
    if let Some(m) = engine_host::files::prepared(PREPARED, key).and_then(|b| from_bytes(&b)) {
        return Ok(m);
    }
    let file = dir.map(|d| d.join(format!("{key}.{EXT}")));
    if let Some(m) = file
        .as_deref()
        .and_then(crate::disk_cache::read)
        .and_then(|b| from_bytes(&b))
    {
        return Ok(m);
    }
    if !reader {
        return Err(format!(
            "cannot load STEP {}: its converted model is not in the game's pack, and this build has no STEP reader (engine feature `step`); package the game again so the pack holds it",
            path.display()
        ));
    }
    let model = convert(path)?;
    if let (Some(dir), Some(file)) = (dir, file.as_deref())
        && crate::disk_cache::write(dir, file, &to_bytes(&model)).is_ok()
    {
        crate::disk_cache::evict(dir, EXT, CACHE_LIMIT);
    }
    Ok(model)
}

/// The prepared form of the STEP file `path` for a pack: its key and blob.
pub fn prepare(path: &Path) -> Result<(String, Vec<u8>), String> {
    let key = key(path)?;
    let model = load_keyed(path, &key, cache_dir().as_deref(), READER)?;
    Ok((key, to_bytes(&model)))
}

#[cfg(feature = "step")]
fn convert(path: &Path) -> Result<ModelData, String> {
    READS.fetch_add(1, Ordering::Relaxed);
    crate::step_file::load(path)
}

#[cfg(not(feature = "step"))]
fn convert(path: &Path) -> Result<ModelData, String> {
    Err(format!(
        "cannot load STEP {}: this build has no STEP reader (engine feature `step`)",
        path.display()
    ))
}

/// The blob key of `path`: the hash of the format, the engine version, the file and its
/// sidecar (empty when it has none).
fn key(path: &Path) -> Result<String, String> {
    let bytes =
        engine_host::files::read(path).map_err(|e| format!("cannot load STEP {}: {e}", path.display()))?;
    let side = crate::import_settings::sidecar_path(path);
    let settings = if engine_host::files::exists(&side) {
        engine_host::files::read(&side).map_err(|e| format!("cannot read {}: {e}", side.display()))?
    } else {
        Vec::new()
    };
    Ok(engine_host::pack::key(&[
        &VERSION.to_le_bytes(),
        env!("CARGO_PKG_VERSION").as_bytes(),
        &bytes,
        &settings,
    ]))
}

/// Sentinel for "no index" in a blob.
const NONE: u32 = u32::MAX;

/// The blob of `m`: magic, version, then materials, parts, rig nodes and notes, each a count
/// and its items. Floats are stored as their bits, so a blob is the same on every machine
/// that made the same model.
pub fn to_bytes(m: &ModelData) -> Vec<u8> {
    let verts: usize = m.parts.iter().map(|p| p.mesh.positions.len()).sum();
    let mut out = Vec::with_capacity(64 + verts * 32);
    out.extend_from_slice(MAGIC);
    put_u32(&mut out, VERSION);
    put_len(&mut out, m.materials.len());
    for mat in &m.materials {
        put_f32s(&mut out, &mat.base_color);
        put_f32s(&mut out, &[mat.metallic, mat.roughness]);
        put_u32(&mut out, u32::from(mat.vertex_data));
        put_str(&mut out, &mat.name);
    }
    put_len(&mut out, m.parts.len());
    for p in &m.parts {
        put_len(&mut out, p.material);
        put_u32(&mut out, p.node.map_or(NONE, |n| n as u32));
        put_f32s(&mut out, &p.transform.to_cols_array());
        put_mesh(&mut out, &p.mesh);
        put_len(&mut out, p.mesh.levels.len());
        for l in &p.mesh.levels {
            put_mesh(&mut out, l);
        }
    }
    put_len(&mut out, m.rig.nodes.len());
    for n in &m.rig.nodes {
        put_str(&mut out, &n.name);
        put_u32(&mut out, n.parent.map_or(NONE, |p| p as u32));
        put_f32s(&mut out, &n.translation);
        put_f32s(&mut out, &n.rotation);
        put_f32s(&mut out, &n.scale);
    }
    put_len(&mut out, m.notes.len());
    for n in &m.notes {
        put_str(&mut out, n);
    }
    out
}

/// Positions, normals, texture coordinates, colours and indices, each a count and its items.
fn put_mesh(out: &mut Vec<u8>, mesh: &MeshData) {
    put_len(out, mesh.positions.len());
    put_f32s(out, mesh.positions.as_flattened());
    put_len(out, mesh.normals.len());
    put_f32s(out, mesh.normals.as_flattened());
    put_len(out, mesh.uvs.len());
    put_f32s(out, mesh.uvs.as_flattened());
    put_len(out, mesh.colors.len());
    put_f32s(out, mesh.colors.as_flattened());
    put_len(out, mesh.indices.len());
    for i in &mesh.indices {
        put_u32(out, *i);
    }
}

/// Most levels a part's mesh may hold in a blob: the reader's own limit, written out because a
/// game built without the reader (feature `step`) still loads blobs.
const MAX_LEVELS: usize = 4;
#[cfg(feature = "step")]
const _: () = assert!(MAX_LEVELS == engine_step::MAX_LEVELS);

/// What [`put_mesh`] wrote, or `None` when it is cut short or does not hold together.
fn get_mesh(r: &mut Cursor) -> Option<MeshData> {
    let n = r.count(12)?;
    let positions = (0..n).map(|_| r.f32s::<3>()).collect::<Option<Vec<_>>>()?;
    let n = r.count(12)?;
    let normals = (0..n).map(|_| r.f32s::<3>()).collect::<Option<Vec<_>>>()?;
    let n = r.count(8)?;
    let uvs = (0..n).map(|_| r.f32s::<2>()).collect::<Option<Vec<_>>>()?;
    let n = r.count(16)?;
    let colors = (0..n).map(|_| r.f32s::<4>()).collect::<Option<Vec<_>>>()?;
    let n = r.count(4)?;
    let indices = (0..n).map(|_| r.u32()).collect::<Option<Vec<_>>>()?;
    // The renderer reads a normal and a coordinate for every position.
    if normals.len() != positions.len()
        || uvs.len() != positions.len()
        || !(colors.is_empty() || colors.len() == positions.len())
        || indices.iter().any(|&i| i as usize >= positions.len())
    {
        return None;
    }
    Some(MeshData {
        positions,
        normals,
        uvs,
        colors,
        indices,
        ..MeshData::default()
    })
}

/// The model of a blob, or `None` when it is not a whole blob of this [`VERSION`] with every
/// index in range (a damaged cache file is converted again, never trusted).
pub fn from_bytes(bytes: &[u8]) -> Option<ModelData> {
    let mut r = Cursor { rest: bytes };
    if r.take(4)? != MAGIC || r.u32()? != VERSION {
        return None;
    }
    let mut m = ModelData::default();
    // Each item takes at least 4 bytes, so a count larger than the bytes left is damage, and
    // no allocation is made from it.
    let count = r.count(32)?;
    for _ in 0..count {
        let c = r.f32s::<4>()?;
        let [metallic, roughness] = r.f32s::<2>()?;
        let vertex_data = match r.u32()? {
            0 => false,
            1 => true,
            _ => return None,
        };
        let name = r.string()?;
        m.materials.push(MaterialData {
            base_color: c,
            metallic,
            roughness,
            name,
            vertex_data,
            ..MaterialData::default()
        });
    }
    let count = r.count(108)?;
    let mut part_nodes = Vec::with_capacity(count);
    for _ in 0..count {
        let material = r.u32()? as usize;
        let node = r.u32()?;
        let transform = Mat4::from_cols_array(&r.f32s::<16>()?);
        let mut mesh = get_mesh(&mut r)?;
        // At most a handful of levels, each at least an empty mesh's 20 bytes.
        let n = r.count(20)?;
        mesh.levels = (0..n).map(|_| get_mesh(&mut r)).collect::<Option<Vec<_>>>()?;
        if material >= m.materials.len() || mesh.levels.len() > MAX_LEVELS {
            return None;
        }
        part_nodes.push(node);
        m.parts.push(Part {
            mesh,
            material,
            transform,
            node: (node != NONE).then_some(node as usize),
            skin: None,
        });
    }
    let count = r.count(48)?;
    let mut rig = Rig::default();
    for _ in 0..count {
        let name = r.string()?;
        let parent = r.u32()?;
        let translation = r.f32s::<3>()?;
        let rotation = r.f32s::<4>()?;
        let scale = r.f32s::<3>()?;
        // Parents come first, so a parent's index is below its child's.
        if parent != NONE && parent as usize >= rig.nodes.len() {
            return None;
        }
        rig.nodes.push(RigNode {
            name,
            parent: (parent != NONE).then_some(parent as usize),
            translation,
            rotation,
            scale,
        });
    }
    if part_nodes
        .iter()
        .any(|&n| n != NONE && n as usize >= rig.nodes.len())
    {
        return None;
    }
    m.rig = rig;
    let count = r.count(4)?;
    for _ in 0..count {
        m.notes.push(r.string()?);
    }
    r.rest.is_empty().then_some(m)
}

fn put_u32(out: &mut Vec<u8>, v: u32) {
    out.extend_from_slice(&v.to_le_bytes());
}

/// A count or an index; a model's counts are far below 2^32 (the reader stops at its
/// triangle limit), so the cast keeps every value.
fn put_len(out: &mut Vec<u8>, v: usize) {
    put_u32(out, v as u32);
}

fn put_f32s(out: &mut Vec<u8>, v: &[f32]) {
    for f in v {
        out.extend_from_slice(&f.to_bits().to_le_bytes());
    }
}

fn put_str(out: &mut Vec<u8>, s: &str) {
    put_len(out, s.len());
    out.extend_from_slice(s.as_bytes());
}

/// Reads a blob front to back; every read checks the bytes left, so a cut blob ends in
/// `None` rather than a panic.
struct Cursor<'a> {
    rest: &'a [u8],
}

impl<'a> Cursor<'a> {
    fn take(&mut self, n: usize) -> Option<&'a [u8]> {
        let (head, rest) = self.rest.split_at_checked(n)?;
        self.rest = rest;
        Some(head)
    }

    fn u32(&mut self) -> Option<u32> {
        Some(u32::from_le_bytes(self.take(4)?.try_into().ok()?))
    }

    fn f32s<const N: usize>(&mut self) -> Option<[f32; N]> {
        let mut out = [0.0; N];
        for v in &mut out {
            *v = f32::from_bits(self.u32()?);
        }
        Some(out)
    }

    /// A count of items of at least `size` bytes each, refused when they cannot fit in what
    /// is left.
    fn count(&mut self, size: usize) -> Option<usize> {
        let n = self.u32()? as usize;
        (n.checked_mul(size)? <= self.rest.len()).then_some(n)
    }

    fn string(&mut self) -> Option<String> {
        let n = self.count(1)?;
        String::from_utf8(self.take(n)?.to_vec()).ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture(name: &str) -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../engine-step/tests/fixtures")
            .join(name)
    }

    fn sha(bytes: &[u8]) -> String {
        engine_host::pack::key(&[bytes])
    }

    /// The blob of a fixture is the same bytes on every machine (the Linux and Windows test
    /// jobs both run this). A change of the reader's output fails here: bump [`VERSION`] and
    /// pin the new hash.
    #[test]
    fn a_blob_is_the_same_on_every_machine() {
        let m = load_in(&fixture("shed.step"), None, true).unwrap();
        let blob = to_bytes(&m);
        assert_eq!(
            sha(&blob),
            "3e8e96b42f4eb63ed3b23d9e30c9e4717e719de2f0bb8a00e2804a2794f0f889",
            "{} bytes",
            blob.len()
        );
    }

    #[test]
    fn a_blob_gives_back_the_model_it_was_made_from() {
        let m = load_in(&fixture("small.step"), None, true).unwrap();
        let blob = to_bytes(&m);
        let back = from_bytes(&blob).unwrap();
        assert_eq!(to_bytes(&back), blob);
        assert_eq!(back.parts.len(), m.parts.len());
        assert_eq!(back.rig.nodes.len(), m.rig.nodes.len());
    }

    #[test]
    fn a_damaged_blob_is_refused() {
        let m = load_in(&fixture("small.step"), None, true).unwrap();
        let blob = to_bytes(&m);
        let step = (blob.len() / 200).max(1);
        for cut in (0..blob.len()).step_by(step) {
            assert!(from_bytes(&blob[..cut]).is_none(), "cut at {cut}");
        }
        let mut long = blob.clone();
        long.push(0);
        assert!(from_bytes(&long).is_none(), "a byte too many");
        // A count far beyond the bytes left: refused before anything is allocated.
        let mut huge = blob.clone();
        huge[8..12].copy_from_slice(&u32::MAX.to_le_bytes());
        assert!(from_bytes(&huge).is_none());
        // An index out of range.
        let mut bad = blob;
        // Past the materials (24 bytes of numbers and a name each) to the first part's index.
        let at = 12 + m.materials.iter().map(|x| 32 + x.name.len()).sum::<usize>() + 4;
        bad[at..at + 4].copy_from_slice(&(m.materials.len() as u32).to_le_bytes());
        assert!(from_bytes(&bad).is_none());
    }

    #[test]
    fn a_second_load_reads_the_cache_and_an_edit_converts_again() {
        let tmp = engine_host::temp_dir("step-cache-test").unwrap();
        let cache = tmp.path().join("cache");
        let file = tmp.path().join("model.step");
        std::fs::copy(fixture("small.step"), &file).unwrap();
        let first = load_in(&file, Some(&cache), true).unwrap();
        // Without the reader, only the cache can answer.
        let again = load_in(&file, Some(&cache), false).unwrap();
        assert_eq!(to_bytes(&again), to_bytes(&first));
        // An edited file or sidecar has a new key: the old blob does not answer it.
        std::fs::write(crate::import_settings::sidecar_path(&file), r#"{ "scale": 2.0 }"#).unwrap();
        let e = load_in(&file, Some(&cache), false).err().unwrap();
        assert!(e.contains("no STEP reader"), "{e}");
        let scaled = load_in(&file, Some(&cache), true).unwrap();
        assert_ne!(to_bytes(&scaled), to_bytes(&first));
        // A damaged cache file is converted again, not trusted.
        for f in std::fs::read_dir(&cache).unwrap().flatten() {
            std::fs::write(f.path(), b"SYCM").unwrap();
        }
        assert!(load_in(&file, Some(&cache), false).is_err());
        assert_eq!(
            to_bytes(&load_in(&file, Some(&cache), true).unwrap()),
            to_bytes(&scaled)
        );
    }

    /// A packaged game: the pack holds the STEP file and its blob, and the build without the
    /// reader loads the model from the blob.
    #[test]
    fn a_pack_needs_no_reader() {
        let tmp = engine_host::temp_dir("step-pack-test").unwrap();
        let base = tmp.path().join("game");
        std::fs::create_dir_all(&base).unwrap();
        let path = fixture("shed.step");
        let (key, blob) = prepare(&path).unwrap();
        let mut w = engine_host::pack::Writer::default();
        w.file("shed.step", std::fs::read(&path).unwrap()).unwrap();
        w.prepared(PREPARED, &key, blob).unwrap();
        engine_host::files::mount_memory(&base, "test", w.to_bytes(true)).unwrap();
        let found = engine_host::files::prepared_found();
        let m = load_in(&base.join("shed.step"), None, false);
        engine_host::files::unmount(&base);
        let m = m.unwrap();
        assert_eq!(m.parts.len(), 12);
        assert!(engine_host::files::prepared_found() > found);
    }
}
