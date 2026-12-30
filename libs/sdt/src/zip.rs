//! The zip form of a `.sdt` file (section 2.2 of the design of 2026-12-16): one strict reader and one writer, our own code over the
//! inflate and deflate of `flate2`. A `.sdt` file is a zip file that any zip tool opens; this reader accepts only the shape the
//! packager writes:
//!
//! - the entries are `sdt.toml`, `sdt.sig`, then `files/PATH` sorted by the bytes of the name, then `variants/br|gzip|zstd/PATH`
//!   sorted the same way;
//! - method 0 (stored) and 8 (deflate), flag bit 11 (UTF-8 names) and no other flag, no encryption, no data descriptor, no disk
//!   other than 0, no comment, no extra field other than ZIP64, no link, no folder;
//! - the local headers and the data follow one another from the first byte to the central directory, with no byte unused and none
//!   shared, and every local header says what the central directory says;
//! - the caps of the [`Limits`] hold before any entry is read: entries, path-bytes, entry-bytes, unpacked-bytes (all site files
//!   together), ratio and meta-bytes. The bytes of an entry are counted while they are inflated and the count stops one byte over the
//!   number the header gives, so a header that lies about the size cannot make the reader write more than the cap.
//!
//! Every refusal is `sdt-zip-*` or `sdt-too-large` and names the entry. The signature and the digests are the business of
//! `sdtfile.rs`; this file knows names, sizes and the checksum of each entry.

use std::{
    collections::{HashMap, HashSet},
    io::{self, BufRead, Read, Write},
};

use flate2::{bufread::DeflateDecoder, write::DeflateEncoder, Compression, Crc};

use crate::{
    error::{Result, SdtError},
    limits::{bytes_text, raise_text, Limits, RATIO_EXEMPT_BYTES},
    path::{check_path, fold},
    source::ReadAt,
};

/// The name of the meta entry.
pub const META_ENTRY: &str = "sdt.toml";
/// The name of the signature entry.
pub const SIG_ENTRY: &str = "sdt.sig";
/// The most bytes of `sdt.sig`: the largest signature text of suite 3 (a 2,624-byte key and a 4,691-byte signature in hexadecimal) with room.
pub const MAX_SIG_BYTES: u64 = 32 * 1024;
/// The longest segment of a path, in bytes.
pub const MAX_SEGMENT_BYTES: usize = 255;

const LOCAL_SIG: u32 = 0x0403_4b50;
const CENTRAL_SIG: u32 = 0x0201_4b50;
const EOCD_SIG: u32 = 0x0605_4b50;
const EOCD64_SIG: u32 = 0x0606_4b50;
const LOCATOR_SIG: u32 = 0x0706_4b50;
const LOCAL_FIXED: usize = 30;
const CENTRAL_FIXED: usize = 46;
/// The most bytes of the ZIP64 field of an entry in the central directory: its head and three numbers.
const CENTRAL_EXTRA: usize = 28;
const EOCD_LEN: usize = 22;
const EOCD64_LEN: usize = 56;
const LOCATOR_LEN: usize = 20;
const FLAG_UTF8: u16 = 0x0800;
/// 1980-01-01: the time of every entry, so the same folder gives the same bytes.
const DOS_DATE: u16 = 0x0021;
const DOS_TIME: u16 = 0;
const MAX32: u32 = u32::MAX;
const MAX16: u16 = u16::MAX;
const ZIP64_ID: u16 = 1;
/// "Made by Unix, version 2.0": the high byte says which kind of attributes the entry has.
const MADE_BY_UNIX: u16 = 3 << 8;
const MODE_FILE: u32 = 0o100_644 << 16;
const CHUNK: usize = 64 * 1024;
const DIR_PREFIXES: [&str; 2] = ["files/", "variants/"];
/// `variants/gzip/` and one byte more than the longest folder of the variants: the room a name has beyond its site path.
const NAME_EXTRA_BYTES: usize = 14;

/// How the bytes of an entry are kept.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Method {
    /// Method 0.
    Stored,
    /// Method 8.
    Deflate,
}

impl Method {
    fn code(self) -> u16 {
        match self {
            Method::Stored => 0,
            Method::Deflate => 8,
        }
    }
}

/// How the writer keeps one entry.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Compress {
    /// Method 0.
    Stored,
    /// Method 8.
    Deflate,
    /// Method 8 when that is at least 5 percent smaller, else method 0.
    Smallest,
}

/// A precompressed copy of a file.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Variant {
    Br,
    Gzip,
    Zstd,
}

impl Variant {
    /// The three variants in the order of their folders.
    pub const ALL: [Variant; 3] = [Variant::Br, Variant::Gzip, Variant::Zstd];

    /// The folder under `variants/`.
    #[must_use]
    pub fn dir(self) -> &'static str {
        match self {
            Variant::Br => "br",
            Variant::Gzip => "gzip",
            Variant::Zstd => "zstd",
        }
    }

    /// The variant of a folder name.
    #[must_use]
    pub fn from_dir(dir: &str) -> Option<Variant> {
        Variant::ALL.into_iter().find(|variant| variant.dir() == dir)
    }
}

/// What an entry is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Part {
    /// `sdt.toml`.
    Meta,
    /// `sdt.sig`.
    Sig,
    /// `files/PATH`.
    File,
    /// `variants/KIND/PATH`.
    Variant(Variant),
}

/// The name of an entry as the format has it: the part and the site path (`/a/b.html`, empty for the two identity files).
///
/// # Errors
///
/// `sdt-zip-name` for a name that is none of the four forms or a path that the rules of a path refuse, `sdt-zip-folder` for a folder,
/// and `sdt-too-large` (path-bytes) for a path over the cap.
pub fn classify(name: &str, limits: &Limits) -> Result<(Part, String)> {
    if name == META_ENTRY {
        return Ok((Part::Meta, String::new()));
    }
    if name == SIG_ENTRY {
        return Ok((Part::Sig, String::new()));
    }
    let bad = |why: &str| SdtError::zip("sdt-zip-name", format!("the entry {name:?} {why}"));
    if name.is_empty() {
        return Err(SdtError::zip("sdt-zip-name", "an entry has an empty name"));
    }
    if name.ends_with('/') {
        return Err(SdtError::zip("sdt-zip-folder", format!("the entry {name} is a folder: a .sdt file holds files only, each under its own name")));
    }
    if name.starts_with('/') {
        return Err(bad("is an absolute name: the names start with files/ or variants/"));
    }
    let bytes = name.as_bytes();
    if bytes.len() >= 2 && bytes[1] == b':' && bytes[0].is_ascii_alphabetic() {
        return Err(bad("starts with a drive letter: the names start with files/ or variants/"));
    }
    let (part, rest) = if let Some(rest) = name.strip_prefix(DIR_PREFIXES[0]) {
        (Part::File, rest)
    } else if let Some(after) = name.strip_prefix(DIR_PREFIXES[1]) {
        let (dir, rest) = after.split_once('/').ok_or_else(|| bad("names no file under variants/KIND/"))?;
        let variant = Variant::from_dir(dir).ok_or_else(|| bad(&format!("is under variants/{dir}/, and the folders of variants are br, gzip and zstd")))?;
        (Part::Variant(variant), rest)
    } else {
        return Err(bad("is none of sdt.toml, sdt.sig, files/PATH and variants/KIND/PATH"));
    };
    let site_path = format!("/{rest}");
    if site_path.len() > limits.path_bytes {
        return Err(SdtError::cap(
            "path-bytes",
            format!("the path {site_path} is {} bytes", site_path.len()),
            raise_text(limits.path_bytes as u64, site_path.len() as u64, crate::limits::HARD_PATH_BYTES as u64, false),
            "shorten the folder names",
        ));
    }
    check_path(&site_path, limits.path_bytes).map_err(|error| SdtError::zip("sdt-zip-name", format!("the entry {name:?} has a path that is refused: {}", error.detail)))?;
    if rest.split('/').any(|segment| segment.len() > MAX_SEGMENT_BYTES) {
        return Err(bad(&format!("has a folder or file name of more than {MAX_SEGMENT_BYTES} bytes")));
    }
    Ok((part, site_path))
}

/// One entry of a zip file that passed the checks of [`open`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ZipEntry {
    /// The name in the zip file.
    pub name: String,
    pub part: Part,
    /// The path of a site file (`/a/b.html`); empty for `sdt.toml` and `sdt.sig`.
    pub path: String,
    pub method: Method,
    /// The CRC-32 of the unpacked bytes.
    pub crc: u32,
    /// The bytes in the file.
    pub packed: u64,
    /// The bytes unpacked, as the header says; [`read_entry`] checks it by counting.
    pub unpacked: u64,
    /// Where the local header starts.
    pub header_offset: u64,
    /// Where the bytes of the entry start.
    pub data_offset: u64,
}

/// The entries of a zip file, in the order of the file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ZipIndex {
    pub entries: Vec<ZipEntry>,
    /// The size of the file.
    pub size: u64,
}

impl ZipIndex {
    /// The entry of a name.
    #[must_use]
    pub fn find(&self, name: &str) -> Option<&ZipEntry> {
        if let Some(entry) = self.entries.iter().take(2).find(|entry| entry.name == name) {
            return Some(entry);
        }
        let rest = self.entries.get(2..)?;
        rest.binary_search_by(|entry| entry.name.as_bytes().cmp(name.as_bytes())).ok().map(|at| &rest[at])
    }
}

fn le16(bytes: &[u8], at: usize) -> u16 {
    u16::from_le_bytes([bytes[at], bytes[at + 1]])
}

fn le32(bytes: &[u8], at: usize) -> u32 {
    u32::from_le_bytes([bytes[at], bytes[at + 1], bytes[at + 2], bytes[at + 3]])
}

fn le64(bytes: &[u8], at: usize) -> u64 {
    let mut word = [0u8; 8];
    word.copy_from_slice(&bytes[at..at + 8]);
    u64::from_le_bytes(word)
}

fn count_text(n: u64) -> String {
    let digits = n.to_string();
    let mut out = String::new();
    for (at, digit) in digits.chars().enumerate() {
        if at > 0 && (digits.len() - at).is_multiple_of(3) {
            out.push(',');
        }
        out.push(digit);
    }
    out
}

/// Reads a range of the source in chunks, so the central directory is never held whole.
struct Seq<'a, R: ReadAt + ?Sized> {
    source: &'a R,
    buf: Vec<u8>,
    used: usize,
    next: u64,
    end: u64,
}

impl<'a, R: ReadAt + ?Sized> Seq<'a, R> {
    fn new(source: &'a R, start: u64, end: u64) -> Self {
        Seq { source, buf: Vec::new(), used: 0, next: start, end }
    }

    fn take(&mut self, n: usize) -> Result<&[u8]> {
        let have = self.buf.len() - self.used;
        if have < n {
            self.buf.drain(..self.used);
            self.used = 0;
            let missing = (n - have) as u64;
            if self.end - self.next < missing {
                return Err(SdtError::zip("sdt-zip-directory", "the central directory ends inside an entry"));
            }
            let want = missing.max(CHUNK as u64).min(self.end - self.next);
            let old = self.buf.len();
            self.buf.resize(old + want as usize, 0);
            self.source.read_at(self.next, &mut self.buf[old..])?;
            self.next += want;
        }
        let start = self.used;
        self.used += n;
        Ok(&self.buf[start..start + n])
    }

    fn at_end(&self) -> bool {
        self.used == self.buf.len() && self.next == self.end
    }
}

/// The three numbers of an end record, read from the end record of ZIP64 when the plain one says so.
struct Directory {
    entries: u64,
    size: u64,
    offset: u64,
    /// Where the directory has to end: the start of the records that follow it.
    end: u64,
}

fn read_directory<R: ReadAt + ?Sized>(source: &R, size: u64) -> Result<Directory> {
    if size < EOCD_LEN as u64 {
        return Err(SdtError::zip("sdt-zip-short", format!("the file is {size} bytes, shorter than the end record of a zip file ({EOCD_LEN} bytes)")));
    }
    let mut end = [0u8; EOCD_LEN];
    source.read_at(size - EOCD_LEN as u64, &mut end)?;
    if le32(&end, 0) != EOCD_SIG {
        return Err(SdtError::zip("sdt-zip-end", "the file does not end with the end record of a zip file (a zip comment or bytes after the last entry are refused)"));
    }
    if le16(&end, 20) != 0 {
        return Err(SdtError::zip("sdt-zip-comment", "the file has a zip comment, which is refused"));
    }
    if le16(&end, 4) != 0 || le16(&end, 6) != 0 {
        return Err(SdtError::zip("sdt-zip-disk", "the file is one part of a zip file that spans several disks, which is refused"));
    }
    let (here, total) = (le16(&end, 8), le16(&end, 10));
    let (cd_size, cd_offset) = (le32(&end, 12), le32(&end, 16));
    let wide = total == MAX16 || here == MAX16 || cd_size == MAX32 || cd_offset == MAX32;
    if !wide {
        if here != total {
            return Err(SdtError::zip("sdt-zip-disk", "the end record counts the entries of this disk and of all disks differently"));
        }
        let (size_of_cd, at) = (u64::from(cd_size), u64::from(cd_offset));
        let ends = size - EOCD_LEN as u64;
        if at.checked_add(size_of_cd) != Some(ends) {
            return Err(SdtError::zip("sdt-zip-directory", "the central directory does not end where the end record starts (bytes between them, or a directory outside the file)"));
        }
        return Ok(Directory { entries: u64::from(total), size: size_of_cd, offset: at, end: ends });
    }
    let fixed = (EOCD_LEN + LOCATOR_LEN + EOCD64_LEN) as u64;
    if size < fixed {
        return Err(SdtError::zip("sdt-zip-short", "the end record asks for ZIP64 and the file is too short to hold its records"));
    }
    let mut locator = [0u8; LOCATOR_LEN];
    source.read_at(size - (EOCD_LEN + LOCATOR_LEN) as u64, &mut locator)?;
    if le32(&locator, 0) != LOCATOR_SIG || le32(&locator, 4) != 0 || le32(&locator, 16) != 1 {
        return Err(SdtError::zip("sdt-zip-zip64", "the end record asks for ZIP64 and the locator of the ZIP64 end record is missing or names another disk"));
    }
    let at64 = le64(&locator, 8);
    if at64.checked_add(EOCD64_LEN as u64) != Some(size - (EOCD_LEN + LOCATOR_LEN) as u64) {
        return Err(SdtError::zip("sdt-zip-zip64", "the ZIP64 end record is not right before its locator (an extensible data sector or bytes between them are refused)"));
    }
    let mut record = [0u8; EOCD64_LEN];
    source.read_at(at64, &mut record)?;
    if le32(&record, 0) != EOCD64_SIG || le64(&record, 4) != (EOCD64_LEN - 12) as u64 || le32(&record, 16) != 0 || le32(&record, 20) != 0 {
        return Err(SdtError::zip("sdt-zip-zip64", "the ZIP64 end record is not the plain one (an extensible data sector or another disk)"));
    }
    let (entries_here, entries, cd_size64, cd_offset64) = (le64(&record, 24), le64(&record, 32), le64(&record, 40), le64(&record, 48));
    if entries_here != entries {
        return Err(SdtError::zip("sdt-zip-disk", "the ZIP64 end record counts the entries of this disk and of all disks differently"));
    }
    let same = (total == MAX16 || u64::from(total) == entries) && (cd_size == MAX32 || u64::from(cd_size) == cd_size64) && (cd_offset == MAX32 || u64::from(cd_offset) == cd_offset64);
    if !same {
        return Err(SdtError::zip("sdt-zip-zip64", "the end record and the ZIP64 end record give different numbers"));
    }
    if cd_offset64.checked_add(cd_size64) != Some(at64) {
        return Err(SdtError::zip("sdt-zip-directory", "the central directory does not end where the ZIP64 end record starts"));
    }
    Ok(Directory { entries, size: cd_size64, offset: cd_offset64, end: at64 })
}

/// The values a ZIP64 extra field holds, for the header fields that are at their maximum, in the order of the format.
fn zip64_values(label: &str, extra: &[u8], need: [bool; 3]) -> Result<[u64; 3]> {
    let wanted = need.iter().filter(|needed| **needed).count();
    if extra.is_empty() {
        return if wanted == 0 { Ok([0; 3]) } else { Err(SdtError::zip("sdt-zip-zip64", format!("{label} has a size or an offset at its maximum and no ZIP64 field to say the real number"))) };
    }
    if extra.len() < 4 {
        return Err(SdtError::zip("sdt-zip-extra", format!("{label} has an extra field that ends inside its header")));
    }
    let (id, len) = (le16(extra, 0), usize::from(le16(extra, 2)));
    if id != ZIP64_ID || extra.len() != 4 + len {
        return Err(SdtError::zip("sdt-zip-extra", format!("{label} has an extra field (id {id:#06x}, {} bytes) and only one ZIP64 field is read", extra.len())));
    }
    if wanted == 0 || len != 8 * wanted {
        return Err(SdtError::zip("sdt-zip-zip64", format!("{label} has a ZIP64 field of {len} bytes where its header needs {} bytes", 8 * wanted)));
    }
    let mut out = [0u64; 3];
    let mut at = 4;
    for (slot, needed) in out.iter_mut().zip(need) {
        if needed {
            *slot = le64(extra, at);
            at += 8;
        }
    }
    Ok(out)
}

struct Central {
    entry: ZipEntry,
    flags: u16,
    time: u16,
    date: u16,
    big_sizes: bool,
}

fn read_central(seq: &mut Seq<'_, impl ReadAt + ?Sized>, number: usize, limits: &Limits) -> Result<Central> {
    let mut head = [0u8; CENTRAL_FIXED];
    head.copy_from_slice(seq.take(CENTRAL_FIXED)?);
    let label_number = format!("entry {}", number + 1);
    if le32(&head, 0) != CENTRAL_SIG {
        return Err(SdtError::zip("sdt-zip-directory", format!("{label_number} of the central directory does not start with its signature")));
    }
    let (name_len, extra_len, comment_len) = (usize::from(le16(&head, 28)), usize::from(le16(&head, 30)), usize::from(le16(&head, 32)));
    if name_len == 0 || name_len > limits.path_bytes + NAME_EXTRA_BYTES {
        return Err(SdtError::zip("sdt-zip-name", format!("{label_number} has a name of {name_len} bytes: a name is 1 to {} bytes", limits.path_bytes + NAME_EXTRA_BYTES)));
    }
    let name_bytes = seq.take(name_len)?.to_vec();
    let extra = seq.take(extra_len)?.to_vec();
    seq.take(comment_len)?;
    let name = String::from_utf8(name_bytes).map_err(|_| SdtError::zip("sdt-zip-name", format!("{label_number} has a name that is not UTF-8")))?;
    let label = format!("the entry {name}");
    let (made_by, needed, flags, method_code) = (le16(&head, 4), le16(&head, 6), le16(&head, 8), le16(&head, 10));
    if flags & 1 != 0 || method_code == 99 {
        return Err(SdtError::zip("sdt-zip-encrypted", format!("{label} is encrypted, which is refused")));
    }
    if flags & 8 != 0 {
        return Err(SdtError::zip("sdt-zip-descriptor", format!("{label} uses a data descriptor, which is refused: its sizes are in its header")));
    }
    if flags & !FLAG_UTF8 != 0 {
        return Err(SdtError::zip("sdt-zip-flags", format!("{label} sets the flag bits {:#06x}, and only bit 11 (UTF-8 names) is read", flags & !FLAG_UTF8)));
    }
    if flags & FLAG_UTF8 == 0 {
        return Err(SdtError::zip("sdt-zip-flags", format!("{label} does not mark its name as UTF-8 (flag bit 11)")));
    }
    let method = match method_code {
        0 => Method::Stored,
        8 => Method::Deflate,
        other => return Err(SdtError::zip("sdt-zip-method", format!("{label} uses the compression method {other}, and only 0 (stored) and 8 (deflate) are read"))),
    };
    if needed > 45 {
        return Err(SdtError::zip("sdt-zip-version", format!("{label} needs version {} of the zip format, and this reader knows up to 4.5", needed / 10)));
    }
    if le16(&head, 34) != 0 {
        return Err(SdtError::zip("sdt-zip-disk", format!("{label} starts on another disk, which is refused")));
    }
    if comment_len != 0 {
        return Err(SdtError::zip("sdt-zip-comment", format!("{label} has a comment, which is refused")));
    }
    let attrs = le32(&head, 38);
    if made_by >> 8 == 3 {
        let kind = (attrs >> 16) & 0o170_000;
        match kind {
            0 | 0o100_000 => {}
            0o120_000 => return Err(SdtError::zip("sdt-zip-link", format!("{label} is a symbolic link, which is refused: a .sdt file holds files only"))),
            0o040_000 => return Err(SdtError::zip("sdt-zip-folder", format!("{label} is a folder, which is refused: a .sdt file holds files only"))),
            other => return Err(SdtError::zip("sdt-zip-link", format!("{label} is a device, a pipe or a socket (mode {other:#o}), which is refused"))),
        }
    }
    if attrs & 0x10 != 0 {
        return Err(SdtError::zip("sdt-zip-folder", format!("{label} is marked as a folder, which is refused: a .sdt file holds files only")));
    }
    if attrs & 0x400 != 0 {
        return Err(SdtError::zip("sdt-zip-link", format!("{label} is a reparse point (a link of Windows), which is refused")));
    }
    let (part, path) = classify(&name, limits)?;
    let (crc, packed32, unpacked32, offset32) = (le32(&head, 16), le32(&head, 20), le32(&head, 24), le32(&head, 42));
    let need = [unpacked32 == MAX32, packed32 == MAX32, offset32 == MAX32];
    let wide = zip64_values(&label, &extra, need)?;
    let big_sizes = need[0] || need[1];
    let unpacked = if need[0] { wide[0] } else { u64::from(unpacked32) };
    let packed = if need[1] { wide[1] } else { u64::from(packed32) };
    let header_offset = if need[2] { wide[2] } else { u64::from(offset32) };
    if method == Method::Stored && packed != unpacked {
        return Err(SdtError::zip("sdt-zip-size", format!("{label} is stored and its packed size {packed} differs from its unpacked size {unpacked}")));
    }
    Ok(Central {
        entry: ZipEntry { name, part, path, method, crc, packed, unpacked, header_offset, data_offset: 0 },
        flags,
        time: le16(&head, 12),
        date: le16(&head, 14),
        big_sizes,
    })
}

/// The caps that hold for one entry before it is read (sizes from the header) and again for what was written.
fn check_entry_caps(entry: &ZipEntry, limits: &Limits) -> Result<()> {
    let hard = Limits::hard();
    let (cap, setting, hard_cap) = match entry.part {
        Part::Meta => (limits.meta_bytes as u64, "meta-bytes", hard.meta_bytes as u64),
        Part::Sig => {
            if entry.unpacked > MAX_SIG_BYTES {
                return Err(SdtError::zip("sdt-zip-size", format!("{} is {} bytes, and a signature text is at most {MAX_SIG_BYTES}", entry.name, entry.unpacked)));
            }
            return Ok(());
        }
        Part::File | Part::Variant(_) => (limits.entry_bytes, "entry-bytes", hard.entry_bytes),
    };
    if entry.unpacked > cap {
        let head = if entry.part == Part::Meta {
            format!("{} is {} and the digest list and the tables of a site are that large", entry.name, bytes_text(entry.unpacked))
        } else {
            format!("{} unpacks to more than {}", entry.name, bytes_text(cap))
        };
        return Err(SdtError::cap(setting, head, raise_text(cap, entry.unpacked, hard_cap, true), ""));
    }
    if entry.unpacked >= RATIO_EXEMPT_BYTES {
        let ratio = if entry.packed == 0 { u64::MAX } else { entry.unpacked.div_ceil(entry.packed) };
        if entry.packed == 0 || entry.unpacked > limits.ratio.saturating_mul(entry.packed) {
            let shown = if entry.packed == 0 { "more than any ratio".to_string() } else { format!("{ratio} to 1") };
            return Err(SdtError::cap(
                "ratio",
                format!("{} packs {shown} and the limit of ratio is {}", entry.name, limits.ratio),
                raise_text(limits.ratio, ratio, hard.ratio, false),
                "store the file as it is",
            ));
        }
    }
    Ok(())
}

/// Opens a zip file: reads the end record and the central directory, checks every rule of the module header and reads every local
/// header. No entry is inflated.
///
/// # Errors
///
/// `sdt-zip-*` for a file that is not in the shape this module describes, `sdt-too-large` for a cap, `sdt-io` for bytes that cannot be read.
pub fn open<R: ReadAt + ?Sized>(source: &R, limits: &Limits) -> Result<ZipIndex> {
    let size = source.len()?;
    if size > limits.container_bytes {
        return Err(SdtError::cap(
            "container-bytes",
            format!("the file is {} and over {}", bytes_text(size), bytes_text(limits.container_bytes)),
            raise_text(limits.container_bytes, size, Limits::hard().container_bytes, true),
            "",
        ));
    }
    let directory = read_directory(source, size)?;
    let most = 4 * limits.entries as u64 + 2;
    if directory.entries > most {
        return Err(SdtError::cap(
            "entries",
            format!("the file has {} entries and a file of at most {} site files has at most {} (the files, three variants of each, sdt.toml and sdt.sig)", count_text(directory.entries), count_text(limits.entries as u64), count_text(most)),
            raise_text(limits.entries as u64, directory.entries / 4, Limits::hard().entries as u64, false),
            "exclude files in [package]",
        ));
    }
    let least = (CENTRAL_FIXED + 1) as u64;
    if directory.size < directory.entries.saturating_mul(least) {
        return Err(SdtError::zip("sdt-zip-directory", format!("the central directory is {} bytes and {} entries need at least {} bytes", directory.size, count_text(directory.entries), directory.entries.saturating_mul(least))));
    }
    // The names are read before the signature is, and they are kept. Each of them stands in the digest list of sdt.toml too, so a file whose names are
    // longer than sdt.toml may be is not worth reading: it would be refused after gigabytes of names.
    let names = directory.size.saturating_sub(directory.entries.saturating_mul((CENTRAL_FIXED + CENTRAL_EXTRA) as u64));
    if names > limits.meta_bytes as u64 {
        return Err(SdtError::cap(
            "meta-bytes",
            format!("the names of the entries are at least {}, and {META_ENTRY}, which lists each of them, is at most {}", bytes_text(names), bytes_text(limits.meta_bytes as u64)),
            raise_text(limits.meta_bytes as u64, names, Limits::hard().meta_bytes as u64, true),
            "",
        ));
    }
    if directory.offset > directory.end || directory.end > size {
        return Err(SdtError::zip("sdt-zip-directory", "the central directory lies outside the file"));
    }
    let mut seq = Seq::new(source, directory.offset, directory.offset + directory.size);
    let mut entries: Vec<ZipEntry> = Vec::with_capacity(usize::try_from(directory.entries).unwrap_or(0));
    let mut centrals: Vec<Central> = Vec::new();
    let mut folded: HashMap<String, usize> = HashMap::new();
    let mut files = 0usize;
    let mut total = 0u64;
    for number in 0..usize::try_from(directory.entries).unwrap_or(usize::MAX) {
        let central = read_central(&mut seq, number, limits)?;
        let entry = &central.entry;
        match (number, entry.part) {
            (0, Part::Meta) | (1, Part::Sig) => {}
            (0, _) => return Err(SdtError::zip("sdt-zip-order", format!("the first entry is {}, and the first entry of a .sdt file is {META_ENTRY}", entry.name))),
            (1, _) => return Err(SdtError::zip("sdt-zip-order", format!("the second entry is {}, and the second entry of a .sdt file is {SIG_ENTRY}", entry.name))),
            (_, Part::Meta | Part::Sig) => return Err(SdtError::zip("sdt-zip-order", format!("{} is the entry {} and belongs at the start of the file", entry.name, number + 1))),
            (_, _) => {
                let before = &entries[number - 1];
                if number > 2 && entry.name.as_bytes() <= before.name.as_bytes() {
                    let why = if entry.name == before.name { "twice" } else { "after a name that sorts later" };
                    return Err(SdtError::zip(
                        "sdt-zip-order",
                        format!("the entry {} comes {why} (after {}): the entries are sdt.toml, sdt.sig, files/ sorted by the bytes of the name, then variants/ sorted the same way", entry.name, before.name),
                    ));
                }
            }
        }
        if let Some(twin) = folded.insert(fold(&entry.name), number) {
            return Err(SdtError::zip("sdt-zip-twin", format!("the entries {} and {} are one name on a disk that folds case: rename one", entries[twin].name, entry.name)));
        }
        check_entry_caps(entry, limits)?;
        if entry.part == Part::File {
            files += 1;
            total = total.saturating_add(entry.unpacked);
            if files > limits.entries {
                return Err(SdtError::cap(
                    "entries",
                    format!("the file holds more than {} site files, the entry {} is the next one", count_text(limits.entries as u64), entry.name),
                    raise_text(limits.entries as u64, (files as u64).max(directory.entries.saturating_sub(2) / 4), Limits::hard().entries as u64, false),
                    "exclude files in [package]",
                ));
            }
            if total > limits.unpacked_bytes {
                return Err(SdtError::cap(
                    "unpacked-bytes",
                    format!("the files unpack to more than {}", bytes_text(limits.unpacked_bytes)),
                    raise_text(limits.unpacked_bytes, total, Limits::hard().unpacked_bytes, true),
                    "",
                ));
            }
        }
        entries.push(entry.clone());
        centrals.push(central);
    }
    if !seq.at_end() {
        return Err(SdtError::zip("sdt-zip-directory", "the central directory has bytes after its last entry"));
    }
    if entries.len() < 2 {
        return Err(SdtError::zip("sdt-zip-order", format!("the file has {} entries, and a .sdt file starts with {META_ENTRY} and {SIG_ENTRY}", entries.len())));
    }
    if total >= RATIO_EXEMPT_BYTES && total > limits.ratio.saturating_mul(size) {
        let ratio = total.div_ceil(size.max(1));
        return Err(SdtError::cap(
            "ratio",
            format!("the files unpack to {} from a file of {}, {ratio} to 1, and the limit of ratio is {}", bytes_text(total), bytes_text(size), limits.ratio),
            raise_text(limits.ratio, ratio, Limits::hard().ratio, false),
            "store the files as they are",
        ));
    }
    let mut next = 0u64;
    for (at, central) in centrals.iter().enumerate() {
        let entry = &central.entry;
        if entry.header_offset != next {
            let why = if entry.header_offset < next { "overlaps the entry before it" } else { "does not start where the entry before it ends (unused bytes lie between them)" };
            return Err(SdtError::zip("sdt-zip-layout", format!("the entry {} starts at byte {} and {why}, which ends at byte {next}", entry.name, entry.header_offset)));
        }
        let data_offset = check_local(source, central, size)?;
        let end = data_offset.checked_add(entry.packed).filter(|end| *end <= directory.offset);
        let Some(end) = end else {
            return Err(SdtError::zip("sdt-zip-layout", format!("the bytes of the entry {} run past the central directory (its header says {} packed bytes)", entry.name, entry.packed)));
        };
        next = end;
        entries[at].data_offset = data_offset;
    }
    if next != directory.offset {
        return Err(SdtError::zip("sdt-zip-layout", format!("the last entry ends at byte {next} and the central directory starts at byte {}: unused bytes lie between them", directory.offset)));
    }
    Ok(ZipIndex { entries, size })
}

/// Reads the local header of an entry, checks it against the central directory, and returns where the bytes start.
fn check_local<R: ReadAt + ?Sized>(source: &R, central: &Central, size: u64) -> Result<u64> {
    let entry = &central.entry;
    let label = format!("the entry {}", entry.name);
    let room = |need: u64| -> Result<()> {
        if entry.header_offset.checked_add(need).is_none_or(|end| end > size) {
            Err(SdtError::zip("sdt-zip-layout", format!("{label} has its local header outside the file")))
        } else {
            Ok(())
        }
    };
    room(LOCAL_FIXED as u64)?;
    let mut head = [0u8; LOCAL_FIXED];
    source.read_at(entry.header_offset, &mut head)?;
    if le32(&head, 0) != LOCAL_SIG {
        return Err(SdtError::zip("sdt-zip-header", format!("{label} has no local header where the central directory says")));
    }
    let (name_len, extra_len) = (usize::from(le16(&head, 26)), usize::from(le16(&head, 28)));
    room((LOCAL_FIXED + name_len + extra_len) as u64)?;
    let mut tail = vec![0u8; name_len + extra_len];
    source.read_at(entry.header_offset + LOCAL_FIXED as u64, &mut tail)?;
    let differs = |what: &str| SdtError::zip("sdt-zip-header", format!("{label} has a local header that differs from the central directory in {what}"));
    if &tail[..name_len] != entry.name.as_bytes() {
        return Err(differs("its name"));
    }
    if le16(&head, 6) != central.flags {
        return Err(differs("its flags"));
    }
    if le16(&head, 8) != entry.method.code() {
        return Err(differs("its method"));
    }
    if le16(&head, 10) != central.time || le16(&head, 12) != central.date {
        return Err(differs("its time"));
    }
    if le16(&head, 4) > 45 {
        return Err(differs("the version it needs"));
    }
    if le32(&head, 14) != entry.crc {
        return Err(differs("its checksum"));
    }
    let (packed32, unpacked32) = (le32(&head, 18), le32(&head, 22));
    let need = [unpacked32 == MAX32, packed32 == MAX32, false];
    if need[0] != need[1] || need[0] != central.big_sizes {
        return Err(differs("whether its sizes are in a ZIP64 field"));
    }
    let wide = zip64_values(&label, &tail[name_len..], if need[0] { [true, true, false] } else { [false; 3] })?;
    let (unpacked, packed) = if need[0] { (wide[0], wide[1]) } else { (u64::from(unpacked32), u64::from(packed32)) };
    if unpacked != entry.unpacked || packed != entry.packed {
        return Err(differs("its sizes"));
    }
    Ok(entry.header_offset + (LOCAL_FIXED + name_len + extra_len) as u64)
}

/// The bytes of one entry, as a reader for the decoder; it knows where the entry ends.
struct Packed<'a, R: ReadAt + ?Sized> {
    source: &'a R,
    at: u64,
    left: u64,
    buf: Vec<u8>,
    start: usize,
    end: usize,
}

impl<R: ReadAt + ?Sized> Read for Packed<'_, R> {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        let have = self.fill_buf()?;
        let n = have.len().min(out.len());
        out[..n].copy_from_slice(&have[..n]);
        self.consume(n);
        Ok(n)
    }
}

impl<R: ReadAt + ?Sized> BufRead for Packed<'_, R> {
    fn fill_buf(&mut self) -> io::Result<&[u8]> {
        if self.start == self.end && self.left > 0 {
            let n = self.left.min(self.buf.len() as u64) as usize;
            self.source.read_at(self.at, &mut self.buf[..n]).map_err(|error| io::Error::other(error.detail))?;
            self.at += n as u64;
            self.left -= n as u64;
            self.start = 0;
            self.end = n;
        }
        Ok(&self.buf[self.start..self.end])
    }

    fn consume(&mut self, amount: usize) {
        self.start = (self.start + amount).min(self.end);
    }
}

/// Hands the unpacked bytes of one entry to `sink`, a chunk at a time, and checks them: the count stops one byte over the size of the
/// header (and over entry-bytes), the checksum has to equal the header's, a deflate stream has to end where the entry ends.
///
/// # Errors
///
/// `sdt-zip-data` for a stream that is no deflate data, a count that differs from the header, a checksum that differs, or bytes after the
/// end of the stream; `sdt-too-large` over a cap; what `sink` returns.
pub fn read_entry<R: ReadAt + ?Sized>(source: &R, entry: &ZipEntry, limits: &Limits, sink: &mut dyn FnMut(&[u8]) -> Result<()>) -> Result<()> {
    let cap = match entry.part {
        Part::Meta => limits.meta_bytes as u64,
        Part::Sig => MAX_SIG_BYTES,
        Part::File | Part::Variant(_) => limits.entry_bytes,
    };
    let stop = entry.unpacked.min(cap);
    let mut crc = Crc::new();
    let mut count = 0u64;
    let mut buf = vec![0u8; CHUNK];
    let over = |count: u64| -> SdtError {
        if count > cap {
            SdtError::cap("entry-bytes", format!("{} unpacks to more than {}", entry.name, bytes_text(cap)), raise_text(cap, count, Limits::hard().entry_bytes, true), "")
        } else {
            SdtError::zip("sdt-zip-data", format!("{} unpacks to more than the {} bytes its header says", entry.name, entry.unpacked))
        }
    };
    match entry.method {
        Method::Stored => {
            while count < entry.unpacked {
                let n = (entry.unpacked - count).min(CHUNK as u64) as usize;
                source.read_at(entry.data_offset + count, &mut buf[..n])?;
                count += n as u64;
                if count > stop {
                    return Err(over(count));
                }
                crc.update(&buf[..n]);
                sink(&buf[..n])?;
            }
        }
        Method::Deflate => {
            let packed = Packed { source, at: entry.data_offset, left: entry.packed, buf: vec![0u8; CHUNK], start: 0, end: 0 };
            let mut decoder = DeflateDecoder::new(packed);
            loop {
                let n = decoder.read(&mut buf).map_err(|error| SdtError::zip("sdt-zip-data", format!("{} is not valid deflate data: {error}", entry.name)))?;
                if n == 0 {
                    break;
                }
                count += n as u64;
                if count > stop {
                    return Err(over(count));
                }
                crc.update(&buf[..n]);
                sink(&buf[..n])?;
            }
            let rest = decoder.into_inner();
            if rest.left != 0 || rest.start != rest.end {
                return Err(SdtError::zip("sdt-zip-data", format!("{} has bytes after the end of its deflate data", entry.name)));
            }
        }
    }
    if count != entry.unpacked {
        return Err(SdtError::zip("sdt-zip-data", format!("{} unpacks to {count} bytes and its header says {}", entry.name, entry.unpacked)));
    }
    if crc.sum() != entry.crc {
        return Err(SdtError::zip("sdt-zip-crc", format!("the bytes of {} do not match the checksum of its header", entry.name)));
    }
    Ok(())
}

/// The unpacked bytes of one entry, whole.
///
/// # Errors
///
/// Those of [`read_entry`].
pub fn read_all<R: ReadAt + ?Sized>(source: &R, entry: &ZipEntry, limits: &Limits) -> Result<Vec<u8>> {
    let mut out = Vec::with_capacity(usize::try_from(entry.unpacked.min(limits.entry_bytes)).unwrap_or(0).min(64 * 1024 * 1024));
    read_entry(source, entry, limits, &mut |chunk| {
        out.extend_from_slice(chunk);
        Ok(())
    })?;
    Ok(out)
}

/// What the writer wrote for one entry.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Added {
    pub method: Method,
    pub crc: u32,
    pub packed: u64,
    pub unpacked: u64,
}

struct Done {
    name: String,
    method: Method,
    crc: u32,
    packed: u64,
    unpacked: u64,
    offset: u64,
}

/// Writes a zip file in the shape [`open`] reads, entry by entry. The writer refuses what the reader would refuse: a name out of order,
/// a second name that folds to the same, a size over a cap.
pub struct ZipWriter<W: Write> {
    out: W,
    limits: Limits,
    pos: u64,
    done: Vec<Done>,
    folded: HashSet<String>,
    files: usize,
    total: u64,
}

fn deflate_bytes(data: &[u8]) -> Result<Vec<u8>> {
    let mut encoder = DeflateEncoder::new(Vec::new(), Compression::new(9));
    encoder.write_all(data).map_err(|error| SdtError::io(format!("the bytes could not be deflated: {error}")))?;
    encoder.finish().map_err(|error| SdtError::io(format!("the bytes could not be deflated: {error}")))
}

impl<W: Write> ZipWriter<W> {
    /// A writer into `out` under `limits`.
    pub fn new(out: W, limits: &Limits) -> ZipWriter<W> {
        ZipWriter { out, limits: limits.clone(), pos: 0, done: Vec::new(), folded: HashSet::new(), files: 0, total: 0 }
    }

    fn put(&mut self, bytes: &[u8]) -> Result<()> {
        self.out.write_all(bytes).map_err(|error| SdtError::io(format!("the .sdt file could not be written: {error}")))?;
        self.pos += bytes.len() as u64;
        Ok(())
    }

    /// The bytes written so far.
    #[must_use]
    pub fn position(&self) -> u64 {
        self.pos
    }

    /// Adds one entry. `name` is `sdt.toml`, `sdt.sig`, `files/PATH` or `variants/KIND/PATH`, and each name sorts after the one before it.
    ///
    /// # Errors
    ///
    /// `sdt-zip-name`, `sdt-zip-order`, `sdt-zip-twin` and the caps for a name or a size the reader would refuse; `sdt-io` when the bytes cannot be written.
    pub fn add(&mut self, name: &str, data: &[u8], how: Compress) -> Result<Added> {
        let (part, path) = classify(name, &self.limits)?;
        match (self.done.len(), part) {
            (0, Part::Meta) | (1, Part::Sig) => {}
            (0, _) => return Err(SdtError::zip("sdt-zip-order", format!("the first entry is {META_ENTRY}, not {name}"))),
            (1, _) => return Err(SdtError::zip("sdt-zip-order", format!("the second entry is {SIG_ENTRY}, not {name}"))),
            (_, Part::Meta | Part::Sig) => return Err(SdtError::zip("sdt-zip-order", format!("{name} belongs at the start of the file"))),
            (count, _) => {
                if count > 2 && name.as_bytes() <= self.done[count - 1].name.as_bytes() {
                    return Err(SdtError::zip("sdt-zip-order", format!("the entry {name} comes after {}: the entries are sorted by the bytes of the name", self.done[count - 1].name)));
                }
            }
        }
        if self.done.len() as u64 >= 4 * self.limits.entries as u64 + 2 {
            return Err(SdtError::cap("entries", format!("the file has more than {} entries", count_text(4 * self.limits.entries as u64 + 2)), None, "exclude files in [package]"));
        }
        let key = fold(name);
        if !self.folded.insert(key) {
            return Err(SdtError::zip("sdt-zip-twin", format!("the entry {name} is one name with an entry before it on a disk that folds case: rename one")));
        }
        let mut crc = Crc::new();
        crc.update(data);
        let unpacked = data.len() as u64;
        let (method, packed_bytes) = match how {
            Compress::Stored => (Method::Stored, None),
            Compress::Deflate => (Method::Deflate, Some(deflate_bytes(data)?)),
            Compress::Smallest => {
                let packed = deflate_bytes(data)?;
                if (packed.len() as u64).saturating_mul(100) <= unpacked.saturating_mul(95) {
                    (Method::Deflate, Some(packed))
                } else {
                    (Method::Stored, None)
                }
            }
        };
        let body: &[u8] = packed_bytes.as_deref().unwrap_or(data);
        let candidate = ZipEntry { name: name.to_string(), part, path, method, crc: crc.sum(), packed: body.len() as u64, unpacked, header_offset: self.pos, data_offset: 0 };
        check_entry_caps(&candidate, &self.limits)?;
        if part == Part::File {
            self.files += 1;
            self.total = self.total.saturating_add(unpacked);
            if self.files > self.limits.entries {
                return Err(SdtError::cap(
                    "entries",
                    format!("the folder holds {} files and the limit of entries is {}", count_text(self.files as u64), count_text(self.limits.entries as u64)),
                    raise_text(self.limits.entries as u64, self.files as u64, Limits::hard().entries as u64, false),
                    "exclude files in [package]",
                ));
            }
            if self.total > self.limits.unpacked_bytes {
                return Err(SdtError::cap(
                    "unpacked-bytes",
                    format!("the files unpack to more than {}", bytes_text(self.limits.unpacked_bytes)),
                    raise_text(self.limits.unpacked_bytes, self.total, Limits::hard().unpacked_bytes, true),
                    "",
                ));
            }
        }
        let big = body.len() as u64 >= u64::from(MAX32) || unpacked >= u64::from(MAX32);
        let mut local = Vec::with_capacity(LOCAL_FIXED + name.len() + 20);
        let needed: u16 = if big {
            45
        } else if method == Method::Deflate {
            20
        } else {
            10
        };
        local.extend_from_slice(&LOCAL_SIG.to_le_bytes());
        local.extend_from_slice(&needed.to_le_bytes());
        local.extend_from_slice(&FLAG_UTF8.to_le_bytes());
        local.extend_from_slice(&method.code().to_le_bytes());
        local.extend_from_slice(&DOS_TIME.to_le_bytes());
        local.extend_from_slice(&DOS_DATE.to_le_bytes());
        local.extend_from_slice(&crc.sum().to_le_bytes());
        let (packed32, unpacked32) = if big { (MAX32, MAX32) } else { (body.len() as u32, unpacked as u32) };
        local.extend_from_slice(&packed32.to_le_bytes());
        local.extend_from_slice(&unpacked32.to_le_bytes());
        local.extend_from_slice(&(name.len() as u16).to_le_bytes());
        local.extend_from_slice(&(if big { 20u16 } else { 0 }).to_le_bytes());
        local.extend_from_slice(name.as_bytes());
        if big {
            local.extend_from_slice(&ZIP64_ID.to_le_bytes());
            local.extend_from_slice(&16u16.to_le_bytes());
            local.extend_from_slice(&unpacked.to_le_bytes());
            local.extend_from_slice(&(body.len() as u64).to_le_bytes());
        }
        let offset = self.pos;
        if offset.saturating_add(local.len() as u64).saturating_add(body.len() as u64) > self.limits.container_bytes {
            return Err(SdtError::cap(
                "container-bytes",
                format!("the file is over {} with the entry {name}", bytes_text(self.limits.container_bytes)),
                raise_text(self.limits.container_bytes, offset + local.len() as u64 + body.len() as u64, Limits::hard().container_bytes, true),
                "",
            ));
        }
        self.put(&local)?;
        self.put(body)?;
        self.done.push(Done { name: name.to_string(), method, crc: crc.sum(), packed: body.len() as u64, unpacked, offset });
        Ok(Added { method, crc: crc.sum(), packed: body.len() as u64, unpacked })
    }

    /// Writes the central directory and the end records, and returns the output and the size of the file.
    ///
    /// # Errors
    ///
    /// `sdt-zip-order` when `sdt.toml` or `sdt.sig` is missing, `sdt-too-large` over container-bytes, `sdt-io` when the bytes cannot be written.
    pub fn finish(mut self) -> Result<(W, u64)> {
        if self.done.len() < 2 {
            return Err(SdtError::zip("sdt-zip-order", format!("a .sdt file has {META_ENTRY} and {SIG_ENTRY} before anything else; {} entries were added", self.done.len())));
        }
        let cd_offset = self.pos;
        let mut directory = Vec::new();
        let done = std::mem::take(&mut self.done);
        for entry in &done {
            let big_sizes = entry.packed >= u64::from(MAX32) || entry.unpacked >= u64::from(MAX32);
            let big_offset = entry.offset >= u64::from(MAX32);
            let needed: u16 = if big_sizes || big_offset {
                45
            } else if entry.method == Method::Deflate {
                20
            } else {
                10
            };
            let mut extra = Vec::new();
            if big_sizes || big_offset {
                let mut values = Vec::new();
                if big_sizes {
                    values.extend_from_slice(&entry.unpacked.to_le_bytes());
                    values.extend_from_slice(&entry.packed.to_le_bytes());
                }
                if big_offset {
                    values.extend_from_slice(&entry.offset.to_le_bytes());
                }
                extra.extend_from_slice(&ZIP64_ID.to_le_bytes());
                extra.extend_from_slice(&(values.len() as u16).to_le_bytes());
                extra.extend_from_slice(&values);
            }
            directory.extend_from_slice(&CENTRAL_SIG.to_le_bytes());
            directory.extend_from_slice(&(MADE_BY_UNIX | needed).to_le_bytes());
            directory.extend_from_slice(&needed.to_le_bytes());
            directory.extend_from_slice(&FLAG_UTF8.to_le_bytes());
            directory.extend_from_slice(&entry.method.code().to_le_bytes());
            directory.extend_from_slice(&DOS_TIME.to_le_bytes());
            directory.extend_from_slice(&DOS_DATE.to_le_bytes());
            directory.extend_from_slice(&entry.crc.to_le_bytes());
            directory.extend_from_slice(&(if big_sizes { MAX32 } else { entry.packed as u32 }).to_le_bytes());
            directory.extend_from_slice(&(if big_sizes { MAX32 } else { entry.unpacked as u32 }).to_le_bytes());
            directory.extend_from_slice(&(entry.name.len() as u16).to_le_bytes());
            directory.extend_from_slice(&(extra.len() as u16).to_le_bytes());
            directory.extend_from_slice(&0u16.to_le_bytes());
            directory.extend_from_slice(&0u16.to_le_bytes());
            directory.extend_from_slice(&0u16.to_le_bytes());
            directory.extend_from_slice(&MODE_FILE.to_le_bytes());
            directory.extend_from_slice(&(if big_offset { MAX32 } else { entry.offset as u32 }).to_le_bytes());
            directory.extend_from_slice(entry.name.as_bytes());
            directory.extend_from_slice(&extra);
        }
        let count = done.len() as u64;
        let cd_size = directory.len() as u64;
        let wide = count >= u64::from(MAX16) || cd_size >= u64::from(MAX32) || cd_offset >= u64::from(MAX32);
        let mut tail = Vec::new();
        if wide {
            let at64 = cd_offset + cd_size;
            tail.extend_from_slice(&EOCD64_SIG.to_le_bytes());
            tail.extend_from_slice(&((EOCD64_LEN - 12) as u64).to_le_bytes());
            tail.extend_from_slice(&(MADE_BY_UNIX | 45).to_le_bytes());
            tail.extend_from_slice(&45u16.to_le_bytes());
            tail.extend_from_slice(&0u32.to_le_bytes());
            tail.extend_from_slice(&0u32.to_le_bytes());
            tail.extend_from_slice(&count.to_le_bytes());
            tail.extend_from_slice(&count.to_le_bytes());
            tail.extend_from_slice(&cd_size.to_le_bytes());
            tail.extend_from_slice(&cd_offset.to_le_bytes());
            tail.extend_from_slice(&LOCATOR_SIG.to_le_bytes());
            tail.extend_from_slice(&0u32.to_le_bytes());
            tail.extend_from_slice(&at64.to_le_bytes());
            tail.extend_from_slice(&1u32.to_le_bytes());
        }
        tail.extend_from_slice(&EOCD_SIG.to_le_bytes());
        tail.extend_from_slice(&0u16.to_le_bytes());
        tail.extend_from_slice(&0u16.to_le_bytes());
        let (here, size32, offset32) = if wide { (MAX16, MAX32, MAX32) } else { (count as u16, cd_size as u32, cd_offset as u32) };
        tail.extend_from_slice(&here.to_le_bytes());
        tail.extend_from_slice(&here.to_le_bytes());
        tail.extend_from_slice(&size32.to_le_bytes());
        tail.extend_from_slice(&offset32.to_le_bytes());
        tail.extend_from_slice(&0u16.to_le_bytes());
        let total = self.pos + directory.len() as u64 + tail.len() as u64;
        if total > self.limits.container_bytes {
            return Err(SdtError::cap(
                "container-bytes",
                format!("the file is {} and over {}", bytes_text(total), bytes_text(self.limits.container_bytes)),
                raise_text(self.limits.container_bytes, total, Limits::hard().container_bytes, true),
                "",
            ));
        }
        self.put(&directory)?;
        self.put(&tail)?;
        self.out.flush().map_err(|error| SdtError::io(format!("the .sdt file could not be written: {error}")))?;
        Ok((self.out, self.pos))
    }
}

#[cfg(test)]
#[path = "zip_test.rs"]
mod tests;
