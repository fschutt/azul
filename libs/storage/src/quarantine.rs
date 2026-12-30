//! The system's "downloaded from elsewhere" mark on a file (AZ-W20).
//!
//! A file that came down from a drive - another person's, or the user's own on a computer that is
//! not this one - gets the mark the system keeps for that, so the system checks it before it runs:
//! `com.apple.quarantine` on macOS (Gatekeeper), the `Zone.Identifier` stream ("Mark of the Web") on
//! Windows (SmartScreen). Linux has no such check, so nothing is set there.
//!
//! Four callers: the folder sync marks the files other people's devices wrote (azlin-cloud-kit,
//! `sync::quarantine`), and so does the opening of a file that stayed in the cloud (`fetch_file`);
//! AzDrive's own copies mark what they bring to this disk ([`mark_downloaded`], called by
//! [`crate::durable`] for a Download, a Paste, the rescue copy of a read-only drive and a file that the
//! sync brings, and by AzDrive's Open for its copy of a file) - an `.exe`, a `.js` or a `.lnk` of a
//! shared drive opened from AzDrive was run without the system's second look. The fourth is
//! [`save_received`]: AzMail and AzChat save what somebody sent with it.
//!
//! The mark goes on before the file has its own name. A file that cannot be marked (a disk without
//! extended attributes or streams) is still there; the sync lists that once as a warning, and a copy
//! counts it ([`carry`]).

use std::{io::Write, path::Path};

/// The agent named in the mark (macOS shows it: "downloaded by AzDrive").
pub const AGENT: &str = "AzDrive";

/// Whether this system has a mark at all.
#[must_use]
pub fn supported() -> bool {
    cfg!(target_os = "macos") || crate::key::System::here() == crate::key::System::Windows
}

/// Marks the file at `path` as downloaded from someone else, at `now` (seconds). `Ok(false)`
/// on a system without marks.
///
/// # Errors
///
/// When the system has marks and this one could not be set.
pub fn mark(path: &Path, now: i64) -> std::io::Result<bool> {
    imp::mark(path, now, AGENT)
}

/// Whether the file at `path` carries the mark (`false` on a system without marks).
#[must_use]
pub fn is_marked(path: &Path) -> bool {
    imp::is_marked(path)
}

/// The value of macOS's attribute: flags (0x0081: downloaded, by an app that is not the
/// system's own), the time in hex seconds, the agent, an event id.
#[must_use]
pub fn macos_value(now: i64, event: &str) -> String {
    macos_value_by(AGENT, now, event)
}

/// [`macos_value`] with the program that brought the file: macOS asks "AzMail downloaded this file today. Open it?".
fn macos_value_by(agent: &str, now: i64, event: &str) -> String {
    format!("0081;{:08x};{agent};{event}", now.max(0))
}

/// The text of Windows's `Zone.Identifier` stream: zone 3 is "the Internet".
pub const ZONE_IDENTIFIER: &str = "[ZoneTransfer]\r\nZoneId=3\r\n";

#[cfg(target_os = "macos")]
mod imp {
    use std::{ffi::CString, os::unix::ffi::OsStrExt, path::Path};

    const NAME: &[u8] = b"com.apple.quarantine\0";

    fn c_path(path: &Path) -> std::io::Result<CString> {
        CString::new(path.as_os_str().as_bytes())
            .map_err(|_| std::io::Error::new(std::io::ErrorKind::InvalidInput, "a NUL in the path"))
    }

    pub fn mark(path: &Path, now: i64, agent: &str) -> std::io::Result<bool> {
        let c = c_path(path)?;
        let event = crate::checked::blake3_hex(path.as_os_str().as_bytes());
        let value = super::macos_value_by(agent, now, &event[..32]);
        // SAFETY: both strings are NUL-terminated and live across the call; the value is
        // `value.len()` bytes. XATTR_NOFOLLOW: a link swapped in is never marked through.
        let rc = unsafe {
            libc::setxattr(
                c.as_ptr(),
                NAME.as_ptr().cast(),
                value.as_ptr().cast(),
                value.len(),
                0,
                libc::XATTR_NOFOLLOW,
            )
        };
        if rc == 0 {
            Ok(true)
        } else {
            Err(std::io::Error::last_os_error())
        }
    }

    pub fn is_marked(path: &Path) -> bool {
        let Ok(c) = c_path(path) else {
            return false;
        };
        // SAFETY: a size query (null buffer, size 0) of a NUL-terminated name and path.
        let n = unsafe {
            libc::getxattr(
                c.as_ptr(),
                NAME.as_ptr().cast(),
                std::ptr::null_mut(),
                0,
                0,
                libc::XATTR_NOFOLLOW,
            )
        };
        n > 0
    }
}

#[cfg(windows)]
mod imp {
    use std::path::Path;

    fn stream(path: &Path) -> std::path::PathBuf {
        let mut s = path.as_os_str().to_os_string();
        s.push(":Zone.Identifier");
        s.into()
    }

    pub fn mark(path: &Path, _now: i64, _agent: &str) -> std::io::Result<bool> {
        let before = std::fs::metadata(path)?.modified()?;
        std::fs::write(stream(path), super::ZONE_IDENTIFIER)?;
        // The stream is a part of the file, so the write gave the file the time of now. Its content is as old as before.
        // drop: the mark is there, and a wrong time costs only the order in a list
        let _ = std::fs::OpenOptions::new().write(true).open(path).and_then(|file| file.set_modified(before));
        Ok(true)
    }

    pub fn is_marked(path: &Path) -> bool {
        std::fs::read_to_string(stream(path)).is_ok_and(|t| t.contains("ZoneId=3"))
    }
}

#[cfg(not(any(target_os = "macos", windows)))]
mod imp {
    use std::path::Path;

    pub fn mark(_path: &Path, _now: i64, _agent: &str) -> std::io::Result<bool> {
        Ok(false)
    }

    pub fn is_marked(_path: &Path) -> bool {
        false
    }
}

/// Marks a file this program has just brought from a drive to this disk, at the time of now. A disk
/// that cannot hold the mark still has the file: the mark is a look the system takes before it runs
/// the file, and a disk without marks (FAT, a share without streams) has always had files without
/// one.
pub fn mark_downloaded(path: &Path) {
    // collapse-ok: the download landed; what a disk that keeps no marks refuses is the check the
    // system would have made, which that disk never made for anything.
    let _ = mark_now(path);
}

fn mark_now(path: &Path) -> std::io::Result<bool> {
    mark(path, i64::try_from(crate::time::now_unix()).unwrap_or(i64::MAX))
}

/// Whether a file that was copied to this disk has the mark that it should have.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OnTheCopy {
    /// It has it, or it needs none: it was made on this computer, or this system has no marks.
    AsItShould,
    /// The disk did not take it, for example a USB stick with FAT on Windows. The system runs a program there without a question.
    Missing,
}

/// Looks at the file `to`, a copy of `from`, and gives it the mark of `from`. On a Mac the copy has it with the other attributes already
/// ([`crate::xattrs`]). `None`: it came from a drive.
#[must_use]
pub fn carry(from: Option<&Path>, to: &Path) -> OnTheCopy {
    let needs_it = supported() && from.is_none_or(is_marked);
    if !needs_it || is_marked(to) || matches!(mark_now(to), Ok(true)) {
        OnTheCopy::AsItShould
    } else {
        OnTheCopy::Missing
    }
}

/// The mark on a file that [`save_received`] saved.
#[must_use]
#[derive(Debug)]
pub enum MarkOnReceived {
    /// The system asks the person before it runs the file.
    Set,
    /// This system has no such mark: Linux.
    SystemHasNone,
    /// The system has the mark and the disk did not take it, for example a USB stick with FAT on Windows. The system runs the file
    /// without a question, so the person hears it.
    NotSet(std::io::Error),
}

fn mark_on_received(set: std::io::Result<bool>) -> MarkOnReceived {
    match set {
        Ok(true) => MarkOnReceived::Set,
        Ok(false) => MarkOnReceived::SystemHasNone,
        Err(why) => MarkOnReceived::NotSet(why),
    }
}

/// Saves what somebody sent - the attachment of a mail, the file of a chat - at the place the person chose, with the mark on it.
/// `agent` is the program's name, for example `AzMail`.
///
/// The mark is set while the file is still empty, so the content never lies there without it. The file is written in place: a program
/// may write the one name the person chose, and macOS asks before the same program makes a second file beside it in Downloads. When the
/// write breaks off, for example on a full disk, the half file is removed.
///
/// # Errors
/// The file cannot be made or written; the error says it when a half file stayed. A disk that keeps no marks is no error: the file is
/// saved there, and the answer is [`MarkOnReceived::NotSet`].
pub fn save_received(path: &Path, bytes: &[u8], agent: &str) -> std::io::Result<MarkOnReceived> {
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .open(path)?;
    // the name may be a link, and the mark belongs on the file behind it
    let place = path.canonicalize()?;
    let now = i64::try_from(crate::time::now_unix()).unwrap_or(i64::MAX);
    let mark = mark_on_received(imp::mark(&place, now, agent));
    let written = file.write_all(bytes).and_then(|()| file.sync_all());
    drop(file);
    match written {
        Ok(()) => Ok(mark),
        Err(why) => Err(half_file_removed(why, std::fs::remove_file(&place))),
    }
}

/// Why the write broke off, and also that a half file is still there when it could not be removed.
fn half_file_removed(why: std::io::Error, removed: std::io::Result<()>) -> std::io::Error {
    match removed {
        Ok(()) => why,
        Err(stays) => std::io::Error::new(
            why.kind(),
            format!("{why}. A part of the file is still there: {stays}"),
        ),
    }
}

#[cfg(test)]
#[path = "tests/save_received.rs"]
mod tests;
