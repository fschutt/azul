//! A decoded version: the files of one verified `.sdt` as plain files on disk, and the index that maps a
//! path of the manifest to one of them. A request path is looked up in this index and nowhere else: it is
//! never joined to a folder, so nothing outside the version can be named.
//!
//! ```text
//! versions/<n>-<root>/site.idx      the index (text, tab separated, below)
//! versions/<n>-<root>/f/<number>    the bytes of file <number>
//! ```
//!
//! `site.idx` is the header `azproxy-site 1`, then `meta<TAB>name<TAB>value` lines for `root`, `version`,
//! `site_id`, `signer`, `name` and (when the site has one) `not_found`, then one `index<TAB>name` line for
//! each index name, then one line for each file: `file<TAB>number<TAB>size<TAB>etag<TAB>immutable<TAB>
//! content-type<TAB>path`. No field can hold a tab or a line break: the container refuses such a path and
//! such a type, and the name is cleaned when the index is written.

use std::{
    collections::HashMap,
    fs,
    io::Write,
    path::{Path, PathBuf},
};

use azdrive_cli::tools::exit::Failure;
use azlin_sdt::{
    source::ReadAt,
    text::{hex, unhex},
    Container,
};

pub const SITE_HEADER: &str = "azproxy-site 1";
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

fn clean(text: &str) -> String {
    text.chars().map(|c| if c.is_control() { ' ' } else { c }).collect()
}

/// Writes every file of the container into `dest` (a folder that is made new) and the index beside them.
/// The container has been opened and verified; each body is checked again against its row as it is read.
///
/// # Errors
///
/// An integrity failure (65) for a body that does not match its row, an IO failure (74) for a disk that
/// cannot be written.
pub fn decode<S: ReadAt>(container: &Container<S>, dest: &Path) -> Result<Decoded, Failure> {
    if dest.exists() {
        fs::remove_dir_all(dest).map_err(|error| io(dest, &error))?;
    }
    let files_dir = dest.join("f");
    fs::create_dir_all(&files_dir).map_err(|error| io(&files_dir, &error))?;
    let manifest = container.manifest();
    let mut index = String::new();
    index.push_str(&format!("{SITE_HEADER}\n"));
    let signer = container.signed_by().map_or_else(|| "-".to_string(), |key| hex(&key));
    let meta = [("root", hex(&container.root())), ("version", container.version().to_string()), ("site_id", hex(&manifest.site_id)), ("signer", signer), ("name", clean(&manifest.name))];
    for (name, value) in meta {
        index.push_str(&format!("meta\t{name}\t{}\n", if value.is_empty() { "-" } else { &value }));
    }
    if let Some(page) = &manifest.not_found {
        index.push_str(&format!("meta\tnot_found\t{}\n", page.strip_prefix('/').unwrap_or(page)));
    }
    let names: Vec<&str> = if manifest.index.is_empty() { DEFAULT_INDEX.to_vec() } else { manifest.index.iter().map(String::as_str).collect() };
    for name in names {
        index.push_str(&format!("index\t{name}\n"));
    }
    let (mut number, mut bytes) = (0usize, 0u64);
    container
        .for_each_file(|row, body| {
            let path = files_dir.join(number.to_string());
            let mut file = fs::File::create(&path).map_err(|error| azlin_sdt::SdtError::io(format!("{}: {error}", path.display())))?;
            file.write_all(&body).map_err(|error| azlin_sdt::SdtError::io(format!("{}: {error}", path.display())))?;
            index.push_str(&format!("file\t{number}\t{}\t{}\t{}\t{}\t{}\n", body.len(), row.etag, u8::from(row.immutable), row.content_type, row.path.strip_prefix('/').unwrap_or(&row.path)));
            number += 1;
            bytes += body.len() as u64;
            Ok(())
        })
        .map_err(|error| Failure::new(65, &error.code, format!("a file of the container cannot be decoded: {}", error.detail)))?;
    let idx = dest.join("site.idx");
    fs::write(&idx, index.as_bytes()).map_err(|error| io(&idx, &error))?;
    Ok(Decoded { files: number, bytes })
}

impl Site {
    /// Reads the index of the version in `dir` and checks that every file it names is there with its size.
    ///
    /// # Errors
    ///
    /// A config failure (78) for an index that is not what `decode` writes, or a file that is missing or
    /// of another size (a version that a crash cut short).
    pub fn load(dir: &Path) -> Result<Site, Failure> {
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
        Ok(Site { dir: dir.to_path_buf(), root, version, site_id, signer, name, not_found, index, files, by_path })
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

    /// The folder of this version.
    #[must_use]
    pub fn dir(&self) -> &Path {
        &self.dir
    }
}

#[cfg(test)]
#[path = "site_test.rs"]
mod tests;
