//! Programs that come onto the server with an order.
//!
//! ```text
//! /usr/local/bin/.azdrive.azlin-new    written, made executable, asked for its version by an account that owns nothing
//! /usr/local/bin/azdrive               only then it takes this name, in one step
//! ```
//!
//! So a file for another processor, or of another version than the order says, never stands where a service would start it.

use std::{
    fs::{File, Permissions},
    io,
    os::unix::fs::PermissionsExt as _,
    path::Path,
    time::Duration,
};

use azlin_orders::server::Place;
use azlin_run_program::Input;

use super::system::{as_nobody, Said, System};
use crate::names::Version;

const TO_ANSWER: Duration = Duration::from_secs(20);

/// A program that is to stand at `to`.
#[derive(Clone, Copy, Debug)]
pub struct Coming<'a> {
    pub to: &'a Path,
    /// The word with which it is asked for its version, for example `--version`.
    pub asked: &'a str,
    pub version: Version,
}

/// Why a program was not put there. The one from before still is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NotIn {
    /// The file that came is not what it should be.
    File,
    NoRoom,
    NotWritten,
    /// It says of itself that it is another version.
    OtherVersion,
    DoesNotStart,
}

impl NotIn {
    /// Why something was not written.
    #[must_use]
    pub fn of(error: &io::Error) -> NotIn {
        match error.kind() {
            io::ErrorKind::StorageFull | io::ErrorKind::QuotaExceeded => NotIn::NoRoom,
            _ => NotIn::NotWritten,
        }
    }
}

/// What a program says about its version.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Says {
    Version(Version),
    /// It starts, and names none.
    None,
    /// It does not start, or gave no answer.
    Nothing,
}

/// Asks the program at `path` for its version.
pub fn version_of(system: &dyn System, path: &str, asked: &str) -> Says {
    match as_nobody(system, &[path, asked], Input::Closed, TO_ANSWER) {
        Said::Code { code: 0, printed } => printed.split_whitespace().find_map(|word| Version::try_from(word).ok()).map_or(Says::None, Says::Version),
        Said::Code { .. } | Said::NotThere | Said::NoAnswer => Says::Nothing,
    }
}

/// Puts a program into its place. `write` gives its content.
///
/// # Errors
///
/// It did not get there. What stood there before is untouched.
pub fn bring(system: &dyn System, place: &Place, coming: Coming<'_>, write: impl FnOnce(&mut File) -> Result<(), NotIn>) -> Result<(), NotIn> {
    let Coming { to, asked, version } = coming;
    let mut name = std::ffi::OsString::from(".");
    name.push(to.file_name().ok_or(NotIn::NotWritten)?);
    name.push(".azlin-new");
    let new = to.with_file_name(name);
    let ready = || -> Result<(), NotIn> {
        let mut file = place.new_file(&new).map_err(|_| NotIn::NotWritten)?;
        write(&mut file)?;
        file.set_permissions(Permissions::from_mode(0o755)).and_then(|()| file.sync_all()).map_err(|error| NotIn::of(&error))?;
        // the kernel starts no file that is still open for writing
        drop::<File>(file);
        let at = place.at(&new);
        match version_of(system, at.to_str().ok_or(NotIn::NotWritten)?, asked) {
            Says::Version(is) if is == version => {}
            Says::Version(_) | Says::None => return Err(NotIn::OtherVersion),
            Says::Nothing => return Err(NotIn::DoesNotStart),
        }
        // one that runs goes on with the old file
        place.rename(&new, to).map_err(|_| NotIn::NotWritten)
    };
    ready().inspect_err(|_| {
        // drop: the first error counts, and the next order for this program takes the rest away
        let _ = place.remove(&new);
    })
}
