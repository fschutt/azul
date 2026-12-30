//! A `.sdt` file in the zip form, as one thing: [`open`] reads and checks it (the zip shape and the caps, the signature over the exact
//! bytes of `sdt.toml` before any TOML is parsed, the digest list against the entries), [`read_verified`] hands out one entry after its
//! digest was checked, and [`write`] makes the file from an `sdt.toml` of an author, the files and the owner key.
//!
//! The order of the checks of [`open`] is the order of trust: the end record and the central directory (sizes only), then `sdt.toml`
//! and `sdt.sig` (the only two entries that are inflated), then the signature, then the pin, then the TOML. No other entry is
//! inflated before the signature holds.

use std::io::Write;

use azul_crypto::rng::Rng;

use crate::{
    error::{Result, SdtError},
    keys::OwnerKeys,
    limits::Limits,
    sig::{self, Sig},
    sitemeta::{self, Mode, Options, SiteMeta, MARKER},
    source::{Content, ReadAt},
    suite::{Suite, DIGEST_BYTES},
    text::hex,
    zip::{self, Compress, ZipEntry, ZipIndex, ZipWriter},
};

/// The word before the digits of a digest. A later suite changes the word and `digest_of`, not the call sites.
pub const DIGEST_WORD: &str = "sha256";
/// The label of the build id: the hash of the exact bytes of `sdt.toml`.
pub const BUILD_ID_LABEL: &[u8] = b"azlin-sdt/v4 build";

/// How a file is opened.
#[derive(Clone, Debug)]
pub struct OpenOptions {
    pub limits: Limits,
    /// The version of this program, for `min_azproxy`.
    pub program_version: String,
    /// The id of the publisher this site is pinned to. When it is set, a file signed by another key is refused.
    pub publisher: Option<[u8; DIGEST_BYTES]>,
}

/// An open `.sdt` file.
#[derive(Clone, Debug)]
pub struct SdtFile {
    pub index: ZipIndex,
    pub meta: SiteMeta,
    /// The exact bytes of `sdt.toml`.
    pub meta_bytes: Vec<u8>,
    pub sig: Sig,
    /// The hash of the exact bytes of `sdt.toml`: the root that rollout records name.
    pub build_id: [u8; DIGEST_BYTES],
    limits: Limits,
}

/// The digest of bytes as `[files]` writes it: `sha256-` and 64 digits.
#[must_use]
pub fn digest_of(suite: Suite, bytes: &[u8]) -> String {
    format!("{DIGEST_WORD}-{}", hex(&suite.digest(&[bytes])))
}

fn mismatch(code: &'static str, detail: String) -> SdtError {
    SdtError::zip(code, detail)
}

/// Opens a `.sdt` file.
///
/// # Errors
///
/// `sdt-zip-*` and `sdt-too-large` from the zip layer, `sdt-sig-format` and `sdt-reject-signature` for the signature,
/// `sdt-reject-signer` for a file signed by another publisher than the pinned one, `sdt-toml-*` for `sdt.toml`, and `sdt-reject-files`
/// when `[files]` and the entries differ.
pub fn open<R: ReadAt + ?Sized>(source: &R, options: &OpenOptions) -> Result<SdtFile> {
    let limits = &options.limits;
    let index = zip::open(source, limits)?;
    let meta_bytes = zip::read_all(source, &index.entries[0], limits)?;
    let sig_bytes = zip::read_all(source, &index.entries[1], limits)?;
    let sig_text = String::from_utf8(sig_bytes).map_err(|_| SdtError::zip("sdt-sig-format", "sdt.sig is not UTF-8 text"))?;
    let sig = sig::parse(&sig_text)?;
    sig::verify(&meta_bytes, &sig)?;
    if let Some(pinned) = options.publisher {
        if pinned != sig.publisher {
            return Err(SdtError::zip(
                "sdt-reject-signer",
                format!("the file is signed by the publisher {} and this site is pinned to {}", hex(&sig.publisher), hex(&pinned)),
            ));
        }
    }
    let text = std::str::from_utf8(&meta_bytes).map_err(|_| SdtError::input("sdt-toml-syntax", "sdt.toml is not UTF-8 text"))?;
    let meta = sitemeta::parse(text, &Options { mode: Mode::Built, program_version: options.program_version.clone() }, limits)?;
    let Some(generated) = &meta.generated else { return Err(SdtError::input("sdt-toml-missing", "sdt.toml has no tables of azproxy package")) };
    if generated.suite != sig.suite.id() || generated.publisher != hex(&sig.publisher) {
        return Err(SdtError::zip("sdt-reject-signer", "the [sign] table of sdt.toml names another suite or publisher than sdt.sig"));
    }
    let listed = &generated.files;
    let entries = &index.entries[2..];
    for (at, (name, _)) in listed.iter().enumerate() {
        match entries.get(at) {
            Some(entry) if entry.name == *name => {}
            Some(entry) => return Err(mismatch("sdt-reject-files", format!("[files] lists {name} where the file has the entry {}: the list and the entries are the same names in the same order", entry.name))),
            None => return Err(mismatch("sdt-reject-files", format!("[files] lists {name} and the file has no such entry"))),
        }
    }
    if let Some(entry) = entries.get(listed.len()) {
        return Err(mismatch("sdt-reject-files", format!("the entry {} is in the file and [files] does not list it", entry.name)));
    }
    for entry in entries {
        if let zip::Part::Variant(variant) = entry.part {
            if entry.method != zip::Method::Stored {
                return Err(mismatch("sdt-reject-files", format!("the entry {} is deflated and a variant is stored: it is {} data already", entry.name, variant.dir())));
            }
            let original = format!("files{}", entry.path);
            if index.find(&original).is_none() {
                return Err(mismatch("sdt-reject-files", format!("the variant {} has no file {original} that it is a copy of", entry.name)));
            }
        }
    }
    let build_id = sig.suite.digest(&[BUILD_ID_LABEL, &meta_bytes]);
    Ok(SdtFile { index, meta, meta_bytes, sig, build_id, limits: limits.clone() })
}

impl SdtFile {
    /// The digest `[files]` lists for an entry.
    #[must_use]
    pub fn listed_digest(&self, name: &str) -> Option<&str> {
        // The list has the names of the entries in their order, sorted by their bytes ([`open`]).
        let files = &self.meta.generated.as_ref()?.files;
        files.binary_search_by(|(entry, _)| entry.as_bytes().cmp(name.as_bytes())).ok().map(|at| files[at].1.as_str())
    }

    /// The unpacked bytes of an entry, after the digest of `[files]` was checked.
    ///
    /// # Errors
    ///
    /// `sdt-zip-*` for the entry itself, `sdt-reject-digest` when its bytes are not the ones that were signed.
    pub fn read_verified<R: ReadAt + ?Sized>(&self, source: &R, entry: &ZipEntry) -> Result<Vec<u8>> {
        let bytes = zip::read_all(source, entry, &self.limits)?;
        let listed = self.listed_digest(&entry.name).ok_or_else(|| mismatch("sdt-reject-files", format!("the entry {} is not in [files]", entry.name)))?;
        if digest_of(self.sig.suite, &bytes) != listed {
            return Err(mismatch("sdt-reject-digest", format!("the bytes of {} are not the ones that were signed (the digest in [files] differs)", entry.name)));
        }
        Ok(bytes)
    }

    /// Every entry after the two identity files, read and checked against its digest, one at a time. `each` gets the entry and its bytes.
    ///
    /// # Errors
    ///
    /// The first entry that fails; what `each` returns.
    pub fn verify_all<R: ReadAt + ?Sized>(&self, source: &R, mut each: impl FnMut(&ZipEntry, Vec<u8>) -> Result<()>) -> Result<()> {
        for entry in &self.index.entries[2..] {
            let bytes = self.read_verified(source, entry)?;
            each(entry, bytes)?;
        }
        Ok(())
    }

    /// As [`SdtFile::verify_all`], and each compressed copy unpacks to the file it is a copy of. A proxy serves the copy to every browser
    /// that takes it, so whoever looks at the files alone would not see what the visitors get.
    ///
    /// # Errors
    ///
    /// The first entry that fails, `sdt-variant-differs` for a copy of something else.
    pub fn verify_copies<R: ReadAt + ?Sized>(&self, source: &R) -> Result<()> {
        self.verify_all(source, |entry, bytes| {
            let zip::Part::Variant(variant) = entry.part else { return Ok(()) };
            let name = format!("files{}", entry.path);
            // no more is unpacked than the file has, so a small copy cannot grow
            let size = self.index.find(&name).map_or(0, |file| file.unpacked);
            let unpacked = crate::pack::unpack_variant(variant, &bytes, size)?;
            if self.listed_digest(&name) == Some(digest_of(self.sig.suite, &unpacked).as_str()) {
                Ok(())
            } else {
                Err(SdtError::zip("sdt-variant-differs", format!("the compressed copy {} does not unpack to the file {name}: a browser would get something else than the file", entry.name)))
            }
        })
    }
}

/// One file of the site, or one variant of it.
pub struct FileInput<'a> {
    /// The name in the zip file: `files/PATH` or `variants/KIND/PATH`.
    pub name: String,
    pub content: &'a dyn Content,
    pub compress: Compress,
}

/// The facts of a build that are not the files.
#[derive(Clone, Debug)]
pub struct Build<'a> {
    /// The text of `sdt.toml` the author wrote.
    pub authored: &'a str,
    pub version: u64,
    pub built_at: u64,
    /// The end the signed file names (`until` of `[build]`), in seconds since 1970; it is after `built_at`.
    pub until: Option<u64>,
    pub generator: &'a str,
    pub site_id: [u8; 16],
    /// The version of this program, for `min_azproxy`.
    pub program_version: &'a str,
}

/// What [`write`] made.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Written {
    pub size: u64,
    pub build_id: [u8; DIGEST_BYTES],
    pub publisher: [u8; DIGEST_BYTES],
    /// The files and variants in the file.
    pub entries: usize,
    /// The bytes of `sdt.toml` as signed.
    pub meta_bytes: usize,
}

/// A text as TOML writes it in quotes.
#[must_use]
pub fn quote(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 2);
    out.push('"');
    for ch in text.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            other => out.push(other),
        }
    }
    out.push('"');
    out
}

/// The text of `sdt.toml` as it goes into the file: what the author wrote, the marker line, and the tables of the packager.
#[must_use]
pub fn built_text(authored: &str, build: &Build<'_>, suite: Suite, publisher: &[u8; DIGEST_BYTES], files: &[(String, String)]) -> String {
    let mut out = String::with_capacity(authored.len() + 256 + files.len() * 120);
    out.push_str(authored);
    if !authored.ends_with('\n') {
        out.push('\n');
    }
    out.push_str(MARKER);
    let until = build.until.map_or_else(String::new, |end| format!("until = {end}\n"));
    out.push_str(&format!("\n[build]\nversion = {}\nbuilt_at = {}\n{until}generator = {}\nsite_id = \"{}\"\n\n", build.version, build.built_at, quote(build.generator), hex(&build.site_id)));
    out.push_str(&format!("[sign]\nfile = \"{}\"\nsuite = {}\npublisher = \"{}\"\n\n[files]\n", zip::SIG_ENTRY, suite.id(), hex(publisher)));
    for (name, digest) in files {
        out.push_str(&format!("{} = \"{digest}\"\n", quote(name)));
    }
    out
}

/// Writes a `.sdt` file: checks the author's `sdt.toml`, hashes every file, signs the text, and writes the zip. Each file is read twice
/// (once for its digest, once for the zip) and a file that changed in between is refused.
///
/// # Errors
///
/// `sdt-toml-*` for the author's text, `sdt-zip-*` and `sdt-too-large` for names and caps, `sdt-input-changed` for a file that changed
/// while it was packed, `sdt-io` when a file cannot be read or the output cannot be written.
pub fn write<W: Write>(out: W, build: &Build<'_>, items: &[FileInput<'_>], owner: &OwnerKeys, limits: &Limits, rng: &mut dyn Rng) -> Result<(W, Written)> {
    if build.authored.lines().any(|line| line == MARKER) {
        return Err(SdtError::input("sdt-toml-table", "sdt.toml holds the marker line that azproxy package writes: remove it"));
    }
    sitemeta::parse(build.authored, &Options { mode: Mode::Author, program_version: build.program_version.to_string() }, limits)?;
    let mut order: Vec<usize> = (0..items.len()).collect();
    order.sort_by(|a, b| items[*a].name.as_bytes().cmp(items[*b].name.as_bytes()));
    let suite = owner.suite;
    let mut files = Vec::with_capacity(items.len());
    for at in &order {
        let item = &items[*at];
        let bytes = item.content.read()?;
        files.push((item.name.clone(), digest_of(suite, &bytes)));
    }
    let publisher = owner.publisher();
    let text = built_text(build.authored, build, suite, &publisher, &files);
    let meta_bytes = text.as_bytes();
    let mut writer = ZipWriter::new(out, limits);
    writer.add(zip::META_ENTRY, meta_bytes, Compress::Smallest)?;
    let sig_text = sig::sign(meta_bytes, owner, rng)?;
    writer.add(zip::SIG_ENTRY, sig_text.as_bytes(), Compress::Stored)?;
    for (rank, at) in order.iter().enumerate() {
        let item = &items[*at];
        let bytes = item.content.read()?;
        if digest_of(suite, &bytes) != files[rank].1 {
            return Err(SdtError::input("sdt-input-changed", format!("the file {} changed while it was packed: package again", item.name)));
        }
        writer.add(&item.name, &bytes, item.compress)?;
    }
    let (out, size) = writer.finish()?;
    let build_id = suite.digest(&[BUILD_ID_LABEL, meta_bytes]);
    Ok((out, Written { size, build_id, publisher, entries: items.len(), meta_bytes: meta_bytes.len() }))
}

#[cfg(test)]
#[path = "sdtfile_test.rs"]
mod tests;
