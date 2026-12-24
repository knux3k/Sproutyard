//! glTF files read through the game file layer (decision 0563).
//!
//! `gltf::import` and `gltf::import_buffers` open the file and every file it names
//! themselves, which would go around [`engine_host::files`] (folders laid over the game folder,
//! the open-file bound). Here the `.gltf`/`.glb` file and every buffer or image file it names
//! are read through the layer; data URIs and the binary chunk are handed to the `gltf` crate
//! as before, and images are decoded by the `gltf` crate as before, so the pixels are the same.
//!
//! An image in its own file is handed over as one more buffer and buffer view appended to the
//! document (the image then reads from that view): the `gltf` crate decodes only views and
//! data URIs without a folder. Nothing that reads meshes, skins or clips looks at buffers past
//! the file's own, so the appended ones change nothing else.

use std::path::{Path, PathBuf};

use gltf::json;

/// Runs `f`, which reads a glTF file, and turns a panic inside the `gltf` crate into an error.
/// That crate indexes the file's lists and sizes with plain `[]` and `-` in places (found by the
/// hostile-input test, TLS-8, decision 0642), so a damaged file can panic after the file has
/// parsed. Nothing `f` shares is left half changed: it only reads the file and builds values.
pub(crate) fn guarded<T>(path: &Path, f: impl FnOnce() -> Result<T, String>) -> Result<T, String> {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(f)).unwrap_or_else(|_| {
        Err(format!(
            "cannot load glTF {}: the file names something that is not in it",
            path.display()
        ))
    })
}

/// The `gltf` crate reads an image's source with `unwrap`: an image with no `uri` and no
/// `bufferView`, a view past the end, or a view without a `mimeType` would panic there. A file
/// from outside is refused here with a sentence first (TLS-8, found by the hostile-input test).
fn check_images(document: &gltf::Document) -> Result<(), String> {
    let json = document.as_json();
    for (i, image) in json.images.iter().enumerate() {
        match &image.buffer_view {
            Some(view) => {
                if view.value() >= json.buffer_views.len() {
                    return Err(format!(
                        "image {i} names buffer view {}, which does not exist",
                        view.value()
                    ));
                }
                if image.mime_type.is_none() {
                    return Err(format!("image {i} is in a buffer view and has no mimeType"));
                }
            }
            None if image.uri.is_none() => {
                return Err(format!("image {i} has neither a uri nor a bufferView"));
            }
            None => {}
        }
    }
    Ok(())
}

/// Refuses a node graph that is not a set of trees, as the format demands: every walk over the
/// nodes would run for ever on a node below itself, and a node under two parents doubles the
/// work at each level it does so (decision 0778).
pub(crate) fn check_nodes(document: &gltf::Document) -> Result<(), String> {
    let nodes = &document.as_json().nodes;
    let mut parent = vec![None; nodes.len()];
    for (i, node) in nodes.iter().enumerate() {
        for child in node.children.iter().flatten() {
            // An index past the end was refused when the file was read.
            if let Some(p) = parent.get_mut(child.value())
                && p.replace(i).is_some()
            {
                return Err(format!("node {} is a child twice", child.value()));
            }
        }
    }
    // With one parent each, a walk up from every node meets a loop or a root. `done` marks the
    // nodes known to lead to a root, so the whole check is one pass.
    let mut done = vec![false; nodes.len()];
    let mut path = Vec::new();
    for start in 0..nodes.len() {
        let mut at = Some(start);
        path.clear();
        while let Some(i) = at.filter(|i| !done[*i]) {
            if path.len() == nodes.len() {
                return Err(format!("node {start} is below itself"));
            }
            path.push(i);
            at = parent[i];
        }
        for i in &path {
            done[*i] = true;
        }
    }
    Ok(())
}

/// Extensions a file may require that the engine reads in no build: compressed meshes and
/// textures, each with why (decision 0550). A file that requires one cannot be drawn right, so
/// it is refused with its name here instead of the `gltf` crate's bare "Unsupported extension".
const NOT_READ: &[(&str, &str)] = &[
    (
        "KHR_draco_mesh_compression",
        "Draco compressed meshes have no safe-Rust decoder here; export the model without mesh compression",
    ),
    (
        "EXT_meshopt_compression",
        "meshopt compressed buffers have no safe-Rust decoder here; export the model without meshopt compression",
    ),
    (
        "KHR_texture_basisu",
        "Basis Universal textures are not read; export PNG, JPEG or WebP textures, or a KTX2 file without supercompression",
    ),
    (
        "EXT_texture_webp",
        "WebP textures inside glTF files are not read; export PNG or JPEG textures",
    ),
];

/// Checks the extensions a file requires, then validates the document. `KHR_mesh_quantization`
/// is read by this crate (feature `quantized`), not by the `gltf` crate, so it is taken off the
/// list the `gltf` crate checks.
fn check_required(document: gltf::Document) -> Result<gltf::Document, String> {
    let mut root = document.into_json();
    let mut ours = false;
    for name in &root.extensions_required {
        if let Some((_, why)) = NOT_READ.iter().find(|(n, _)| n == name) {
            return Err(format!("the file requires {name}: {why}"));
        }
        ours |= name == "KHR_mesh_quantization";
    }
    if ours {
        if !cfg!(feature = "quantized") {
            return Err(
                "the file requires KHR_mesh_quantization; this build of engine-assets has no cargo feature `quantized`"
                    .into(),
            );
        }
        root.extensions_required.retain(|n| n != "KHR_mesh_quantization");
    }
    gltf::Document::from_json(root).map_err(|e| e.to_string())
}

/// The document and its buffers, without images (bounds, rigs).
pub(crate) fn open(path: &Path) -> Result<(gltf::Document, Vec<gltf::buffer::Data>), String> {
    let bytes =
        engine_host::files::read(path).map_err(|e| format!("cannot load glTF {}: {e}", path.display()))?;
    // The `gltf` crate's own validation indexes the file's lists without a bounds check (a
    // primitive naming an accessor that is not there panics inside `from_slice`), found by
    // the hostile-input test (TLS-8). A panic there is an unreadable file, so it is caught
    // and reported as one; `bytes` is only read, nothing is left half changed.
    let parsed = std::panic::catch_unwind(|| {
        let gltf = gltf::Gltf::from_slice_without_validation(&bytes).map_err(|e| e.to_string())?;
        let gltf::Gltf { document, blob } = gltf;
        let document = check_required(document)?;
        Ok::<_, String>(gltf::Gltf { document, blob })
    })
    .map_err(|_| {
        format!(
            "cannot load glTF {}: the file names something that is not in it",
            path.display()
        )
    })?;
    let gltf::Gltf { document, mut blob } =
        parsed.map_err(|e| format!("cannot load glTF {}: {e}", path.display()))?;
    check_nodes(&document)
        .and_then(|()| check_images(&document))
        .map_err(|e| format!("cannot load glTF {}: {e}", path.display()))?;
    let dir = path.parent().unwrap_or(Path::new(""));
    let mut buffers = Vec::with_capacity(document.buffers().len());
    for buffer in document.buffers() {
        let source = buffer.source();
        let data = match source {
            gltf::buffer::Source::Uri(uri) if external(uri).is_some() => {
                let mut data = read_named(dir, uri, path)?;
                // As the gltf crate does: buffers are padded to four bytes.
                while !data.len().is_multiple_of(4) {
                    data.push(0);
                }
                gltf::buffer::Data(data)
            }
            _ => gltf::buffer::Data::from_source_and_blob(source, None, &mut blob)
                .map_err(|e| format!("cannot load glTF buffers of {}: {e}", path.display()))?,
        };
        if data.len() < buffer.length() {
            return Err(format!(
                "cannot load glTF buffers of {}: buffer {} has {} bytes, not {}",
                path.display(),
                buffer.index(),
                data.len(),
                buffer.length()
            ));
        }
        buffers.push(data);
    }
    Ok((document, buffers))
}

/// The document, its buffers and its decoded images (what `gltf::import` returns).
pub(crate) fn import(
    path: &Path,
) -> Result<(gltf::Document, Vec<gltf::buffer::Data>, Vec<gltf::image::Data>), String> {
    let (document, mut buffers) = open(path)?;
    let dir = path.parent().unwrap_or(Path::new(""));
    // Images in their own files: read now, appended as views below.
    let mut named = Vec::new();
    for image in document.images() {
        if let gltf::image::Source::Uri { uri, mime_type } = image.source()
            && external(uri).is_some()
        {
            let mime = match mime_type {
                Some(m) => m.to_string(),
                None => mime_by_name(uri).to_string(),
            };
            named.push((image.index(), read_named(dir, uri, path)?, mime));
        }
    }
    let document = if named.is_empty() {
        document
    } else {
        let mut root = document.into_json();
        for (index, mut bytes, mime) in named {
            let len = bytes.len();
            while !bytes.len().is_multiple_of(4) {
                bytes.push(0);
            }
            let buffer = root.buffers.len();
            root.buffers.push(json::Buffer {
                byte_length: json::validation::USize64::from(len),
                name: None,
                uri: None,
                extensions: None,
                extras: Default::default(),
            });
            buffers.push(gltf::buffer::Data(bytes));
            let view = root.buffer_views.len();
            root.buffer_views.push(json::buffer::View {
                buffer: json::Index::new(buffer as u32),
                byte_length: json::validation::USize64::from(len),
                byte_offset: None,
                byte_stride: None,
                name: None,
                target: None,
                extensions: None,
                extras: Default::default(),
            });
            if let Some(image) = root.images.get_mut(index) {
                image.uri = None;
                image.buffer_view = Some(json::Index::new(view as u32));
                image.mime_type = Some(json::image::MimeType(mime));
            }
        }
        gltf::Document::from_json_without_validation(root)
    };
    // No image names a file any more, so the folder given here is never read from.
    let images = gltf::import_images(&document, Some(dir), &buffers)
        .map_err(|e| format!("cannot load glTF {}: {e}", path.display()))?;
    Ok((document, buffers, images))
}

/// The file an image or buffer URI names, relative to the glTF's folder `dir` unless it is
/// absolute; `None` for a data URI or another scheme.
pub(crate) fn named_file(dir: &Path, uri: &str) -> Option<PathBuf> {
    let name = external(uri)?;
    Some(if name.is_absolute() { name } else { dir.join(name) })
}

/// The file a URI names, or `None` for a data URI or a scheme the gltf crate reports itself.
fn external(uri: &str) -> Option<PathBuf> {
    if let Some(rest) = uri.strip_prefix("file://").or_else(|| uri.strip_prefix("file:")) {
        return Some(PathBuf::from(rest));
    }
    if uri.contains(':') {
        return None;
    }
    Some(PathBuf::from(percent_decode(uri)))
}

/// Reads a file a glTF names, relative to the glTF's folder unless it is absolute.
fn read_named(dir: &Path, uri: &str, gltf_path: &Path) -> Result<Vec<u8>, String> {
    let Some(name) = external(uri) else {
        return Err(format!(
            "cannot load glTF {}: unsupported URI",
            gltf_path.display()
        ));
    };
    let file = if name.is_absolute() { name } else { dir.join(name) };
    engine_host::files::read(&file).map_err(|e| {
        format!(
            "cannot load glTF {}: {}: {e}",
            gltf_path.display(),
            file.display()
        )
    })
}

/// The MIME type the gltf crate picks from a file name when the document gives none.
fn mime_by_name(uri: &str) -> &'static str {
    match uri.rsplit('.').next() {
        Some("png") => "image/png",
        Some("jpg" | "jpeg") => "image/jpeg",
        _ => "",
    }
}

/// `%20` and the like back to bytes; a broken escape is kept as written.
fn percent_decode(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        let hex = |b: u8| (b as char).to_digit(16);
        if bytes[i] == b'%'
            && let (Some(&h), Some(&l)) = (bytes.get(i + 1), bytes.get(i + 2))
            && let (Some(h), Some(l)) = (hex(h), hex(l))
        {
            out.push((h * 16 + l) as u8);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A `.gltf` whose buffer and image are files beside it, read through the layer: a folder
    /// laid over the game folder replaces the image.
    #[test]
    fn named_files_are_read_through_the_layer() {
        let dir = engine_host::temp_dir("gltf-named-files").unwrap();
        let game = dir.path().join("game");
        let laid = dir.path().join("laid");
        std::fs::create_dir_all(game.join("m")).unwrap();
        std::fs::create_dir_all(laid.join("m")).unwrap();
        let tri: Vec<u8> = [0.0f32, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0]
            .iter()
            .flat_map(|f| f.to_le_bytes())
            .collect();
        std::fs::write(game.join("m/tri data.bin"), &tri).unwrap();
        std::fs::write(game.join("m/t.png"), crate::encode_png(1, 1, &[200, 10, 10, 255])).unwrap();
        std::fs::write(laid.join("m/t.png"), crate::encode_png(1, 1, &[10, 10, 200, 255])).unwrap();
        let doc = r#"{"asset":{"version":"2.0"},"scene":0,"scenes":[{"nodes":[0]}],"nodes":[{"mesh":0}],
            "meshes":[{"primitives":[{"attributes":{"POSITION":0},"material":0}]}],
            "materials":[{"pbrMetallicRoughness":{"baseColorTexture":{"index":0}}}],
            "textures":[{"source":0}],"images":[{"uri":"t.png"}],
            "buffers":[{"uri":"tri%20data.bin","byteLength":36}],
            "bufferViews":[{"buffer":0,"byteLength":36}],
            "accessors":[{"bufferView":0,"componentType":5126,"count":3,"type":"VEC3",
                "min":[0,0,0],"max":[1,1,0]}]}"#;
        std::fs::write(game.join("m/tri.gltf"), doc).unwrap();
        let path = game.join("m/tri.gltf");

        let model = crate::load_gltf(&path).unwrap();
        assert_eq!(model.parts[0].mesh.positions.len(), 3);
        assert_eq!(&model.images[0].rgba[..4], &[200, 10, 10, 255]);
        let (_, buffers) = open(&path).unwrap();
        assert_eq!(
            buffers.len(),
            1,
            "bounds and rigs read the file's own buffers only"
        );

        engine_host::files::lay_over(&game, std::slice::from_ref(&laid)).unwrap();
        let model = crate::load_gltf(&path).unwrap();
        assert_eq!(&model.images[0].rgba[..4], &[10, 10, 200, 255]);
        engine_host::files::lay_over(&game, &[]).unwrap();
    }

    #[test]
    fn names_decode() {
        assert_eq!(percent_decode("a%20b.png"), "a b.png");
        assert_eq!(percent_decode("bad%2"), "bad%2");
        assert!(external("data:application/octet-stream;base64,AAAA").is_none());
        assert_eq!(external("tex/a.png"), Some(PathBuf::from("tex/a.png")));
    }
}
