//! A decoded version: the files of one verified `.sdt` as plain files on disk, and the table that maps a
//! path of the site to one of them. A request path is looked up in this table and nowhere else: it is
//! never joined to a folder, so nothing outside the version can be named.
//!
//! A version of the zip form is a folder that holds what the file held:
//!
//! ```text
//! versions/<n>-<root>/sdt.toml           the bytes of sdt.toml as they were signed
//! versions/<n>-<root>/f/<number>         the bytes of the file <number> (the order of [files])
//! versions/<n>-<root>/v/br/<number>      the br copy of that file, when the file has one
//! versions/<n>-<root>/v/gzip/<number>    the gzip copy of that file, when the file has one
//! versions/<n>-<root>/complete           the build id, written last, after every file and folder reached the disk
//! ```
//!
//! The table is made again from `sdt.toml` every time a version is loaded: the paths, the types and the tags come from the
//! signed text, so nothing else has to be kept in step with it. A load reads every file and every copy once and compares its
//! digest with the one in `[files]`: a folder whose bytes changed on the disk is refused, whatever the lengths are.
//!
//! A folder of the form of the first version of azproxy holds `site.idx` and `f/<number>` and no `complete`. It loads as it did
//! (the version of a site that is live keeps serving after the program is replaced); no new one of that form is made.
//!
//! `site.idx` is the header `azproxy-site 1`, then `meta<TAB>name<TAB>value` lines for `root`, `version`,
//! `site_id`, `signer`, `name` and (when the site has one) `not_found`, then one `index<TAB>name` line for
//! each index name, then one line for each file: `file<TAB>number<TAB>size<TAB>etag<TAB>immutable<TAB>
//! content-type<TAB>path`.

use std::{
    borrow::Cow,
    collections::{HashMap, HashSet},
    fs,
    io::Write,
    path::{Path, PathBuf},
    sync::{Arc, OnceLock},
};

use azdrive_cli::tools::exit::{self, Failure};
use crate::{
    webclient::Client,
    edge::{Dress, Rules, IMMUTABLE, REVALIDATE},
    http::encode_path,
    limits::Limits,
    visitor::Closing,
};
use azlin_sdt::{
    hashed::may_hold_hash,
    limits::Limits as SdtLimits,
    path::{is_page, names_file, never_sent},
    sdtfile::{digest_of, SdtFile, BUILD_ID_LABEL},
    sitemeta::{self, Hashed, Mode, Options, Routes, SiteMeta, Source},
    source::ReadAt,
    text::{base64url, hex, unhex},
    zip::{Part, Variant},
    SdtError, Suite,
};

/// The tag of a file: 16 bytes of the hash of its content together with its content type, so a change of the type alone (a new
/// `[[type]]` rule for the same bytes) is a new tag, and a browser that asks with the old one gets the file and not a 304. The same for
/// every proxy: both are in the signed file.
#[must_use]
pub fn etag_of(digest: &str, content_type: &str) -> String {
    match unhex::<32>(digest.strip_prefix("sha256-").unwrap_or(digest)) {
        Some(hash) => {
            let mut input = hash.to_vec();
            input.push(0);
            input.extend_from_slice(content_type.as_bytes());
            base64url(&azul_crypto::compat::sha256(&input)[..16])
        }
        None => digest.to_string(),
    }
}

/// The first line of the index of a version of the first form.
pub const SITE_HEADER: &str = "azproxy-site 1";
/// The file of a version that holds `sdt.toml` as it was signed.
pub const META_FILE: &str = "sdt.toml";
/// The file that is written last, when a version is whole: the build id, in hexadecimal digits.
pub const COMPLETE_FILE: &str = "complete";
/// The largest `site.idx` that is read: 100,000 files with the longest path and type each.
pub const MAX_INDEX_BYTES: u64 = 512 * 1024 * 1024;
/// What one file of a version costs in memory besides the bytes of its path, type and tag: the row, the entry of the table by
/// path, and what the allocator adds. An estimate that was reasoned, not measured: the row holds three strings, two
/// numbers and a flag (about 80 bytes), the table entry a string and a number (about 48 bytes), and each string
/// allocation rounds up.
pub const ROW_MEMORY_BYTES: u64 = 192;
/// What the tag of a file costs in memory: 16 bytes in base64url.
pub const ETAG_BYTES: usize = 22;
/// The index names of a site that names none.
pub static DEFAULT_INDEX: [&str; 1] = ["index.html"];

/// The memory the index of a version holds for files with these lengths of path, type and tag: the path is held twice (in
/// the row and in the table by path).
#[must_use]
pub fn index_memory(rows: impl Iterator<Item = (usize, usize, usize)>) -> u64 {
    rows.map(|(path, content_type, etag)| ROW_MEMORY_BYTES + 2 * path as u64 + content_type as u64 + etag as u64).sum()
}

/// One file of a version.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SiteFile {
    pub number: usize,
    pub size: u64,
    pub etag: String,
    pub immutable: bool,
    pub content_type: String,
    pub path: String,
    /// The bytes of the br copy and of the gzip copy of the file, when the version holds them.
    pub br: Option<u64>,
    pub gzip: Option<u64>,
}

/// A copy of a file that the packager made once.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Encoding {
    Br,
    Gzip,
}

impl Encoding {
    /// The value of `Content-Encoding` and of `Accept-Encoding` for it.
    #[must_use]
    pub const fn word(self) -> &'static str {
        match self {
            Encoding::Br => "br",
            Encoding::Gzip => "gzip",
        }
    }

    fn folder(self) -> &'static str {
        self.word()
    }
}

/// The folder of the proxy with the other forms of the pictures of a site: `_azl/pic/avif/photo.jpg` is `photo.jpg` as AVIF. The packager makes
/// them, a visitor gets one at the address of the picture and never at this one.
pub static PICTURES: &str = "_azl/pic/";

/// The content type of a form of [`PICTURES`] by the name of its folder.
fn form_type(folder: &str) -> Option<&'static str> {
    match folder {
        "avif" => Some("image/avif"),
        "webp" => Some("image/webp"),
        "jxl" => Some("image/jxl"),
        _ => None,
    }
}

/// The largest body of a file that is kept ready in memory without its copies: a larger one is read from the disk when it is asked for.
pub const PIN_FILE_BYTES: u64 = 1024 * 1024;
/// A file this small is kept ready in memory also when it has a br or gzip copy (a browser takes the copy, a tool takes the file).
pub const PIN_SMALL_BYTES: u64 = 16 * 1024;

/// The bodies of one file that are kept in memory: its bytes, and the bytes of its br copy and of its gzip copy.
#[derive(Clone, Debug, Default)]
pub struct Pinned {
    pub identity: Option<Arc<[u8]>>,
    pub br: Option<Arc<[u8]>>,
    pub gzip: Option<Arc<[u8]>>,
}

/// What a request path is.
#[derive(Debug, PartialEq, Eq)]
pub enum Found<'a> {
    File(&'a SiteFile),
    /// A folder written without its closing `/`: go to this path.
    Redirect(String),
    /// Nothing; the site's own page for it, when it has one.
    Missing(Option<&'a SiteFile>),
}

/// How a request is answered once the rules of the version have been applied.
#[derive(Debug, PartialEq, Eq)]
pub enum Route<'a> {
    /// A file of the version, with the status of the answer: 200, or 404 for the page of a missing path.
    File { file: &'a SiteFile, status: u16 },
    /// A redirect of the rules.
    Redirect { to: String, status: u16 },
    /// A folder written without its closing `/`: the address with it (301).
    Folder(String),
    /// A path the version refuses to give (403), with the page that the version names for it.
    Denied(Option<&'a SiteFile>),
    /// No file of the version at an address that is the name of one (a script, a picture): never the page of a rewrite. An older version may have the
    /// file. With the page of the site for a missing path.
    MissingFile(Option<&'a SiteFile>),
    /// No file of the version, and no page of the site for it.
    Missing,
}

/// One decoded version, ready to answer requests: the table of its files, the rules of its `sdt.toml`, the headers that go with
/// each file, and the bodies that fit in the memory it was given. It is never changed after it is loaded, so a request that took
/// it (an `Arc`) keeps one version to its end whatever is switched meanwhile.
#[derive(Clone, Debug)]
pub struct Site {
    dir: PathBuf,
    pub root: [u8; 32],
    pub version: u64,
    pub site_id: [u8; 16],
    pub signer: Option<[u8; 32]>,
    pub name: String,
    pub not_found: Option<String>,
    pub index: Vec<String>,
    /// What `sdt.toml` of the version says (the routes, the headers, the cache rules); `None` for a version of the first form.
    pub meta: Option<Arc<SiteMeta>>,
    /// What the rules of `sdt.toml` say; `None` for a version of the first form.
    rules: Option<Arc<Rules>>,
    files: Vec<SiteFile>,
    by_path: HashMap<String, usize>,
    /// The headers of each file for a request at its own address, made when the version was loaded (the same order as `files`).
    dressed: Vec<Dress>,
    /// The bodies that are kept in memory (the same order as `files`).
    pinned: Vec<Pinned>,
    /// The other forms of the pictures of the site ([`PICTURES`]): the number of the picture, then its forms, the smallest first.
    forms: HashMap<usize, Vec<usize>>,
    pinned_bytes: u64,
    /// What a browser may keep of the version ([`crate::webclient`]), made when it is first asked for.
    client: OnceLock<Option<Arc<Client>>>,
}

/// What a decode wrote.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Decoded {
    pub files: usize,
    pub bytes: u64,
}

fn io(path: &Path, error: &std::io::Error) -> Failure {
    Failure::io(&path.display().to_string(), error)
}

/// The failure for an error of the file that is being decoded: the disk is 74, a file that is not what was signed is a refusal.
fn file_failure(error: &SdtError) -> Failure {
    if error.kind == azlin_sdt::Kind::Io {
        Failure::new(exit::IO, "io", error.detail.clone())
    } else {
        Failure::new(exit::REFUSED, error.code, error.detail.clone())
    }
}

/// The content type of a form of a picture and the path of the picture, for the path of a form ([`PICTURES`]).
fn picture_of(path: &str) -> Option<(&'static str, &str)> {
    let (folder, picture) = path.strip_prefix(PICTURES)?.split_once('/')?;
    Some((form_type(folder)?, picture)).filter(|_| !picture.is_empty())
}

/// Writes `bytes` to a new file at `path` and makes sure they reached the disk.
fn write_synced(path: &Path, bytes: &[u8]) -> Result<(), Failure> {
    let mut file = fs::OpenOptions::new().write(true).create_new(true).open(path).map_err(|error| io(path, &error))?;
    file.write_all(bytes).map_err(|error| io(path, &error))?;
    file.sync_all().map_err(|error| io(path, &error))
}

/// Makes the entries of a folder reach the disk (a rename that follows is then safe after a crash).
fn sync_dir(path: &Path) -> Result<(), Failure> {
    #[cfg(unix)]
    {
        fs::File::open(path).and_then(|dir| dir.sync_all()).map_err(|error| io(path, &error))
    }
    #[cfg(not(unix))]
    {
        let _ = path;
        Ok(())
    }
}

/// Writes every file and every br and gzip copy of an open `.sdt` into `dest` (a folder that is made new), each one after its digest
/// was compared with `[files]`, and the marker `complete` last.
///
/// # Errors
///
/// A refusal (2) for an entry whose bytes are not the ones that were signed or that the zip cannot give, an IO failure (74) for a
/// disk that cannot be written.
pub fn decode<R: ReadAt + ?Sized>(file: &SdtFile, source: &R, dest: &Path) -> Result<Decoded, Failure> {
    if dest.exists() {
        fs::remove_dir_all(dest).map_err(|error| io(dest, &error))?;
    }
    let folders = [dest.join("f"), dest.join("v").join("br"), dest.join("v").join("gzip")];
    // one after the other, and not with the folders above: a site that is taken away while its version is unpacked does not come back
    if let Some(versions) = dest.parent().filter(|versions| !versions.is_dir()) {
        fs::create_dir(versions).map_err(|error| io(versions, &error))?;
    }
    for folder in [dest, folders[0].as_path(), &dest.join("v"), folders[1].as_path(), folders[2].as_path()] {
        fs::create_dir(folder).map_err(|error| io(folder, &error))?;
    }
    write_synced(&dest.join(META_FILE), &file.meta_bytes)?;
    let mut numbers: HashMap<String, usize> = HashMap::new();
    let (mut count, mut bytes) = (0usize, 0u64);
    for entry in &file.index.entries[2..] {
        let body = file.read_verified(source, entry).map_err(|error| file_failure(&error))?;
        match entry.part {
            Part::File => {
                write_synced(&folders[0].join(count.to_string()), &body)?;
                numbers.insert(entry.path.clone(), count);
                count += 1;
                bytes += body.len() as u64;
            }
            Part::Variant(variant @ (Variant::Br | Variant::Gzip)) => {
                let Some(number) = numbers.get(&entry.path) else {
                    return Err(Failure::new(exit::REFUSED, "sdt-reject-files", format!("the copy {} comes before the file it is a copy of", entry.name)));
                };
                let folder = &folders[if variant == Variant::Br { 1 } else { 2 }];
                write_synced(&folder.join(number.to_string()), &body)?;
            }
            Part::Variant(Variant::Zstd) | Part::Meta | Part::Sig => {}
        }
    }
    for folder in folders.iter().rev().chain([&dest.join("v")]) {
        sync_dir(folder)?;
    }
    sync_dir(dest)?;
    write_synced(&dest.join(COMPLETE_FILE), format!("{}\n", hex(&file.build_id)).as_bytes())?;
    sync_dir(dest)?;
    Ok(Decoded { files: count, bytes })
}

/// What the head of a version of the zip form says: `sdt.toml` read and checked against the marker `complete`. No file of the
/// version is read for it.
struct Header {
    meta: SiteMeta,
    generated: sitemeta::Generated,
    suite: Suite,
    build_id: [u8; 32],
    site_id: [u8; 16],
    signer: [u8; 32],
}

/// What the owner wrote about the version in `dir`, without a look at its files; `None` for one that does not load.
#[must_use]
pub fn meta_of(dir: &Path) -> Option<SiteMeta> {
    meta_in(dir).ok()
}

/// Reads `sdt.toml` and the marker of the version in `dir`.
///
/// # Errors
///
/// A config failure (78) for a folder that is not what `decode` writes or whose marker is not the build id of its `sdt.toml` (a
/// version that a crash cut short), and (74) for a file that cannot be read.
fn read_header(dir: &Path) -> Result<Header, Failure> {
    let bad = |why: String| Failure::config("site-index", format!("{}: {why}", dir.display()));
    let limits = SdtLimits::hard();
    let meta_bytes = azdrive_cli::tools::perm::read_capped(&dir.join(META_FILE), limits.meta_bytes as u64)?;
    let marker = azdrive_cli::tools::perm::read_capped(&dir.join(COMPLETE_FILE), 256)?;
    let text = std::str::from_utf8(&meta_bytes).map_err(|_| bad("sdt.toml is not text".to_string()))?;
    let meta = sitemeta::parse(text, &Options { mode: Mode::Built, program_version: env!("CARGO_PKG_VERSION").to_string() }, &limits).map_err(|error| bad(format!("sdt.toml: {error}")))?;
    let generated = meta.generated.clone().ok_or_else(|| bad("sdt.toml has no tables of azproxy package".to_string()))?;
    let suite = Suite::from_id(generated.suite).map_err(|error| bad(error.detail))?;
    let build_id = suite.digest(&[BUILD_ID_LABEL, &meta_bytes]);
    if String::from_utf8_lossy(&marker).trim() != hex(&build_id) {
        return Err(bad("the marker complete is not the build id of sdt.toml: the version was not finished".to_string()));
    }
    let site_id = unhex::<16>(&generated.site_id).ok_or_else(|| bad("the site id is no id".to_string()))?;
    let signer = unhex::<32>(&generated.publisher).ok_or_else(|| bad("the publisher is no key".to_string()))?;
    Ok(Header { meta, generated, suite, build_id, site_id, signer })
}

/// The signed settings of the version in `dir`, read without its files.
///
/// # Errors
///
/// A config failure (78) for a folder that holds no whole version, and (74) for a file that cannot be read.
pub(crate) fn meta_in(dir: &Path) -> Result<SiteMeta, Failure> {
    read_header(dir).map(|header| header.meta)
}

/// What answers for the pages of a version that are no files.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AppOf {
    /// Nothing: the version is files only.
    NoApp,
    App,
    /// An app with a setup step (`[run.setup]`): it is closed until the step says that the site is set up.
    WithSetup,
}

impl AppOf {
    /// Reads the head of the version in `dir`. No version of the first form has an app.
    ///
    /// # Errors
    ///
    /// As [`Live::read`].
    pub fn read(dir: &Path) -> Result<AppOf, Failure> {
        if !dir.join(COMPLETE_FILE).exists() {
            return Ok(AppOf::NoApp);
        }
        Ok(match read_header(dir)?.meta.run {
            None => AppOf::NoApp,
            Some(run) if run.setup.is_none() => AppOf::App,
            Some(_) => AppOf::WithSetup,
        })
    }
}

/// As [`meta_in`]; `None` for a version of the first form, which has files and no such settings.
///
/// # Errors
///
/// As [`meta_in`].
pub(crate) fn meta_if_any(dir: &Path) -> Result<Option<SiteMeta>, Failure> {
    if dir.join(COMPLETE_FILE).exists() { meta_in(dir).map(Some) } else { Ok(None) }
}

/// What tells one version from another, read without reading its files: the number, the root, the site id and the signed end.
/// A rule that compares versions (the switch to a newer one, the floor) needs this and not the bytes of the version.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Live {
    pub version: u64,
    pub root: [u8; 32],
    pub site_id: [u8; 16],
    /// The end that the signed `sdt.toml` names (`until` of `[build]`), in seconds since 1970.
    pub until: Option<u64>,
    /// The folder of the version, when it is known: a rule that wants to know whether the folder is still whole reads it from there.
    pub dir: Option<PathBuf>,
}

impl Live {
    /// The identity of a version that is loaded.
    #[must_use]
    pub fn of(site: &Site) -> Live {
        Live { version: site.version, root: site.root, site_id: site.site_id, until: site.until(), dir: Some(site.dir().to_path_buf()) }
    }

    /// The identity of the version in `dir`: for the zip form `sdt.toml` and the marker are read and no file of the version is; a
    /// version of the first form is read as [`Site::load`] reads it, which looks at the size of each file.
    ///
    /// # Errors
    ///
    /// As [`Site::load`] for the head of the version: a folder that is not whole is a config failure (78).
    pub fn read(dir: &Path) -> Result<Live, Failure> {
        if dir.join(COMPLETE_FILE).exists() {
            let header = read_header(dir)?;
            Ok(Live { version: header.generated.version, root: header.build_id, site_id: header.site_id, until: header.generated.valid_until, dir: Some(dir.to_path_buf()) })
        } else {
            Site::load_first(dir).map(|site| Live::of(&site))
        }
    }
}

/// What the types of a site say for `path`: the row of `[types]` for its extension, else the type of the extension.
fn type_of(types: &[(String, String)], path: &str) -> String {
    let name = path.rsplit('/').next().unwrap_or(path);
    if let Some((_, extension)) = name.rsplit_once('.') {
        let extension = extension.to_ascii_lowercase();
        if let Some((_, media)) = types.iter().find(|(known, _)| *known == extension) {
            return media.clone();
        }
    }
    azlin_sdt::path::content_type(path).to_string()
}

impl Site {
    /// Loads the version in `dir`: a folder of the zip form (it has the marker `complete`) is checked against its digests, a folder of
    /// the first form is read as it was.
    ///
    /// # Errors
    ///
    /// A config failure (78) for a folder that is not what `decode` writes, a file that is missing, of another size or not the bytes
    /// that were signed (a version that a crash cut short, or that the disk changed), and (74) for a file that cannot be read.
    pub fn load(dir: &Path) -> Result<Site, Failure> {
        Site::load_with(dir, None)
    }

    /// [`Site::load`], and the bodies of the files are kept in memory as far as `limits` allow (see [`Limits::pin_bytes`]), in the
    /// order of the files of the version: a file of at most 1 MiB, and its br and gzip copies. A file of more than 16 KiB that
    /// has a copy is kept by its copies only (a browser takes a copy). A body that does not fit is read from the folder when a
    /// request asks for it. `None` keeps none.
    ///
    /// # Errors
    ///
    /// As [`Site::load`].
    pub fn load_with(dir: &Path, limits: Option<&Limits>) -> Result<Site, Failure> {
        if dir.join(COMPLETE_FILE).exists() {
            Site::load_zip(dir, limits, true)
        } else {
            Site::load_first(dir)
        }
    }

    /// [`Site::load_with`] for a folder that `decode` wrote a moment ago in this process: every file was compared with its signed digest
    /// as it was written and reached the disk, so the load looks at the marker and at each file being there and does not hash them
    /// a second time. A folder that was written earlier, or by another process, is loaded with [`Site::load_with`].
    ///
    /// # Errors
    ///
    /// As [`Site::load`], except that a file with other bytes is not found.
    pub fn load_decoded(dir: &Path, limits: Option<&Limits>) -> Result<Site, Failure> {
        if dir.join(COMPLETE_FILE).exists() {
            Site::load_zip(dir, limits, false)
        } else {
            Site::load_first(dir)
        }
    }

    /// [`Site::load`], keeping bodies in memory up to `body_budget` bytes (the same file selection rules as
    /// [`Site::load_with`]).
    ///
    /// # Errors
    ///
    /// As [`Site::load`].
    pub fn load_with_budget(dir: &Path, body_budget: u64) -> Result<Site, Failure> {
        if dir.join(COMPLETE_FILE).exists() {
            Site::load_zip_budget(dir, Some(body_budget), true)
        } else {
            Site::load_first(dir)
        }
    }

    /// [`Site::load_with_budget`] for a folder that `decode` wrote a moment ago in this process (skips re-hashing).
    ///
    /// # Errors
    ///
    /// As [`Site::load_decoded`].
    pub fn load_decoded_with_budget(dir: &Path, body_budget: u64) -> Result<Site, Failure> {
        if dir.join(COMPLETE_FILE).exists() {
            Site::load_zip_budget(dir, Some(body_budget), false)
        } else {
            Site::load_first(dir)
        }
    }

    /// A clone of this version with all cached body buffers dropped; the file index and headers stay in RAM and
    /// bodies are read from disk on demand with zero downtime.
    #[must_use]
    pub fn without_bodies(&self) -> Site {
        let mut copy = self.clone();
        copy.pinned = vec![Pinned::default(); self.files.len()];
        copy.pinned_bytes = 0;
        copy
    }

    /// The version of the zip form in `dir`, with every file and every copy compared with the digest that `sdt.toml` lists.
    fn load_zip(dir: &Path, pin: Option<&Limits>, digests: bool) -> Result<Site, Failure> {
        Site::load_zip_inner(dir, pin, None, digests)
    }

    fn load_zip_budget(dir: &Path, body_budget: Option<u64>, digests: bool) -> Result<Site, Failure> {
        Site::load_zip_inner(dir, None, body_budget, digests)
    }

    fn load_zip_inner(dir: &Path, pin: Option<&Limits>, body_budget: Option<u64>, digests: bool) -> Result<Site, Failure> {
        let bad = |why: String| Failure::config("site-index", format!("{}: {why}", dir.display()));
        let Header { meta, generated, suite, build_id, site_id, signer } = read_header(dir)?;
        // What is read to compare the digest is kept, when it is to be kept, so that no file is read twice.
        let table = index_memory(generated.files.iter().filter_map(|(name, _)| name.strip_prefix("files")).map(|path| (path.len(), azlin_sdt::path::content_type(path).len(), ETAG_BYTES)));
        let pin_bytes = body_budget.unwrap_or_else(|| pin.map_or(0, |limits| limits.pin_bytes(table)));
        let check = |path: &Path, listed: &str, size: u64| -> Result<Vec<u8>, Failure> {
            let bytes = azdrive_cli::tools::perm::read_capped(path, size.max(1) + 1).map_err(|failure| if failure.exit == exit::REFUSED { bad(format!("{} is not there", path.display())) } else { failure })?;
            if bytes.len() as u64 != size {
                return Err(bad(format!("{} is not the size it had when the version was made", path.display())));
            }
            if digests && digest_of(suite, &bytes) != listed {
                return Err(bad(format!("{} is not the bytes that were signed (its digest differs from [files])", path.display())));
            }
            Ok(bytes)
        };
        let mut with_copy: HashSet<&str> = generated.files.iter().filter_map(|(name, _)| name.strip_prefix("variants/")).filter_map(|rest| rest.split_once('/').map(|(_, path)| path)).collect();
        // The picture and its form, by their paths.
        let of_pictures: Vec<(&str, &str)> = generated.files.iter().filter_map(|(name, _)| name.strip_prefix("files/")).filter_map(|form| Some((picture_of(form)?.1, form))).collect();
        with_copy.extend(of_pictures.iter().map(|(picture, _)| *picture));
        let mut files: Vec<SiteFile> = Vec::new();
        let mut pinned: Vec<Pinned> = Vec::new();
        let mut used: u64 = 0;
        let mut keep = |size: u64, wanted: bool| -> bool {
            let fits = wanted && used.saturating_add(size) <= pin_bytes;
            if fits {
                used += size;
            }
            fits
        };
        let mut by_name: HashMap<&str, usize> = HashMap::new();
        for (name, digest) in &generated.files {
            if let Some(path) = name.strip_prefix("files") {
                let number = files.len();
                let size = fs::metadata(dir.join("f").join(number.to_string())).map_err(|error| io(&dir.join("f").join(number.to_string()), &error))?.len();
                let bytes = check(&dir.join("f").join(number.to_string()), digest, size)?;
                let content_type = picture_of(path.trim_start_matches('/')).map_or_else(|| type_of(&meta.types, path), |(kind, _)| kind.to_string());
                let etag = etag_of(digest, &content_type);
                let wanted = size <= PIN_FILE_BYTES && (size <= PIN_SMALL_BYTES || !with_copy.contains(path.strip_prefix('/').unwrap_or(path)));
                let identity = keep(size, wanted).then(|| Arc::<[u8]>::from(bytes));
                pinned.push(Pinned { identity, br: None, gzip: None });
                files.push(SiteFile { number, size, etag, immutable: false, content_type, path: path.strip_prefix('/').unwrap_or(path).to_string(), br: None, gzip: None });
                by_name.insert(path, number);
            } else if let Some(rest) = name.strip_prefix("variants/") {
                let (kind, path) = rest.split_once('/').map_or((rest, ""), |(kind, path)| (kind, path));
                let path = format!("/{path}");
                let Some(&number) = by_name.get(path.as_str()) else { continue };
                let folder = match kind {
                    "br" => "br",
                    "gzip" => "gzip",
                    _ => continue,
                };
                let at = dir.join("v").join(folder).join(number.to_string());
                let size = fs::metadata(&at).map_err(|error| io(&at, &error))?.len();
                let bytes = check(&at, digest, size)?;
                let copy = keep(size, true).then(|| Arc::<[u8]>::from(bytes));
                if folder == "br" {
                    files[number].br = Some(size);
                    pinned[number].br = copy;
                } else {
                    files[number].gzip = Some(size);
                    pinned[number].gzip = copy;
                }
            }
        }
        let by_path: HashMap<String, usize> = files.iter().enumerate().map(|(at, file)| (file.path.clone(), at)).collect();
        if by_path.len() != files.len() {
            return Err(bad("two files have the same path".to_string()));
        }
        let mut forms: HashMap<usize, Vec<usize>> = HashMap::new();
        for (picture, form) in of_pictures {
            if let (Some(&picture), Some(&form)) = (by_path.get(picture), by_path.get(form)) {
                if files[picture].content_type.starts_with("image/") && files[form].size < files[picture].size {
                    forms.entry(picture).or_default().push(form);
                }
            }
        }
        for list in forms.values_mut() {
            list.sort_by_key(|&form| (files[form].size, form));
        }
        let index = if meta.routes.index.is_empty() { DEFAULT_INDEX.iter().map(|name| (*name).to_string()).collect() } else { meta.routes.index.clone() };
        let not_found = Some(meta.routes.not_found.strip_prefix('/').unwrap_or(&meta.routes.not_found).to_string());
        let rules = Rules::of(&meta);
        let dressed: Vec<Dress> = files
            .iter()
            .map(|file| {
                let path = format!("/{}", file.path);
                let address = meta.routes.address_of(&path);
                rules.dress(&address, &address[1..])
            })
            .collect();
        Ok(Site { dir: dir.to_path_buf(), root: build_id, version: generated.version, site_id, signer: Some(signer), name: meta.site.name.clone(), not_found, index, meta: Some(Arc::new(meta)), rules: Some(Arc::new(rules)), files, by_path, dressed, pinned, forms, pinned_bytes: used, client: OnceLock::new() })
    }

    /// The version of the first form in `dir`: its index, with every file it names there and of its size.
    fn load_first(dir: &Path) -> Result<Site, Failure> {
        let path = dir.join("site.idx");
        let bytes = azdrive_cli::tools::perm::read_capped(&path, MAX_INDEX_BYTES)?;
        let text = String::from_utf8(bytes).map_err(|_| Failure::config("site-index", format!("{} is not text", path.display())))?;
        let bad = |line: usize, why: &str| Failure::config("site-index", format!("{} line {line}: {why}", path.display()));
        let mut lines = text.lines().enumerate().map(|(n, line)| (n + 1, line));
        if lines.next().map(|(_, line)| line) != Some(SITE_HEADER) {
            return Err(bad(1, &format!("expected {SITE_HEADER:?}")));
        }
        let mut meta: HashMap<&str, &str> = HashMap::new();
        let mut index = Vec::new();
        let mut files: Vec<SiteFile> = Vec::new();
        for (number, line) in lines {
            let parts: Vec<&str> = line.split('\t').collect();
            match parts.as_slice() {
                ["meta", name, value] if files.is_empty() && index.is_empty() => {
                    if meta.insert(*name, *value).is_some() {
                        return Err(bad(number, "a value is given twice"));
                    }
                }
                ["index", name] if files.is_empty() => index.push((*name).to_string()),
                ["file", n, size, etag, immutable, content_type, path] => {
                    let row = SiteFile {
                        number: n.parse().map_err(|_| bad(number, "the file number is no number"))?,
                        size: size.parse().map_err(|_| bad(number, "the size is no number"))?,
                        etag: (*etag).to_string(),
                        immutable: match *immutable {
                            "0" => false,
                            "1" => true,
                            _ => return Err(bad(number, "the immutable flag is 0 or 1")),
                        },
                        content_type: (*content_type).to_string(),
                        path: (*path).to_string(),
                        br: None,
                        gzip: None,
                    };
                    if row.number != files.len() {
                        return Err(bad(number, "the files are not numbered in order"));
                    }
                    files.push(row);
                }
                _ => return Err(bad(number, "a line this program does not know")),
            }
        }
        let get = |name: &str| meta.get(name).copied().ok_or_else(|| Failure::config("site-index", format!("{} has no meta line {name}", path.display())));
        let root = unhex::<32>(get("root")?).ok_or_else(|| Failure::config("site-index", "the root is no hash"))?;
        let version = get("version")?.parse().map_err(|_| Failure::config("site-index", "the version is no number"))?;
        let site_id = unhex::<16>(get("site_id")?).ok_or_else(|| Failure::config("site-index", "the site id is no id"))?;
        let signer = match get("signer")? {
            "-" => None,
            text => Some(unhex::<32>(text).ok_or_else(|| Failure::config("site-index", "the signer is no key"))?),
        };
        let name = get("name")?.to_string();
        let not_found = meta.get("not_found").map(|page| (*page).to_string());
        let by_path: HashMap<String, usize> = files.iter().enumerate().map(|(at, file)| (file.path.clone(), at)).collect();
        if by_path.len() != files.len() {
            return Err(Failure::config("site-index", "two files have the same path"));
        }
        for file in &files {
            let on_disk = dir.join("f").join(file.number.to_string());
            match fs::metadata(&on_disk) {
                Ok(meta) if meta.len() == file.size => {}
                Ok(_) => return Err(Failure::config("site-index", format!("{} is not the size the index says", on_disk.display()))),
                Err(error) => return Err(io(&on_disk, &error)),
            }
        }
        let dressed = files.iter().map(|file| Dress { cache_control: if file.immutable { IMMUTABLE } else { REVALIDATE }.to_string(), extra: Vec::new() }).collect();
        let pinned = vec![Pinned::default(); files.len()];
        Ok(Site { dir: dir.to_path_buf(), root, version, site_id, signer, name, not_found, index, meta: None, rules: None, files, by_path, dressed, pinned, forms: HashMap::new(), pinned_bytes: 0, client: OnceLock::new() })
    }

    /// The end that the signed `sdt.toml` of this version names, in seconds since 1970; `None` for a version that names none.
    #[must_use]
    pub fn until(&self) -> Option<u64> {
        self.meta.as_ref().and_then(|meta| meta.generated.as_ref()).and_then(|generated| generated.valid_until)
    }

    /// The memory the index of this version holds (see [`index_memory`]).
    #[must_use]
    pub fn memory_bytes(&self) -> u64 {
        index_memory(self.files.iter().map(|file| (file.path.len(), file.content_type.len(), file.etag.len())))
    }

    /// The bytes of bodies that this version keeps in memory.
    #[must_use]
    pub fn pinned_bytes(&self) -> u64 {
        self.pinned_bytes
    }

    /// The bodies of `file` that are kept in memory.
    #[must_use]
    pub fn pinned(&self, file: &SiteFile) -> &Pinned {
        &self.pinned[file.number]
    }

    /// Whether the version holds `file` in other forms, so that the answer depends on the `Accept` of the browser.
    #[must_use]
    pub fn has_forms(&self, file: &SiteFile) -> bool {
        self.forms.contains_key(&file.number)
    }

    /// The other forms of a picture, the smallest first.
    pub fn forms_of(&self, file: &SiteFile) -> impl Iterator<Item = &SiteFile> {
        self.forms.get(&file.number).into_iter().flatten().map(move |&form| &self.files[form])
    }

    /// The smallest form of a picture that a browser with this `Accept` header says it can show; `None` is the picture as it is. A browser
    /// names the kinds it knows: `*/*` and `image/*` are said by those too that know none of them.
    #[must_use]
    pub fn form_for(&self, file: &SiteFile, accept: Option<&str>) -> Option<&SiteFile> {
        let accept = accept?;
        self.forms_of(file).find(|form| azlin_sdt::text::accepts(accept, &form.content_type))
    }

    /// The headers for an answer with `file` to a request for `request_path`: the ones made at the load when the request is for the
    /// address of the file, else made now by the rules of the version.
    #[must_use]
    pub fn dress(&self, file: &SiteFile, request_path: &str) -> Cow<'_, Dress> {
        let own = match self.folders() {
            None => request_path.strip_prefix('/') == Some(file.path.as_str()),
            Some(_) => self.address(file) == request_path,
        };
        match (&self.rules, own) {
            (Some(rules), false) => {
                let mut dress = rules.dress(request_path, self.address(file).trim_start_matches('/'));
                // A page in the place of another address is never kept for good: the cache rule of `/assets/*` is one for the files there.
                if is_page(&file.content_type) && dress.cache_control.split(',').any(|word| word.trim().eq_ignore_ascii_case("immutable")) {
                    dress.cache_control = REVALIDATE.to_string();
                }
                Cow::Owned(dress)
            }
            _ => Cow::Borrowed(&self.dressed[file.number]),
        }
    }

    /// The headers that every answer of this version carries, also one that has no file.
    #[must_use]
    pub fn always(&self) -> &[(String, String)] {
        self.rules.as_ref().map_or(&[], |rules| rules.always())
    }

    /// The rules of the version, for its limits; `None` for one that came without an `azproxy.json`.
    #[must_use]
    pub fn rules(&self) -> Option<&Arc<Rules>> {
        self.rules.as_ref()
    }

    /// Whether the name at `path` may hold a hash of the content, by the list of the site or by its look.
    #[must_use]
    pub fn names_content(&self, path: &str) -> bool {
        self.rules.as_ref().map_or_else(|| may_hold_hash(path, &Hashed::Detect), |rules| rules.names_content(path))
    }

    /// The paths of the version that need a sign-in; `None` when it says nothing of one.
    #[must_use]
    pub fn closing(&self) -> Option<&Closing> {
        self.rules.as_ref()?.closing.as_ref()
    }

    /// Whether `request_path` is one of `[routes] preview_only`: denied unless the visitor holds a preview link.
    #[must_use]
    pub fn preview_only(&self, request_path: &str) -> bool {
        self.rules.as_ref().is_some_and(|rules| rules.preview_only(request_path))
    }

    /// Whether the proxy itself gives `file` for `request_path`. The table of files of a version with an app holds the whole app, so the proxy
    /// gives only what lies below a `[[routes.static]]` prefix from the tree, and never a script: the source of a program is no answer. A script
    /// that the packager put there for the browser ([`crate::webclient::is_file`]) is given at its own address: a rewrite or the page for a
    /// missing file leads from there to a script of the site.
    #[must_use]
    pub fn gives(&self, request_path: &str, file: &SiteFile) -> bool {
        let Some(meta) = self.meta.as_deref().filter(|meta| meta.run.is_some()) else { return true };
        if crate::webclient::is_file(request_path) {
            return request_path.strip_prefix('/') == Some(file.path.as_str());
        }
        // A file of such a folder is found at its address only.
        !azrun::words::runs_as_code(&file.path)
            && (meta.routes.in_folder(&format!("/{}", file.path)) || meta.routes.statics.iter().any(|route| route.from == Source::Tree && request_path.starts_with(&route.prefix)))
    }

    /// What a browser may keep of this version; `None` for a site that has nothing for it.
    #[must_use]
    pub fn client(&self) -> Option<&Arc<Client>> {
        self.client.get_or_init(|| Client::of(self).map(Arc::new)).as_ref()
    }

    #[must_use]
    pub fn files(&self) -> &[SiteFile] {
        &self.files
    }

    /// The file at `path` of the version (`public/a.css`).
    #[must_use]
    pub fn get(&self, path: &str) -> Option<&SiteFile> {
        self.by_path.get(path).map(|&at| &self.files[at])
    }

    /// The routes of a version where a folder stands below another address than its path (`from = "folder:NAME"`).
    fn folders(&self) -> Option<&Routes> {
        self.meta.as_deref().map(|meta| &meta.routes).filter(|routes| routes.has_folders())
    }

    /// The file that stands at an address, written without its leading `/`.
    #[must_use]
    pub fn at(&self, address: &str) -> Option<&SiteFile> {
        match self.folders() {
            None => self.get(address),
            Some(routes) => routes.files_at(&format!("/{address}")).find_map(|path| self.get(&path[1..])),
        }
    }

    /// The address of a file, with its leading `/`.
    #[must_use]
    pub fn address(&self, file: &SiteFile) -> String {
        let path = format!("/{}", file.path);
        self.folders().map_or_else(|| path.clone(), |routes| routes.address_of(&path).into_owned())
    }

    /// What `request_path` (decoded, starting with `/`, no query) is: a file of the site, a folder to
    /// redirect to its closing `/`, or nothing.
    #[must_use]
    pub fn find(&self, request_path: &str) -> Found<'_> {
        let relative = request_path.strip_prefix('/').unwrap_or(request_path);
        let index_of = |folder: &str| self.index.iter().find_map(|name| self.at(&format!("{folder}{name}")));
        if relative.is_empty() || relative.ends_with('/') {
            if let Some(file) = index_of(relative) {
                return Found::File(file);
            }
        } else if let Some(file) = self.at(relative) {
            return Found::File(file);
        } else if index_of(&format!("{relative}/")).is_some_and(|index| self.folders().is_none() || self.gives(&format!("/{relative}/"), index)) {
            return Found::Redirect(format!("/{relative}/"));
        }
        // What is not in the folder of an app is for the app, so the page for missing paths is no file of that folder.
        Found::Missing(self.not_found.as_deref().and_then(|page| self.get(page)).filter(|page| self.folders().is_none_or(|routes| !routes.in_folder(&format!("/{}", page.path)))))
    }

    /// Whether PHP answers for this site: its server sends every file of its folder that it does not run.
    fn runs_php(&self) -> bool {
        self.meta.as_deref().is_some_and(|meta| meta.web.php.is_some() || meta.run.as_ref().and_then(|run| run.command.first()).is_some_and(|word| word == "php"))
    }

    /// How a request for `request_path` (decoded, starting with `/`) with `query` is answered: the rules of the version first
    /// (what is denied, a redirect, a rewrite that has no condition), then its files and their folders, then a rewrite that
    /// applies when no file is there, then the page for a missing path.
    #[must_use]
    pub fn route(&self, request_path: &str, query: Option<&str>) -> Route<'_> {
        // The packer refuses files such as `.env`, but a package made by an older version may contain one: it gets a 403. An app that shows source code
        // may have a page at `/src/.htaccess`; without a file of that name, the request goes to the app.
        if never_sent(request_path) && (self.runs_php() || matches!(self.find(request_path), Found::File(_))) {
            return Route::Denied(None);
        }
        let rules = self.rules.as_deref();
        if let Some(rules) = rules.filter(|rules| rules.has_first_rules()) {
            if rules.denies(request_path) {
                return Route::Denied(rules.error_403.as_deref().and_then(|page| self.get(page)));
            }
            if let Some((to, status)) = rules.redirect(request_path, query) {
                return Route::Redirect { to, status };
            }
            if let Some(file) = rules.rewrites(request_path, false).find_map(|to| self.resolve(&to)) {
                return Route::File { file, status: 200 };
            }
        }
        match self.find(request_path) {
            Found::File(file) => Route::File { file, status: 200 },
            Found::Redirect(to) => Route::Folder(encode_path(&to)),
            Found::Missing(page) => {
                let is_file = names_file(request_path, self.meta.as_deref().map_or(&[], |meta| meta.types.as_slice()));
                let mut targets = rules.into_iter().flat_map(|rules| rules.rewrites(request_path, true)).filter_map(|to| self.resolve(&to));
                match (targets.find(|file| !(is_file && is_page(&file.content_type))), page) {
                    (Some(file), _) => Route::File { file, status: 200 },
                    (None, page) if is_file => Route::MissingFile(page),
                    (None, Some(file)) => Route::File { file, status: 404 },
                    (None, None) => Route::Missing,
                }
            }
        }
    }

    /// The file a rule names: the file at that path, or the index of that folder.
    fn resolve(&self, target: &str) -> Option<&SiteFile> {
        let relative = target.trim_start_matches('/');
        if relative.is_empty() || relative.ends_with('/') {
            self.index.iter().find_map(|name| self.at(&format!("{relative}{name}")))
        } else {
            self.at(relative).or_else(|| self.index.iter().find_map(|name| self.at(&format!("{relative}/{name}"))))
        }
    }

    /// The file on disk.
    ///
    /// # Errors
    ///
    /// The error of opening it.
    pub fn open(&self, file: &SiteFile) -> std::io::Result<fs::File> {
        fs::File::open(self.dir.join("f").join(file.number.to_string()))
    }

    /// The br or gzip copy of a file on disk, when the version holds it.
    ///
    /// # Errors
    ///
    /// The error of opening it.
    pub fn open_copy(&self, file: &SiteFile, copy: Encoding) -> std::io::Result<fs::File> {
        fs::File::open(self.dir.join("v").join(copy.folder()).join(file.number.to_string()))
    }

    /// The folder of this version.
    #[must_use]
    pub fn dir(&self) -> &Path {
        &self.dir
    }
}

#[cfg(test)]
#[path = "site_test.rs"]
pub(crate) mod tests;
