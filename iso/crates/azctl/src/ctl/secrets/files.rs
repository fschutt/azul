//! The files of the secrets repo, read and written without following a link.
//!
//! Whoever can push to the repo's remote decides what each name in it is, and git makes links too.
//! Example: he commits `live/old.yaml.age` as a link to `/Users/op/backup/2025.age`, an old export that
//! the operator's key opens. `azctl secrets add-recipient` opens every file of the repo, seals it for
//! the new list and pushes it: through the link it would put the export into the repo. The same
//! holds for a linked folder, `live -> /Users/op/backup`.
//!
//! So a file is opened from the repo's folder down, one folder from the other
//! ([`safe_fs::open_beneath`]), and a link on the way is an error that names it. azctl makes no
//! links in the repo.

use std::path::{Path, PathBuf};

use azinit::util::durable::DurableFile;
use azinit::util::{present, safe_fs};
use azlin_proto::units::ByteSize;

/// The environments whose files are sealed again when the list of the recipients changes.
const FOLDERS: [&str; 2] = ["trial", "live"];

/// More than a file of the repo ever has: a few keys and tokens per file.
const LARGEST: ByteSize = ByteSize::mib(4);

/// What to do about an entry that is no file of ours.
const NOT_OURS: &str = "azctl makes only plain files and folders in the secrets repo and follows no link there. If you did not put it there, somebody else can write to the repo. Nothing was changed";

/// The name in the repo of the YAML file `file`: `trial/cloudflare.yaml` is `trial/cloudflare.yaml.age`.
pub(super) fn sealed_name(file: &str) -> String {
    format!("{}.age", file.trim_end_matches(".age"))
}

/// The bytes of the repo's file `name` (`trial/cloudflare.yaml.age`); none only when no such entry is
/// there. "None" becomes a new file, so a file that cannot be read is never "none".
///
/// # Errors
/// A link or no plain file; a name that leads out of the repo; a file that cannot be read.
pub(in crate::ctl) fn read(repo: &Path, name: &str) -> anyhow::Result<Option<Vec<u8>>> {
    match safe_fs::read_beneath(repo, Path::new(name), LARGEST) {
        Ok(bytes) => Ok(Some(bytes)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(anyhow::anyhow!(
            "{}: cannot be read ({e}); nothing was changed",
            repo.join(name).display()
        )),
    }
}

/// Replaces the repo's file `name` whole (written beside it, synced, renamed, the folder synced), and
/// makes its folder when it is not there. An interrupted write never leaves a torn encrypted file for
/// the next commit to take.
///
/// # Errors
/// A link in the place of a folder; a name that leads out of the repo; too many bytes; the write.
pub(in crate::ctl) fn write(repo: &Path, name: &str, bytes: &[u8]) -> anyhow::Result<()> {
    // more than `read` takes would be a file that nothing opens again
    anyhow::ensure!(
        ByteSize::of_len(bytes.len()) <= LARGEST,
        "{name}: more than {} bytes; nothing was changed",
        LARGEST.get()
    );
    let mut path = repo.to_path_buf();
    let mut names = safe_fs::names_beneath(Path::new(name))?;
    let file = names.pop();
    for folder in names {
        path.push(folder);
        make_folder(&path)?;
    }
    path.extend(file);
    DurableFile::new(&path)
        .replace(bytes)
        .map_err(|e| anyhow::anyhow!("{}: {e}", path.display()))
}

/// The folder at `path`, made when it is not there.
fn make_folder(path: &Path) -> anyhow::Result<()> {
    if !is_folder(path)? {
        std::fs::create_dir(path).map_err(|e| anyhow::anyhow!("{}: {e}", path.display()))?;
    }
    Ok(())
}

/// Whether a folder is at `path`; `false` when nothing is.
///
/// # Errors
/// Something else is there (a link to a folder is), or it cannot be looked at.
fn is_folder(path: &Path) -> anyhow::Result<bool> {
    match present::lstat(path) {
        Ok(None) => Ok(false),
        Ok(Some(m)) if m.is_dir() => Ok(true),
        Ok(Some(_)) => Err(anyhow::anyhow!(
            "{}: is no folder. {NOT_OURS}",
            path.display()
        )),
        Err(e) => Err(anyhow::anyhow!(
            "{}: cannot be looked at ({e}); nothing was changed",
            path.display()
        )),
    }
}

/// Makes the folders of a new repo.
pub(super) fn make_folders(repo: &Path) -> anyhow::Result<()> {
    std::fs::create_dir_all(repo)?;
    FOLDERS.iter().try_for_each(|f| make_folder(&repo.join(f)))
}

/// The names of the repo's sealed files (`live/cloudflare.yaml.age`), sorted. Every one of them is
/// opened, sealed again and pushed when the list of the recipients changes.
///
/// # Errors
/// A folder that cannot be read, and an entry with the name of a sealed file that is none. Left
/// out in silence, it would stay sealed for a computer that was taken off the list.
pub(super) fn sealed(repo: &Path) -> anyhow::Result<Vec<String>> {
    let mut out = Vec::new();
    for folder in FOLDERS {
        let dir = repo.join(folder);
        if !is_folder(&dir)? {
            continue;
        }
        let unread = |path: PathBuf, e: std::io::Error| {
            anyhow::anyhow!(
                "{}: cannot be read ({e}); nothing was changed",
                path.display()
            )
        };
        for entry in std::fs::read_dir(&dir).map_err(|e| unread(dir.clone(), e))? {
            let entry = entry.map_err(|e| unread(dir.clone(), e))?;
            let path = entry.path();
            if path.extension().is_none_or(|x| x != "age") {
                continue;
            }
            // the type of the entry itself, not of what a link points at
            let plain = entry
                .file_type()
                .map_err(|e| unread(path.clone(), e))?
                .is_file();
            let name = entry.file_name();
            match name.to_str() {
                Some(name) if plain => out.push(format!("{folder}/{name}")),
                Some(_) | None => anyhow::bail!("{}: is no plain file. {NOT_OURS}", path.display()),
            }
        }
    }
    out.sort();
    Ok(out)
}

#[cfg(all(test, unix))]
#[path = "files_tests.rs"]
mod tests;
