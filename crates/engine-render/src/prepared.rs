//! Model data prepared at build time (decision 0559, roadmap package AST-12).
//!
//! Decoding a model for drawing does three slow things the result of which only depends on
//! the file: it reorders each part's triangles for the vertex cache and builds its reduced
//! levels of detail (decision 0080), it builds every texture's mipmap chain (decision 0280),
//! and it encodes textures as GPU blocks (BC7, decision 0283; ASTC or ETC2 for phones, 0593). A packed game's build step runs the
//! same functions once ([`prepare_model`]) and stores what they made in the pack, keyed by a
//! hash of their input; the loader then looks each result up before making it. So a prepared
//! model is drawn from exactly the same data as an unprepared one, and a pack built from
//! older files simply misses and falls back.
//!
//! Keys hash the raw bytes of index and position arrays in this machine's byte order; packs
//! are built and played on little-endian machines (every target is).

use crate::assets::{self, ModelData, compress::Codec};

/// What a pack names prepared mesh data (`mesh/<key>`).
pub const MESH: &str = "mesh";
/// Changes when the vertex-cache order or the reduced levels would come out differently.
const MESH_VERSION: u32 = 1;

/// One result for a pack: stored as the prepared entry `<what>/<key>`.
#[derive(Debug, Clone, PartialEq)]
pub struct Prepared {
    pub what: &'static str,
    pub key: String,
    pub bytes: Vec<u8>,
}

fn mesh_key(indices: &[u32], positions: &[[f32; 3]]) -> String {
    engine_host::pack::key(&[
        &MESH_VERSION.to_le_bytes(),
        bytemuck::cast_slice(indices),
        bytemuck::cast_slice(positions),
    ])
}

/// Orders `indices` for the vertex cache and, when `lod`, returns the reduced levels: from a
/// mounted pack when prepared, else made here. `lod` is false for skinned and morphed parts.
pub(crate) fn mesh(indices: &mut Vec<u32>, positions: &[[f32; 3]], lod: bool) -> Vec<Vec<u32>> {
    if engine_host::files::mounted()
        && let Some((ordered, levels)) = engine_host::files::prepared(MESH, &mesh_key(indices, positions))
            .and_then(|b| parse_mesh(&b, indices.len()))
    {
        *indices = ordered;
        return if lod { levels } else { Vec::new() };
    }
    crate::cull::cache_order(indices, positions.len());
    if lod {
        crate::cull::reduced_levels(indices, positions)
    } else {
        Vec::new()
    }
}

/// `u32` count and indices of the ordered list, then the level count and each level's count
/// and indices, all little-endian.
fn mesh_bytes(ordered: &[u32], levels: &[Vec<u32>]) -> Vec<u8> {
    let words = 2 + ordered.len() + levels.iter().map(|l| 1 + l.len()).sum::<usize>();
    let mut out = Vec::with_capacity(4 * words);
    out.extend_from_slice(&(ordered.len() as u32).to_le_bytes());
    ordered
        .iter()
        .for_each(|i| out.extend_from_slice(&i.to_le_bytes()));
    out.extend_from_slice(&(levels.len() as u32).to_le_bytes());
    for l in levels {
        out.extend_from_slice(&(l.len() as u32).to_le_bytes());
        l.iter().for_each(|i| out.extend_from_slice(&i.to_le_bytes()));
    }
    out
}

/// Reads [`mesh_bytes`]; `None` when the ordered list is not `count` long or the bytes end
/// early or run on.
fn parse_mesh(bytes: &[u8], count: usize) -> Option<(Vec<u32>, Vec<Vec<u32>>)> {
    let (words, tail) = bytes.as_chunks::<4>();
    if !tail.is_empty() {
        return None;
    }
    let mut at = 0;
    let ordered = take_list(words, &mut at)?;
    if ordered.len() != count {
        return None;
    }
    let n = u32::from_le_bytes(*words.get(at)?) as usize;
    at += 1;
    // Each level takes at least one word: a bound before anything is allocated.
    if n > words.len() - at {
        return None;
    }
    let mut levels = Vec::with_capacity(n);
    for _ in 0..n {
        levels.push(take_list(words, &mut at)?);
    }
    (at == words.len()).then_some((ordered, levels))
}

/// A count and that many words from `words[*at..]`, moving `at` past them.
fn take_list(words: &[[u8; 4]], at: &mut usize) -> Option<Vec<u32>> {
    let n = u32::from_le_bytes(*words.get(*at)?) as usize;
    let list = words.get(*at + 1..(*at + 1).checked_add(n)?)?;
    *at += 1 + n;
    Some(list.iter().map(|w| u32::from_le_bytes(*w)).collect())
}

/// Everything a pack can hold for drawing the model `asset` (a path relative to `base`, as
/// a scene names it): mesh order and levels per part, the mip chain of every texture, and
/// its BC7 blocks when the texture is a whole number of blocks. Runs on the CPU only.
pub fn prepare_model(asset: &str, base: &std::path::Path) -> Result<Vec<Prepared>, String> {
    prepare_model_for(asset, base, &[Codec::Bc7])
}

/// [`prepare_model`] with the block codecs of the package's GPUs (decision 0593): BC7 for
/// desktop targets, ASTC and ETC2 for phones. A codec this build cannot encode is skipped.
pub fn prepare_model_for(
    asset: &str,
    base: &std::path::Path,
    codecs: &[Codec],
) -> Result<Vec<Prepared>, String> {
    let model = assets::load_model(asset, base)?;
    let mut out = Vec::new();
    for p in &model.parts {
        let mut ordered = p.mesh.indices.clone(); // the model keeps its own order: the key is made from it
        let key = mesh_key(&p.mesh.indices, &p.mesh.positions);
        crate::cull::cache_order(&mut ordered, p.mesh.positions.len());
        let levels = if p.skin.is_none() && p.mesh.morph_targets.is_empty() {
            crate::cull::reduced_levels(&ordered, &p.mesh.positions)
        } else {
            Vec::new()
        };
        out.push(Prepared {
            what: MESH,
            key,
            bytes: mesh_bytes(&ordered, &levels),
        });
    }
    out.extend(prepare_textures(&model, codecs));
    Ok(out)
}

fn prepare_textures(model: &ModelData, codecs: &[Codec]) -> Vec<Prepared> {
    let mut out = Vec::new();
    for (img, kind) in model.images.iter().zip(crate::renderer::mip_kinds(model)) {
        let (key, bytes) = assets::mips::prepare(img, kind);
        out.push(Prepared {
            what: assets::mips::PREPARED,
            key,
            bytes,
        });
        let encodable: Vec<Codec> = codecs.iter().copied().filter(|c| c.can_encode()).collect();
        if encodable.is_empty() {
            continue;
        }
        let mips = assets::mips::chain(img, kind);
        for codec in encodable {
            if let Some((key, bytes)) = assets::compress::prepare(img, &mips, codec) {
                out.push(Prepared {
                    what: codec.prepared_name(),
                    key,
                    bytes,
                });
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What a pack prepared is what the loader would have made: same mesh order and levels,
    /// same mip chains, same BC7 blocks, and the loader takes them from the pack.
    #[test]
    fn prepared_results_equal_what_the_loader_makes() {
        let base = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples");
        let asset = "assets/material-ball.glb";
        let made = prepare_model(asset, &base).unwrap();
        let model = assets::load_model(asset, &base).unwrap();
        assert!(!model.images.is_empty(), "the test model has textures");
        let mut w = engine_host::pack::Writer::new();
        for p in &made {
            w.prepared(p.what, &p.key, p.bytes.clone()).unwrap();
        }
        let game = std::path::Path::new("/prepared-test-game");
        engine_host::files::mount_memory(game, "prepared-test", w.to_bytes(true)).unwrap();
        let found = engine_host::files::prepared_found();
        for p in &model.parts {
            let lod = p.skin.is_none() && p.mesh.morph_targets.is_empty();
            let mut fresh = p.mesh.indices.clone();
            crate::cull::cache_order(&mut fresh, p.mesh.positions.len());
            let levels = if lod {
                crate::cull::reduced_levels(&fresh, &p.mesh.positions)
            } else {
                Vec::new()
            };
            let mut from_pack = p.mesh.indices.clone();
            assert_eq!(mesh(&mut from_pack, &p.mesh.positions, lod), levels);
            assert_eq!(from_pack, fresh);
        }
        for (img, kind) in model.images.iter().zip(crate::renderer::mip_kinds(&model)) {
            let chain = assets::mips::chain(img, kind);
            assert_eq!(assets::mips::chain_prepared(img, kind), chain);
            #[cfg(all(feature = "compress", not(target_os = "android")))]
            {
                use assets::compress::{compress, compress_cached};
                assert_eq!(
                    compress_cached(img, &chain, Codec::Bc7, None, 0),
                    compress(img, &chain, Codec::Bc7)
                );
            }
        }
        let used = engine_host::files::prepared_found() - found;
        engine_host::files::unmount(game);
        assert!(
            used >= model.parts.len() + model.images.len(),
            "{used} results taken from the pack"
        );
    }

    #[test]
    fn mesh_bytes_read_back_and_refuse_the_wrong_length() {
        let levels = vec![vec![0, 1, 2], vec![]];
        let b = mesh_bytes(&[2, 1, 0, 3, 4, 5], &levels);
        assert_eq!(parse_mesh(&b, 6), Some((vec![2, 1, 0, 3, 4, 5], levels)));
        assert_eq!(parse_mesh(&b, 5), None);
        assert_eq!(parse_mesh(&b[..b.len() - 4], 6), None);
        let mut longer = b.clone();
        longer.extend_from_slice(&[0; 4]);
        assert_eq!(parse_mesh(&longer, 6), None);
        assert_eq!(parse_mesh(&[255; 8], 6), None);
    }
}
