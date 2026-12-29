//! `azci cache seed` and `azci cache materialize`: the files that a lock file pins, kept as entries of the cache under a key made of the
//! pin itself.
//!
//! Three ecosystems:
//! * `gomod`: one entry for each module version of a go.sum, with the three files of the module proxy (`<version>.info`, `.mod`, `.zip`).
//!   The key is made of the module path, the version and the `h1:` hash of the zip that go.sum names. The zip is checked with the hash of
//!   the go command (dirhash Hash1: SHA-256 over the sorted lines `<sha256 hex>  <name>` of the files in the zip, in base64), the `.mod`
//!   file with the `h1:` of its `/go.mod` line, the `.info` file by the version it names.
//! * `pip`: one entry for each file that a requirements file pins with `--hash=sha256:`. The key is made of the project name (normalized
//!   as PEP 503 says), the version and the SHA-256. The entry keeps the real file name as its crate name; its output has the name that an
//!   output may have.
//! * `npm`: one entry for each tarball of a package-lock.json of version 2 or 3. The key is made of the package name, the version and the
//!   SHA-512 of its `integrity`.
//!
//! `seed` checks every file against its pin, makes the entry, signs it with the cache signing key of this machine and keeps the files and then the
//! entry in the cache folder. `materialize` reads the lock files of a project, looks each key up through the stores of a build (this
//! folder, the nodes of `AZCI_CACHE_PEERS`, the shared cache with the trust judgement of `cache_trust.rs`), checks every file against the
//! pin again, and writes the hits into the layouts the tools read: a GOPROXY folder, a find-links folder of pip and the content folder of
//! the npm cache (`_cacache/content-v2`, which npm reads by the digest of `integrity`). Each tool checks the bytes once more (go.sum,
//! `pip --require-hashes`, the `integrity` of npm), and a key that misses is fetched by the tool from the network.

use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    io::{self, Read},
    path::{Path, PathBuf},
};

use azul_crypto::{
    hash::{HashAlg, HashRole, Hasher},
    vectors::{decode_hex, encode_hex},
};
use serde_json::Value;

use crate::{
    cache::{self, ChainStore, Entry, LocalStore, Meta, Output, Producer},
    cache_goprog::{base64_decode, base64_encode},
    cache_trust::{self, Trust},
    rustc_cache::Config,
};

/// The longest lock file that is read.
const MOST_LOCK_BYTES: u64 = 32 << 20;
/// Pins of one lock file that are used.
const MOST_PINS: usize = 50_000;
/// Files of a folder that `seed` reads.
const MOST_SCANNED: usize = 100_000;
/// The longest file that becomes part of an entry (a module zip of Go is at most 500 MiB).
const MOST_FILE_BYTES: u64 = 512 << 20;
/// Files in one module zip, and their bytes unpacked.
const MOST_ZIP_FILES: usize = 200_000;
const MOST_UNZIPPED_BYTES: u64 = 1 << 30;
/// Lines of skipped items and refusals that a report keeps.
const MOST_LINES: usize = 50;
/// Requirements files of one project that are read.
const MOST_REQUIREMENTS_FILES: usize = 64;

/// The ecosystems of seeds.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Kind {
    GoMod,
    Pip,
    Npm,
}

impl Kind {
    pub const ALL: [Kind; 3] = [Kind::GoMod, Kind::Pip, Kind::Npm];

    /// The name of the ecosystem in an entry and in the route of the shared cache.
    pub fn word(self) -> &'static str {
        match self {
            Kind::GoMod => "gomod",
            Kind::Pip => "pip",
            Kind::Npm => "npm",
        }
    }

    pub fn of(word: &str) -> Option<Kind> {
        Kind::ALL.into_iter().find(|kind| kind.word() == word)
    }
}

/// One item a lock file pins.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Pin {
    pub kind: Kind,
    /// The module path, the normalized project name or the package name.
    pub name: String,
    pub version: String,
    /// `h1:<base64>` of the zip, the SHA-256 in lower case hex, or `sha512-<base64>`.
    pub digest: String,
    /// gomod: the `h1:` of the `/go.mod` line, empty when go.sum has none.
    pub extra: String,
}

/// The pins of a lock file and the lines about what was left out.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Parsed {
    pub pins: Vec<Pin>,
    pub notes: Vec<String>,
}

/// Adds a line to a list of at most [`MOST_LINES`] lines; the line after the last one says that more were left out.
fn line(lines: &mut Vec<String>, text: String) {
    if lines.len() < MOST_LINES {
        lines.push(text);
    } else if lines.len() == MOST_LINES {
        lines.push("more lines are left out".to_string());
    }
}

impl Parsed {
    fn note(&mut self, text: String) {
        line(&mut self.notes, text);
    }

    fn finish(mut self, pins: BTreeSet<Pin>) -> Parsed {
        if pins.len() > MOST_PINS {
            self.note(format!("{} pins, the first {MOST_PINS} are used", pins.len()));
        }
        self.pins = pins.into_iter().take(MOST_PINS).collect();
        self
    }
}

fn hex(bytes: &[u8]) -> String {
    encode_hex(bytes)
}

fn digest_of(alg: HashAlg, data: &[u8]) -> Vec<u8> {
    let mut hasher = Hasher::new(alg);
    hasher.update(data);
    hasher.finalize().bytes
}

fn sha256_hex(data: &[u8]) -> String {
    hex(&digest_of(HashAlg::Sha256, data))
}

/// The digest of a file, read in pieces.
fn file_digest(path: &Path, alg: HashAlg) -> Result<Vec<u8>, String> {
    let mut file = fs::File::open(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let mut hasher = Hasher::new(alg);
    let mut chunk = vec![0u8; 1 << 16];
    loop {
        let n = file.read(&mut chunk).map_err(|e| format!("{}: {e}", path.display()))?;
        if n == 0 {
            return Ok(hasher.finalize().bytes);
        }
        hasher.update(&chunk[..n]);
    }
}

/// The bytes of a file of at most `most` bytes; a longer file is an error that names the limit.
pub fn read_capped(path: &Path, most: u64) -> Result<Vec<u8>, String> {
    let file = fs::File::open(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let mut data = Vec::new();
    file.take(most + 1).read_to_end(&mut data).map_err(|e| format!("{}: {e}", path.display()))?;
    if data.len() as u64 > most {
        return Err(format!("{}: over {most} bytes, the most this command reads", path.display()));
    }
    Ok(data)
}

/// The bytes of a file, `None` when there is none.
fn read_optional(path: &Path, most: u64) -> Result<Option<Vec<u8>>, String> {
    match fs::metadata(path) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(format!("{}: {e}", path.display())),
        Ok(_) => read_capped(path, most).map(Some),
    }
}

/// Writes a file whole, in a folder that is made when it is missing.
fn write_file(path: &Path, data: &[u8]) -> Result<(), String> {
    let parent = path.parent().ok_or_else(|| format!("{}: no folder", path.display()))?;
    fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
    crate::fsio::write_whole(path, data)
}

// ---------------------------------------------------------------------------------------------------------------------------
// Names

/// A file name as an output of an entry holds it: letters, digits and `._+-`, every other character as `-`, a `-` before a first dot,
/// at most 200 bytes (the end is kept, which holds the extension).
pub fn output_name(raw: &str) -> String {
    let mut name: String = raw.chars().map(|c| if c.is_ascii_alphanumeric() || "._+-".contains(c) { c } else { '-' }).collect();
    if name.len() > 199 {
        name = name[name.len() - 199..].to_string();
    }
    if name.is_empty() || name.starts_with('.') {
        name.insert(0, '-');
    }
    name
}

/// Whether a file name of pip is one this command writes into a folder: letters, digits and `._+-!~_`, no dot first.
pub fn valid_file_name(name: &str) -> bool {
    !name.is_empty() && name.len() <= 255 && !name.starts_with('.') && name.bytes().all(|b| b.is_ascii_alphanumeric() || b"._+-!~_".contains(&b))
}

/// Whether a module path of Go is one this command writes into folders: elements of letters, digits and `-._~+`, none empty, none that
/// starts with a dot.
pub fn valid_module_path(path: &str) -> bool {
    !path.is_empty()
        && path.len() <= 400
        && path.split('/').all(|e| !e.is_empty() && !e.starts_with('.') && e.bytes().all(|b| b.is_ascii_alphanumeric() || b"-._~+".contains(&b)))
}

/// Whether a text is a version of a Go module: `v`, then letters, digits and `-.+`.
pub fn valid_go_version(version: &str) -> bool {
    version.starts_with('v') && version.len() <= 128 && !version.contains("..") && version.bytes().all(|b| b.is_ascii_alphanumeric() || b"-.+".contains(&b))
}

/// The escaping of the go command for a module path or a version in a file name: an upper case letter is `!` and the letter in lower case.
pub fn escape_go(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        if c.is_ascii_uppercase() {
            out.push('!');
            out.push(c.to_ascii_lowercase());
        } else {
            out.push(c);
        }
    }
    out
}

/// The name of a project as PEP 503 normalizes it: lower case, each run of `-`, `_` and `.` one `-`.
pub fn normalize_project(name: &str) -> String {
    let mut out = String::with_capacity(name.len());
    let mut in_run = false;
    for c in name.trim().chars() {
        if matches!(c, '-' | '_' | '.') {
            if !in_run {
                out.push('-');
                in_run = true;
            }
        } else {
            in_run = false;
            out.push(c.to_ascii_lowercase());
        }
    }
    out
}

/// The normalized project and the version that a wheel (`<name>-<version>-<tags>.whl`) or an sdist (`<name>-<version>.tar.gz`, `.zip`)
/// file name names.
pub fn pip_file_project(file: &str) -> Option<(String, String)> {
    if let Some(stem) = file.strip_suffix(".whl") {
        let mut parts = stem.split('-');
        let (name, version) = (parts.next()?, parts.next()?);
        return Some((normalize_project(name), version.to_string()));
    }
    let stem = file.strip_suffix(".tar.gz").or_else(|| file.strip_suffix(".zip"))?;
    let (name, version) = stem.rsplit_once('-')?;
    Some((normalize_project(name), version.to_string()))
}

/// Whether a text is the name of an npm package: an optional `@scope/`, then letters, digits and `-._~`, no dot first.
pub fn valid_npm_name(name: &str) -> bool {
    let plain = |part: &str| !part.is_empty() && !part.starts_with('.') && part.bytes().all(|b| b.is_ascii_alphanumeric() || b"-._~".contains(&b));
    name.len() <= 214
        && match name.strip_prefix('@') {
            Some(scoped) => matches!(scoped.split_once('/'), Some((scope, rest)) if plain(scope) && plain(rest)),
            None => plain(name),
        }
}

fn valid_npm_version(version: &str) -> bool {
    !version.is_empty() && version.len() <= 128 && version.bytes().all(|b| b.is_ascii_alphanumeric() || b"-.+_".contains(&b))
}

/// The name `npm pack` gives the tarball of a package: `@scope/name` 1.0.0 is `scope-name-1.0.0.tgz`.
pub fn npm_tarball_name(name: &str, version: &str) -> String {
    format!("{}-{version}.tgz", name.trim_start_matches('@').replace('/', "-"))
}

/// The SHA-512 of an `integrity` text (one or more words `<algorithm>-<base64>`), as `sha512-<base64>`.
pub fn sha512_integrity(text: &str) -> Option<String> {
    text.split_whitespace().filter_map(|word| word.strip_prefix("sha512-")).find_map(|b64| {
        let bytes = base64_decode(b64.split('?').next().unwrap_or(""))?;
        (bytes.len() == 64).then(|| format!("sha512-{}", base64_encode(&bytes)))
    })
}

fn integrity_bytes(digest: &str) -> Option<Vec<u8>> {
    base64_decode(digest.strip_prefix("sha512-")?).filter(|bytes| bytes.len() == 64)
}

/// The bytes a pin of pip or npm names.
fn pin_bytes(pin: &Pin) -> Option<Vec<u8>> {
    match pin.kind {
        Kind::Pip => decode_hex(&pin.digest).filter(|bytes| bytes.len() == 32),
        Kind::Npm => integrity_bytes(&pin.digest),
        Kind::GoMod => None,
    }
}

// ---------------------------------------------------------------------------------------------------------------------------
// The hash of the go command

fn h1_valid(text: &str) -> bool {
    text.strip_prefix("h1:").and_then(base64_decode).is_some_and(|bytes| bytes.len() == 32)
}

/// The `h1:` hash of the go command (golang.org/x/mod/sumdb/dirhash, Hash1) of files given as (name, SHA-256 hex of the bytes): the
/// names sorted, a name that is there twice hashed with the bytes of its last file, as the go command opens a zip.
pub fn hash1(files: &[(Vec<u8>, String)]) -> Result<String, String> {
    let mut last: BTreeMap<&[u8], &str> = BTreeMap::new();
    for (name, sum) in files {
        last.insert(name.as_slice(), sum.as_str());
    }
    let mut names: Vec<&[u8]> = files.iter().map(|(name, _)| name.as_slice()).collect();
    names.sort();
    let mut hasher = Hasher::new(HashAlg::Sha256);
    for name in names {
        if name.contains(&b'\n') {
            return Err("a file name in the zip holds a line break".to_string());
        }
        hasher.update(last.get(&name).copied().unwrap_or_default().as_bytes());
        hasher.update(b"  ");
        hasher.update(name);
        hasher.update(b"\n");
    }
    Ok(format!("h1:{}", base64_encode(&hasher.finalize().bytes)))
}

fn u16_at(data: &[u8], at: usize) -> Option<u16> {
    data.get(at..at.checked_add(2)?).map(|b| u16::from_le_bytes([b[0], b[1]]))
}

fn u32_at(data: &[u8], at: usize) -> Option<u32> {
    data.get(at..at.checked_add(4)?).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
}

fn hash_into(reader: &mut dyn Read, hasher: &mut Hasher) -> Result<u64, String> {
    let mut chunk = vec![0u8; 1 << 16];
    let mut total = 0u64;
    loop {
        let n = reader.read(&mut chunk).map_err(|e| format!("the zip: {e}"))?;
        if n == 0 {
            return Ok(total);
        }
        hasher.update(&chunk[..n]);
        total += n as u64;
    }
}

/// The files of a zip as (name, SHA-256 hex of the bytes unpacked), in the order of its central directory. A file is stored or deflated,
/// as the go command writes a module zip; a zip64 archive and an encrypted file are errors.
pub fn zip_file_sums(zip: &[u8]) -> Result<Vec<(Vec<u8>, String)>, String> {
    const END: u32 = 0x0605_4b50;
    const CENTRAL: u32 = 0x0201_4b50;
    const LOCAL: u32 = 0x0403_4b50;
    if zip.len() < 22 {
        return Err("the zip is shorter than its end record".to_string());
    }
    let lowest = zip.len().saturating_sub(22 + 0xFFFF);
    let mut at = zip.len() - 22;
    let end = loop {
        if u32_at(zip, at) == Some(END) {
            break at;
        }
        if at <= lowest {
            return Err("the zip has no end record".to_string());
        }
        at -= 1;
    };
    let count = usize::from(u16_at(zip, end + 10).unwrap_or(0));
    let start = u32_at(zip, end + 16).unwrap_or(u32::MAX);
    if count == 0xFFFF || start == u32::MAX {
        return Err("a zip64 archive; this command reads the zip of a module, which is smaller".to_string());
    }
    if count > MOST_ZIP_FILES {
        return Err(format!("{count} files in the zip, the most this command reads is {MOST_ZIP_FILES}"));
    }
    let short = || "the central directory of the zip is cut short".to_string();
    let mut at = start as usize;
    let mut sums = Vec::with_capacity(count);
    let mut unpacked = 0u64;
    for _ in 0..count {
        if u32_at(zip, at) != Some(CENTRAL) {
            return Err(short());
        }
        let flags = u16_at(zip, at + 8).ok_or_else(short)?;
        let method = u16_at(zip, at + 10).ok_or_else(short)?;
        let packed = u32_at(zip, at + 20).ok_or_else(short)?;
        let size = u32_at(zip, at + 24).ok_or_else(short)?;
        let name_len = usize::from(u16_at(zip, at + 28).ok_or_else(short)?);
        let extra_len = usize::from(u16_at(zip, at + 30).ok_or_else(short)?);
        let comment_len = usize::from(u16_at(zip, at + 32).ok_or_else(short)?);
        let local = u32_at(zip, at + 42).ok_or_else(short)? as usize;
        let name = zip.get(at + 46..at + 46 + name_len).ok_or_else(short)?.to_vec();
        at += 46 + name_len + extra_len + comment_len;
        let shown = String::from_utf8_lossy(&name).into_owned();
        if flags & 1 != 0 {
            return Err(format!("{shown}: an encrypted file in the zip"));
        }
        if packed == u32::MAX || size == u32::MAX {
            return Err(format!("{shown}: a zip64 size; this command reads the zip of a module, which is smaller"));
        }
        let size = u64::from(size);
        unpacked += size;
        if unpacked > MOST_UNZIPPED_BYTES {
            return Err(format!("the zip unpacks to more than {MOST_UNZIPPED_BYTES} bytes"));
        }
        if u32_at(zip, local) != Some(LOCAL) {
            return Err(format!("{shown}: no local header where the directory of the zip says"));
        }
        let local_name = usize::from(u16_at(zip, local + 26).ok_or_else(short)?);
        let local_extra = usize::from(u16_at(zip, local + 28).ok_or_else(short)?);
        let data_start = local + 30 + local_name + local_extra;
        let data = zip.get(data_start..data_start + packed as usize).ok_or_else(|| format!("{shown}: the data runs past the end of the zip"))?;
        let mut hasher = Hasher::new(HashAlg::Sha256);
        let got = match method {
            0 => {
                hasher.update(data);
                data.len() as u64
            }
            8 => {
                let mut reader = flate2::read::DeflateDecoder::new(data).take(size + 1);
                hash_into(&mut reader, &mut hasher)?
            }
            other => return Err(format!("{shown}: compression method {other}; a module zip is stored or deflated")),
        };
        if got != size {
            return Err(format!("{shown}: {got} bytes unpacked where the directory of the zip says {size}"));
        }
        sums.push((name, hex(&hasher.finalize().bytes)));
    }
    Ok(sums)
}

/// The `h1:` of a module zip, as go.sum names it.
pub fn go_h1_zip(zip: &[u8]) -> Result<String, String> {
    hash1(&zip_file_sums(zip)?)
}

/// The `h1:` of a go.mod file, as the `/go.mod` line of go.sum names it.
pub fn go_h1_mod(data: &[u8]) -> String {
    hash1(&[(b"go.mod".to_vec(), sha256_hex(data))]).unwrap_or_default()
}

/// Why the three files of a module version differ from the pins; `None` when each one matches.
fn check_go(pin: &Pin, zip: &[u8], module: &[u8], info: &[u8]) -> Option<String> {
    let who = format!("{} {}", pin.name, pin.version);
    match go_h1_zip(zip) {
        Ok(h1) if h1 == pin.digest => {}
        Ok(h1) => return Some(format!("{who}: the zip hashes to {h1}, go.sum pins {}", pin.digest)),
        Err(why) => return Some(format!("{who}: {why}")),
    }
    if pin.extra.is_empty() {
        return Some(format!("{who}: go.sum has no /go.mod line to check the .mod file with"));
    }
    let h1 = go_h1_mod(module);
    if h1 != pin.extra {
        return Some(format!("{who}: the .mod file hashes to {h1}, go.sum pins {}", pin.extra));
    }
    let named = serde_json::from_slice::<Value>(info).ok().and_then(|v| v["Version"].as_str().map(str::to_string));
    if named.as_deref() != Some(pin.version.as_str()) {
        return Some(format!("{who}: the .info file names the version {named:?}"));
    }
    None
}

// ---------------------------------------------------------------------------------------------------------------------------
// The lock files

/// The pins of a go.sum: one for each module version with a zip line, with the hash of its `/go.mod` line.
pub fn parse_go_sum(text: &str) -> Parsed {
    let mut parsed = Parsed::default();
    let mut zips: BTreeMap<(String, String), String> = BTreeMap::new();
    let mut mods: BTreeMap<(String, String), String> = BTreeMap::new();
    for (at, row) in text.lines().enumerate() {
        let words: Vec<&str> = row.split_whitespace().collect();
        if words.is_empty() {
            continue;
        }
        let (module, version, hash) = match words.as_slice() {
            [module, version, hash] => (*module, *version, *hash),
            _ => {
                parsed.note(format!("go.sum line {}: three words are expected", at + 1));
                continue;
            }
        };
        if !h1_valid(hash) {
            parsed.note(format!("go.sum line {}: the third word is no h1: hash", at + 1));
            continue;
        }
        let (version, table) = match version.strip_suffix("/go.mod") {
            Some(plain) => (plain, &mut mods),
            None => (version, &mut zips),
        };
        if !valid_module_path(module) || !valid_go_version(version) {
            parsed.note(format!("go.sum line {}: a module path or version that this command leaves to the go command", at + 1));
            continue;
        }
        table.insert((module.to_string(), version.to_string()), hash.to_string());
    }
    let mut pins = BTreeSet::new();
    for ((module, version), hash) in zips {
        let extra = mods.get(&(module.clone(), version.clone())).cloned().unwrap_or_default();
        pins.insert(Pin { kind: Kind::GoMod, name: module, version, digest: hash, extra });
    }
    parsed.finish(pins)
}

/// The text of a line of a requirements file before its comment: a `#` at the start or after white space starts one.
fn strip_comment(row: &str) -> &str {
    let bytes = row.as_bytes();
    for (at, &b) in bytes.iter().enumerate() {
        if b == b'#' && (at == 0 || bytes[at - 1].is_ascii_whitespace()) {
            return &row[..at];
        }
    }
    row
}

/// The pins of a requirements file: one for each `--hash=sha256:` of a line `name==version`. A line that ends with a backslash goes on
/// in the next line; option lines (`-r`, `--index-url`) are skipped.
pub fn parse_requirements(text: &str) -> Parsed {
    let mut parsed = Parsed::default();
    let mut logical: Vec<(usize, String)> = Vec::new();
    let mut current = String::new();
    let mut first = 1;
    for (at, raw) in text.lines().enumerate() {
        if current.is_empty() {
            first = at + 1;
        }
        let row = strip_comment(raw).trim_end();
        match row.strip_suffix('\\') {
            Some(head) => {
                current.push_str(head);
                current.push(' ');
            }
            None => {
                current.push_str(row);
                logical.push((first, std::mem::take(&mut current)));
            }
        }
    }
    if !current.trim().is_empty() {
        logical.push((first, current));
    }
    let mut pins = BTreeSet::new();
    for (number, text) in logical {
        let words: Vec<&str> = text.split_whitespace().collect();
        let Some(head) = words.first() else { continue };
        if head.starts_with('-') {
            continue;
        }
        let (mut spec, mut hashes, mut options, mut at) = (Vec::new(), Vec::new(), false, 0);
        while at < words.len() {
            let word = words[at];
            options |= word.starts_with("--");
            if !options {
                spec.push(word);
                at += 1;
                continue;
            }
            let value = if word == "--hash" {
                at += 1;
                words.get(at).copied()
            } else {
                word.strip_prefix("--hash=")
            };
            if let Some(value) = value {
                match value.strip_prefix("sha256:") {
                    Some(digest) if digest.len() == 64 && digest.bytes().all(|b| b.is_ascii_hexdigit()) => hashes.push(digest.to_ascii_lowercase()),
                    _ => parsed.note(format!("requirements line {number}: a hash that is no sha256 pin is skipped")),
                }
            }
            at += 1;
        }
        let spec = spec.join(" ");
        let spec = spec.split(';').next().unwrap_or("").trim();
        let Some((name, version)) = spec.split_once("==") else {
            parsed.note(format!("requirements line {number}: the version is named with a sign other than =="));
            continue;
        };
        let name = normalize_project(name.split('[').next().unwrap_or(""));
        let version = version.trim_start_matches('=').trim();
        let name_ok = !name.is_empty() && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-');
        let version_ok = !version.is_empty() && version.len() <= 128 && version.bytes().all(|b| b.is_ascii_alphanumeric() || b"._+!-".contains(&b));
        if !name_ok || !version_ok {
            parsed.note(format!("requirements line {number}: a name or version that this command leaves to pip"));
            continue;
        }
        if hashes.is_empty() {
            parsed.note(format!("requirements line {number}: {name}=={version} has no --hash=sha256 pin"));
            continue;
        }
        for digest in hashes {
            pins.insert(Pin { kind: Kind::Pip, name: name.clone(), version: version.to_string(), digest, extra: String::new() });
        }
    }
    parsed.finish(pins)
}

/// The pins of a package-lock.json of version 2 or 3: one for each package of the `packages` map that is fetched from a registry
/// (`resolved` is an http address) and has a SHA-512 `integrity`. Links, the root and bundled packages are skipped.
pub fn parse_package_lock(text: &str) -> Parsed {
    let mut parsed = Parsed::default();
    let doc: Value = match serde_json::from_str(text) {
        Ok(doc) => doc,
        Err(e) => {
            parsed.note(format!("package-lock.json is no JSON: {e}"));
            return parsed;
        }
    };
    let Some(packages) = doc["packages"].as_object() else {
        parsed.note(format!("package-lock.json of lockfileVersion {} has no packages map; versions 2 and 3 have one", doc["lockfileVersion"]));
        return parsed;
    };
    let mut pins = BTreeSet::new();
    for (path, package) in packages {
        if path.is_empty() || package["link"].as_bool() == Some(true) {
            continue;
        }
        let resolved = package["resolved"].as_str().unwrap_or("");
        if !resolved.starts_with("https://") && !resolved.starts_with("http://") {
            continue;
        }
        let from_path = path.rsplit("node_modules/").next().unwrap_or("");
        let name = package["name"].as_str().unwrap_or(from_path);
        let (Some(version), Some(integrity)) = (package["version"].as_str(), package["integrity"].as_str()) else { continue };
        if !valid_npm_name(name) || !valid_npm_version(version) {
            parsed.note(format!("{path}: {name} {version} is a name or version this command leaves to npm"));
            continue;
        }
        let Some(digest) = sha512_integrity(integrity) else {
            parsed.note(format!("{name} {version}: the integrity holds no sha512"));
            continue;
        };
        pins.insert(Pin { kind: Kind::Npm, name: name.to_string(), version: version.to_string(), digest, extra: String::new() });
    }
    parsed.finish(pins)
}

/// The pins of a lock file of the ecosystem.
pub fn parse(kind: Kind, text: &str) -> Parsed {
    match kind {
        Kind::GoMod => parse_go_sum(text),
        Kind::Pip => parse_requirements(text),
        Kind::Npm => parse_package_lock(text),
    }
}

// ---------------------------------------------------------------------------------------------------------------------------
// Keys and entries

/// The key of a pin: the ecosystem, the name, the version, the digest and the scope, each with its length, so that no value runs into the
/// next. A pin that changes is another key.
pub fn key_of(pin: &Pin, scope: &str) -> String {
    let mut text = format!("azci-seed 1 {}\n", pin.kind.word());
    for (name, value) in [("name", pin.name.as_str()), ("version", pin.version.as_str()), ("pin", pin.digest.as_str()), ("scope", scope)] {
        text.push_str(&format!("{name} {}:{value}\n", value.len()));
    }
    cache::id_of(HashRole::Id, &[text.as_bytes()])
}

/// The entry of a pin: `unit` is the module path, the file name of pip or the package name; `files` are (name, bytes) in the order of the
/// outputs, each name made into the name of an output.
pub fn entry_of(pin: &Pin, key: &str, scope: &str, at_s: u64, unit: &str, files: &[(String, &[u8])]) -> Entry {
    Entry {
        key: key.to_string(),
        crate_name: unit.to_string(),
        version: pin.version.clone(),
        target: String::new(),
        toolchain: String::new(),
        meta: Meta { registry: true, ..Meta::default() },
        signer: None,
        scope: scope.to_string(),
        producer: Producer {
            azci: env!("CARGO_PKG_VERSION").to_string(),
            rustc: String::new(),
            os: std::env::consts::OS.to_string(),
            arch: std::env::consts::ARCH.to_string(),
            node: String::new(),
            at_s,
        },
        outputs: files.iter().map(|(name, data)| Output { name: output_name(name), blob: cache::blob_id(data), size: data.len() as u64 }).collect(),
        stderr: String::new(),
        compile_ms: 0,
        verified: 0,
        bad: false,
        ecosystem: pin.kind.word().to_string(),
        action: "seed".to_string(),
        // no program ran: the bytes were checked against the hash of the pin, so a seeded entry names the lane pin
        lane: "pin".to_string(),
    }
}

// ---------------------------------------------------------------------------------------------------------------------------
// seed

/// What `seed` found for one pin.
enum Candidate {
    /// The folder holds no file of the pin.
    Absent,
    /// A file of the pin with other bytes than the pin, or a file that could not be read: the line says which.
    Refused(String),
    /// The files that match the pin: the unit and (name, bytes) in the order of the outputs.
    Files { unit: String, files: Vec<(String, Vec<u8>)> },
}

/// What `seed` did.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SeedReport {
    pub pins: usize,
    pub stored: usize,
    /// Entries the cache folder holds already.
    pub kept: usize,
    /// Pins with no file in the folder.
    pub absent: usize,
    /// Files whose bytes differ from the pin, and files that could not be read.
    pub refused: usize,
    pub lines: Vec<String>,
}

/// A file of the folder that `seed` reads, with its digest.
struct Scanned {
    path: PathBuf,
    name: String,
    digest: Vec<u8>,
}

/// The files at the top of a folder, with their digests, sorted by name.
fn scan(from: &Path, alg: HashAlg, lines: &mut Vec<String>) -> Result<Vec<Scanned>, String> {
    let entries = fs::read_dir(from).map_err(|e| format!("{}: {e}", from.display()))?;
    let mut found = Vec::new();
    for entry in entries.flatten() {
        if found.len() >= MOST_SCANNED {
            line(lines, format!("{}: more than {MOST_SCANNED} files, the first {MOST_SCANNED} are read", from.display()));
            break;
        }
        let Ok(meta) = entry.metadata() else { continue };
        let Some(name) = entry.file_name().to_str().map(str::to_string) else { continue };
        if !meta.is_file() {
            continue;
        }
        if meta.len() > MOST_FILE_BYTES {
            line(lines, format!("{name}: over {MOST_FILE_BYTES} bytes, skipped"));
            continue;
        }
        let path = entry.path();
        let digest = file_digest(&path, alg)?;
        found.push(Scanned { path, name, digest });
    }
    found.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(found)
}

/// The files of the pins of pip or npm in a scanned folder, found by their digest. A file that is named like a pinned version and has
/// other bytes is refused; `names_of` says which name and version a file name stands for.
fn by_scan(pins: &[Pin], scanned: &[Scanned], alg: HashAlg, names_of: &dyn Fn(&str) -> Option<(String, String)>) -> Vec<(Pin, Candidate)> {
    let mut used = BTreeSet::new();
    let mut out = Vec::new();
    for pin in pins {
        let Some(want) = pin_bytes(pin) else {
            out.push((pin.clone(), Candidate::Refused(format!("{} {}: the pin is no digest", pin.name, pin.version))));
            continue;
        };
        let Some(at) = scanned.iter().position(|s| s.digest == want) else {
            out.push((pin.clone(), Candidate::Absent));
            continue;
        };
        used.insert(at);
        let file = &scanned[at];
        let candidate = match read_capped(&file.path, MOST_FILE_BYTES) {
            Ok(data) if digest_of(alg, &data) == want => Candidate::Files { unit: file.name.clone(), files: vec![(file.name.clone(), data)] },
            Ok(_) => Candidate::Refused(format!("{}: the file changed while it was read", file.name)),
            Err(why) => Candidate::Refused(why),
        };
        out.push((pin.clone(), candidate));
    }
    for (at, file) in scanned.iter().enumerate() {
        if used.contains(&at) {
            continue;
        }
        let Some((name, version)) = names_of(&file.name) else { continue };
        if let Some(pin) = pins.iter().find(|p| p.name == name && p.version == version) {
            let why = format!("{}: its bytes match none of the pins of {} {}", file.name, pin.name, pin.version);
            out.push((pin.clone(), Candidate::Refused(why)));
        }
    }
    out
}

/// The three files of a module version in the download folder of the module cache (`<module>/@v/<version>.zip`, escaped).
fn go_files(from: &Path, pin: &Pin) -> Result<Candidate, String> {
    let dir = from.join(escape_go(&pin.name)).join("@v");
    let base = escape_go(&pin.version);
    let Some(zip) = read_optional(&dir.join(format!("{base}.zip")), MOST_FILE_BYTES)? else { return Ok(Candidate::Absent) };
    let module = read_optional(&dir.join(format!("{base}.mod")), MOST_FILE_BYTES)?;
    let info = read_optional(&dir.join(format!("{base}.info")), MOST_FILE_BYTES)?;
    let (Some(module), Some(info)) = (module, info) else {
        return Ok(Candidate::Refused(format!("{} {}: the zip is there and its .mod or .info file is missing", pin.name, pin.version)));
    };
    if let Some(why) = check_go(pin, &zip, &module, &info) {
        return Ok(Candidate::Refused(why));
    }
    let files = vec![(format!("{}.info", pin.version), info), (format!("{}.mod", pin.version), module), (format!("{}.zip", pin.version), zip)];
    Ok(Candidate::Files { unit: pin.name.clone(), files })
}

/// The content folder of an npm cache: `content-v2` in the folder, or in its `_cacache`.
fn cacache_content(from: &Path) -> Option<PathBuf> {
    [from.join("content-v2"), from.join("_cacache").join("content-v2")].into_iter().find(|p| p.is_dir())
}

/// Where the npm cache keeps the bytes of an integrity: `content-v2/sha512/<2 hex>/<2 hex>/<the other hex digits>`.
pub fn cacache_path(content: &Path, digest: &str) -> Option<PathBuf> {
    let hex = hex(&integrity_bytes(digest)?);
    Some(content.join("sha512").join(&hex[..2]).join(&hex[2..4]).join(&hex[4..]))
}

fn npm_from_cacache(content: &Path, pin: &Pin) -> Candidate {
    let Some(path) = cacache_path(content, &pin.digest) else {
        return Candidate::Refused(format!("{} {}: the integrity is no sha512", pin.name, pin.version));
    };
    match read_optional(&path, MOST_FILE_BYTES) {
        Ok(None) => Candidate::Absent,
        Ok(Some(data)) if Some(digest_of(HashAlg::Sha512, &data)) == integrity_bytes(&pin.digest) => {
            Candidate::Files { unit: pin.name.clone(), files: vec![(npm_tarball_name(&pin.name, &pin.version), data)] }
        }
        Ok(Some(_)) => Candidate::Refused(format!("{} {}: the file of the npm cache has other bytes than the integrity", pin.name, pin.version)),
        Err(why) => Candidate::Refused(why),
    }
}

/// Makes an entry for every pin of `lock` whose files are in `from` and match the pin, and keeps it through `chain` (signed with the
/// cache signing key that its trust names, the files first, then the entry). `from` is the download folder of the Go module cache, a folder of
/// wheels and sdists, or a folder of npm tarballs or an npm cache. `at_s` is the time the entries are made.
pub fn seed(kind: Kind, lock: &str, from: &Path, chain: &ChainStore, scope: &str, at_s: u64) -> Result<SeedReport, String> {
    if !from.is_dir() {
        return Err(format!("{}: no such folder", from.display()));
    }
    let parsed = parse(kind, lock);
    let mut report = SeedReport { pins: parsed.pins.len(), ..SeedReport::default() };
    for note in parsed.notes {
        line(&mut report.lines, note);
    }
    let candidates: Vec<(Pin, Candidate)> = match kind {
        Kind::GoMod => parsed.pins.iter().map(|pin| (pin.clone(), go_files(from, pin).unwrap_or_else(Candidate::Refused))).collect(),
        Kind::Pip => {
            let scanned = scan(from, HashAlg::Sha256, &mut report.lines)?;
            by_scan(&parsed.pins, &scanned, HashAlg::Sha256, &pip_file_project)
        }
        Kind::Npm => match cacache_content(from) {
            Some(content) => parsed.pins.iter().map(|pin| (pin.clone(), npm_from_cacache(&content, pin))).collect(),
            None => {
                let scanned = scan(from, HashAlg::Sha512, &mut report.lines)?;
                let names_of = |file: &str| parsed.pins.iter().find(|p| npm_tarball_name(&p.name, &p.version) == file).map(|p| (p.name.clone(), p.version.clone()));
                by_scan(&parsed.pins, &scanned, HashAlg::Sha512, &names_of)
            }
        },
    };
    for (pin, candidate) in candidates {
        let (unit, files) = match candidate {
            Candidate::Absent => {
                report.absent += 1;
                continue;
            }
            Candidate::Refused(why) => {
                report.refused += 1;
                line(&mut report.lines, format!("skipped: {why}"));
                continue;
            }
            Candidate::Files { unit, files } => match kind {
                Kind::Npm => (pin.name.clone(), files.into_iter().map(|(_, data)| (npm_tarball_name(&pin.name, &pin.version), data)).collect::<Vec<_>>()),
                _ => (unit, files),
            },
        };
        if kind == Kind::Pip && !valid_file_name(&unit) {
            report.refused += 1;
            line(&mut report.lines, format!("skipped: {unit:?}: a file name with characters this command writes to no folder"));
            continue;
        }
        let key = key_of(&pin, scope);
        if chain.local.holds(&key) {
            report.kept += 1;
            continue;
        }
        let named: Vec<(String, &[u8])> = files.iter().map(|(name, data)| (name.clone(), data.as_slice())).collect();
        let entry = entry_of(&pin, &key, scope, at_s, &unit, &named);
        let blobs: Vec<Vec<u8>> = files.into_iter().map(|(_, data)| data).collect();
        chain.save(&key, &entry, &blobs)?;
        report.stored += 1;
    }
    Ok(report)
}

// ---------------------------------------------------------------------------------------------------------------------------
// materialize

/// The counts of one ecosystem.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Tally {
    pub pins: usize,
    pub written: usize,
    /// Keys that no store holds: the tool fetches them.
    pub misses: usize,
    /// Entries whose files differ from the pin, and lookups that failed.
    pub refused: usize,
}

/// What `materialize` did: the counts by ecosystem, the lines about what was skipped, and the environment lines for the job.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Report {
    pub tallies: BTreeMap<String, Tally>,
    pub lines: Vec<String>,
    pub env: Vec<String>,
}

/// The names of the lock files at the top of a project folder: go.sum, `requirements*.txt` (at most 64) and package-lock.json. A link counts too:
/// whether it may be read is decided when it is opened ([`lock_text`]).
pub fn lock_files(project: &Path) -> Vec<(Kind, String)> {
    let there = |name: &str| fs::symlink_metadata(project.join(name)).is_ok_and(|meta| !meta.is_dir());
    let mut requirements: Vec<String> = fs::read_dir(project)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|entry| entry.file_name().into_string().ok())
        .filter(|name| name.starts_with("requirements") && name.ends_with(".txt") && there(name))
        .collect();
    requirements.sort();
    let one = |kind: Kind, name: &str| there(name).then(|| (kind, name.to_string()));
    let pip = requirements.into_iter().take(MOST_REQUIREMENTS_FILES).map(|name| (Kind::Pip, name));
    one(Kind::GoMod, "go.sum").into_iter().chain(pip).chain(one(Kind::Npm, "package-lock.json")).collect()
}

/// The text of a lock file of the project. Whoever wrote the project chose its links: with `go.sum -> /home/me/.netrc` the lines of that file would
/// stand in the log of the job, as lines that are no go.sum. So a link is followed only to another file of the project.
fn lock_text(project: &Path, name: &str) -> Result<String, String> {
    crate::step_read::text_inside(project, name, MOST_LOCK_BYTES)
        .ok_or_else(|| format!("{name}: not read. It leads out of the project, is larger than {}, or is no text", crate::textfmt::size(MOST_LOCK_BYTES)))
}

/// The environment lines that point a tool at the folders `materialize` wrote under `out` (an absolute path).
pub fn env_lines(kind: Kind, out: &Path) -> Vec<String> {
    let at = |sub: &str| out.join(sub).display().to_string();
    match kind {
        Kind::GoMod => vec![format!("GOPROXY=file://{},https://proxy.golang.org,direct", at("gomod"))],
        Kind::Pip => vec![format!("PIP_FIND_LINKS={}", at("pip"))],
        Kind::Npm => vec![format!("npm_config_cache={}", at("npm")), "npm_config_prefer_offline=true".to_string()],
    }
}

/// Checks the files of an entry against the pin and writes them into the layout of the tool under `out`.
fn place(pin: &Pin, entry: &Entry, blobs: &[Vec<u8>], out: &Path, go_lists: &mut BTreeMap<String, BTreeSet<String>>) -> Result<(), String> {
    let kind = pin.kind;
    let who = format!("{} {} {}", kind.word(), pin.name, pin.version);
    if entry.ecosystem != kind.word() || entry.version != pin.version || entry.outputs.len() != blobs.len() {
        return Err(format!("{who}: the entry is of {} {} {}", entry.ecosystem, entry.crate_name, entry.version));
    }
    match kind {
        Kind::GoMod => {
            if entry.crate_name != pin.name {
                return Err(format!("{who}: the entry is of the module {}", entry.crate_name));
            }
            let named = |suffix: &str| entry.outputs.iter().zip(blobs).find(|(o, _)| o.name.ends_with(suffix)).map(|(_, data)| data.as_slice());
            let (Some(zip), Some(module), Some(info)) = (named(".zip"), named(".mod"), named(".info")) else {
                return Err(format!("{who}: the entry lacks its .zip, .mod or .info file"));
            };
            if let Some(why) = check_go(pin, zip, module, info) {
                return Err(why);
            }
            let dir = out.join("gomod").join(escape_go(&pin.name)).join("@v");
            let base = escape_go(&pin.version);
            for (extension, data) in [("info", info), ("mod", module), ("zip", zip)] {
                write_file(&dir.join(format!("{base}.{extension}")), data)?;
            }
            go_lists.entry(pin.name.clone()).or_default().insert(pin.version.clone());
        }
        Kind::Pip => {
            let [data] = blobs else { return Err(format!("{who}: an entry of pip holds one file")) };
            if !valid_file_name(&entry.crate_name) || pip_file_project(&entry.crate_name).map(|(name, _)| name).as_deref() != Some(pin.name.as_str()) {
                return Err(format!("{who}: the entry names the file {:?}", entry.crate_name));
            }
            if sha256_hex(data) != pin.digest {
                return Err(format!("{who}: {} has other bytes than the pin sha256:{}", entry.crate_name, pin.digest));
            }
            write_file(&out.join("pip").join(&entry.crate_name), data)?;
        }
        Kind::Npm => {
            let [data] = blobs else { return Err(format!("{who}: an entry of npm holds one file")) };
            if entry.crate_name != pin.name {
                return Err(format!("{who}: the entry is of the package {}", entry.crate_name));
            }
            let want = integrity_bytes(&pin.digest).ok_or_else(|| format!("{who}: the integrity is no sha512"))?;
            if digest_of(HashAlg::Sha512, data) != want {
                return Err(format!("{who}: the tarball has other bytes than the integrity {}", pin.digest));
            }
            let path = cacache_path(&out.join("npm").join("_cacache").join("content-v2"), &pin.digest).ok_or_else(|| format!("{who}: the integrity is no sha512"))?;
            write_file(&path, data)?;
        }
    }
    Ok(())
}

/// Reads the lock files of `project`, looks the key of every pin up in the stores that `chain_for` makes for its ecosystem (the stores of a
/// build: this folder, the nodes, the shared cache with its trust judgement), checks the files of every hit against the pin and writes
/// them under `out` (an absolute path) in the layout of the tool. A key that misses is counted; the tool fetches it. A step planner calls
/// it before a step and adds `Report::env` to the environment of the step.
pub fn materialize(project: &Path, out: &Path, scope: &str, chain_for: &dyn Fn(Kind) -> Result<ChainStore, String>) -> Result<Report, String> {
    let mut report = Report::default();
    let mut chains: BTreeMap<Kind, ChainStore> = BTreeMap::new();
    let mut go_lists: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    for (kind, name) in lock_files(project) {
        let text = match lock_text(project, &name) {
            Ok(text) => text,
            Err(why) => {
                line(&mut report.lines, why);
                continue;
            }
        };
        if kind == Kind::Pip && !text.contains("--hash") {
            continue;
        }
        let parsed = parse(kind, &text);
        for note in parsed.notes {
            line(&mut report.lines, format!("{name}: {note}"));
        }
        if parsed.pins.is_empty() {
            continue;
        }
        if !chains.contains_key(&kind) {
            chains.insert(kind, chain_for(kind)?);
        }
        let chain = &chains[&kind];
        let tally = report.tallies.entry(kind.word().to_string()).or_default();
        for pin in &parsed.pins {
            tally.pins += 1;
            let found = match chain.find(&key_of(pin, scope), scope) {
                Ok(Some(found)) if !found.entry.bad => found,
                Ok(_) => {
                    tally.misses += 1;
                    continue;
                }
                Err(why) => {
                    tally.refused += 1;
                    line(&mut report.lines, format!("{} {} {}: {why}", kind.word(), pin.name, pin.version));
                    continue;
                }
            };
            match place(pin, &found.entry, &found.blobs, out, &mut go_lists) {
                Ok(()) => tally.written += 1,
                Err(why) => {
                    tally.refused += 1;
                    line(&mut report.lines, format!("refused: {why}"));
                }
            }
        }
    }
    // the list of the versions of each module in the GOPROXY folder, with the versions written before
    for (module, versions) in go_lists {
        let path = out.join("gomod").join(escape_go(&module)).join("@v").join("list");
        let mut all: BTreeSet<String> = fs::read_to_string(&path).unwrap_or_default().lines().map(str::trim).filter(|v| valid_go_version(v)).map(str::to_string).collect();
        all.extend(versions);
        let text: String = all.into_iter().map(|v| v + "\n").collect();
        write_file(&path, text.as_bytes())?;
    }
    for kind in Kind::ALL {
        if report.tallies.get(kind.word()).is_some_and(|t| t.written > 0) {
            report.env.extend(env_lines(kind, out));
        }
    }
    Ok(report)
}

// ---------------------------------------------------------------------------------------------------------------------------
// The commands

/// The values of the flags `names` and the other words.
fn flags_of(args: &[String], names: &[&str]) -> Result<(BTreeMap<String, String>, Vec<String>), String> {
    let (mut values, mut words, mut at) = (BTreeMap::new(), Vec::new(), 0);
    while at < args.len() {
        let arg = &args[at];
        if names.contains(&arg.as_str()) {
            let value = args.get(at + 1).ok_or_else(|| format!("{arg} needs a value"))?;
            values.insert(arg.clone(), value.clone());
            at += 2;
        } else {
            words.push(arg.clone());
            at += 1;
        }
    }
    Ok((values, words))
}

/// The settings of the cache from the environment, with the cache folder `dir` when one is named.
fn config_in(dir: Option<&String>) -> Result<Config, String> {
    let mut config = Config::from_env()?;
    if let Some(dir) = dir {
        config.dir = PathBuf::from(dir);
        config.limit_bytes = cache::default_limit(&config.dir);
    }
    Ok(config)
}

/// `azci cache seed gomod|pip|npm --lock FILE --from DIR [--dir DIR]`, after the arguments were checked against the help table.
pub fn seed_command(args: &[String]) -> Result<u8, String> {
    let (values, words) = flags_of(args, &["--lock", "--from", "--dir"])?;
    let kind = match words.as_slice() {
        [word] => Kind::of(word).ok_or_else(|| format!("azci cache seed {word}: the ecosystems are gomod, pip and npm"))?,
        _ => return Err("azci cache seed: name one ecosystem: gomod, pip or npm".to_string()),
    };
    let lock = values.get("--lock").ok_or("azci cache seed: --lock FILE names the lock file")?;
    let from = values.get("--from").ok_or("azci cache seed: --from DIR names the folder of the files")?;
    let config = config_in(values.get("--dir"))?;
    let get = |name: &str| config.env.iter().find(|(k, _)| k == name).map(|(_, v)| v.clone());
    let text = String::from_utf8(read_capped(Path::new(lock), MOST_LOCK_BYTES)?).map_err(|_| format!("{lock}: the lock file is no UTF-8 text"))?;
    let signing = cache_trust::sign_key_path(&get).map(|path| cache_trust::load_signing(&path)).transpose()?.flatten();
    match &signing {
        Some(signing) => crate::say(&format!("seed: the entries are signed with the cache signing key {}", signing.key_id())),
        None => crate::say("seed: this machine has no cache signing key, so the entries stay unsigned and the pool takes none of them; azci cache pool-key --create makes the key"),
    }
    let chain = ChainStore::new(LocalStore::open(&config.dir, config.limit_bytes)?, Vec::new(), false).with_trust(Trust::from_get(&get, &config.dir));
    let report = seed(kind, &text, Path::new(from), &chain, &config.scope, crate::clock::now_s())?;
    for text in &report.lines {
        crate::say(text);
    }
    crate::say(&format!(
        "seed {}: {} pins, {} entries stored, {} kept already, {} absent from {from}, {} skipped; cache folder {}",
        kind.word(),
        report.pins,
        report.stored,
        report.kept,
        report.absent,
        report.refused,
        config.dir.display()
    ));
    Ok(0)
}

/// What a job runner does before the first step that runs a program: the files of the lock files of `project` that the cache holds are
/// written below `out`, and the variables the tool needs to find them come back as (name, value). The lines say what happened. A
/// failure is a line and an empty list: the step runs, and the tool fetches what it needs.
pub fn before_step(project: &Path, out: &Path) -> (Vec<(String, String)>, Vec<String>) {
    if lock_files(project).is_empty() {
        return (Vec::new(), Vec::new());
    }
    let prepared = crate::private::make_folder(out).map_err(|e| format!("{}: {e}", out.display())).and_then(|()| fs::canonicalize(out).map_err(|e| format!("{}: {e}", out.display())));
    let result = prepared.and_then(|out| {
        let config = Config::from_env()?;
        materialize(project, &out, &config.scope, &|kind: Kind| config.chain_for(kind.word()))
    });
    match result {
        Ok(report) => {
            let mut lines: Vec<String> = report.lines.iter().map(|l| format!("seed: {l}")).collect();
            for (word, tally) in &report.tallies {
                lines.push(format!("seed {word}: {} pins, {} written, {} misses, {} refused", tally.pins, tally.written, tally.misses, tally.refused));
            }
            let env = report.env.iter().filter_map(|l| l.split_once('=')).map(|(k, v)| (k.to_string(), v.to_string())).collect();
            (env, lines)
        }
        Err(why) => (Vec::new(), vec![format!("seed: skipped: {why}")]),
    }
}

/// Where a guest sees the seeded files of its run.
pub const GUEST_SEED: &str = "/seed";

/// A new folder for the seeded files of one run below `root` (made if it is missing): its name holds the process and the time, and a
/// folder that exists already is refused, so no run uses the folder of another.
pub fn run_folder(root: &Path) -> Result<PathBuf, String> {
    crate::private::make_folder(root).map_err(|e| format!("{}: {e}", root.display()))?;
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos());
    let folder = root.join(format!("{}-{nanos}", std::process::id()));
    let mut builder = fs::DirBuilder::new();
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
    builder.create(&folder).map_err(|e| format!("{}: {e}", folder.display()))?;
    fs::canonicalize(&folder).map_err(|e| format!("{}: {e}", folder.display()))
}

/// Takes the write bits from every file and folder below `folder` (files 0444, folders 0555; links stay as they are). A guest that
/// runs as the user of the node can still change the mode, so this is the guard until the engine mounts a volume read-only.
pub fn make_read_only(folder: &Path) -> Result<(), String> {
    set_modes(folder, 0o444, 0o555)
}

/// Removes a folder made by [`run_folder`] with everything below it, unread: the modes are restored first. A path that is not below
/// `root` is refused.
pub fn remove_run_folder(root: &Path, folder: &Path) -> Result<(), String> {
    if folder == root || !folder.starts_with(root) {
        return Err(format!("{}: not a folder of a run below {}", folder.display(), root.display()));
    }
    set_modes(folder, 0o600, 0o700)?;
    fs::remove_dir_all(folder).map_err(|e| format!("{}: {e}", folder.display()))
}

#[cfg(unix)]
fn set_modes(at: &Path, file: u32, folder: u32) -> Result<(), String> {
    use std::os::unix::fs::PermissionsExt;
    let meta = fs::symlink_metadata(at).map_err(|e| format!("{}: {e}", at.display()))?;
    if meta.file_type().is_symlink() {
        return Ok(());
    }
    if meta.is_dir() {
        // the folder must be open to be listed, and closed (or opened) last
        fs::set_permissions(at, fs::Permissions::from_mode(0o700)).map_err(|e| format!("{}: {e}", at.display()))?;
        for item in fs::read_dir(at).map_err(|e| format!("{}: {e}", at.display()))? {
            set_modes(&item.map_err(|e| format!("{}: {e}", at.display()))?.path(), file, folder)?;
        }
        fs::set_permissions(at, fs::Permissions::from_mode(folder)).map_err(|e| format!("{}: {e}", at.display()))
    } else {
        fs::set_permissions(at, fs::Permissions::from_mode(file)).map_err(|e| format!("{}: {e}", at.display()))
    }
}

#[cfg(not(unix))]
fn set_modes(_at: &Path, _file: u32, _folder: u32) -> Result<(), String> {
    Ok(())
}

/// The variables of a host run as the guest sees them: the folder of the seeded files is [`GUEST_SEED`] there.
pub fn for_guest(folder: &Path, env: &[(String, String)]) -> Vec<(String, String)> {
    let host = folder.display().to_string();
    env.iter().map(|(name, value)| (name.clone(), value.replace(&host, GUEST_SEED))).collect()
}

/// `azci cache materialize --dir PROJECT --out DIR [--cache-dir DIR]`: the counts and the skipped items go to standard error, the
/// environment lines to standard output, so that `>> "$GITHUB_ENV"` takes them as they are.
pub fn materialize_command(args: &[String]) -> Result<u8, String> {
    let (values, words) = flags_of(args, &["--dir", "--out", "--cache-dir"])?;
    if let Some(word) = words.first() {
        return Err(format!("{word}: not an argument of azci cache materialize"));
    }
    let project = PathBuf::from(values.get("--dir").ok_or("azci cache materialize: --dir DIR names the project folder")?);
    let out = values.get("--out").ok_or("azci cache materialize: --out DIR names the folder to write to")?;
    fs::create_dir_all(out).map_err(|e| format!("{out}: {e}"))?;
    let out = fs::canonicalize(out).map_err(|e| format!("{out}: {e}"))?;
    let config = config_in(values.get("--cache-dir"))?;
    let report = materialize(&project, &out, &config.scope, &|kind: Kind| config.chain_for(kind.word()))?;
    for text in &report.lines {
        eprintln!("AzCI: materialize: {text}");
    }
    for (word, tally) in &report.tallies {
        eprintln!(
            "AzCI: materialize {word}: {} pins, {} written, {} misses (the tool fetches them), {} refused",
            tally.pins, tally.written, tally.misses, tally.refused
        );
    }
    for text in &report.env {
        crate::say(text);
    }
    Ok(0)
}

#[cfg(test)]
#[path = "cache_seed_test.rs"]
mod tests;
