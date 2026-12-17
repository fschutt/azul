//! The cache file of one root: our own binary format, little endian, versioned, one file per root.
//! It holds, for every source file, the path, the size, the modification time, the 64-bit content
//! hash and the result of the scan. A cache that is cut, corrupt, of another version or of another
//! root is dropped and the root is scanned again; reading never panics and never trusts a length.
//!
//! Layout: `AZCI`, version u32, scanner version u32, limits fingerprint u64, the time of writing
//! (ns since the epoch) u64, root path (u32 length, bytes), file count u32, the files, then the 64-bit hash of everything before it.
//! A file: rel path (u32 length, bytes), lang u8, size u64, mtime u64, hash u64, the scan.
//! A scan: lines u32, bytes u32, notes u32, package u32, doc start u32, doc end u32, string table,
//! item count u32, items (56 bytes each), use count u32, uses (28 bytes each).

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

use crate::hash::hash64;
use crate::limits::Limits;
use crate::model::*;
use crate::strings::*;

/// The version of the file format. A new number drops every older cache.
pub const CACHE_VERSION: u32 = 2;
/// The version of the scanners. Bump it when a scanner changes what it finds: old caches then rescan.
pub const SCANNER_VERSION: u32 = 1;

const MAGIC: &[u8; 4] = b"AZCI";

/// One file of the cache.
pub struct CachedFile {
    pub rel: String,
    pub size: u64,
    pub mtime_ns: u64,
    pub hash: u64,
    pub scan: FileScan,
}

/// Why a cache was not used. Data, not words.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CacheDrop {
    /// There is no cache file yet (the first start of this root).
    Missing,
    /// The file cannot be read.
    Unreadable,
    /// The first bytes are not ours.
    BadMagic,
    /// Written by another version of the format or of the scanners.
    OldVersion { found: u32 },
    /// Written for other limits (the file size cap, ...).
    LimitsChanged,
    /// Written for another root (a path hash collision).
    WrongRoot,
    /// The checksum does not match, or the file ends too early.
    Corrupt,
}

/// The fingerprint of what changes the result of a scan: the limits.
pub fn limits_fingerprint(l: &Limits) -> u64 {
    let mut b = Vec::with_capacity(48);
    b.extend_from_slice(&l.max_file_bytes.to_le_bytes());
    b.extend_from_slice(&l.max_line_bytes.to_le_bytes());
    b.extend_from_slice(&l.max_depth.to_le_bytes());
    b.extend_from_slice(&l.max_items_per_file.to_le_bytes());
    b.extend_from_slice(&l.max_tokens.to_le_bytes());
    b.extend_from_slice(&l.max_use_leaves.to_le_bytes());
    hash64(&b, 0x00_41_5a_43_49)
}

/// The name of the cache file of the root `root` inside `dir`.
pub fn cache_path(dir: &Path, root: &Path) -> PathBuf {
    let h = hash64(root.to_string_lossy().as_bytes(), 7);
    dir.join(format!("{:016x}.azci", h))
}

fn put_u32(out: &mut Vec<u8>, v: u32) {
    out.extend_from_slice(&v.to_le_bytes());
}

fn put_u64(out: &mut Vec<u8>, v: u64) {
    out.extend_from_slice(&v.to_le_bytes());
}

/// A file as the writer sees it: borrowed, so no scan is cloned. `scan: None` writes an empty
/// scan (an unsaved buffer, which the next start reads from disk again).
pub struct FileView<'a> {
    pub rel: &'a str,
    pub size: u64,
    pub mtime_ns: u64,
    pub hash: u64,
    pub scan: Option<&'a FileScan>,
    pub lang: Lang,
}

/// Serializes the files of a root.
pub fn encode_files<'a>(root: &Path, limits: &Limits, written_ns: u64, files: impl Iterator<Item = FileView<'a>>) -> Vec<u8> {
    let list: Vec<FileView<'a>> = files.collect();
    let mut out: Vec<u8> = Vec::with_capacity(1 << 20);
    out.extend_from_slice(MAGIC);
    put_u32(&mut out, CACHE_VERSION);
    put_u32(&mut out, SCANNER_VERSION);
    put_u64(&mut out, limits_fingerprint(limits));
    put_u64(&mut out, written_ns);
    let rp = root.to_string_lossy();
    put_u32(&mut out, rp.len() as u32);
    out.extend_from_slice(rp.as_bytes());
    put_u32(&mut out, list.len() as u32);
    let empty_strings = Interner::new();
    for f in &list {
        put_u32(&mut out, f.rel.len() as u32);
        out.extend_from_slice(f.rel.as_bytes());
        out.push(match f.lang {
            Lang::Rust => 1,
            Lang::Go => 2,
        });
        put_u64(&mut out, f.size);
        put_u64(&mut out, f.mtime_ns);
        put_u64(&mut out, f.hash);
        match f.scan {
            Some(s) => {
                put_u32(&mut out, s.lines);
                put_u32(&mut out, s.bytes);
                put_u32(&mut out, s.notes);
                put_u32(&mut out, s.package);
                put_u32(&mut out, s.file_doc_start);
                put_u32(&mut out, s.file_doc_end);
                put_u32(&mut out, s.bloom.len() as u32);
                for w in &s.bloom {
                    put_u64(&mut out, *w);
                }
                s.strings.write(&mut out);
                put_u32(&mut out, s.items.len() as u32);
                for it in &s.items {
                    out.push(it.kind as u8);
                    out.push(it.vis);
                    out.extend_from_slice(&it.flags.to_le_bytes());
                    out.extend_from_slice(&it.name_len.to_le_bytes());
                    out.extend_from_slice(&it.name_col.to_le_bytes());
                    for v in [it.name, it.parent, it.start, it.end, it.name_start, it.sig_end, it.line, it.line_end, it.doc_start, it.doc_end, it.extra, it.extra2] {
                        put_u32(&mut out, v);
                    }
                }
                put_u32(&mut out, s.uses.len() as u32);
                for u in &s.uses {
                    for v in [u.path, u.alias, u.parent, u.start, u.end, u.line] {
                        put_u32(&mut out, v);
                    }
                    out.extend_from_slice(&u.flags.to_le_bytes());
                    out.push(u.vis);
                    out.push(0);
                }
            }
            None => {
                // lines, bytes, notes, package, the two doc offsets, the length of the filter
                for _ in 0..7 {
                    put_u32(&mut out, 0);
                }
                empty_strings.write(&mut out);
                put_u32(&mut out, 0);
                put_u32(&mut out, 0);
            }
        }
    }
    let h = hash64(&out, 0x434b53);
    put_u64(&mut out, h);
    out
}

struct Cur<'a> {
    d: &'a [u8],
    at: usize,
}

impl<'a> Cur<'a> {
    fn u8(&mut self) -> Option<u8> {
        let b = *self.d.get(self.at)?;
        self.at += 1;
        Some(b)
    }
    fn u16(&mut self) -> Option<u16> {
        read_u16(self.d, &mut self.at)
    }
    fn u32(&mut self) -> Option<u32> {
        read_u32(self.d, &mut self.at)
    }
    fn u64(&mut self) -> Option<u64> {
        read_u64(self.d, &mut self.at)
    }
    fn bytes(&mut self, n: usize) -> Option<&'a [u8]> {
        let end = self.at.checked_add(n)?;
        let s = self.d.get(self.at..end)?;
        self.at = end;
        Some(s)
    }
}

/// Reads a cache. `Err` says why it cannot be used.
/// What a cache holds: the files and the time it was written.
pub struct Loaded {
    pub files: Vec<CachedFile>,
    pub written_ns: u64,
}

pub fn decode(data: &[u8], root: &Path, limits: &Limits) -> Result<Loaded, CacheDrop> {
    if data.len() < 12 || &data[..4] != MAGIC {
        return Err(CacheDrop::BadMagic);
    }
    let mut c = Cur { d: data, at: 4 };
    let version = c.u32().ok_or(CacheDrop::Corrupt)?;
    let scanner = c.u32().ok_or(CacheDrop::Corrupt)?;
    if version != CACHE_VERSION {
        return Err(CacheDrop::OldVersion { found: version });
    }
    if scanner != SCANNER_VERSION {
        return Err(CacheDrop::OldVersion { found: scanner });
    }
    // the checksum first: a flipped bit anywhere drops the cache before it can mislead a query
    if data.len() < 8 {
        return Err(CacheDrop::Corrupt);
    }
    let body = &data[..data.len() - 8];
    let mut ck = [0u8; 8];
    ck.copy_from_slice(&data[data.len() - 8..]);
    if hash64(body, 0x434b53) != u64::from_le_bytes(ck) {
        return Err(CacheDrop::Corrupt);
    }
    let fp = c.u64().ok_or(CacheDrop::Corrupt)?;
    if fp != limits_fingerprint(limits) {
        return Err(CacheDrop::LimitsChanged);
    }
    let written_ns = c.u64().ok_or(CacheDrop::Corrupt)?;
    let rl = c.u32().ok_or(CacheDrop::Corrupt)? as usize;
    let rp = c.bytes(rl).ok_or(CacheDrop::Corrupt)?;
    if rp != root.to_string_lossy().as_bytes() {
        return Err(CacheDrop::WrongRoot);
    }
    let n = c.u32().ok_or(CacheDrop::Corrupt)? as usize;
    let mut out = Vec::with_capacity(n.min(1 << 20));
    let end = body.len();
    for _ in 0..n {
        let l = c.u32().ok_or(CacheDrop::Corrupt)? as usize;
        let rel = std::str::from_utf8(c.bytes(l).ok_or(CacheDrop::Corrupt)?).map_err(|_| CacheDrop::Corrupt)?.to_string();
        let lang = match c.u8().ok_or(CacheDrop::Corrupt)? {
            1 => Lang::Rust,
            2 => Lang::Go,
            _ => return Err(CacheDrop::Corrupt),
        };
        let size = c.u64().ok_or(CacheDrop::Corrupt)?;
        let mtime_ns = c.u64().ok_or(CacheDrop::Corrupt)?;
        let hash = c.u64().ok_or(CacheDrop::Corrupt)?;
        let mut s = FileScan::new(lang);
        s.lines = c.u32().ok_or(CacheDrop::Corrupt)?;
        s.bytes = c.u32().ok_or(CacheDrop::Corrupt)?;
        s.notes = c.u32().ok_or(CacheDrop::Corrupt)?;
        s.package = c.u32().ok_or(CacheDrop::Corrupt)?;
        s.file_doc_start = c.u32().ok_or(CacheDrop::Corrupt)?;
        s.file_doc_end = c.u32().ok_or(CacheDrop::Corrupt)?;
        let nb = c.u32().ok_or(CacheDrop::Corrupt)? as usize;
        if nb.checked_mul(8).map(|b| c.at + b > end).unwrap_or(true) {
            return Err(CacheDrop::Corrupt);
        }
        s.bloom.reserve_exact(nb);
        for _ in 0..nb {
            s.bloom.push(c.u64().ok_or(CacheDrop::Corrupt)?);
        }
        s.strings = Interner::read(&data[..end], &mut c.at).ok_or(CacheDrop::Corrupt)?;
        let ni = c.u32().ok_or(CacheDrop::Corrupt)? as usize;
        if ni.checked_mul(56).map(|b| c.at + b > end).unwrap_or(true) {
            return Err(CacheDrop::Corrupt);
        }
        s.items.reserve_exact(ni);
        for _ in 0..ni {
            let kind = Kind::from_u8(c.u8().ok_or(CacheDrop::Corrupt)?).ok_or(CacheDrop::Corrupt)?;
            let vis = c.u8().ok_or(CacheDrop::Corrupt)?;
            let flags = c.u16().ok_or(CacheDrop::Corrupt)?;
            let name_len = c.u16().ok_or(CacheDrop::Corrupt)?;
            let name_col = c.u16().ok_or(CacheDrop::Corrupt)?;
            let mut v = [0u32; 12];
            for x in v.iter_mut() {
                *x = c.u32().ok_or(CacheDrop::Corrupt)?;
            }
            s.items.push(Item {
                kind,
                vis,
                flags,
                name_len,
                name_col,
                name: v[0],
                parent: v[1],
                start: v[2],
                end: v[3],
                name_start: v[4],
                sig_end: v[5],
                line: v[6],
                line_end: v[7],
                doc_start: v[8],
                doc_end: v[9],
                extra: v[10],
                extra2: v[11],
            });
        }
        let nu = c.u32().ok_or(CacheDrop::Corrupt)? as usize;
        if nu.checked_mul(28).map(|b| c.at + b > end).unwrap_or(true) {
            return Err(CacheDrop::Corrupt);
        }
        s.uses.reserve_exact(nu);
        for _ in 0..nu {
            let mut v = [0u32; 6];
            for x in v.iter_mut() {
                *x = c.u32().ok_or(CacheDrop::Corrupt)?;
            }
            let flags = c.u16().ok_or(CacheDrop::Corrupt)?;
            let vis = c.u8().ok_or(CacheDrop::Corrupt)?;
            c.u8().ok_or(CacheDrop::Corrupt)?;
            s.uses.push(UseRec { path: v[0], alias: v[1], parent: v[2], start: v[3], end: v[4], line: v[5], flags, vis });
        }
        // every id and parent must point inside the record: a cache that lies is dropped
        let nstr = s.strings.len() as u32;
        let ok_id = |id: u32| id <= nstr;
        for (i, it) in s.items.iter().enumerate() {
            if !ok_id(it.name) || !ok_id(it.extra) && it.kind != Kind::Mod || !ok_id(it.extra2) || (it.parent != NO_PARENT && it.parent as usize >= i) {
                return Err(CacheDrop::Corrupt);
            }
        }
        for u in &s.uses {
            if !ok_id(u.path) || !ok_id(u.alias) || (u.parent != NO_PARENT && u.parent as usize >= s.items.len()) {
                return Err(CacheDrop::Corrupt);
            }
        }
        s.strings.drop_table();
        out.push(CachedFile { rel, size, mtime_ns, hash, scan: s });
    }
    if c.at != end {
        return Err(CacheDrop::Corrupt);
    }
    Ok(Loaded { files: out, written_ns })
}

/// Reads the cache file of a root.
pub fn load(path: &Path, root: &Path, limits: &Limits) -> Result<Loaded, CacheDrop> {
    let data = match fs::read(path) {
        Ok(d) => d,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Err(CacheDrop::Missing),
        Err(_) => return Err(CacheDrop::Unreadable),
    };
    decode(&data, root, limits)
}

/// Writes `bytes` to `path`: a temporary file next to it, then a rename, so a reader never sees a
/// half-written cache. `tag` makes the temporary name unique for this writer.
pub fn write_atomic(path: &Path, bytes: &[u8], tag: u64) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        make_private_dirs(dir)?;
    }
    let tmp = path.with_extension(format!("tmp{:x}", tag));
    {
        let mut f = private_options().open(&tmp)?;
        f.write_all(bytes)?;
        f.flush()?;
    }
    match fs::rename(&tmp, path) {
        Ok(()) => Ok(()),
        Err(e) => {
            let _ = fs::remove_file(&tmp);
            Err(e)
        }
    }
}

/// Makes `dir` and the folders above it that are missing, for this user alone (`rwx------` on Unix,
/// whatever the umask is).
fn make_private_dirs(dir: &std::path::Path) -> std::io::Result<()> {
    let mut builder = std::fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    builder.create(dir)
}

/// Opens (and makes when new) a file for writing, for this user alone (`rw-------` on Unix, whatever
/// the umask is).
fn private_options() -> std::fs::OpenOptions {
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    options
}

#[cfg(test)]
#[path = "cache_test.rs"]
mod tests;
