//! A game mesh as a binary glTF file (`.glb`), for `mesh_sweep` with a file name: one mesh,
//! one node, positions, normals, texture coordinates and 32-bit indices, no material.
//!
//! Ownership: [`write`] borrows the mesh and returns a new byte buffer the caller owns.

use engine_core::mesh::GameMesh;
use serde_json::json;

fn push_f32s(bin: &mut Vec<u8>, values: impl Iterator<Item = f32>) {
    for v in values {
        bin.extend_from_slice(&v.to_le_bytes());
    }
}

fn pad(bytes: &mut Vec<u8>, with: u8) {
    while !bytes.len().is_multiple_of(4) {
        bytes.push(with);
    }
}

/// The mesh as `.glb` bytes.
pub fn write(mesh: &GameMesh) -> Vec<u8> {
    let n = mesh.positions.len();
    let mut bin = Vec::with_capacity(n * 32 + mesh.indices.len() * 4);
    let (mut min, mut max) = ([f32::MAX; 3], [f32::MIN; 3]);
    for p in &mesh.positions {
        for k in 0..3 {
            min[k] = min[k].min(p[k]);
            max[k] = max[k].max(p[k]);
        }
    }
    if n == 0 {
        (min, max) = ([0.0; 3], [0.0; 3]);
    }
    push_f32s(&mut bin, mesh.positions.iter().flatten().copied());
    let normals = bin.len();
    push_f32s(&mut bin, mesh.normals.iter().flatten().copied());
    let uvs = bin.len();
    push_f32s(&mut bin, mesh.uvs.iter().flatten().copied());
    let indices = bin.len();
    for i in &mesh.indices {
        bin.extend_from_slice(&i.to_le_bytes());
    }
    let end = bin.len();
    let has_normals = mesh.normals.len() == n;
    let has_uvs = mesh.uvs.len() == n;
    let mut attributes = json!({ "POSITION": 0 });
    if has_normals {
        attributes["NORMAL"] = json!(1);
    }
    if has_uvs {
        attributes["TEXCOORD_0"] = json!(2);
    }
    let doc = json!({
        "asset": { "version": "2.0", "generator": "sproutyard mesh_sweep" },
        "scene": 0,
        "scenes": [{ "nodes": [0] }],
        "nodes": [{ "mesh": 0 }],
        "meshes": [{ "primitives": [{ "attributes": attributes, "indices": 3, "mode": 4 }] }],
        "buffers": [{ "byteLength": end }],
        "bufferViews": [
            { "buffer": 0, "byteOffset": 0, "byteLength": normals, "target": 34962 },
            { "buffer": 0, "byteOffset": normals, "byteLength": uvs - normals, "target": 34962 },
            { "buffer": 0, "byteOffset": uvs, "byteLength": indices - uvs, "target": 34962 },
            { "buffer": 0, "byteOffset": indices, "byteLength": end - indices, "target": 34963 },
        ],
        "accessors": [
            { "bufferView": 0, "componentType": 5126, "count": n, "type": "VEC3", "min": min, "max": max },
            { "bufferView": 1, "componentType": 5126, "count": if has_normals { n } else { 0 }, "type": "VEC3" },
            { "bufferView": 2, "componentType": 5126, "count": if has_uvs { n } else { 0 }, "type": "VEC2" },
            { "bufferView": 3, "componentType": 5125, "count": mesh.indices.len(), "type": "SCALAR" },
        ],
    });
    // A `Value` of plain fields always serialises.
    let mut text = serde_json::to_vec(&doc).unwrap_or_default();
    pad(&mut text, b' ');
    pad(&mut bin, 0);
    let total = 12 + 8 + text.len() + 8 + bin.len();
    let mut out = Vec::with_capacity(total);
    out.extend_from_slice(b"glTF");
    out.extend_from_slice(&2u32.to_le_bytes());
    out.extend_from_slice(&(total as u32).to_le_bytes());
    out.extend_from_slice(&(text.len() as u32).to_le_bytes());
    out.extend_from_slice(b"JSON");
    out.extend_from_slice(&text);
    out.extend_from_slice(&(bin.len() as u32).to_le_bytes());
    out.extend_from_slice(b"BIN\0");
    out.extend_from_slice(&bin);
    out
}
