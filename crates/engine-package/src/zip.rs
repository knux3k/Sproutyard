//! A small zip writer (deflate or stored, Unix modes kept, fixed timestamps) so the same folder
//! always gives the same zip bytes, and a reader for the zips `aapt2` writes (decision 0592:
//! an APK is a zip). Covers what packages need: plain files, under 4 GiB each and in total
//! (no zip64).

use flate2::Compression;
use flate2::write::DeflateEncoder;
use std::io::{self, Write};
use std::path::Path;

/// 1980-01-01 00:00 in DOS date and time (the zip epoch): fixed so zips are reproducible.
const DOS_TIME: u16 = 0;
const DOS_DATE: u16 = (1 << 5) | 1;

struct Entry {
    name: String,
    crc: u32,
    compressed: u32,
    size: u32,
    offset: u32,
    mode: u32,
}

/// Zips every file under `dir` (sorted, under the top folder `top`) into `out`, written
/// through a temporary file and renamed at the end.
pub fn write_dir(dir: &Path, top: &str, out: &Path) -> io::Result<()> {
    let mut files = Vec::new();
    collect(dir, "", &mut files)?;
    files.sort();
    let tmp = out.with_extension("zip.partial");
    let result = write_files(dir, top, &files, &tmp);
    match result {
        Ok(()) => std::fs::rename(&tmp, out),
        Err(e) => {
            let _ = std::fs::remove_file(&tmp);
            Err(e)
        }
    }
}

fn collect(root: &Path, rel: &str, out: &mut Vec<String>) -> io::Result<()> {
    let here = if rel.is_empty() {
        root.to_path_buf()
    } else {
        root.join(rel)
    };
    for e in std::fs::read_dir(&here)? {
        let e = e?;
        let name = e.file_name().to_string_lossy().into_owned();
        let path = if rel.is_empty() {
            name
        } else {
            format!("{rel}/{name}")
        };
        if e.file_type()?.is_dir() {
            collect(root, &path, out)?;
        } else {
            out.push(path);
        }
    }
    Ok(())
}

fn too_big() -> io::Error {
    io::Error::other("zip over 4 GiB (zip64 is not supported)")
}

fn mode_of(path: &Path) -> u32 {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if let Ok(m) = std::fs::metadata(path) {
            return m.permissions().mode() & 0o777;
        }
    }
    let _ = path;
    0o644
}

fn write_files(dir: &Path, top: &str, files: &[String], out: &Path) -> io::Result<()> {
    let items: Vec<Item> = files
        .iter()
        .map(|rel| Item {
            name: format!("{top}/{rel}"),
            from: Source::File(dir.join(rel)),
            store: false,
        })
        .collect();
    write_items(&items, out)
}

/// Where an [`Item`]'s bytes come from.
pub enum Source {
    /// A file, read when written (its Unix mode is kept).
    File(std::path::PathBuf),
    /// Bytes in memory (mode 0644).
    Bytes(Vec<u8>),
}

/// One file of a zip written by [`write_items`].
pub struct Item {
    /// Path inside the zip, `/`-separated.
    pub name: String,
    pub from: Source,
    /// Store without compression (an APK's `resources.arsc`, or data compressed already).
    pub store: bool,
}

/// Writes `items` in the order given into `out` (created or replaced; the caller renames).
pub fn write_items(items: &[Item], out: &Path) -> io::Result<()> {
    let mut w = io::BufWriter::new(std::fs::File::create(out)?);
    let mut entries = Vec::new();
    let mut methods = Vec::new();
    let mut offset: u64 = 0;
    for item in items {
        let (data, mode) = match &item.from {
            Source::File(path) => (std::borrow::Cow::Owned(std::fs::read(path)?), mode_of(path)),
            Source::Bytes(b) => (std::borrow::Cow::Borrowed(b.as_slice()), 0o644),
        };
        let mut crc = flate2::Crc::new();
        crc.update(&data);
        let deflated = if item.store {
            None
        } else {
            let mut enc = DeflateEncoder::new(Vec::new(), Compression::default());
            enc.write_all(&data)?;
            Some(enc.finish()?)
        };
        let method: u16 = if deflated.is_some() { 8 } else { 0 };
        let packed: &[u8] = deflated.as_deref().unwrap_or(&data);
        let e = Entry {
            name: item.name.clone(), // the entry list outlives the borrowed item
            crc: crc.sum(),
            compressed: u32::try_from(packed.len()).map_err(|_| too_big())?,
            size: u32::try_from(data.len()).map_err(|_| too_big())?,
            offset: u32::try_from(offset).map_err(|_| too_big())?,
            mode,
        };
        let mut h = Vec::with_capacity(30 + e.name.len());
        h.extend_from_slice(&0x0403_4b50u32.to_le_bytes());
        h.extend_from_slice(&20u16.to_le_bytes()); // version needed
        h.extend_from_slice(&0x0800u16.to_le_bytes()); // UTF-8 names
        h.extend_from_slice(&method.to_le_bytes());
        h.extend_from_slice(&DOS_TIME.to_le_bytes());
        h.extend_from_slice(&DOS_DATE.to_le_bytes());
        h.extend_from_slice(&e.crc.to_le_bytes());
        h.extend_from_slice(&e.compressed.to_le_bytes());
        h.extend_from_slice(&e.size.to_le_bytes());
        h.extend_from_slice(&(e.name.len() as u16).to_le_bytes());
        h.extend_from_slice(&0u16.to_le_bytes());
        h.extend_from_slice(e.name.as_bytes());
        w.write_all(&h)?;
        w.write_all(packed)?;
        offset += (h.len() + packed.len()) as u64;
        entries.push(e);
        methods.push(method);
    }
    let start = u32::try_from(offset).map_err(|_| too_big())?;
    let mut size: u64 = 0;
    for (e, method) in entries.iter().zip(&methods) {
        let mut c = Vec::with_capacity(46 + e.name.len());
        c.extend_from_slice(&0x0201_4b50u32.to_le_bytes());
        c.extend_from_slice(&((3u16 << 8) | 20).to_le_bytes()); // made by Unix, 2.0
        c.extend_from_slice(&20u16.to_le_bytes());
        c.extend_from_slice(&0x0800u16.to_le_bytes());
        c.extend_from_slice(&method.to_le_bytes());
        c.extend_from_slice(&DOS_TIME.to_le_bytes());
        c.extend_from_slice(&DOS_DATE.to_le_bytes());
        c.extend_from_slice(&e.crc.to_le_bytes());
        c.extend_from_slice(&e.compressed.to_le_bytes());
        c.extend_from_slice(&e.size.to_le_bytes());
        c.extend_from_slice(&(e.name.len() as u16).to_le_bytes());
        c.extend_from_slice(&0u16.to_le_bytes()); // extra
        c.extend_from_slice(&0u16.to_le_bytes()); // comment
        c.extend_from_slice(&0u16.to_le_bytes()); // disk
        c.extend_from_slice(&0u16.to_le_bytes()); // internal attributes
        c.extend_from_slice(&((0o100000 | e.mode) << 16).to_le_bytes());
        c.extend_from_slice(&e.offset.to_le_bytes());
        c.extend_from_slice(e.name.as_bytes());
        w.write_all(&c)?;
        size += c.len() as u64;
    }
    let count = u16::try_from(entries.len()).map_err(|_| io::Error::other("more than 65,535 files"))?;
    let mut end = Vec::with_capacity(22);
    end.extend_from_slice(&0x0605_4b50u32.to_le_bytes());
    end.extend_from_slice(&0u16.to_le_bytes());
    end.extend_from_slice(&0u16.to_le_bytes());
    end.extend_from_slice(&count.to_le_bytes());
    end.extend_from_slice(&count.to_le_bytes());
    end.extend_from_slice(&u32::try_from(size).map_err(|_| too_big())?.to_le_bytes());
    end.extend_from_slice(&start.to_le_bytes());
    end.extend_from_slice(&0u16.to_le_bytes());
    w.write_all(&end)?;
    w.into_inner().map_err(|e| e.into_error())?.sync_all()
}

/// Reads every file of a zip (stored or deflated, no zip64), in central directory order:
/// what `aapt2` wrote for an APK, which [`write_items`] then writes again with the rest.
pub fn read_entries(path: &Path) -> io::Result<Vec<(String, Vec<u8>)>> {
    let bytes = std::fs::read(path)?;
    let bad = |why: &str| io::Error::other(format!("{}: {why}", path.display()));
    let u16_at = |at: usize| -> io::Result<u16> {
        bytes
            .get(at..at + 2)
            .map(|b| u16::from_le_bytes([b[0], b[1]]))
            .ok_or_else(|| bad("cut short"))
    };
    let u32_at = |at: usize| -> io::Result<u32> {
        bytes
            .get(at..at + 4)
            .map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
            .ok_or_else(|| bad("cut short"))
    };
    // The end record is the last 22 bytes when the zip has no comment (aapt2 writes none);
    // look back through a comment's 64 KiB otherwise.
    let lowest = bytes.len().saturating_sub(22 + 0xffff);
    let end = (lowest..=bytes.len().saturating_sub(22))
        .rev()
        .find(|&at| u32_at(at).is_ok_and(|sig| sig == 0x0605_4b50))
        .ok_or_else(|| bad("no end of central directory"))?;
    let count = usize::from(u16_at(end + 10)?);
    let mut at = u32_at(end + 16)? as usize;
    let mut out = Vec::with_capacity(count);
    for _ in 0..count {
        if u32_at(at)? != 0x0201_4b50 {
            return Err(bad("damaged central directory"));
        }
        let method = u16_at(at + 10)?;
        let packed = u32_at(at + 20)? as usize;
        let size = u32_at(at + 24)? as usize;
        let name_len = usize::from(u16_at(at + 28)?);
        let extra = usize::from(u16_at(at + 30)?);
        let comment = usize::from(u16_at(at + 32)?);
        let local = u32_at(at + 42)? as usize;
        let name = bytes
            .get(at + 46..at + 46 + name_len)
            .map(|n| String::from_utf8_lossy(n).into_owned())
            .ok_or_else(|| bad("cut short"))?;
        at += 46 + name_len + extra + comment;
        let data_at = local + 30 + usize::from(u16_at(local + 26)?) + usize::from(u16_at(local + 28)?);
        let raw = bytes
            .get(data_at..data_at + packed)
            .ok_or_else(|| bad("cut short"))?;
        let data = match method {
            0 => raw.to_vec(),
            8 => {
                let mut d = Vec::with_capacity(size);
                io::Read::read_to_end(&mut flate2::read::DeflateDecoder::new(raw), &mut d)?;
                d
            }
            m => return Err(bad(&format!("`{name}` uses compression method {m}"))),
        };
        if data.len() != size {
            return Err(bad(&format!("`{name}` has the wrong size")));
        }
        out.push((name, data));
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What `write_items` writes, stored or deflated, `read_entries` reads back in order.
    #[test]
    fn items_read_back() {
        let tmp = engine_host::temp_dir("zip-items").unwrap();
        let file = tmp.path().join("a.txt");
        std::fs::write(&file, "from a file").unwrap();
        let items = [
            Item {
                name: "resources.arsc".into(),
                from: Source::Bytes(vec![7; 300]),
                store: true,
            },
            Item {
                name: "lib/x86_64/liba.so".into(),
                from: Source::File(file),
                store: false,
            },
        ];
        let out = tmp.path().join("t.zip");
        write_items(&items, &out).unwrap();
        let back = read_entries(&out).unwrap();
        assert_eq!(back[0], ("resources.arsc".to_string(), vec![7; 300]));
        assert_eq!(
            back[1],
            ("lib/x86_64/liba.so".to_string(), b"from a file".to_vec())
        );
        let mut cut = std::fs::read(&out).unwrap();
        cut.truncate(cut.len() - 30);
        std::fs::write(&out, cut).unwrap();
        assert!(read_entries(&out).is_err());
    }
}
