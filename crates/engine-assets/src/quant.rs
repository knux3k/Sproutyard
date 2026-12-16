//! Mesh attributes in any glTF component type (`KHR_mesh_quantization`, decision 0550).
//!
//! The `gltf` crate's `Reader` reads positions, normals and texture coordinates as `f32` only:
//! handed a 16-bit integer accessor it reads the wrong bytes and draws garbage. These readers
//! look at the accessor first. A float accessor goes through the crate's reader as before (so
//! files without the extension load the same bytes they always did); an 8 or 16-bit integer
//! accessor is read here element by element, scaled when it is `normalized`. Every offset is
//! checked against the buffer, so a damaged file is an error sentence, never a panic.
//!
//! In C terms: `read_vec` is a loop over `count` strided records that `memcpy`s each component
//! and converts it, with the bounds test done once per record before the copy.

use gltf::accessor::{DataType, Dimensions};
use gltf::mesh::Semantic;

/// Buffers of a loaded file, in the order the file lists them.
pub(crate) type Buffers = [gltf::buffer::Data];

/// Positions of a primitive.
pub(crate) fn positions(prim: &gltf::Primitive, buffers: &Buffers) -> Result<Vec<[f32; 3]>, String> {
    match attribute::<3>(prim, &Semantic::Positions, buffers)? {
        Some(v) => Ok(v),
        None => Err("primitive has no positions".into()),
    }
}

/// Normals of a primitive, `None` when it has none.
pub(crate) fn normals(prim: &gltf::Primitive, buffers: &Buffers) -> Result<Option<Vec<[f32; 3]>>, String> {
    attribute::<3>(prim, &Semantic::Normals, buffers)
}

/// Texture coordinate set `set`, `None` when the primitive has none.
pub(crate) fn tex_coords(
    prim: &gltf::Primitive,
    set: u32,
    buffers: &Buffers,
) -> Result<Option<Vec<[f32; 2]>>, String> {
    attribute::<2>(prim, &Semantic::TexCoords(set), buffers)
}

/// One attribute as `N` floats per vertex.
fn attribute<const N: usize>(
    prim: &gltf::Primitive,
    semantic: &Semantic,
    buffers: &Buffers,
) -> Result<Option<Vec<[f32; N]>>, String> {
    let Some(accessor) = prim.get(semantic) else {
        return Ok(None);
    };
    // The crate's reader steps by the accessor's own size but yields `N` floats per item, so a
    // `VEC2` position would read past its record: debug builds panic there and release builds
    // read the neighbours' bytes. Refused in both (found by the nightly hostile-input run).
    let want = if N == 2 {
        Dimensions::Vec2
    } else {
        Dimensions::Vec3
    };
    if accessor.dimensions() != want {
        return Err(format!(
            "{semantic:?} is a {:?} accessor, not {want:?}",
            accessor.dimensions()
        ));
    }
    let float = accessor.data_type() == DataType::F32;
    // The `gltf` crate's reader is exact for floats and for sparse accessors.
    if float || accessor.sparse().is_some() {
        if !float {
            return Err(format!(
                "{semantic:?} is a sparse accessor of {:?} values, which is not supported",
                accessor.data_type()
            ));
        }
        let reader = prim.reader(|b| buffers.get(b.index()).map(|d| &d.0[..]));
        return Ok(match semantic {
            Semantic::Positions => reader.read_positions().map(|i| convert(i.map(|p| p.to_vec()))),
            Semantic::Normals => reader.read_normals().map(|i| convert(i.map(|p| p.to_vec()))),
            Semantic::TexCoords(set) => reader
                .read_tex_coords(*set)
                .map(|i| convert(i.into_f32().map(|p| p.to_vec()))),
            _ => None,
        });
    }
    if !cfg!(feature = "quantized") {
        return Err(format!(
            "{semantic:?} is stored as {:?} values (KHR_mesh_quantization); this build of engine-assets has no cargo feature `quantized`",
            accessor.data_type()
        ));
    }
    read_vec(&accessor, buffers).map(Some)
}

/// Floats of any length into fixed-size vertices (a short or odd list pads with zeros).
fn convert<const N: usize>(items: impl Iterator<Item = Vec<f32>>) -> Vec<[f32; N]> {
    items
        .map(|v| {
            let mut out = [0.0; N];
            for (o, x) in out.iter_mut().zip(v) {
                *o = x;
            }
            out
        })
        .collect()
}

/// Bytes of one component.
fn component_size(t: DataType) -> usize {
    match t {
        DataType::I8 | DataType::U8 => 1,
        DataType::I16 | DataType::U16 => 2,
        DataType::U32 | DataType::F32 => 4,
    }
}

/// One component as a float; integers divide by their range when `normalized`.
fn component(t: DataType, b: &[u8], normalized: bool) -> f32 {
    match (t, normalized) {
        (DataType::I8, false) => f32::from(b[0] as i8),
        (DataType::I8, true) => (f32::from(b[0] as i8) / 127.0).max(-1.0),
        (DataType::U8, false) => f32::from(b[0]),
        (DataType::U8, true) => f32::from(b[0]) / 255.0,
        (DataType::I16, false) => f32::from(i16::from_le_bytes([b[0], b[1]])),
        (DataType::I16, true) => (f32::from(i16::from_le_bytes([b[0], b[1]])) / 32767.0).max(-1.0),
        (DataType::U16, false) => f32::from(u16::from_le_bytes([b[0], b[1]])),
        (DataType::U16, true) => f32::from(u16::from_le_bytes([b[0], b[1]])) / 65535.0,
        (DataType::U32, _) => u32::from_le_bytes([b[0], b[1], b[2], b[3]]) as f32,
        (DataType::F32, _) => f32::from_le_bytes([b[0], b[1], b[2], b[3]]),
    }
}

/// Reads every element of a plain (not sparse) accessor.
fn read_vec<const N: usize>(accessor: &gltf::Accessor, buffers: &Buffers) -> Result<Vec<[f32; N]>, String> {
    let have = match accessor.dimensions() {
        Dimensions::Vec2 => 2,
        Dimensions::Vec3 => 3,
        Dimensions::Vec4 => 4,
        other => return Err(format!("accessor of {other:?} cannot be a vertex attribute")),
    };
    if have < N {
        return Err(format!("accessor has {have} components, {N} are needed"));
    }
    let t = accessor.data_type();
    let size = component_size(t);
    let normalized = accessor.normalized();
    let element = size * have;
    let count = accessor.count();
    let Some(view) = accessor.view() else {
        // No buffer view means all zeros; bounded so a file cannot ask for a huge list.
        if count > 1 << 24 {
            return Err(format!("accessor of {count} elements is too large"));
        }
        return Ok(vec![[0.0; N]; count]);
    };
    let data = buffers
        .get(view.buffer().index())
        .ok_or("accessor names a buffer that is not in the file")?;
    let stride = view.stride().unwrap_or(element);
    if stride < element {
        return Err(format!(
            "byteStride {stride} is smaller than an element ({element} bytes)"
        ));
    }
    let start = view
        .offset()
        .checked_add(accessor.offset())
        .ok_or("accessor offset overflows")?;
    // The whole list must fit in the buffer and in the view before anything is allocated.
    let last_end = count
        .checked_sub(1)
        .map(|n| {
            n.checked_mul(stride)
                .and_then(|b| b.checked_add(start)?.checked_add(element))
        })
        .unwrap_or(Some(start));
    let view_end = view.offset().saturating_add(view.length());
    match last_end {
        Some(end) if end <= data.0.len() && end <= view_end => {}
        _ => return Err(format!("accessor of {count} elements reads past its buffer view")),
    }
    let mut out = Vec::with_capacity(count);
    for i in 0..count {
        let at = start + i * stride;
        let mut v = [0.0; N];
        for (c, slot) in v.iter_mut().enumerate() {
            let o = at + c * size;
            *slot = component(t, &data.0[o..o + size], normalized);
        }
        out.push(v);
    }
    Ok(out)
}
