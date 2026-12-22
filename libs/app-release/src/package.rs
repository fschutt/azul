//! The package of an app: a `.tar.gz` with the program and what belongs to it, unpacked into a new folder.
//!
//! Only plain files and folders come out of a package, under plain names: no link, no device, no way out of the folder, no two names that
//! are one on a disk that does not tell upper from lower case, no name that Windows keeps for itself. A file is a program (0755) or it is
//! not (0644); every other bit of the package is dropped. The signature is checked before this is called, so a package that breaks one of
//! these rules is our mistake and not an attack. Nothing of it stays.

use std::{
    collections::HashSet,
    fs::{File, OpenOptions},
    io::{Read, Write as _},
    path::{Path, PathBuf},
};

use azul_crypto::hash::{HashRole, Hasher};

use crate::{
    files::Entry,
    list::{Form, ReleaseFile},
    refusal::{refuse, Refusal, Why},
};

/// The most files of a package, and the most bytes that come out of one.
const ENTRIES_MAX: usize = 3_000;
const BYTES_MAX: u64 = 4 * 1024 * 1024 * 1024;

/// The longest path and the longest part of one. Windows takes 260 characters with the folder in front.
const PATH_MAX: usize = 180;
const PART_MAX: usize = 100;

const BLOCK: usize = 256 * 1024;

/// `text` as a path below a folder: parts divided by `/`, none of them empty, `.`, `..`, with a control character or with one of the
/// characters and names that Windows does not take. Spaces and letters of every language are fine.
#[must_use]
pub fn plain_path(text: &str) -> Option<PathBuf> {
    if text.is_empty() || text.len() > PATH_MAX {
        return None;
    }
    text.split('/')
        .all(is_plain)
        .then(|| text.split('/').collect())
}

fn is_plain(part: &str) -> bool {
    const RESERVED: [&str; 4] = ["con", "prn", "aux", "nul"];
    let stem = part
        .split('.')
        .next()
        .unwrap_or(part)
        .trim_end()
        .to_ascii_lowercase();
    let numbered = |name: &str| {
        stem.strip_prefix(name).is_some_and(|rest| {
            rest.chars().count() == 1
                && rest.starts_with(|c: char| {
                    c.is_ascii_digit() || matches!(c, '\u{b9}' | '\u{b2}' | '\u{b3}')
                })
        })
    };
    !part.is_empty()
        && part.len() <= PART_MAX
        && !part.starts_with(' ')
        && !part.ends_with([' ', '.'])
        && !part
            .chars()
            .any(|c| c.is_control() || matches!(c, '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|'))
        && !RESERVED.contains(&stem.as_str())
        && !numbered("com")
        && !numbered("lpt")
}

/// A reader that ends with an error after `left` bytes: what is packed small can be large.
struct Capped<R> {
    inner: R,
    left: u64,
}

impl<R: Read> Read for Capped<R> {
    fn read(&mut self, buffer: &mut [u8]) -> std::io::Result<usize> {
        let read = self.inner.read(buffer)?;
        self.left = self
            .left
            .checked_sub(read as u64)
            .ok_or_else(|| std::io::Error::other("the package is larger than any of ours"))?;
        Ok(read)
    }
}

/// Called for every file with its path, whether it is a program, and its bytes.
type Each<'a> = &'a mut dyn FnMut(&str, bool, &mut dyn Read) -> Result<(), Refusal>;

/// What a package holds.
fn walk(package: impl Read, each: Each<'_>) -> Result<(), Refusal> {
    let bad = |why: String| Refusal::new(Why::BadPackage, why);
    let mut archive = tar::Archive::new(Capped {
        inner: flate2::read::GzDecoder::new(package),
        left: BYTES_MAX,
    });
    let mut names: HashSet<String> = HashSet::new();
    let entries = archive
        .entries()
        .map_err(|e| bad(format!("the package cannot be read: {e}")))?;
    for (count, entry) in entries.enumerate() {
        let mut entry = entry.map_err(|e| bad(format!("the package cannot be read: {e}")))?;
        if count >= ENTRIES_MAX {
            return Err(bad(format!(
                "the package has more than {ENTRIES_MAX} files"
            )));
        }
        let raw = entry.path_bytes().into_owned();
        let name = String::from_utf8(raw)
            .map_err(|_| bad("a file name of the package is not UTF-8".to_string()))?;
        let kind = entry.header().entry_type();
        let is_folder = kind.is_dir();
        let name = if is_folder {
            name.trim_end_matches('/')
        } else {
            name.as_str()
        };
        if !is_folder && !kind.is_file() {
            return Err(bad(format!(
                "the package holds something that is no file: {name:?}"
            )));
        }
        if plain_path(name).is_none() {
            return Err(bad(format!(
                "the package holds a name that is not plain: {name:?}"
            )));
        }
        if crate::swap::OURS.contains(&name.to_lowercase().as_str()) {
            return Err(bad(format!(
                "the package holds {name:?}, a name that is kept for the record of the version"
            )));
        }
        if !names.insert(name.to_lowercase()) {
            return Err(bad(format!("the package holds {name:?} twice")));
        }
        if is_folder {
            continue;
        }
        let runs = entry
            .header()
            .mode()
            .map_err(|e| bad(format!("{name:?}: {e}")))?
            & 0o111
            != 0;
        let (name, size) = (name.to_string(), entry.size());
        let mut counted = Counted {
            inner: &mut entry,
            read: 0,
        };
        each(&name, runs, &mut counted)?;
        let read = counted.read;
        if read != size {
            return Err(bad(format!(
                "{name:?} has {read} bytes, the package says {size}"
            )));
        }
    }
    if names.is_empty() {
        return Err(bad("the package is empty".to_string()));
    }
    Ok(())
}

struct Counted<R> {
    inner: R,
    read: u64,
}

impl<R: Read> Read for Counted<R> {
    fn read(&mut self, buffer: &mut [u8]) -> std::io::Result<usize> {
        let read = self.inner.read(buffer)?;
        self.read += read as u64;
        Ok(read)
    }
}

/// The names of the programs and the other files of a package, for the side that signs. Nothing is written.
///
/// # Errors
///
/// [`Why::BadPackage`]: a client would refuse it.
pub fn look(package: &Path) -> Result<Vec<(String, bool)>, Refusal> {
    let file = File::open(package).map_err(|e| Refusal::disk(package, &e, Why::BadPackage))?;
    let mut found = Vec::new();
    walk(file, &mut |name, runs, bytes| {
        std::io::copy(bytes, &mut std::io::sink())
            .map_err(|e| Refusal::new(Why::BadPackage, format!("{name:?}: {e}")))?;
        found.push((name.to_string(), runs));
        Ok(())
    })?;
    Ok(found)
}

/// Lays the downloaded file `path` out in the new folder `into`, and gives the record of its files. The bytes that are unpacked are hashed as
/// they are read, and have to be the ones that `file` names: a file that is swapped after it was checked is not installed.
///
/// # Errors
///
/// [`Why::Damaged`], [`Why::BadPackage`], or the error of the disk. The caller removes the folder then.
pub fn lay_out(path: &Path, file: &ReleaseFile, into: &Path) -> Result<Vec<Entry>, Refusal> {
    let source = File::open(path).map_err(|e| Refusal::disk(path, &e, Why::Damaged))?;
    let mut hashed = Hashed {
        inner: source,
        hasher: Hasher::for_role(HashRole::Content),
    };
    let laid_out = match file.form {
        Form::Package => unpack(&mut hashed, into, &file.program),
        Form::Program => put_program(&mut hashed, into, &file.program),
    };
    // What follows the end of the archive belongs to the file too. The hash is looked at before the reason of a failure: a package that is
    // not ours fails for being another file, not for what it holds.
    std::io::copy(&mut hashed, &mut std::io::sink())
        .map_err(|e| Refusal::disk(path, &e, Why::Damaged))?;
    if hashed.hasher.finalize().bytes != file.sha384 {
        return refuse(
            Why::Damaged,
            format!("{} is not the file that the list names", path.display()),
        );
    }
    laid_out
}

struct Hashed<R> {
    inner: R,
    hasher: Hasher,
}

impl<R: Read> Read for Hashed<R> {
    fn read(&mut self, buffer: &mut [u8]) -> std::io::Result<usize> {
        let read = self.inner.read(buffer)?;
        self.hasher.update(&buffer[..read]);
        Ok(read)
    }
}

/// Makes the folder of a version, which is not there yet. For this person alone, whatever the umask says: who may write into it chooses the
/// program that starts next.
fn new_folder(path: &Path) -> std::io::Result<()> {
    #[allow(unused_mut)]
    let mut folder = std::fs::DirBuilder::new();
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut folder, 0o700);
    folder.create(path)
}

/// Unpacks `package` into the new folder `into` and gives the record of its files. `program` has to be one of them, and one that runs.
///
/// # Errors
///
/// [`Why::BadPackage`], or the error of the disk. The caller removes the folder then.
pub fn unpack(package: impl Read, into: &Path, program: &str) -> Result<Vec<Entry>, Refusal> {
    let disk = |path: &Path, e: &std::io::Error| Refusal::disk(path, e, Why::NotWritable);
    new_folder(into).map_err(|e| disk(into, &e))?;
    let mut entries = Vec::new();
    walk(package, &mut |name, runs, bytes| {
        let path = into.join(plain_path(name).unwrap_or_default());
        if let Some(folder) = path.parent() {
            azul_storage::durable::create_private_dirs(folder).map_err(|e| disk(folder, &e))?;
        }
        let sha384 = write_new(&path, bytes, runs, name)?;
        entries.push(Entry {
            path: name.to_string(),
            sha384,
            runs,
        });
        Ok(())
    })?;
    if !entries
        .iter()
        .any(|e| e.path == program && (e.runs || cfg!(windows)))
    {
        return refuse(
            Why::BadPackage,
            format!("the package has no program {program:?}"),
        );
    }
    Ok(entries)
}

/// Puts the bare program `source` into the new folder `into` under the name `program`.
///
/// # Errors
///
/// The error of the disk.
pub fn put_program(
    source: &mut dyn Read,
    into: &Path,
    program: &str,
) -> Result<Vec<Entry>, Refusal> {
    let Some(name) = plain_path(program).filter(|p| p.components().count() == 1) else {
        return refuse(
            Why::BadPackage,
            format!("{program:?} is no name of a program"),
        );
    };
    new_folder(into).map_err(|e| Refusal::disk(into, &e, Why::NotWritable))?;
    let sha384 = write_new(&into.join(name), source, true, program)?;
    Ok(vec![Entry {
        path: program.to_string(),
        sha384,
        runs: true,
    }])
}

/// Writes a new file, synced, with one of the two sets of bits, and gives the hash of what was written.
fn write_new(
    path: &Path,
    bytes: &mut dyn Read,
    runs: bool,
    name: &str,
) -> Result<[u8; 48], Refusal> {
    let disk = |e: std::io::Error| Refusal::disk(path, &e, Why::NotWritable);
    let mut out = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)
        .map_err(disk)?;
    let mut hasher = Hasher::for_role(HashRole::Content);
    let mut block = vec![0u8; BLOCK];
    loop {
        // The two errors are kept apart: a package that cannot be read, and a disk that cannot be written.
        let read = match bytes.read(&mut block) {
            Ok(0) => break,
            Ok(read) => read,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(e) => return refuse(Why::BadPackage, format!("{name:?}: {e}")),
        };
        hasher.update(&block[..read]);
        out.write_all(&block[..read]).map_err(disk)?;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        out.set_permissions(std::fs::Permissions::from_mode(if runs {
            0o755
        } else {
            0o644
        }))
        .map_err(disk)?;
    }
    #[cfg(not(unix))]
    let _ = runs;
    out.sync_all().map_err(disk)?;
    hasher
        .finalize()
        .bytes
        .try_into()
        .map_err(|_| Refusal::new(Why::BadPackage, "the hash of a file is no SHA-384"))
}

#[cfg(test)]
#[path = "package_test.rs"]
mod tests;
