//! What a mod may hold (decision 0620): data, scenes, art, scripts and WebAssembly that stays
//! in the job sandbox; never native code. A mod is read whole once, before it is laid: its
//! files are listed, each is checked, and its names and bytes are hashed for the content id.
//! One problem refuses the whole mod with one diagnostic that names the file.

use crate::manifest::{MANIFEST, Manifest};
use crate::patch::{self, Patch};
use crate::{ActiveMod, GameRules, MAX_BYTES, MAX_DEPTH, MAX_FILES, PACK_EXT, RESERVED, Source, codes, hex};
use engine_core::Diagnostic;
use engine_host::files;
use engine_host::pack::{Kind, Pack};
use sha2::{Digest, Sha256};
use std::path::{Component, Path};
use std::sync::Arc;

/// File name endings of native code: libraries and programs for the machine. A file whose
/// first bytes are those of a native program (ELF, PE, Mach-O) is refused whatever its name.
pub const NATIVE_ENDINGS: &[&str] = &[
    ".dll", ".so", ".dylib", ".exe", ".sys", ".bundle", ".node", ".a", ".lib", ".o", ".obj", ".com", ".scr",
    ".msi", ".pyd", ".elf",
];

/// What a WebAssembly module in a mod may import: the job sandbox's own functions (decision
/// 0030): `env.trap`, `env.to_int32`, and the `math` and `noise` functions. A module name with
/// `*` allows every function of it. Nothing that reaches files, the network or the clock.
pub const WASM_IMPORTS: &[(&str, &str)] = &[
    ("env", "trap"),
    ("env", "to_int32"),
    ("math", "*"),
    ("noise", "*"),
];

/// Whether `name` is a plain name relative to a folder: no `..`, no root, no drive, `/`
/// separators.
pub fn relative_name(name: &str) -> bool {
    !name.is_empty()
        && !name.contains('\\')
        && !name.contains(':')
        && Path::new(name)
            .components()
            .all(|c| matches!(c, Component::Normal(_)))
}

/// Checks the mod `id` at `place` for the game in `game`: a folder, or a pack file
/// `<id>.pack` (decision 0629).
pub fn check(game: &Path, rules: &GameRules, id: &str, place: &Path) -> Result<ActiveMod, Diagnostic> {
    let refuse = |code: &'static str, file: &str, m: String| refusal(id, code, file, m);
    // Not followed: a link is refused, never read.
    let kind = std::fs::symlink_metadata(place)
        .map_err(|e| refuse(codes::MANIFEST, "", format!("cannot read: {e}")))?
        .file_type();
    if kind.is_file() {
        return check_pack(game, rules, id, place);
    }
    if !kind.is_dir() {
        return Err(refuse(
            codes::LINK,
            "",
            "it is a link or another kind of file; a mod is a folder or a pack file".into(),
        ));
    }
    let folder = place;
    let manifest = Manifest::read(folder, id)?;
    let mut files: Vec<String> = Vec::new();
    // Folders still to read: (path, name relative to the mod, depth).
    let mut todo: Vec<(std::path::PathBuf, String, usize)> = vec![(folder.to_path_buf(), String::new(), 0)];
    while let Some((dir, prefix, depth)) = todo.pop() {
        let entries = std::fs::read_dir(&dir)
            .map_err(|e| refuse(codes::MANIFEST, &prefix, format!("cannot list: {e}")))?;
        for entry in entries {
            let entry = entry.map_err(|e| refuse(codes::MANIFEST, &prefix, format!("cannot list: {e}")))?;
            let name = entry.file_name().to_string_lossy().into_owned();
            let rel = if prefix.is_empty() {
                name
            } else {
                format!("{prefix}/{name}")
            };
            // Not followed: a link is refused, never read.
            let kind = std::fs::symlink_metadata(entry.path())
                .map_err(|e| refuse(codes::MANIFEST, &rel, format!("cannot read: {e}")))?
                .file_type();
            if kind.is_dir() {
                if depth + 1 > MAX_DEPTH {
                    return Err(refuse(
                        codes::TOO_BIG,
                        &rel,
                        format!("folders deeper than {MAX_DEPTH}"),
                    ));
                }
                todo.push((entry.path(), rel, depth + 1));
            } else if kind.is_file() {
                if files.len() >= MAX_FILES {
                    return Err(refuse(
                        codes::TOO_BIG,
                        &rel,
                        format!("more than {MAX_FILES} files"),
                    ));
                }
                if rel != MANIFEST {
                    files.push(rel);
                }
            } else {
                return Err(refuse(
                    codes::LINK,
                    &rel,
                    "it is a link or another kind of file; a mod holds plain files and folders".into(),
                ));
            }
        }
    }
    files.sort();
    let judged = judge(game, rules, id, &files, |rel| {
        std::fs::read(folder.join(rel)).map_err(|e| refuse(codes::MANIFEST, rel, format!("cannot read: {e}")))
    })?;
    Ok(ActiveMod {
        manifest,
        folder: folder.to_path_buf(),
        source: Source::Folder,
        files,
        replaces: judged.replaces,
        patches: judged.patches,
        hash: judged.hash,
    })
}

fn refusal(id: &str, code: &'static str, file: &str, m: String) -> Diagnostic {
    Diagnostic::error(code, format!("mod `{id}` is refused: {m}")).file(format!("{id}/{file}"))
}

/// Checks the mod `id` in the pack file `path` (decision 0629): the same rules as a folder,
/// read from the pack that will be laid, and every blob's bytes compared with the SHA-256 in
/// the pack's table.
fn check_pack(game: &Path, rules: &GameRules, id: &str, path: &Path) -> Result<ActiveMod, Diagnostic> {
    let refuse = |code: &'static str, file: &str, m: String| refusal(id, code, file, m);
    if path.file_name().and_then(|n| n.to_str()) != Some(&format!("{id}.{PACK_EXT}")) {
        return Err(refuse(
            codes::PACK,
            "",
            format!("a mod pack is named after its id: `{id}.{PACK_EXT}`"),
        ));
    }
    let pack =
        Pack::open(path).map_err(|e| refuse(codes::PACK, "", format!("its pack does not open: {e}")))?;
    let mut files: Vec<String> = Vec::new();
    let mut total: u64 = 0;
    for e in pack.entries() {
        if e.kind != Kind::File {
            return Err(refuse(
                codes::PACK,
                &e.name,
                "it holds a prepared result; a mod pack holds files only".into(),
            ));
        }
        // Folder depth as the folder form counts it: one folder per `/`.
        if e.name.matches('/').count() > MAX_DEPTH {
            return Err(refuse(
                codes::TOO_BIG,
                &e.name,
                format!("folders deeper than {MAX_DEPTH}"),
            ));
        }
        if files.len() >= MAX_FILES {
            return Err(refuse(
                codes::TOO_BIG,
                &e.name,
                format!("more than {MAX_FILES} files"),
            ));
        }
        // Bounded before any blob is read, from the sizes in the table.
        total = total.saturating_add(pack.size_of(e));
        if total > MAX_BYTES {
            return Err(refuse(
                codes::TOO_BIG,
                &e.name,
                format!("more than {MAX_BYTES} bytes"),
            ));
        }
        if e.name != MANIFEST {
            files.push(e.name.clone());
        }
    }
    let read = |rel: &str| -> Result<Vec<u8>, Diagnostic> {
        let entry = pack
            .find(Kind::File, rel)
            .ok_or_else(|| refuse(codes::MANIFEST, rel, "it is not in the pack".into()))?;
        let bytes = pack
            .read(entry)
            .map_err(|e| refuse(codes::PACK, rel, format!("cannot read: {e}")))?;
        let blob = pack.blobs().get(entry.blob as usize);
        if blob.is_none_or(|b| Sha256::digest(&bytes).as_slice() != b.sha256) {
            return Err(refuse(
                codes::PACK,
                rel,
                "its bytes differ from the pack's record of them (a damaged pack)".into(),
            ));
        }
        Ok(bytes)
    };
    let manifest = Manifest::parse(&read(MANIFEST)?, id)?;
    // `files` is sorted: the pack's table is sorted by kind and name.
    let judged = judge(game, rules, id, &files, read)?;
    Ok(ActiveMod {
        manifest,
        folder: path.to_path_buf(),
        source: Source::Pack(Arc::new(pack)),
        files,
        replaces: judged.replaces,
        patches: judged.patches,
        hash: judged.hash,
    })
}

/// What [`judge`] finds in a mod's files.
struct Judged {
    replaces: Vec<String>,
    patches: Vec<(String, Patch)>,
    hash: String,
}

/// Checks every file of a mod (`files` sorted, `mod.json` left out), reading each once with
/// `read`, and hashes names and bytes; the same for a folder and a pack, so both forms of one
/// mod have one hash.
fn judge(
    game: &Path,
    rules: &GameRules,
    id: &str,
    files: &[String],
    mut read: impl FnMut(&str) -> Result<Vec<u8>, Diagnostic>,
) -> Result<Judged, Diagnostic> {
    let refuse = |code: &'static str, file: &str, m: String| refusal(id, code, file, m);
    let mut hash = Sha256::new();
    let mut total: u64 = 0;
    let mut replaces = Vec::new();
    let mut patches: Vec<(String, Patch)> = Vec::new();
    for rel in files {
        if !relative_name(rel) {
            return Err(refuse(
                codes::MANIFEST,
                rel,
                "its name is not a plain relative name".into(),
            ));
        }
        if RESERVED.contains(&rel.as_str()) {
            return Err(refuse(
                codes::RESERVED,
                rel,
                "only the game holds this file".into(),
            ));
        }
        let lower = rel.to_ascii_lowercase();
        if NATIVE_ENDINGS.iter().any(|e| lower.ends_with(e)) || lower.contains(".so.") {
            return Err(refuse(
                codes::NATIVE_CODE,
                rel,
                "it holds native code (a library or program); mods hold scripts and job TypeScript only"
                    .into(),
            ));
        }
        let bytes = read(rel)?;
        total += bytes.len() as u64;
        if total > MAX_BYTES {
            return Err(refuse(
                codes::TOO_BIG,
                rel,
                format!("more than {MAX_BYTES} bytes"),
            ));
        }
        if native_magic(&bytes) {
            return Err(refuse(
                codes::NATIVE_CODE,
                rel,
                "it is a native program or library; mods hold scripts and job TypeScript only".into(),
            ));
        }
        if bytes.starts_with(b"\0asm") || lower.ends_with(".wasm") {
            wasm_imports_allowed(&bytes).map_err(|m| refuse(codes::WASM_IMPORT, rel, m))?;
        }
        hash.update(rel.as_bytes());
        hash.update([0u8]);
        hash.update(Sha256::digest(&bytes));
        if rel.starts_with(patch::FOLDER) {
            let p = patch::parse(&bytes).map_err(|m| refuse(codes::PATCH, rel, m))?;
            if !rules.may_patch(&p.file) {
                return Err(refuse(
                    codes::PATCH,
                    rel,
                    format!("it patches `{}`, which the game does not let packs patch", p.file),
                )
                .fix("the game lists the files packs may patch under `mods.tables` in its marionette.json"));
            }
            patches.push((rel.clone(), p));
            continue;
        }
        well_formed(rel, &bytes).map_err(|m| refuse(codes::BAD_FILE, rel, m))?;
        if files::own_exists(&game.join(rel)) && !crate::NOTES.contains(&rel.as_str()) {
            if !rules.may_replace(rel) {
                return Err(refuse(
                    codes::REPLACE,
                    rel,
                    "it replaces a game file the game does not let mods replace".into(),
                )
                .fix("the game lists what mods may replace under `mods.replace` in its marionette.json"));
            }
            replaces.push(rel.clone());
        }
    }
    Ok(Judged {
        replaces,
        patches,
        hash: hex(&hash.finalize()),
    })
}

/// The check every host makes at load, with no engine registry (decision 0625): a scene or
/// prefab must read as one, any other `.json` file as JSON. `mods_check` checks more (the
/// components against the game's types, scripts through the script check).
pub fn well_formed(rel: &str, bytes: &[u8]) -> Result<(), String> {
    let lower = rel.to_ascii_lowercase();
    if !lower.ends_with(".json") {
        return Ok(());
    }
    let text = std::str::from_utf8(bytes).map_err(|_| "it is not UTF-8 text".to_string())?;
    let first = |e: engine_core::Errors| {
        e.0.first().map_or_else(
            || "it does not read".to_string(),
            |d| format!("{}: {}", d.code, d.message),
        )
    };
    if lower.ends_with(".scene.json") {
        engine_core::scene::parse(text).map(|_| ()).map_err(first)
    } else if lower.ends_with(engine_core::prefab::EXT) {
        engine_core::prefab::parse(text).map(|_| ()).map_err(first)
    } else {
        serde_json::from_str::<serde_json::Value>(text)
            .map(|_| ())
            .map_err(|e| format!("not JSON: {e}"))
    }
}

/// The first bytes of a native program or library: ELF, PE (`MZ`), Mach-O (both byte orders,
/// 32 and 64 bit, and universal).
pub fn native_magic(bytes: &[u8]) -> bool {
    const MAGIC: &[&[u8]] = &[
        b"\x7fELF",
        b"MZ",
        b"\xfe\xed\xfa\xce",
        b"\xfe\xed\xfa\xcf",
        b"\xce\xfa\xed\xfe",
        b"\xcf\xfa\xed\xfe",
        b"\xca\xfe\xba\xbe",
    ];
    MAGIC.iter().any(|m| bytes.starts_with(m))
}

/// Reads one LEB128 number (up to 64 bits) at `*at`.
fn leb(bytes: &[u8], at: &mut usize) -> Option<u64> {
    let mut value: u64 = 0;
    for shift in (0..64).step_by(7) {
        let b = *bytes.get(*at)?;
        *at += 1;
        value |= u64::from(b & 0x7f) << shift;
        if b & 0x80 == 0 {
            return Some(value);
        }
    }
    None
}

fn name<'a>(bytes: &'a [u8], at: &mut usize) -> Option<&'a str> {
    let len = usize::try_from(leb(bytes, at)?).ok()?;
    let end = at.checked_add(len)?;
    let s = std::str::from_utf8(bytes.get(*at..end)?).ok()?;
    *at = end;
    Some(s)
}

fn limits(bytes: &[u8], at: &mut usize) -> Option<()> {
    let flags = *bytes.get(*at)?;
    *at += 1;
    leb(bytes, at)?;
    if flags & 1 != 0 {
        leb(bytes, at)?;
    }
    Some(())
}

/// Every import of a WebAssembly module: (module, name, kind: 0 function, 1 table, 2 memory,
/// 3 global, 4 tag). `None` for bytes that are not a module this reader understands.
pub fn wasm_imports(bytes: &[u8]) -> Option<Vec<(String, String, u8)>> {
    if bytes.get(..4)? != b"\0asm" {
        return None;
    }
    let mut at = 8;
    let mut out = Vec::new();
    while at < bytes.len() {
        let id = *bytes.get(at)?;
        at += 1;
        let size = usize::try_from(leb(bytes, &mut at)?).ok()?;
        let end = at.checked_add(size)?;
        if end > bytes.len() {
            return None;
        }
        if id == 2 {
            let mut p = at;
            for _ in 0..leb(bytes, &mut p)? {
                let module = name(bytes, &mut p)?.to_string();
                let field = name(bytes, &mut p)?.to_string();
                let kind = *bytes.get(p)?;
                p += 1;
                match kind {
                    0 => {
                        leb(bytes, &mut p)?;
                    }
                    1 => {
                        p += 1;
                        limits(bytes, &mut p)?;
                    }
                    2 => limits(bytes, &mut p)?,
                    3 => p += 2,
                    4 => {
                        p += 1;
                        leb(bytes, &mut p)?;
                    }
                    _ => return None,
                }
                out.push((module, field, kind));
            }
        }
        at = end;
    }
    Some(out)
}

/// `Ok` when every import of the module is in [`WASM_IMPORTS`] (functions only).
pub fn wasm_imports_allowed(bytes: &[u8]) -> Result<(), String> {
    let Some(imports) = wasm_imports(bytes) else {
        return Err("it is not a WebAssembly module this engine can read".into());
    };
    for (module, field, kind) in imports {
        let listed = WASM_IMPORTS
            .iter()
            .any(|(m, f)| *m == module && (*f == "*" || *f == field));
        if !listed || kind != 0 {
            return Err(format!(
                "its WebAssembly imports `{module}.{field}`; only the job sandbox's math, noise and trap functions may be imported"
            ));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A module importing `module.field` as a function of type 0.
    fn module_importing(module: &str, field: &str) -> Vec<u8> {
        let mut imports = vec![1u8];
        for s in [module, field] {
            imports.push(s.len() as u8);
            imports.extend_from_slice(s.as_bytes());
        }
        imports.extend_from_slice(&[0, 0]);
        let mut m = b"\0asm\x01\0\0\0".to_vec();
        // Type section: one function type () -> ().
        m.extend_from_slice(&[1, 4, 1, 0x60, 0, 0]);
        m.push(2);
        m.push(imports.len() as u8);
        m.extend_from_slice(&imports);
        m
    }

    #[test]
    fn native_code_is_seen_by_its_bytes() {
        assert!(native_magic(b"\x7fELF\x02\x01"));
        assert!(native_magic(b"MZ\x90\0"));
        assert!(native_magic(b"\xcf\xfa\xed\xfe"));
        assert!(!native_magic(b"\x89PNG"));
        assert!(!native_magic(b"{\"format\""));
    }

    #[test]
    fn wasm_imports_are_read_and_checked() {
        let fine = module_importing("math", "sin");
        assert_eq!(
            wasm_imports(&fine).unwrap(),
            vec![("math".into(), "sin".into(), 0)]
        );
        assert!(wasm_imports_allowed(&fine).is_ok());
        assert!(wasm_imports_allowed(&module_importing("env", "trap")).is_ok());
        for (m, f) in [
            ("wasi_snapshot_preview1", "fd_read"),
            ("env", "open"),
            ("net", "send"),
        ] {
            let e = wasm_imports_allowed(&module_importing(m, f)).unwrap_err();
            assert!(e.contains(&format!("{m}.{f}")), "{e}");
        }
        assert!(
            wasm_imports_allowed(b"\0asm\x01\0\0\0\x02\x05").is_err(),
            "cut short"
        );
        assert!(wasm_imports_allowed(b"not wasm").is_err());
    }

    #[test]
    fn job_typescript_stays_in_the_sandbox() {
        // What the engine's own job compiler makes is always allowed.
        let src = "export function f(a: Float32Array): void { for (let i = 0; i < a.length; i++) { a[i] = Math.sin(a[i]); } }";
        let compiled = engine_jobs_ts::compile(src, "f.job.ts").unwrap();
        assert!(
            wasm_imports(&compiled.wasm)
                .unwrap()
                .iter()
                .any(|(m, _, _)| m == "math")
        );
        wasm_imports_allowed(&compiled.wasm).unwrap();
    }

    #[test]
    fn names_stay_relative() {
        for good in ["a", "a/b.png", "scenes/x.scene.json"] {
            assert!(relative_name(good), "{good}");
        }
        for bad in ["", "../a", "a/../../b", "/abs", "c:/x", "a\\b"] {
            assert!(!relative_name(bad), "{bad}");
        }
    }
}
