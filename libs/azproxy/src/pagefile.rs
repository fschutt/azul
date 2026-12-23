//! What a `.sdt` file on this computer says of itself: the page a person is about to put on servers. The file is read where it
//! lies and stays there; its signature and every entry are checked, so that a damaged file is refused before anything is sent.

use std::{fs, path::Path, time::UNIX_EPOCH};

use azdrive_cli::tools::exit::{self, Failure};
use azlin_sdt::{
    sdtfile::{self, OpenOptions},
    sitemeta::Kind,
    FileSource,
};

use crate::{limits::Limits, packager};

/// A `.sdt` file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PageFile {
    /// The name of the site.
    pub name: String,
    /// The host names the file is made for; empty when it names none.
    pub hosts: Vec<String>,
    pub version: u64,
    /// The public key that signed it, 64 hexadecimal digits.
    pub publisher: String,
    /// When it was built, in seconds since 1970.
    pub built_at: u64,
    /// The size of the file.
    pub bytes: u64,
    /// When the file was written last, in seconds since 1970.
    pub modified: u64,
    /// It is an app: a server needs the app runner.
    pub needs_runner: bool,
    /// It talks to a database through the relay of the server, or it has to before it goes live ([`crate::app_database`]).
    pub needs_database: bool,
}

/// The size and the time of the last change of a file: what tells whether it is the same file as before.
///
/// # Errors
///
/// (2, `file-missing`) when there is no file.
pub fn stamp(path: &Path) -> Result<(u64, u64), Failure> {
    let missing = || Failure::new(exit::REFUSED, "file-missing", format!("{} is not there", path.display()));
    let meta = fs::metadata(path).map_err(|_| missing())?;
    if !meta.is_file() {
        return Err(missing());
    }
    let modified = meta.modified().ok().and_then(|time| time.duration_since(UNIX_EPOCH).ok()).map_or(0, |time| time.as_secs());
    Ok((meta.len(), modified))
}

/// Reads the file at `path`.
///
/// # Errors
///
/// (2) no file there, a file of the first form, one that `azproxy package` did not make; the refusals of the format: a damaged
/// file, a signature that is not good, a file that needs a newer program.
pub fn read(path: &Path) -> Result<PageFile, Failure> {
    let (bytes, modified) = stamp(path)?;
    let shown = path.display().to_string();
    if crate::adopt::first_form(path) {
        return Err(Failure::new(exit::REFUSED, "sdt-old-form", format!("{shown} is a file of the first form")));
    }
    let failed = |error| packager::failure_of(&shown, &error);
    let source = FileSource::open(path).map_err(failed)?;
    let options = OpenOptions { limits: Limits::default().sdt, program_version: env!("CARGO_PKG_VERSION").to_string(), publisher: None };
    let file = sdtfile::open(&source, &options).map_err(|error| packager::failure_of(&shown, &error))?;
    file.verify_all(&source, |_, _| Ok(())).map_err(|error| packager::failure_of(&shown, &error))?;
    let built = file.meta.generated.as_ref().ok_or_else(|| Failure::new(exit::REFUSED, "sdt-not-built", format!("{shown} is not made by azproxy package")))?;
    Ok(PageFile {
        name: file.meta.site.name.clone(),
        hosts: file.meta.site.hosts.clone(),
        version: built.version,
        publisher: built.publisher.clone(),
        built_at: built.built_at,
        bytes,
        modified,
        needs_runner: file.meta.site.kind == Kind::Wasix,
        needs_database: file.meta.relay.is_some() || crate::app_database::is_in_a_file(&file.meta),
    })
}

#[cfg(test)]
#[path = "pagefile_test.rs"]
mod tests;
