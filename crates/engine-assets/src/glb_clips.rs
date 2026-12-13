//! Writing animation clips into a binary glTF file (decision 0459): the file's own nodes,
//! meshes, skins, materials and images are kept; clips of the same name, or every clip, are
//! replaced. Data no longer used (the old clips' keys) is dropped and the binary chunk
//! repacked, so writing the same clips again gives the same file, byte for byte.
//!
//! Ownership, for a C reader: [`write_clips`] borrows the input bytes and returns a new
//! owned byte vector; the JSON tree and binary chunk are rebuilt in owned buffers that live
//! only during the call.

use crate::rig::{Clip, Interpolation, Property};
use serde_json::{Value, json};
use std::collections::BTreeSet;

/// Extensions whose data never names an accessor or buffer view: a file using any other is
/// not repacked (old data is then kept, unused).
const SAFE_EXTENSIONS: [&str; 10] = [
    "KHR_materials_emissive_strength",
    "KHR_materials_unlit",
    "KHR_texture_transform",
    "KHR_materials_transmission",
    "KHR_materials_ior",
    "KHR_materials_specular",
    "KHR_materials_volume",
    "KHR_materials_clearcoat",
    "KHR_lights_punctual",
    "KHR_mesh_quantization",
];

/// Splits a GLB into its JSON and binary chunks.
pub fn split_glb(bytes: &[u8]) -> Result<(Value, Vec<u8>), String> {
    let word = |at: usize| -> Result<u32, String> {
        bytes
            .get(at..at + 4)
            .and_then(|b| <[u8; 4]>::try_from(b).ok())
            .map(u32::from_le_bytes)
            .ok_or_else(|| "the file ends inside its header".to_string())
    };
    if bytes.get(0..4) != Some(b"glTF") || word(4)? != 2 {
        return Err(
            "not a binary glTF 2.0 file (.glb); convert a .gltf with `gltf_pack` or Blender first".into(),
        );
    }
    let json_len = word(12)? as usize;
    if word(16)? != 0x4E4F_534A {
        return Err("the first chunk is not JSON".into());
    }
    let json_bytes = bytes
        .get(20..20 + json_len)
        .ok_or("the JSON chunk runs past the end")?;
    let doc: Value = serde_json::from_slice(json_bytes).map_err(|e| format!("bad JSON chunk: {e}"))?;
    let at = 20 + json_len;
    let bin = if at + 8 <= bytes.len() && word(at + 4)? == 0x004E_4942 {
        let n = word(at)? as usize;
        bytes
            .get(at + 8..at + 8 + n)
            .ok_or("the binary chunk runs past the end")?
            .to_vec()
    } else {
        Vec::new()
    };
    Ok((doc, bin))
}

/// Joins a JSON tree and a binary chunk into GLB bytes.
pub fn join_glb(doc: &Value, bin: &[u8]) -> Vec<u8> {
    let mut json_chunk = serde_json::to_vec(doc).unwrap_or_default();
    while !json_chunk.len().is_multiple_of(4) {
        json_chunk.push(b' ');
    }
    let mut bin = bin.to_vec();
    while !bin.len().is_multiple_of(4) {
        bin.push(0);
    }
    let total = 12 + 8 + json_chunk.len() + if bin.is_empty() { 0 } else { 8 + bin.len() };
    let mut out = Vec::with_capacity(total);
    out.extend_from_slice(b"glTF");
    out.extend_from_slice(&2u32.to_le_bytes());
    out.extend_from_slice(&(total as u32).to_le_bytes());
    out.extend_from_slice(&(json_chunk.len() as u32).to_le_bytes());
    out.extend_from_slice(b"JSON");
    out.extend_from_slice(&json_chunk);
    if !bin.is_empty() {
        out.extend_from_slice(&(bin.len() as u32).to_le_bytes());
        out.extend_from_slice(b"BIN\0");
        out.extend_from_slice(&bin);
    }
    out
}

/// The array `doc[key]`, made empty first when it is missing or not an array. `None` only
/// when `doc` is not an object, which `write_clips` refuses up front.
fn arr<'a>(doc: &'a mut Value, key: &str) -> Option<&'a mut Vec<Value>> {
    if !doc.get(key).is_some_and(Value::is_array) {
        doc.as_object_mut()?.insert(key.to_string(), json!([]));
    }
    doc.get_mut(key)?.as_array_mut()
}

fn index(v: &Value) -> Option<usize> {
    v.as_u64().map(|n| n as usize)
}

/// Writes `clips` (node numbers of this file) into GLB `bytes`. Clips of the file with the
/// same names are replaced; with `keep` false every clip of the file is.
pub fn write_clips(bytes: &[u8], clips: &[Clip], keep: bool) -> Result<Vec<u8>, String> {
    let (mut doc, mut bin) = split_glb(bytes)?;
    if !doc.is_object() {
        return Err("the JSON chunk is not an object".into());
    }
    if doc
        .get("buffers")
        .and_then(Value::as_array)
        .is_some_and(|b| b.first().is_some_and(|b0| b0.get("uri").is_some()))
    {
        return Err(
            "the file's first buffer is a separate file; write clips into a self-contained .glb".into(),
        );
    }
    let nodes = doc.get("nodes").and_then(Value::as_array).map_or(0, Vec::len);
    for c in clips {
        if let Some(ch) = c.channels.iter().find(|ch| ch.node >= nodes) {
            return Err(format!(
                "clip `{}` moves node {}, and the file has {nodes}",
                c.name, ch.node
            ));
        }
    }
    let names: BTreeSet<&str> = clips.iter().map(|c| c.name.as_str()).collect();
    if let Some(anims) = arr(&mut doc, "animations") {
        anims.retain(|a| keep && !names.contains(a.get("name").and_then(Value::as_str).unwrap_or("")));
    }
    for clip in clips {
        add_clip(&mut doc, &mut bin, clip);
    }
    if arr(&mut doc, "animations").is_none_or(|a| a.is_empty())
        && let Value::Object(o) = &mut doc
    {
        o.remove("animations");
    }
    let safe = doc
        .get("extensionsUsed")
        .and_then(Value::as_array)
        .is_none_or(|used| {
            used.iter()
                .all(|e| e.as_str().is_some_and(|e| SAFE_EXTENSIONS.contains(&e)))
        });
    if safe {
        bin = repack(&mut doc, &bin);
    }
    if let Some(b0) = doc
        .get_mut("buffers")
        .and_then(Value::as_array_mut)
        .and_then(|b| b.first_mut())
    {
        b0["byteLength"] = json!(bin.len());
    } else if !bin.is_empty()
        && let Some(buffers) = arr(&mut doc, "buffers")
    {
        buffers.push(json!({ "byteLength": bin.len() }));
    }
    Ok(join_glb(&doc, &bin))
}

/// Appends one float accessor (and its buffer view) and returns its index.
fn push_floats(doc: &mut Value, bin: &mut Vec<u8>, data: &[f32], kind: &str, minmax: bool) -> usize {
    while !bin.len().is_multiple_of(4) {
        bin.push(0);
    }
    let offset = bin.len();
    for v in data {
        bin.extend_from_slice(&v.to_le_bytes());
    }
    let width = match kind {
        "VEC4" => 4,
        "VEC3" => 3,
        _ => 1,
    };
    let Some(views) = arr(doc, "bufferViews") else {
        return 0;
    };
    views.push(json!({ "buffer": 0, "byteOffset": offset, "byteLength": data.len() * 4 }));
    let view = views.len() - 1;
    let mut acc = json!({
        "bufferView": view,
        "componentType": 5126,
        "count": data.len() / width,
        "type": kind,
    });
    if minmax {
        let lo = data.iter().copied().fold(f32::INFINITY, f32::min);
        let hi = data.iter().copied().fold(f32::NEG_INFINITY, f32::max);
        acc["min"] = json!([lo]);
        acc["max"] = json!([hi]);
    }
    let Some(accs) = arr(doc, "accessors") else {
        return 0;
    };
    accs.push(acc);
    accs.len() - 1
}

fn add_clip(doc: &mut Value, bin: &mut Vec<u8>, clip: &Clip) {
    let mut samplers = Vec::new();
    let mut channels = Vec::new();
    // Channels sharing key times share one time accessor.
    let mut times_seen: Vec<(Vec<u32>, usize)> = Vec::new();
    for ch in &clip.channels {
        let bits: Vec<u32> = ch.times.iter().map(|t| t.to_bits()).collect();
        let input = match times_seen.iter().find(|(b, _)| *b == bits) {
            Some((_, i)) => *i,
            None => {
                let i = push_floats(doc, bin, &ch.times, "SCALAR", true);
                times_seen.push((bits, i));
                i
            }
        };
        let (kind, path) = match ch.property {
            Property::Translation => ("VEC3", "translation"),
            Property::Rotation => ("VEC4", "rotation"),
            Property::Scale => ("VEC3", "scale"),
            Property::Weights => ("SCALAR", "weights"),
        };
        let output = push_floats(doc, bin, &ch.values, kind, false);
        let interpolation = match ch.interpolation {
            Interpolation::Step => "STEP",
            Interpolation::Linear => "LINEAR",
            Interpolation::CubicSpline => "CUBICSPLINE",
        };
        samplers.push(json!({ "input": input, "output": output, "interpolation": interpolation }));
        channels.push(json!({ "sampler": samplers.len() - 1, "target": { "node": ch.node, "path": path } }));
    }
    if let Some(anims) = arr(doc, "animations") {
        anims.push(json!({ "name": clip.name, "samplers": samplers, "channels": channels }));
    }
}

/// Every place that names an accessor, as (pointer to the number) visits.
fn accessor_refs(doc: &mut Value, mut f: impl FnMut(&mut Value)) {
    if let Some(meshes) = doc.get_mut("meshes").and_then(Value::as_array_mut) {
        for m in meshes {
            if let Some(prims) = m.get_mut("primitives").and_then(Value::as_array_mut) {
                for p in prims {
                    if let Some(attrs) = p.get_mut("attributes").and_then(Value::as_object_mut) {
                        attrs.values_mut().for_each(&mut f);
                    }
                    if let Some(i) = p.get_mut("indices") {
                        f(i);
                    }
                    if let Some(targets) = p.get_mut("targets").and_then(Value::as_array_mut) {
                        for t in targets {
                            if let Some(t) = t.as_object_mut() {
                                t.values_mut().for_each(&mut f);
                            }
                        }
                    }
                }
            }
        }
    }
    if let Some(skins) = doc.get_mut("skins").and_then(Value::as_array_mut) {
        for s in skins {
            if let Some(i) = s.get_mut("inverseBindMatrices") {
                f(i);
            }
        }
    }
    if let Some(anims) = doc.get_mut("animations").and_then(Value::as_array_mut) {
        for a in anims {
            if let Some(samplers) = a.get_mut("samplers").and_then(Value::as_array_mut) {
                for s in samplers {
                    for key in ["input", "output"] {
                        if let Some(i) = s.get_mut(key) {
                            f(i);
                        }
                    }
                }
            }
        }
    }
}

/// Every place that names a buffer view (accessors, their sparse parts, images).
fn view_refs(doc: &mut Value, mut f: impl FnMut(&mut Value)) {
    if let Some(accs) = doc.get_mut("accessors").and_then(Value::as_array_mut) {
        for a in accs {
            if let Some(v) = a.get_mut("bufferView") {
                f(v);
            }
            if let Some(sparse) = a.get_mut("sparse") {
                for key in ["indices", "values"] {
                    if let Some(v) = sparse.get_mut(key).and_then(|s| s.get_mut("bufferView")) {
                        f(v);
                    }
                }
            }
        }
    }
    if let Some(images) = doc.get_mut("images").and_then(Value::as_array_mut) {
        for i in images {
            if let Some(v) = i.get_mut("bufferView") {
                f(v);
            }
        }
    }
}

/// Drops accessors and buffer views nothing names, and repacks the binary chunk.
fn repack(doc: &mut Value, bin: &[u8]) -> Vec<u8> {
    let n_acc = doc.get("accessors").and_then(Value::as_array).map_or(0, Vec::len);
    let mut live_acc = vec![false; n_acc];
    accessor_refs(doc, |v| {
        if let Some(i) = index(v).filter(|&i| i < n_acc) {
            live_acc[i] = true;
        }
    });
    let acc_map = remap(&live_acc);
    if let Some(accs) = doc.get_mut("accessors").and_then(Value::as_array_mut) {
        let mut k = 0;
        accs.retain(|_| {
            k += 1;
            live_acc[k - 1]
        });
    }
    accessor_refs(doc, |v| {
        if let Some(Some(j)) = index(v).and_then(|i| acc_map.get(i).copied()) {
            *v = json!(j);
        }
    });
    let n_view = doc
        .get("bufferViews")
        .and_then(Value::as_array)
        .map_or(0, Vec::len);
    let mut live_view = vec![false; n_view];
    view_refs(doc, |v| {
        if let Some(i) = index(v).filter(|&i| i < n_view) {
            live_view[i] = true;
        }
    });
    let view_map = remap(&live_view);
    let mut out = Vec::with_capacity(bin.len());
    if let Some(views) = doc.get_mut("bufferViews").and_then(Value::as_array_mut) {
        let mut k = 0;
        views.retain(|_| {
            k += 1;
            live_view[k - 1]
        });
        for v in views.iter_mut() {
            if v.get("buffer").and_then(index) != Some(0) {
                continue;
            }
            let start = v.get("byteOffset").and_then(index).unwrap_or(0);
            let n = v.get("byteLength").and_then(index).unwrap_or(0);
            while !out.len().is_multiple_of(4) {
                out.push(0);
            }
            let at = out.len();
            out.extend_from_slice(bin.get(start..start + n).unwrap_or(&[]));
            out.resize(at + n, 0);
            v["byteOffset"] = json!(at);
        }
    }
    view_refs(doc, |v| {
        if let Some(Some(j)) = index(v).and_then(|i| view_map.get(i).copied()) {
            *v = json!(j);
        }
    });
    out
}

/// New index of each kept slot.
fn remap(live: &[bool]) -> Vec<Option<usize>> {
    let mut next = 0;
    live.iter()
        .map(|&on| {
            on.then(|| {
                next += 1;
                next - 1
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rig::Channel;

    fn tiny_glb() -> Vec<u8> {
        let doc = json!({
            "asset": { "version": "2.0" },
            "nodes": [{ "name": "a" }, { "name": "b" }],
            "scenes": [{ "nodes": [0, 1] }],
        });
        join_glb(&doc, &[])
    }

    fn clip(name: &str, v: f32) -> Clip {
        Clip {
            name: name.into(),
            duration: 1.0,
            channels: vec![Channel {
                node: 1,
                property: Property::Rotation,
                interpolation: Interpolation::Linear,
                times: vec![0.0, 1.0],
                values: vec![0.0, 0.0, 0.0, 1.0, v, 0.0, 0.0, 1.0],
                width: 4,
            }],
        }
    }

    #[test]
    fn clips_are_written_replaced_and_repacked() {
        let one = write_clips(&tiny_glb(), &[clip("walk", 0.5), clip("run", 0.2)], true).unwrap();
        let again = write_clips(&one, &[clip("walk", 0.5)], true).unwrap();
        // Replacing a clip with the same keys gives the same size (old keys dropped) and both
        // clips are still there.
        let (doc, bin) = split_glb(&again).unwrap();
        let names: Vec<&str> = doc["animations"]
            .as_array()
            .unwrap()
            .iter()
            .map(|a| a["name"].as_str().unwrap())
            .collect();
        assert_eq!(names, vec!["run", "walk"]);
        assert_eq!(bin.len(), split_glb(&one).unwrap().1.len());
        assert_eq!(doc["accessors"].as_array().unwrap().len(), 4);
        let only = write_clips(&again, &[clip("wave", 0.1)], false).unwrap();
        let (doc, _) = split_glb(&only).unwrap();
        assert_eq!(doc["animations"].as_array().unwrap().len(), 1);
        assert_eq!(doc["accessors"].as_array().unwrap().len(), 2);
        // Same input, same bytes.
        assert_eq!(
            write_clips(&tiny_glb(), &[clip("walk", 0.5)], true).unwrap(),
            write_clips(&tiny_glb(), &[clip("walk", 0.5)], true).unwrap()
        );
        assert!(write_clips(b"nope", &[], true).is_err());
    }
}
