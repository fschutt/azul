//! The atoms of a package: the modules inside a `.webc` that Wasmer compiles, with the two numbers that name each one.
//!
//! A package of the tool store (`python`, `bash`, `find`) is a file of the format webc. Wasmer compiles an atom of it when a
//! command of the package starts, and keeps the compiled module in its cache under the sha256 that the manifest of the
//! package gives the atom (`signature`). The store holds a compiled module under the sha384 of the plain bytes of the atom.
//! This reads both numbers from the file, so that `compiled.rs` can put the one where Wasmer looks for the other.
//!
//! The layout of version 3, as the crate `webc` 12.0.1 reads it (`src/v3`, checked on the files of the tool store):
//! - The file starts with `\0webc003`. Sections follow. The first is the index: its tag (2), its length (u64, little endian)
//!   and its data. Every other section is its tag (1 byte), the sha256 of its data (32 bytes), its length and its data. The tags
//!   are 1 (manifest), 3 (atoms) and 4 (a volume).
//! - The manifest is CBOR. `atoms.<name>.kind` says that an atom is WebAssembly, and `atoms.<name>.signature` is
//!   `sha256:<base64>`: the name of the file of the cache of Wasmer.
//! - The data of the atoms section is the length of a header (u64), the header, the length of the bytes (u64) and the bytes.
//!   The header is a directory: the tag 30, the length of the rest, three timestamps, a hash, and for each file the offset of
//!   its entry in the header, a hash, the length of its name and the name. The entry of a file is the tag 31, the start and the
//!   end of the file in the bytes, its sha256 and three timestamps.
//!
//! A file that cannot be read this way is no error for a job: Wasmer compiles the atoms itself, and one line says why.

use std::{
    fs,
    io::{self, Read, Seek, SeekFrom},
    path::Path,
};

use crate::{
    job::Store,
    replicate,
    tool_use::{self, Used},
};

/// How every package of Wasmer begins.
pub(crate) const MAGIC: &[u8] = b"\0webc";
const VERSION: &[u8] = b"003";
const MANIFEST: u8 = 1;
const INDEX: u8 = 2;
const ATOMS: u8 = 3;
const DIRECTORY: u8 = 30;
const FILE: u8 = 31;
/// What the manifest calls an atom that is a module of WebAssembly.
const WASM_KIND: &str = "https://webc.org/kind/wasm";
const WASM_MAGIC: &[u8] = b"\0asm";
const SHA256_PREFIX: &str = "sha256:";
/// The first line of the file in which the atoms of a package are kept.
const KEPT: &str = "azci-atoms 1";

/// A package has a handful of sections: the index, the manifest, the atoms, and a volume for each file system.
const MOST_SECTIONS: usize = 64;
const LARGEST_MANIFEST: u64 = 4 << 20;
const LARGEST_HEADER: u64 = 1 << 20;
const MOST_ATOMS: usize = 256;
const MOST_DECLARED: usize = 1024;
const LONGEST_NAME: usize = 128;
const MOST_DEPTH: u32 = 32;

/// CBOR: the major types that are read, and the byte that ends an item of no fixed length.
const MAJOR_TEXT: u8 = 3;
const MAJOR_ARRAY: u8 = 4;
const MAJOR_MAP: u8 = 5;
const MAJOR_TAG: u8 = 6;
const MAJOR_SIMPLE: u8 = 7;
const STOP: u8 = 0xFF;

/// One module of a package.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Atom {
    /// The name in the manifest, which can stand in a file name (`python`, `xargs`).
    pub name: String,
    /// The sha256 of the bytes in upper case, 64 digits: the file name of the cache of Wasmer, without `.bin`.
    pub key: String,
    /// `sha384:<hex>` of the bytes: the `module` of a compiled module of the store.
    pub digest: String,
    pub size: u64,
}

/// What is known of the atoms of a package.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Package {
    /// The atoms that are modules and whose numbers agree.
    pub atoms: Vec<Atom>,
    /// The atoms that are left out, each with the name (empty when the name is not a plain one) and why. The module is
    /// compiled here.
    pub left_out: Vec<(String, String)>,
}

/// Whether `name` can stand in a file name and in a line of a log.
fn plain(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= LONGEST_NAME
        && !name.starts_with('.')
        && name.chars().all(|c| c.is_ascii_alphanumeric() || "-_.+".contains(c))
}

fn is_key(text: &str) -> bool {
    text.len() == 64 && text.chars().all(|c| c.is_ascii_digit() || ('A'..='F').contains(&c))
}

fn is_digest(text: &str) -> bool {
    text.strip_prefix("sha384:").is_some_and(|hex| hex.len() == 96 && hex.chars().all(|c| c.is_ascii_digit() || ('a'..='f').contains(&c)))
}

impl Package {
    fn to_text(&self) -> String {
        let mut text = format!("{KEPT}\n");
        for atom in &self.atoms {
            text.push_str(&format!("atom {} {} {} {}\n", atom.name, atom.key, atom.digest, atom.size));
        }
        for (name, why) in &self.left_out {
            let name = if name.is_empty() { "-" } else { name.as_str() };
            text.push_str(&format!("left {name} {why}\n"));
        }
        text
    }

    /// The atoms as `to_text` wrote them. Text that is not exactly that is no answer.
    fn from_text(text: &str) -> Option<Package> {
        let mut lines = text.lines();
        if lines.next()? != KEPT {
            return None;
        }
        let mut package = Package::default();
        for line in lines {
            let (kind, rest) = line.split_once(' ')?;
            match kind {
                "atom" => {
                    let mut words = rest.split(' ');
                    let (name, key, digest, size) = (words.next()?, words.next()?, words.next()?, words.next()?);
                    if words.next().is_some() || !plain(name) || !is_key(key) || !is_digest(digest) {
                        return None;
                    }
                    package.atoms.push(Atom { name: name.to_string(), key: key.to_string(), digest: digest.to_string(), size: size.parse().ok()? });
                }
                "left" => {
                    let (name, why) = rest.split_once(' ')?;
                    if name != "-" && !plain(name) {
                        return None;
                    }
                    let name = if name == "-" { String::new() } else { name.to_string() };
                    package.left_out.push((name, why.to_string()));
                }
                _ => return None,
            }
        }
        Some(package)
    }
}

/// The atoms of the package `used`. They are read from its file once: the answer is kept next to the file under its sha384,
/// which names the bytes. A package that cannot be read is an `Err` with the reason, and the job goes on.
pub fn of(store: &Store, used: &Used) -> Result<Package, String> {
    let kept = store.root.join("tools").join("atoms").join(used.file_name());
    if let Some(found) = fs::read_to_string(&kept).ok().and_then(|text| Package::from_text(&text)) {
        return Ok(found);
    }
    let package = read_file(&tool_use::blob(store, used))?;
    let failed = |e: io::Error| format!("{}: {e}", kept.display());
    fs::create_dir_all(kept.parent().ok_or("no folder")?).map_err(failed)?;
    crate::fsio::write_whole(&kept, package.to_text())?;
    Ok(package)
}

fn read_file(path: &Path) -> Result<Package, String> {
    let failed = |e: io::Error| format!("{}: {e}", path.display());
    let mut file = fs::File::open(path).map_err(failed)?;
    let length = file.metadata().map_err(failed)?.len();
    read(&mut file, length)
}

/// A reader of a slice that says when the slice ends too soon.
struct Bytes<'a> {
    data: &'a [u8],
    at: usize,
}

impl<'a> Bytes<'a> {
    fn new(data: &'a [u8]) -> Bytes<'a> {
        Bytes { data, at: 0 }
    }

    fn take(&mut self, count: u64) -> Result<&'a [u8], String> {
        let end = usize::try_from(count).ok().and_then(|count| self.at.checked_add(count)).filter(|end| *end <= self.data.len());
        let end = end.ok_or_else(|| format!("the data ends too soon: {count} bytes are wanted at offset {} and the data has {} bytes", self.at, self.data.len()))?;
        let found = &self.data[self.at..end];
        self.at = end;
        Ok(found)
    }

    fn peek(&self) -> Result<u8, String> {
        self.data.get(self.at).copied().ok_or_else(|| format!("the data ends too soon: a byte is wanted at offset {} and the data has {} bytes", self.at, self.data.len()))
    }

    fn byte(&mut self) -> Result<u8, String> {
        Ok(self.take(1)?[0])
    }

    fn array<const N: usize>(&mut self) -> Result<[u8; N], String> {
        let mut out = [0u8; N];
        out.copy_from_slice(self.take(N as u64)?);
        Ok(out)
    }

    fn u64_le(&mut self) -> Result<u64, String> {
        Ok(u64::from_le_bytes(self.array()?))
    }
}

/// `count` bytes of the file from `at`.
fn bytes_at<F: Read + Seek>(file: &mut F, at: u64, count: usize) -> Result<Vec<u8>, String> {
    file.seek(SeekFrom::Start(at)).map_err(|e| e.to_string())?;
    let mut out = vec![0u8; count];
    file.read_exact(&mut out).map_err(|e| format!("the file is cut off: {count} bytes are wanted at offset {at}: {e}"))?;
    Ok(out)
}

/// A section of the file: its tag and where its data stands.
struct Section {
    tag: u8,
    start: u64,
    len: u64,
}

/// The sections, one after the other from byte 8, without reading their data.
fn sections<F: Read + Seek>(file: &mut F, length: u64) -> Result<Vec<Section>, String> {
    let mut found = Vec::new();
    let mut at = 8u64;
    while at < length {
        if found.len() == MOST_SECTIONS {
            return Err(format!("the package has more than {MOST_SECTIONS} sections"));
        }
        let tag = bytes_at(file, at, 1)?[0];
        let head: usize = if tag == INDEX { 9 } else { 41 };
        let raw = bytes_at(file, at, head)?;
        let mut head = Bytes::new(&raw);
        head.take(raw.len() as u64 - 8)?;
        let len = head.u64_le()?;
        let start = at + raw.len() as u64;
        let end = start.checked_add(len).filter(|end| *end <= length).ok_or("a section reaches past the end of the file: the file is cut off")?;
        found.push(Section { tag, start, len });
        at = end;
    }
    Ok(found)
}

/// A file of the volume of the atoms, as its header says.
struct Member {
    name: String,
    start: u64,
    end: u64,
    sha256: [u8; 32],
}

/// The files of the directory at the start of a volume header, and the names that were left out.
fn members(header: &[u8]) -> Result<(Vec<Member>, Vec<(String, String)>), String> {
    let mut top = Bytes::new(header);
    if top.byte()? != DIRECTORY {
        return Err("the atoms are not in a directory".to_string());
    }
    let rest = top.u64_le()?;
    let end = usize::try_from(rest).ok().and_then(|rest| rest.checked_add(9)).filter(|end| *end <= header.len()).ok_or("the directory of the atoms reaches past its header")?;
    // the three timestamps and the hash of the directory
    top.take(24 + 32)?;
    let (mut found, mut left_out) = (Vec::new(), Vec::new());
    while top.at < end {
        if found.len() + left_out.len() == MOST_ATOMS {
            return Err(format!("the package has more than {MOST_ATOMS} atoms"));
        }
        let offset = top.u64_le()?;
        top.take(32)?;
        let name_len = top.u64_le()?;
        let name = String::from_utf8_lossy(top.take(name_len)?).into_owned();
        if !plain(&name) {
            left_out.push((String::new(), "an atom has a name that is not a plain file name: no compiled module is looked up for it".to_string()));
            continue;
        }
        let mut entry = Bytes::new(header);
        entry.take(offset)?;
        if entry.byte()? != FILE {
            left_out.push((name, "the entry in the volume is not a file: no compiled module is looked up".to_string()));
            continue;
        }
        let (start, stop) = (entry.u64_le()?, entry.u64_le()?);
        found.push(Member { name, start, end: stop, sha256: entry.array()? });
    }
    Ok((found, left_out))
}

/// The sha384 of `size` bytes of the file from `start`, as `sha384:<hex>`.
fn digest_of<F: Read + Seek>(file: &mut F, start: u64, size: u64) -> Result<String, String> {
    replicate::sha384(|sink| {
        file.seek(SeekFrom::Start(start)).map_err(|e| e.to_string())?;
        let mut bytes = io::BufReader::with_capacity(1 << 20, (&mut *file).take(size));
        let copied = io::copy(&mut bytes, sink).map_err(|e| e.to_string())?;
        if copied == size {
            Ok(())
        } else {
            Err(format!("the file is cut off: {size} bytes are wanted at offset {start} and the file has {copied} of them"))
        }
    })
}

fn upper_hex(bytes: &[u8]) -> String {
    azul_crypto::vectors::encode_hex(bytes).to_ascii_uppercase()
}

/// Writes the bytes of the atom `name` of a package to the file `to`, when they are those that [`of`] has named.
pub fn write_atom(store: &Store, used: &Used, name: &str, to: &Path) -> Result<(), String> {
    let known = of(store, used)?;
    let atom = known.atoms.iter().find(|atom| atom.name == name).ok_or_else(|| format!("{} has no program {name}", used.name))?;
    let path = tool_use::blob(store, used);
    let failed = |e: io::Error| format!("{}: {e}", path.display());
    let mut file = fs::File::open(&path).map_err(failed)?;
    let length = file.metadata().map_err(failed)?.len();
    let section = sections(&mut file, length)?.into_iter().find(|section| section.tag == ATOMS).ok_or("the package has no atoms")?;
    let header_len = Bytes::new(&bytes_at(&mut file, section.start, 8)?).u64_le()?;
    if header_len > LARGEST_HEADER {
        return Err("the header of the atoms is too long".to_string());
    }
    let header = bytes_at(&mut file, section.start + 8, usize::try_from(header_len).map_err(|e| e.to_string())?)?;
    let member = members(&header)?.0.into_iter().find(|member| member.name == name).ok_or_else(|| format!("{} has no program {name}", used.name))?;
    let at = section.start + 16 + header_len + member.start;
    if digest_of(&mut file, at, atom.size)? != atom.digest {
        return Err(format!("{}: the program {name} is not the one that was read before", path.display()));
    }
    file.seek(SeekFrom::Start(at)).map_err(failed)?;
    let mut out = crate::private::create(to).map_err(|e| crate::fsio::io_error(to, &e))?;
    io::copy(&mut (&mut file).take(atom.size), &mut out).map_err(failed).map(|_| ())
}

/// The atoms of the package in `file`, which is `length` bytes long.
fn read<F: Read + Seek>(file: &mut F, length: u64) -> Result<Package, String> {
    let start = bytes_at(file, 0, 8).map_err(|_| "the file is too short to be a package".to_string())?;
    if !start.starts_with(MAGIC) {
        return Err("the file is not a package (webc)".to_string());
    }
    if &start[MAGIC.len()..] != VERSION {
        let version = &start[MAGIC.len()..];
        return Err(if version.iter().all(u8::is_ascii_digit) {
            format!("the package is of version {}, and only version 3 is read", String::from_utf8_lossy(version))
        } else {
            "the package is of a version that is not read".to_string()
        });
    }
    let sections = sections(file, length)?;
    let section = |tag: u8| sections.iter().find(|section| section.tag == tag);
    let manifest = section(MANIFEST).ok_or("the package has no manifest")?;
    let atoms = section(ATOMS).ok_or("the package has no atoms")?;
    if manifest.len > LARGEST_MANIFEST {
        return Err(format!("the manifest is larger than {} MiB", LARGEST_MANIFEST >> 20));
    }
    let manifest_len = usize::try_from(manifest.len).map_err(|e| e.to_string())?;
    let declared = declared(&bytes_at(file, manifest.start, manifest_len)?)?;

    // the volume of the atoms: its header, and where its bytes stand in the file
    if atoms.len < 16 {
        return Err("the section of the atoms is too short".to_string());
    }
    let header_len = Bytes::new(&bytes_at(file, atoms.start, 8)?).u64_le()?;
    if header_len > LARGEST_HEADER || header_len + 16 > atoms.len {
        return Err(format!("the header of the atoms is {header_len} bytes: more than the section or than {} KiB", LARGEST_HEADER >> 10));
    }
    let header = bytes_at(file, atoms.start + 8, usize::try_from(header_len).map_err(|e| e.to_string())?)?;
    let data_len = Bytes::new(&bytes_at(file, atoms.start + 8 + header_len, 8)?).u64_le()?;
    if data_len > atoms.len - 16 - header_len {
        return Err("the bytes of the atoms reach past their section".to_string());
    }
    let data_start = atoms.start + 16 + header_len;

    let (members, left_out) = members(&header)?;
    let mut package = Package { atoms: Vec::new(), left_out };
    for member in members {
        let name = member.name.clone();
        let mut leave = |why: &str| package.left_out.push((name.clone(), format!("{why}: no compiled module is looked up")));
        let Some(about) = declared.iter().find(|about| about.name == member.name) else {
            leave("the manifest of the package does not list the atom");
            continue;
        };
        match about.kind.as_deref() {
            Some(WASM_KIND) => {}
            // not a module: Wasmer compiles nothing of it
            Some(_) => continue,
            None => {
                leave("the manifest does not say what kind of atom it is");
                continue;
            }
        }
        let key = match about.signature.as_deref().ok_or_else(|| "the manifest gives no signature".to_string()).and_then(key_of) {
            Ok(key) => key,
            Err(why) => {
                leave(&why);
                continue;
            }
        };
        if key != upper_hex(&member.sha256) {
            leave("the manifest names another sha256 than the file has");
            continue;
        }
        let size = match member.end.checked_sub(member.start) {
            Some(size) if member.end <= data_len && size >= WASM_MAGIC.len() as u64 => size,
            _ => {
                leave("the atom does not stand inside the bytes of the volume");
                continue;
            }
        };
        let at = data_start + member.start;
        if bytes_at(file, at, WASM_MAGIC.len())? != WASM_MAGIC {
            leave("the atom is not a module of WebAssembly");
            continue;
        }
        package.atoms.push(Atom { name: member.name.clone(), key, digest: digest_of(file, at, size)?, size });
    }
    Ok(package)
}

/// The key of Wasmer for `sha256:<base64>`, the signature of an atom: the 32 bytes in upper case hex.
fn key_of(signature: &str) -> Result<String, String> {
    let encoded = signature.strip_prefix(SHA256_PREFIX).ok_or("the signature in the manifest is not a sha256")?;
    let bytes = base64(encoded).ok_or("the signature in the manifest is not base64")?;
    if bytes.len() != 32 {
        return Err("the signature in the manifest is not 32 bytes".to_string());
    }
    Ok(upper_hex(&bytes))
}

/// The bytes of base64 text in the standard alphabet, with or without the `=` at its end.
fn base64(text: &str) -> Option<Vec<u8>> {
    let text = text.trim_end_matches('=');
    let mut out = Vec::with_capacity(text.len() * 3 / 4);
    let (mut buffer, mut bits) = (0u32, 0u32);
    for c in text.bytes() {
        let value = match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            _ => return None,
        };
        buffer = (buffer << 6) | u32::from(value);
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push(u8::try_from(buffer >> bits).ok()?);
            buffer &= (1 << bits) - 1;
        }
    }
    Some(out)
}

/// What the manifest says of an atom.
struct Declared {
    name: String,
    kind: Option<String>,
    signature: Option<String>,
}

/// The atoms that the manifest (CBOR) lists, with their kind and their signature.
fn declared(manifest: &[u8]) -> Result<Vec<Declared>, String> {
    let mut cbor = Cbor { bytes: Bytes::new(manifest) };
    let mut top = cbor.open(MAJOR_MAP, "the manifest")?;
    let mut found = None;
    while cbor.more(&mut top)? {
        let key = cbor.text(1)?;
        if found.is_none() && key == Some("atoms") {
            found = Some(cbor.declared_atoms()?);
        } else {
            cbor.skip(1)?;
        }
    }
    Ok(found.unwrap_or_default())
}

/// How many items of a map or an array are left to read.
enum Left {
    Count(u64),
    Until,
}

/// A reader of the subset of CBOR that a manifest uses: maps, arrays, text and bytes, numbers, simple values, tags. Items of
/// no fixed length are read. The depth is limited.
struct Cbor<'a> {
    bytes: Bytes<'a>,
}

impl<'a> Cbor<'a> {
    /// The head of an item: its major type and its argument, which an item of no fixed length does not have.
    fn head(&mut self) -> Result<(u8, Option<u64>), String> {
        let first = self.bytes.byte()?;
        let (major, info) = (first >> 5, first & 31);
        let argument = match info {
            0..=23 => Some(u64::from(info)),
            24 => Some(u64::from(self.bytes.byte()?)),
            25 => Some(u64::from(u16::from_be_bytes(self.bytes.array()?))),
            26 => Some(u64::from(u32::from_be_bytes(self.bytes.array()?))),
            27 => Some(u64::from_be_bytes(self.bytes.array()?)),
            31 => None,
            _ => return Err(format!("the manifest has an item of an unknown kind ({info})")),
        };
        Ok((major, argument))
    }

    /// The start of a map or an array.
    fn open(&mut self, wanted: u8, what: &str) -> Result<Left, String> {
        match self.head()? {
            (major, argument) if major == wanted => Ok(argument.map_or(Left::Until, Left::Count)),
            _ => Err(format!("{what} is not a {}", if wanted == MAJOR_MAP { "map" } else { "list" })),
        }
    }

    /// Whether the map or the array has another item. The end of one of no fixed length is read.
    fn more(&mut self, left: &mut Left) -> Result<bool, String> {
        match left {
            Left::Count(0) => Ok(false),
            Left::Count(count) => {
                *count -= 1;
                Ok(true)
            }
            Left::Until => {
                if self.bytes.peek()? == STOP {
                    self.bytes.byte()?;
                    Ok(false)
                } else {
                    Ok(true)
                }
            }
        }
    }

    /// The text at the cursor. An item that is not text is skipped and gives `None`.
    fn text(&mut self, depth: u32) -> Result<Option<&'a str>, String> {
        let before = self.bytes.at;
        if let (MAJOR_TEXT, Some(count)) = self.head()? {
            return Ok(std::str::from_utf8(self.bytes.take(count)?).ok());
        }
        self.bytes.at = before;
        self.skip(depth)?;
        Ok(None)
    }

    /// The item at the cursor is passed over, whatever it holds.
    fn skip(&mut self, depth: u32) -> Result<(), String> {
        if depth > MOST_DEPTH {
            return Err(format!("the manifest nests deeper than {MOST_DEPTH} levels"));
        }
        let (major, argument) = self.head()?;
        match (major, argument) {
            (0 | 1, Some(_)) | (MAJOR_SIMPLE, Some(_)) => Ok(()),
            (2 | MAJOR_TEXT, Some(count)) => self.bytes.take(count).map(|_| ()),
            // text or bytes in pieces: each piece is of the same major type and has its length
            (2 | MAJOR_TEXT, None) => {
                while self.bytes.peek()? != STOP {
                    match self.head()? {
                        (piece, Some(count)) if piece == major => {
                            self.bytes.take(count)?;
                        }
                        _ => return Err("the manifest has text in pieces that are not text".to_string()),
                    }
                }
                self.bytes.byte().map(|_| ())
            }
            (MAJOR_ARRAY | MAJOR_MAP, argument) => {
                let mut left = argument.map_or(Left::Until, Left::Count);
                while self.more(&mut left)? {
                    self.skip(depth + 1)?;
                    if major == MAJOR_MAP {
                        self.skip(depth + 1)?;
                    }
                }
                Ok(())
            }
            (MAJOR_TAG, Some(_)) => self.skip(depth + 1),
            _ => Err("the manifest has an item that is not where it can be".to_string()),
        }
    }

    /// The map at the cursor: the atoms of the manifest, each with a map of what is said of it.
    fn declared_atoms(&mut self) -> Result<Vec<Declared>, String> {
        let mut found = Vec::new();
        let mut map = self.open(MAJOR_MAP, "the list of atoms in the manifest")?;
        while self.more(&mut map)? {
            let Some(name) = self.text(2)? else {
                self.skip(2)?;
                continue;
            };
            if found.len() == MOST_DECLARED {
                return Err(format!("the manifest lists more than {MOST_DECLARED} atoms"));
            }
            let mut atom = Declared { name: name.to_string(), kind: None, signature: None };
            let mut entry = self.open(MAJOR_MAP, "an atom in the manifest")?;
            while self.more(&mut entry)? {
                match self.text(3)? {
                    Some("kind") => atom.kind = self.text(3)?.map(str::to_string),
                    Some("signature") => atom.signature = self.text(3)?.map(str::to_string),
                    _ => self.skip(3)?,
                }
            }
            found.push(atom);
        }
        Ok(found)
    }
}

#[cfg(test)]
#[path = "atoms_test.rs"]
pub(crate) mod tests;
