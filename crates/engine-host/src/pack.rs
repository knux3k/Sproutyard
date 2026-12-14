//! Pack files: a game's files in one file, read through [`crate::files`] (decision 0558,
//! roadmap package AST-12).
//!
//! A shipped game reads its scenes, images, models and scripts from one pack instead of a
//! folder of loose files. The format is the project's own, small enough to read in full here:
//!
//! ```text
//! header   48 bytes  magic "SYPACK\r\n", version, flags, table offset and length, table CRC,
//!                    entry and blob counts, header CRC
//! blobs    ...       each file's bytes, stored or deflated, back to back
//! table    ...       blob records (offset, stored and raw length, codec, CRC, SHA-256), then
//!                    entries (kind, name, blob) sorted by kind and name
//! ```
//!
//! - **Content-hashed blobs.** Each blob carries the SHA-256 of its bytes; files with equal
//!   bytes share one blob. The hash is what a store patch compares.
//! - **Stable order.** Entries are sorted by name and blobs follow the first name that uses
//!   them, so changing one file changes that file's blob and nothing before it.
//! - **Integrity.** The header and the table carry CRC-32s checked when a pack is opened, and
//!   every blob's CRC is checked on every read, so a damaged pack gives an
//!   [`std::io::ErrorKind::InvalidData`] error that names the pack and the entry, never a
//!   panic or garbage. [`Pack::check`] also compares every blob with its SHA-256.
//! - **Prepared data.** Beside the files (kind [`Kind::File`]) a pack holds results made at
//!   build time (kind [`Kind::Prepared`], named `<what>/<key>`), which loaders look up by a
//!   key made from their input (decision 0559).
//!
//! Every length read from a pack is checked against the pack's size before anything is
//! allocated, so a hostile pack cannot ask for more memory than it holds (a deflated blob is
//! bounded by its recorded raw length, at most [`MAX_BLOB`]).
//!
//! In C terms: [`Pack`] owns the open file (behind a mutex, so the two reader threads of
//! [`crate::files::read_later`] seek and read one at a time) or the bytes of a pack held in
//! memory, plus the decoded table as two flat arrays; a read returns a new owned buffer.

use sha2::{Digest, Sha256};
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

/// The first 8 bytes of every pack. The `\r\n` catches a pack mangled by a text-mode copy.
pub const MAGIC: [u8; 8] = *b"SYPACK\r\n";
/// The format version this code writes and reads.
pub const VERSION: u32 = 1;
/// Header size in bytes.
pub const HEADER: u64 = 48;
/// The largest blob a pack may hold (raw bytes): 1 GiB.
pub const MAX_BLOB: u64 = 1 << 30;
/// The largest table a pack may hold: 64 MiB, far above a million entries.
pub const MAX_TABLE: u64 = 64 << 20;
/// Bytes per blob record in the table.
const BLOB_RECORD: usize = 64;
/// Longest entry name in bytes.
pub const MAX_NAME: usize = 1024;

/// What an entry is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Kind {
    /// A game file, named by its path relative to the game folder with `/` between parts.
    File,
    /// A result prepared at build time, named `<what>/<key>` (decision 0559).
    Prepared,
}

impl Kind {
    fn tag(self) -> u8 {
        match self {
            Kind::File => 0,
            Kind::Prepared => 1,
        }
    }

    fn from_tag(t: u8) -> Option<Self> {
        match t {
            0 => Some(Kind::File),
            1 => Some(Kind::Prepared),
            _ => None,
        }
    }
}

/// How a blob's bytes are stored.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Codec {
    /// As they are.
    Stored,
    /// Raw deflate (RFC 1951).
    Deflate,
}

impl Codec {
    fn tag(self) -> u8 {
        match self {
            Codec::Stored => 0,
            Codec::Deflate => 1,
        }
    }

    fn from_tag(t: u8) -> Option<Self> {
        match t {
            0 => Some(Codec::Stored),
            1 => Some(Codec::Deflate),
            _ => None,
        }
    }
}

/// One blob's record.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Blob {
    /// Byte offset in the pack.
    pub offset: u64,
    /// Bytes in the pack.
    pub stored: u64,
    /// Bytes once read.
    pub raw: u64,
    pub codec: Codec,
    /// CRC-32 of the stored bytes, checked on every read.
    pub crc: u32,
    /// SHA-256 of the raw bytes: the blob's identity.
    pub sha256: [u8; 32],
}

/// One entry: a name and the blob that holds its bytes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub kind: Kind,
    pub name: String,
    pub blob: u32,
}

/// Where a pack's bytes are.
enum Source {
    File(Mutex<std::fs::File>),
    Memory(Vec<u8>),
}

/// An opened pack: its table, and the file or bytes behind it.
pub struct Pack {
    /// The pack file, or a `memory:` label for a pack held in memory.
    label: PathBuf,
    source: Source,
    entries: Vec<Entry>,
    blobs: Vec<Blob>,
}

fn bad(label: &Path, what: impl std::fmt::Display) -> std::io::Error {
    std::io::Error::new(
        std::io::ErrorKind::InvalidData,
        format!("pack.corrupt: {}: {what}", label.display()),
    )
}

fn u32_at(b: &[u8], at: usize) -> u32 {
    let mut a = [0u8; 4];
    if let Some(s) = b.get(at..at + 4) {
        a.copy_from_slice(s);
    }
    u32::from_le_bytes(a)
}

fn u64_at(b: &[u8], at: usize) -> u64 {
    let mut a = [0u8; 8];
    if let Some(s) = b.get(at..at + 8) {
        a.copy_from_slice(s);
    }
    u64::from_le_bytes(a)
}

impl Pack {
    /// Opens a pack file and checks its header and table.
    pub fn open(path: &Path) -> std::io::Result<Self> {
        let mut file = std::fs::File::open(path)?;
        let len = file.metadata()?.len();
        let mut header = [0u8; HEADER as usize];
        if len < HEADER {
            return Err(bad(path, "shorter than its header"));
        }
        file.read_exact(&mut header)?;
        let (table_offset, table_len) = check_header(path, &header, len)?;
        let mut table = vec![0u8; usize::try_from(table_len).map_err(|_| bad(path, "table too big"))?];
        file.seek(SeekFrom::Start(table_offset))?;
        file.read_exact(&mut table)?;
        let (entries, blobs) = parse_table(path, &header, &table, table_offset)?;
        Ok(Self {
            label: path.to_path_buf(),
            source: Source::File(Mutex::new(file)),
            entries,
            blobs,
        })
    }

    /// A pack held in memory (a game with no disk to read from), checked like a file.
    pub fn from_bytes(label: &str, bytes: Vec<u8>) -> std::io::Result<Self> {
        let label = PathBuf::from(format!("memory:{label}"));
        let len = bytes.len() as u64;
        let header = bytes
            .get(..HEADER as usize)
            .ok_or_else(|| bad(&label, "shorter than its header"))?;
        let (table_offset, table_len) = check_header(&label, header, len)?;
        let (entries, blobs) = {
            let table =
                slice(&bytes, table_offset, table_len).ok_or_else(|| bad(&label, "table out of range"))?;
            parse_table(&label, header, table, table_offset)?
        };
        Ok(Self {
            label,
            source: Source::Memory(bytes),
            entries,
            blobs,
        })
    }

    /// The pack file, or `memory:<label>`.
    pub fn label(&self) -> &Path {
        &self.label
    }

    /// Every entry, sorted by kind and name.
    pub fn entries(&self) -> &[Entry] {
        &self.entries
    }

    /// Every blob record, in the order they are stored.
    pub fn blobs(&self) -> &[Blob] {
        &self.blobs
    }

    /// The entry of `kind` named `name`.
    pub fn find(&self, kind: Kind, name: &str) -> Option<&Entry> {
        self.entries
            .binary_search_by(|e| (e.kind, e.name.as_str()).cmp(&(kind, name)))
            .ok()
            .and_then(|i| self.entries.get(i))
    }

    /// The raw size of an entry's bytes.
    pub fn size_of(&self, entry: &Entry) -> u64 {
        self.blobs.get(entry.blob as usize).map_or(0, |b| b.raw)
    }

    /// Reads an entry's bytes, checking its CRC (and inflating it).
    pub fn read(&self, entry: &Entry) -> std::io::Result<Vec<u8>> {
        let blob = self
            .blobs
            .get(entry.blob as usize)
            .ok_or_else(|| bad(&self.label, format!("{} names a missing blob", entry.name)))?;
        let stored = self.stored_bytes(blob, &entry.name)?;
        if crc32fast::hash(&stored) != blob.crc {
            return Err(bad(
                &self.label,
                format!("{} is damaged (CRC differs)", entry.name),
            ));
        }
        match blob.codec {
            Codec::Stored => Ok(stored),
            Codec::Deflate => {
                let limit = usize::try_from(blob.raw).map_err(|_| bad(&self.label, "blob too big"))?;
                let raw = miniz_oxide::inflate::decompress_to_vec_with_limit(&stored, limit)
                    .map_err(|e| bad(&self.label, format!("{} does not inflate: {e:?}", entry.name)))?;
                if raw.len() as u64 != blob.raw {
                    return Err(bad(
                        &self.label,
                        format!("{} inflates to the wrong size", entry.name),
                    ));
                }
                Ok(raw)
            }
        }
    }

    fn stored_bytes(&self, blob: &Blob, name: &str) -> std::io::Result<Vec<u8>> {
        match &self.source {
            Source::Memory(bytes) => slice(bytes, blob.offset, blob.stored)
                .map(<[u8]>::to_vec)
                .ok_or_else(|| bad(&self.label, format!("{name} is out of range"))),
            Source::File(file) => {
                // Both lengths were checked against the file's size when it was opened.
                let mut out =
                    vec![0u8; usize::try_from(blob.stored).map_err(|_| bad(&self.label, "blob too big"))?];
                // A reader that panicked holding the lock leaves a whole file handle.
                let mut f = file.lock().unwrap_or_else(|e| e.into_inner());
                f.seek(SeekFrom::Start(blob.offset))?;
                f.read_exact(&mut out)
                    .map_err(|e| bad(&self.label, format!("{name} cannot be read: {e}")))?;
                Ok(out)
            }
        }
    }

    /// Reads every blob and compares it with its SHA-256: the names of the entries whose bytes
    /// are damaged, with why (empty for a whole pack).
    pub fn check(&self) -> Vec<String> {
        let mut out = Vec::new();
        for (i, blob) in self.blobs.iter().enumerate() {
            let Some(entry) = self.entries.iter().find(|e| e.blob as usize == i) else {
                continue;
            };
            match self.read(entry) {
                Ok(raw) => {
                    if Sha256::digest(&raw).as_slice() != blob.sha256 {
                        out.push(format!("{}: SHA-256 differs", entry.name));
                    }
                }
                Err(e) => out.push(format!("{}: {e}", entry.name)),
            }
        }
        out
    }
}

fn slice(bytes: &[u8], offset: u64, len: u64) -> Option<&[u8]> {
    let start = usize::try_from(offset).ok()?;
    let end = start.checked_add(usize::try_from(len).ok()?)?;
    bytes.get(start..end)
}

/// Checks the header of a pack of `len` bytes; returns the table's offset and length.
fn check_header(label: &Path, h: &[u8], len: u64) -> std::io::Result<(u64, u64)> {
    if h.get(..8) != Some(&MAGIC[..]) {
        return Err(bad(label, "not a pack (wrong magic bytes)"));
    }
    if crc32fast::hash(h.get(..44).unwrap_or_default()) != u32_at(h, 44) {
        return Err(bad(label, "the header is damaged"));
    }
    let version = u32_at(h, 8);
    if version != VERSION {
        return Err(bad(
            label,
            format!("format version {version}, this engine reads {VERSION}"),
        ));
    }
    let table_offset = u64_at(h, 16);
    let table_len = u64_at(h, 24);
    if table_offset < HEADER || table_len > MAX_TABLE || table_offset.checked_add(table_len) != Some(len) {
        return Err(bad(label, "the table is out of range"));
    }
    Ok((table_offset, table_len))
}

/// Decodes the table; every blob must lie between the header and the table.
fn parse_table(
    label: &Path,
    h: &[u8],
    table: &[u8],
    table_offset: u64,
) -> std::io::Result<(Vec<Entry>, Vec<Blob>)> {
    if crc32fast::hash(table) != u32_at(h, 32) {
        return Err(bad(label, "the table is damaged"));
    }
    let entry_count = u32_at(h, 36) as usize;
    let blob_count = u32_at(h, 40) as usize;
    let blob_bytes = blob_count
        .checked_mul(BLOB_RECORD)
        .filter(|n| *n <= table.len())
        .ok_or_else(|| bad(label, "more blobs than the table holds"))?;
    let mut blobs = Vec::with_capacity(blob_count);
    for r in table[..blob_bytes].as_chunks::<BLOB_RECORD>().0 {
        let codec = Codec::from_tag(r[24]).ok_or_else(|| bad(label, "unknown codec"))?;
        let mut sha256 = [0u8; 32];
        sha256.copy_from_slice(&r[32..64]);
        let blob = Blob {
            offset: u64_at(r, 0),
            stored: u64_at(r, 8),
            raw: u64_at(r, 16),
            codec,
            crc: u32_at(r, 28),
            sha256,
        };
        let inside = blob.offset >= HEADER
            && blob
                .offset
                .checked_add(blob.stored)
                .is_some_and(|e| e <= table_offset);
        if !inside || blob.raw > MAX_BLOB || (codec == Codec::Stored && blob.raw != blob.stored) {
            return Err(bad(label, "a blob is out of range"));
        }
        blobs.push(blob);
    }
    let mut rest = &table[blob_bytes..];
    // Each entry takes at least 7 bytes: a bound on the list before it is allocated.
    if entry_count > rest.len() / 7 + 1 {
        return Err(bad(label, "more entries than the table holds"));
    }
    let mut entries: Vec<Entry> = Vec::with_capacity(entry_count);
    for _ in 0..entry_count {
        let (&tag, after) = rest
            .split_first()
            .ok_or_else(|| bad(label, "the table ends early"))?;
        let kind = Kind::from_tag(tag).ok_or_else(|| bad(label, "unknown entry kind"))?;
        let n = after
            .get(..2)
            .map(|b| u16::from_le_bytes([b[0], b[1]]) as usize)
            .ok_or_else(|| bad(label, "the table ends early"))?;
        let name = after
            .get(2..2 + n)
            .ok_or_else(|| bad(label, "the table ends early"))?;
        let name = std::str::from_utf8(name).map_err(|_| bad(label, "a name is not UTF-8"))?;
        let blob = after
            .get(2 + n..6 + n)
            .map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
            .ok_or_else(|| bad(label, "the table ends early"))?;
        if blob as usize >= blobs.len() {
            return Err(bad(label, format!("{name} names a missing blob")));
        }
        let entry = Entry {
            kind,
            name: name.to_string(),
            blob,
        };
        if entries
            .last()
            .is_some_and(|p| (p.kind, p.name.as_str()) >= (entry.kind, entry.name.as_str()))
        {
            return Err(bad(label, "the entries are not sorted"));
        }
        entries.push(entry);
        rest = &after[6 + n..];
    }
    if !rest.is_empty() {
        return Err(bad(label, "bytes after the last entry"));
    }
    Ok((entries, blobs))
}

/// The key of a prepared result (decision 0559): the SHA-256, in hex, of its inputs in order,
/// each with its length before it so two splits of the same bytes differ.
pub fn key(parts: &[&[u8]]) -> String {
    let mut h = Sha256::new();
    for p in parts {
        h.update((p.len() as u64).to_le_bytes());
        h.update(p);
    }
    h.finalize().iter().map(|b| format!("{b:02x}")).collect()
}

/// Collects files and prepared results, then writes a pack.
#[derive(Default)]
pub struct Writer {
    /// (kind, name) to bytes; a BTreeMap keeps them in the order the table wants.
    items: std::collections::BTreeMap<(Kind, String), Vec<u8>>,
}

/// Blobs smaller than this stay stored: deflate saves too little on them.
const DEFLATE_FROM: usize = 64;

impl Writer {
    pub fn new() -> Self {
        Self::default()
    }

    /// Adds a game file (`name` relative to the game folder, `/` between parts). A second
    /// file of the same name replaces the first.
    pub fn file(&mut self, name: &str, bytes: Vec<u8>) -> std::io::Result<()> {
        self.add(Kind::File, name, bytes)
    }

    /// Adds a prepared result named `<what>/<key>` (decision 0559).
    pub fn prepared(&mut self, what: &str, key: &str, bytes: Vec<u8>) -> std::io::Result<()> {
        self.add(Kind::Prepared, &format!("{what}/{key}"), bytes)
    }

    fn add(&mut self, kind: Kind, name: &str, bytes: Vec<u8>) -> std::io::Result<()> {
        let invalid =
            |why: &str| std::io::Error::new(std::io::ErrorKind::InvalidInput, format!("{name}: {why}"));
        if name.is_empty() || name.len() > MAX_NAME {
            return Err(invalid("a name must be 1 to 1024 bytes"));
        }
        if name.contains('\\')
            || name.starts_with('/')
            || name.split('/').any(|p| p.is_empty() || p == "." || p == "..")
        {
            return Err(invalid("a name is a relative path with `/` between parts"));
        }
        if bytes.len() as u64 > MAX_BLOB {
            return Err(invalid("larger than 1 GiB"));
        }
        self.items.insert((kind, name.to_string()), bytes);
        Ok(())
    }

    /// Files added so far.
    pub fn len(&self) -> usize {
        self.items.len()
    }

    /// True when nothing was added.
    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    /// The pack's bytes. `deflate` packs each blob that shrinks by at least an eighth.
    pub fn to_bytes(&self, deflate: bool) -> Vec<u8> {
        let mut out = vec![0u8; HEADER as usize];
        let mut blobs: Vec<Blob> = Vec::new();
        let mut by_hash: std::collections::HashMap<[u8; 32], u32> = std::collections::HashMap::new();
        let mut entries: Vec<(Kind, &str, u32)> = Vec::with_capacity(self.items.len());
        for ((kind, name), raw) in &self.items {
            let mut sha256 = [0u8; 32];
            sha256.copy_from_slice(&Sha256::digest(raw));
            let index = match by_hash.get(&sha256) {
                Some(i) => *i,
                None => {
                    let packed = (deflate && raw.len() >= DEFLATE_FROM)
                        .then(|| miniz_oxide::deflate::compress_to_vec(raw, 6))
                        .filter(|p| p.len() <= raw.len() - raw.len() / 8);
                    let (codec, stored) = match &packed {
                        Some(p) => (Codec::Deflate, p.as_slice()),
                        None => (Codec::Stored, raw.as_slice()),
                    };
                    blobs.push(Blob {
                        offset: out.len() as u64,
                        stored: stored.len() as u64,
                        raw: raw.len() as u64,
                        codec,
                        crc: crc32fast::hash(stored),
                        sha256,
                    });
                    out.extend_from_slice(stored);
                    let i = (blobs.len() - 1) as u32;
                    by_hash.insert(sha256, i);
                    i
                }
            };
            entries.push((*kind, name.as_str(), index));
        }
        let table_offset = out.len() as u64;
        for b in &blobs {
            out.extend_from_slice(&b.offset.to_le_bytes());
            out.extend_from_slice(&b.stored.to_le_bytes());
            out.extend_from_slice(&b.raw.to_le_bytes());
            out.extend_from_slice(&[b.codec.tag(), 0, 0, 0]);
            out.extend_from_slice(&b.crc.to_le_bytes());
            out.extend_from_slice(&b.sha256);
        }
        for (kind, name, blob) in &entries {
            out.push(kind.tag());
            // Names are at most MAX_NAME bytes (checked in `add`).
            out.extend_from_slice(&(name.len() as u16).to_le_bytes());
            out.extend_from_slice(name.as_bytes());
            out.extend_from_slice(&blob.to_le_bytes());
        }
        let table_len = out.len() as u64 - table_offset;
        let table_crc = crc32fast::hash(&out[table_offset as usize..]);
        let mut h = [0u8; HEADER as usize];
        h[..8].copy_from_slice(&MAGIC);
        h[8..12].copy_from_slice(&VERSION.to_le_bytes());
        h[16..24].copy_from_slice(&table_offset.to_le_bytes());
        h[24..32].copy_from_slice(&table_len.to_le_bytes());
        h[32..36].copy_from_slice(&table_crc.to_le_bytes());
        h[36..40].copy_from_slice(&(entries.len() as u32).to_le_bytes());
        h[40..44].copy_from_slice(&(blobs.len() as u32).to_le_bytes());
        let header_crc = crc32fast::hash(&h[..44]);
        h[44..48].copy_from_slice(&header_crc.to_le_bytes());
        out[..HEADER as usize].copy_from_slice(&h);
        out
    }

    /// Writes the pack to `path` crash-safely ([`crate::write_replacing`]); returns its size.
    pub fn write(&self, path: &Path, deflate: bool) -> std::io::Result<u64> {
        crate::write_replacing(path, &self.to_bytes(deflate), None)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> Writer {
        let mut w = Writer::new();
        w.file("main.scene.json", br#"{"entities":[]}"#.repeat(20))
            .unwrap();
        w.file("art/a.png", vec![1, 2, 3]).unwrap();
        w.file("art/copy.png", vec![1, 2, 3]).unwrap();
        w.prepared("bc7", "00ff", vec![9; 100]).unwrap();
        w
    }

    #[test]
    fn writes_and_reads_back() {
        let bytes = sample().to_bytes(true);
        let pack = Pack::from_bytes("t", bytes).unwrap();
        assert_eq!(pack.entries().len(), 4);
        assert_eq!(pack.blobs().len(), 3, "equal bytes share a blob");
        let e = pack.find(Kind::File, "art/copy.png").unwrap();
        assert_eq!(pack.read(e).unwrap(), vec![1, 2, 3]);
        let s = pack.find(Kind::File, "main.scene.json").unwrap();
        assert_eq!(pack.read(s).unwrap(), br#"{"entities":[]}"#.repeat(20));
        assert_eq!(pack.blobs()[s.blob as usize].codec, Codec::Deflate);
        let p = pack.find(Kind::Prepared, "bc7/00ff").unwrap();
        assert_eq!(pack.read(p).unwrap(), vec![9; 100]);
        assert!(pack.find(Kind::File, "bc7/00ff").is_none());
        assert!(pack.check().is_empty());
    }

    #[test]
    fn the_same_files_give_the_same_bytes() {
        assert_eq!(sample().to_bytes(true), sample().to_bytes(true));
    }

    #[test]
    fn bad_names_are_refused() {
        let mut w = Writer::new();
        for name in ["", "/abs", "a/../b", "a//b", "a\\b", "./a"] {
            assert!(w.file(name, vec![]).is_err(), "{name}");
        }
    }

    #[test]
    fn damage_is_reported_not_crashed_on() {
        let good = sample().to_bytes(false);
        // Every single flipped byte is either caught or harmless (never a panic).
        for at in 0..good.len() {
            let mut b = good.clone();
            b[at] ^= 0x5a;
            match Pack::from_bytes("t", b) {
                Err(e) => assert_eq!(e.kind(), std::io::ErrorKind::InvalidData),
                Ok(p) => {
                    let broken: Vec<_> = p.entries().iter().filter(|e| p.read(e).is_err()).collect();
                    assert!(
                        !broken.is_empty() || !p.check().is_empty(),
                        "flip at {at} went unseen"
                    );
                    for e in broken {
                        assert!(p.read(e).unwrap_err().to_string().contains("pack.corrupt"));
                    }
                }
            }
        }
        // Cut short at every length.
        for n in 0..good.len() {
            assert!(Pack::from_bytes("t", good[..n].to_vec()).is_err());
        }
    }
}
