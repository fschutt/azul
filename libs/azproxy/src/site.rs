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
    collections::HashMap,
    fs,
    io::Write,
    path::{Path, PathBuf},
    sync::Arc,
};

use azdrive_cli::tools::exit::{self, Failure};
use azlin_sdt::{
    limits::Limits as SdtLimits,
    sdtfile::{digest_of, SdtFile, BUILD_ID_LABEL},
    sitemeta::{self, Mode, Options, SiteMeta},
    source::ReadAt,
    text::{base64url, hex, unhex},
    zip::{Part, Variant},
    SdtError, Suite,
};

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

/// What a request path is.
#[derive(Debug, PartialEq, Eq)]
pub enum Found<'a> {
    File(&'a SiteFile),
    /// A folder written without its closing `/`: go to this path.
    Redirect(String),
    /// Nothing; the site's own page for it, when it has one.
    Missing(Option<&'a SiteFile>),
}

/// One decoded version.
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
    files: Vec<SiteFile>,
    by_path: HashMap<String, usize>,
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
    for folder in &folders {
        fs::create_dir_all(folder).map_err(|error| io(folder, &error))?;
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
        if dir.join(COMPLETE_FILE).exists() {
            Site::load_zip(dir)
        } else {
            Site::load_first(dir)
        }
    }

    /// The version of the zip form in `dir`, with every file and every copy compared with the digest that `sdt.toml` lists.
    fn load_zip(dir: &Path) -> Result<Site, Failure> {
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
        let check = |path: &Path, listed: &str, size: u64| -> Result<(), Failure> {
            let bytes = azdrive_cli::tools::perm::read_capped(path, size.max(1) + 1).map_err(|failure| if failure.exit == exit::REFUSED { bad(format!("{} is not there", path.display())) } else { failure })?;
            if bytes.len() as u64 != size {
                return Err(bad(format!("{} is not the size it had when the version was made", path.display())));
            }
            if digest_of(suite, &bytes) != listed {
                return Err(bad(format!("{} is not the bytes that were signed (its digest differs from [files])", path.display())));
            }
            Ok(())
        };
        let mut files: Vec<SiteFile> = Vec::new();
        let mut by_name: HashMap<&str, usize> = HashMap::new();
        for (name, digest) in &generated.files {
            if let Some(path) = name.strip_prefix("files") {
                let number = files.len();
                let size = fs::metadata(dir.join("f").join(number.to_string())).map_err(|error| io(&dir.join("f").join(number.to_string()), &error))?.len();
                check(&dir.join("f").join(number.to_string()), digest, size)?;
                let etag = unhex::<32>(digest.strip_prefix("sha256-").unwrap_or(digest)).map_or_else(|| digest.clone(), |hash| base64url(&hash[..16]));
                files.push(SiteFile { number, size, etag, immutable: false, content_type: type_of(&meta.types, path), path: path.strip_prefix('/').unwrap_or(path).to_string(), br: None, gzip: None });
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
                check(&at, digest, size)?;
                if folder == "br" {
                    files[number].br = Some(size);
                } else {
                    files[number].gzip = Some(size);
                }
            }
        }
        let by_path: HashMap<String, usize> = files.iter().enumerate().map(|(at, file)| (file.path.clone(), at)).collect();
        if by_path.len() != files.len() {
            return Err(bad("two files have the same path".to_string()));
        }
        let index = if meta.routes.index.is_empty() { DEFAULT_INDEX.iter().map(|name| (*name).to_string()).collect() } else { meta.routes.index.clone() };
        let not_found = Some(meta.routes.not_found.strip_prefix('/').unwrap_or(&meta.routes.not_found).to_string());
        Ok(Site { dir: dir.to_path_buf(), root: build_id, version: generated.version, site_id, signer: Some(signer), name: meta.site.name.clone(), not_found, index, meta: Some(Arc::new(meta)), files, by_path })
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
        Ok(Site { dir: dir.to_path_buf(), root, version, site_id, signer, name, not_found, index, meta: None, files, by_path })
    }

    /// The memory the index of this version holds (see [`index_memory`]).
    #[must_use]
    pub fn memory_bytes(&self) -> u64 {
        index_memory(self.files.iter().map(|file| (file.path.len(), file.content_type.len(), file.etag.len())))
    }

    #[must_use]
    pub fn files(&self) -> &[SiteFile] {
        &self.files
    }

    #[must_use]
    pub fn get(&self, path: &str) -> Option<&SiteFile> {
        self.by_path.get(path).map(|&at| &self.files[at])
    }

    /// What `request_path` (decoded, starting with `/`, no query) is: a file of the site, a folder to
    /// redirect to its closing `/`, or nothing.
    #[must_use]
    pub fn find(&self, request_path: &str) -> Found<'_> {
        let relative = request_path.strip_prefix('/').unwrap_or(request_path);
        let index_of = |folder: &str| self.index.iter().find_map(|name| self.get(&format!("{folder}{name}")));
        if relative.is_empty() || relative.ends_with('/') {
            if let Some(file) = index_of(relative) {
                return Found::File(file);
            }
        } else if let Some(file) = self.get(relative) {
            return Found::File(file);
        } else if index_of(&format!("{relative}/")).is_some() {
            return Found::Redirect(format!("/{relative}/"));
        }
        Found::Missing(self.not_found.as_deref().and_then(|page| self.get(page)))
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
mod tests;
