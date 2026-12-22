//! The folder on the drive where the requests lie. Both sides open the drive by their own right; this module names the files and reads them
//! with a cap. Nothing in the folder is trusted: whoever reads a file checks its signature.
//!
//! ```text
//! .azlin-pages/admins/<fingerprint>.txt         the signed card of an admin who takes requests
//! .azlin-pages/requests/<number>/page.sdt       the page
//! .azlin-pages/requests/<number>/statements.toml   the text of its database statements, when it has some
//! .azlin-pages/requests/<number>/request.txt    the signed request, written last
//! .azlin-pages/requests/<number>/withdrawn.txt  the sender took it back
//! .azlin-pages/requests/<number>/decision.txt   the signed decision
//! ```

use std::{
    fs,
    io::{Read, Write},
    path::Path,
};

use azlin_sdt::text::{hex, unhex};
use azul_crypto::hash::{HashAlg, Hasher};
use azul_storage::{ctl::Ctl, limits::Limit, ByteRange, Drive, DriveError, ListRequest};

use crate::{
    admin::Card,
    request::{Id, Request},
    signed::MAX_TEXT_BYTES,
    Refused,
};

/// The folder of the drive.
pub const FOLDER: &str = ".azlin-pages/";
/// The most admins that are read.
pub const MAX_ADMINS: usize = 32;
/// The most requests that are read at one look.
pub const MAX_REQUESTS: usize = 500;
/// The bytes of a page that are fetched at a time.
const CHUNK: u64 = 4 * 1024 * 1024;

/// One of the files of a request.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Part {
    Page,
    Statements,
    Request,
    Withdrawn,
    Decision,
}

impl Part {
    const fn name(self) -> &'static str {
        match self {
            Part::Page => "page.sdt",
            Part::Statements => "statements.toml",
            Part::Request => "request.txt",
            Part::Withdrawn => "withdrawn.txt",
            Part::Decision => "decision.txt",
        }
    }
}

fn requests() -> String {
    format!("{FOLDER}requests/")
}

/// The key of a file of the request `id`.
#[must_use]
pub fn key(id: &Id, part: Part) -> String {
    format!("{}{}/{}", requests(), hex(id), part.name())
}

fn admin_key(id: &str) -> String {
    format!("{FOLDER}admins/{id}.txt")
}

fn drive_failed(error: &DriveError) -> Refused {
    Refused::new("drive", error.to_string())
}

/// A small text of the drive: `None` when it is not there.
///
/// # Errors
///
/// `drive` when the drive does not answer, `malformed` for a text that is too long or no text.
pub fn read_text(drive: &dyn Drive, key: &str) -> Result<Option<String>, Refused> {
    match drive.get_range(key, ByteRange::new(0, Some(MAX_TEXT_BYTES as u64))) {
        Ok(bytes) if bytes.len() > MAX_TEXT_BYTES => Err(Refused::new("malformed", format!("{key} is too long"))),
        Ok(bytes) => String::from_utf8(bytes).map(Some).map_err(|_| Refused::new("malformed", format!("{key} is no text"))),
        Err(DriveError::NotFound { .. }) => Ok(None),
        Err(DriveError::InvalidRange { .. }) => Err(Refused::new("malformed", format!("{key} is empty"))),
        Err(error) => Err(drive_failed(&error)),
    }
}

/// The names directly in `prefix`, at most `most`, and whether there are more.
fn names(drive: &dyn Drive, prefix: &str, most: usize) -> Result<(Vec<String>, bool), Refused> {
    let mut found = Vec::new();
    let mut request = ListRequest::folder(prefix);
    request.refresh = true;
    loop {
        let page = match drive.list(&request) {
            Ok(page) => page,
            Err(DriveError::NotFound { .. }) => return Ok((found, false)),
            Err(error) => return Err(drive_failed(&error)),
        };
        for name in page.folders.iter().chain(page.objects.iter().map(|object| &object.key)) {
            let Some(name) = name.strip_prefix(prefix).map(|name| name.trim_end_matches('/')).filter(|name| !name.is_empty()) else { continue };
            if found.len() == most {
                return Ok((found, true));
            }
            found.push(name.to_string());
        }
        match page.next {
            Some(next) => request.continuation = Some(next),
            None => return Ok((found, false)),
        }
    }
}

/// The admins who take requests on this drive, by name. A card that does not hold, or lies under another name than its key has, is left out.
///
/// # Errors
///
/// `drive` when the drive does not answer.
pub fn admins(drive: &dyn Drive, now: u64) -> Result<Vec<Card>, Refused> {
    let (files, _) = names(drive, &format!("{FOLDER}admins/"), MAX_ADMINS)?;
    let mut cards = Vec::new();
    for file in files {
        let Some(id) = file.strip_suffix(".txt").filter(|id| unhex::<16>(id).is_some()) else { continue };
        match read_text(drive, &admin_key(id)) {
            Ok(Some(text)) => cards.extend(Card::open(&text, now).ok().filter(|card| card.id == id)),
            Ok(None) => {}
            Err(refused) if refused.code == "drive" => return Err(refused),
            Err(_) => {}
        }
    }
    cards.sort_by(|a, b| (&a.name, &a.id).cmp(&(&b.name, &b.id)));
    Ok(cards)
}

/// The card of the admin with the fingerprint `id`; `None` when there is none that holds.
///
/// # Errors
///
/// `drive` when the drive does not answer.
pub fn admin(drive: &dyn Drive, id: &str, now: u64) -> Result<Option<Card>, Refused> {
    match read_text(drive, &admin_key(id)) {
        Ok(text) => Ok(text.and_then(|text| Card::open(&text, now).ok()).filter(|card| card.id == id)),
        Err(refused) if refused.code == "drive" => Err(refused),
        Err(_) => Ok(None),
    }
}

/// Puts the card of an admin on the drive.
///
/// # Errors
///
/// `drive` when the drive does not take it.
pub fn put_admin(drive: &dyn Drive, card: &Card, text: &str) -> Result<(), Refused> {
    drive.put(&admin_key(&card.id), text.as_bytes()).map_err(|error| drive_failed(&error))
}

/// Takes the card of an admin off the drive.
///
/// # Errors
///
/// `drive` when the drive does not answer.
pub fn remove_admin(drive: &dyn Drive, id: &str) -> Result<(), Refused> {
    match drive.delete(&admin_key(id)) {
        Ok(()) | Err(DriveError::NotFound { .. }) => Ok(()),
        Err(error) => Err(drive_failed(&error)),
    }
}

/// The numbers of the requests on the drive (at most [`MAX_REQUESTS`]), and whether there are more.
///
/// # Errors
///
/// `drive` when the drive does not answer.
pub fn numbers(drive: &dyn Drive) -> Result<(Vec<Id>, bool), Refused> {
    let (folders, more) = names(drive, &requests(), MAX_REQUESTS)?;
    Ok((folders.iter().filter_map(|name| unhex::<16>(name)).collect(), more))
}

/// Writes a small text of a request.
///
/// # Errors
///
/// `drive` when the drive does not take it.
pub fn put_text(drive: &dyn Drive, id: &Id, part: Part, text: &str) -> Result<(), Refused> {
    drive.put(&key(id, part), text.as_bytes()).map_err(|error| drive_failed(&error))
}

/// Puts the files of a request on the drive. The request itself goes last, so that it is seen with its page or not at all.
///
/// # Errors
///
/// `drive` when the drive does not take a file: what was put is taken away again as far as the drive lets it.
pub fn put_request(drive: &dyn Drive, id: &Id, text: &str, page: &Path, statements: Option<&[u8]>, ctl: &dyn Ctl) -> Result<(), Refused> {
    let put = || -> Result<(), DriveError> {
        drive.put_file(&key(id, Part::Page), page, ctl)?;
        if let Some(bytes) = statements {
            drive.put(&key(id, Part::Statements), bytes)?;
        }
        drive.put(&key(id, Part::Request), text.as_bytes())
    };
    put().map_err(|error| {
        remove_files(drive, id, &[Part::Request, Part::Statements, Part::Page]);
        drive_failed(&error)
    })
}

/// Takes files of a request away; one that is not there is no error.
pub fn remove_files(drive: &dyn Drive, id: &Id, parts: &[Part]) {
    for part in parts {
        let _ = drive.delete(&key(id, *part));
    }
}

/// The SHA-256 and the size of a file of this computer.
///
/// # Errors
///
/// `disk` when it cannot be read.
pub fn digest_of(path: &Path) -> Result<([u8; 32], u64), Refused> {
    let failed = |error: std::io::Error| Refused::new("disk", format!("{}: {error}", path.display()));
    let mut file = fs::File::open(path).map_err(failed)?;
    let mut hasher = Hasher::new(HashAlg::Sha256);
    let mut buffer = vec![0u8; 256 * 1024];
    let mut size = 0u64;
    loop {
        let count = file.read(&mut buffer).map_err(failed)?;
        if count == 0 {
            return Ok((finish(hasher)?, size));
        }
        hasher.update(&buffer[..count]);
        size += count as u64;
    }
}

fn finish(hasher: Hasher) -> Result<[u8; 32], Refused> {
    hasher.finalize().bytes.try_into().map_err(|_| Refused::new("disk", "the hash has another size"))
}

/// Copies the page of a request into the private file `to` and compares it with the digest that the sender signed. A copy that is there
/// and has the digest is kept.
///
/// # Errors
///
/// `too-large` for a page over `cap`, `gone` when it is not on the drive, `other-file` when it is not the file that was sent, `drive` and
/// `disk` when they fail.
pub fn fetch(drive: &dyn Drive, request: &Request, to: &Path, cap: u64) -> Result<(), Refused> {
    if request.size > cap {
        return Err(Refused::new("too-large", format!("the page is {} bytes and at most {cap} are read", request.size)));
    }
    if to.is_file() && digest_of(to)? == (request.file, request.size) {
        return Ok(());
    }
    let from = key(&request.id, Part::Page);
    let other = || Refused::new("other-file", "the file on the drive is not the one that was sent");
    let answer = |error: DriveError| match error {
        DriveError::NotFound { .. } => Refused::new("gone", "the page is not on the drive any more"),
        DriveError::InvalidRange { .. } => other(),
        error => drive_failed(&error),
    };
    if drive.head(&from).map_err(answer)?.size != request.size {
        return Err(other());
    }
    let disk = |error: std::io::Error| Refused::new("disk", format!("{}: {error}", to.display()));
    if let Some(folder) = to.parent() {
        private_folder(folder)?;
    }
    let part = to.with_extension("part");
    let _ = fs::remove_file(&part);
    let copied = (|| {
        let mut file = private_file(&part).map_err(disk)?;
        let mut hasher = Hasher::new(HashAlg::Sha256);
        let mut at = 0u64;
        while at < request.size {
            let end = request.size.min(at + CHUNK) - 1;
            let bytes = drive.get_range(&from, ByteRange::new(at, Some(end))).map_err(answer)?;
            if bytes.len() as u64 != end - at + 1 {
                return Err(other());
            }
            hasher.update(&bytes);
            file.write_all(&bytes).map_err(disk)?;
            at = end + 1;
        }
        file.sync_all().map_err(disk)?;
        if finish(hasher)? != request.file {
            return Err(other());
        }
        fs::rename(&part, to).map_err(disk)
    })();
    if copied.is_err() {
        let _ = fs::remove_file(&part);
    }
    copied
}

/// The text of the statements that goes with a request, compared with the digest that the sender signed; `None` when it has none.
///
/// # Errors
///
/// As [`fetch`], and `malformed` when it is no text.
pub fn fetch_statements(drive: &dyn Drive, request: &Request) -> Result<Option<String>, Refused> {
    let Some((digest, size)) = request.statements else { return Ok(None) };
    let bytes = drive.get_limited(&key(&request.id, Part::Statements), Limit::new("the statements of a page", crate::request::MAX_STATEMENTS_BYTES)).map_err(|error| match error {
        DriveError::NotFound { .. } => Refused::new("gone", "the statements are not on the drive any more"),
        error => drive_failed(&error),
    })?;
    if bytes.len() as u64 != size || azul_crypto::hash::sha256_parts(&[&bytes]) != digest {
        return Err(Refused::new("other-file", "the statements on the drive are not the ones that were sent"));
    }
    String::from_utf8(bytes).map(Some).map_err(|_| Refused::new("malformed", "the statements are no text"))
}

/// A folder that only this user reads.
pub(crate) fn private_folder(folder: &Path) -> Result<(), Refused> {
    let mut builder = fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    builder.create(folder).map_err(|error| Refused::new("disk", format!("{}: {error}", folder.display())))
}

/// A new file that only this user reads.
pub(crate) fn private_file(path: &Path) -> std::io::Result<fs::File> {
    let mut options = fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    options.open(path)
}

/// Writes `text` to `path` whole: a reader sees the old text or the new one.
pub(crate) fn replace_private(path: &Path, text: &str) -> Result<(), Refused> {
    let failed = |error: std::io::Error| Refused::new("disk", format!("{}: {error}", path.display()));
    if let Some(folder) = path.parent() {
        private_folder(folder)?;
    }
    let part = path.with_extension(format!("part-{}", std::process::id()));
    let _ = fs::remove_file(&part);
    let done = private_file(&part).and_then(|mut file| file.write_all(text.as_bytes()).and_then(|()| file.sync_all())).and_then(|()| fs::rename(&part, path));
    if done.is_err() {
        let _ = fs::remove_file(&part);
    }
    done.map_err(failed)
}

/// Reads a private text of at most `most` bytes; `None` when there is none.
pub(crate) fn read_private(path: &Path, most: u64) -> Result<Option<String>, Refused> {
    let failed = |why: String| Refused::new("disk", format!("{}: {why}", path.display()));
    let file = match fs::File::open(path) {
        Ok(file) => file,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(failed(error.to_string())),
    };
    let mut text = String::new();
    file.take(most + 1).read_to_string(&mut text).map_err(|error| failed(error.to_string()))?;
    if text.len() as u64 > most {
        return Err(failed(format!("over {most} bytes")));
    }
    Ok(Some(text))
}

#[cfg(test)]
#[path = "place_test.rs"]
mod tests;
