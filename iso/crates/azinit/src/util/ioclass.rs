//! What an I/O error says about the disk it came from (ARCH27 RF2, K6): the server ran short, the
//! medium failed, the disk or file is gone, or nothing answered in time. One classification for
//! the store's probe, its reader and its writer (`Volume::create`) and init's rescan, so no caller
//! fails a disk for the server's own shortage (R05, R31, 117f12fd, K5-8), and none reads a
//! shortage as "the file system no longer answers".

use std::io;

/// A read or write error, the same number on Linux and macOS.
const EIO: i32 = 5;
/// The process (EMFILE) or the system (ENFILE) has no file descriptor left: the same numbers on
/// Linux and macOS.
const EMFILE: i32 = 24;
const ENFILE: i32 = 23;
/// No memory for the kernel's side of the call, the same number on Linux and macOS.
const ENOMEM: i32 = 12;
/// A signal broke the call off, the same number on Linux and macOS.
const EINTR: i32 = 4;

/// The class of an I/O error.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IoClass {
    /// The server ran short (file descriptors, memory) or the call asks to be tried again: not
    /// the disk's fault. The caller tries again later; the disk is neither failed nor counted
    /// against.
    Shortage,
    /// The device answered with a read or write error (EIO): the medium is failing, or (an XFS
    /// that shut down) the disk under it was pulled.
    Media,
    /// The disk, its file system or the file is not there, or refuses (ENOENT, ENODEV, ENXIO,
    /// ESTALE, EACCES): anything that is neither a shortage nor a media error nor a timeout.
    Gone,
    /// Nothing answered in time.
    Timeout,
}

impl IoClass {
    /// The class of `e`.
    pub fn of(e: &io::Error) -> IoClass {
        match e.raw_os_error() {
            Some(EMFILE | ENFILE | ENOMEM | EINTR) => return IoClass::Shortage,
            Some(EIO) => return IoClass::Media,
            _ => {}
        }
        match e.kind() {
            io::ErrorKind::OutOfMemory | io::ErrorKind::WouldBlock | io::ErrorKind::Interrupted => {
                IoClass::Shortage
            }
            io::ErrorKind::TimedOut => IoClass::Timeout,
            _ => IoClass::Gone,
        }
    }

    /// Whether the error is the server's shortage, not the disk's.
    pub fn is_shortage(self) -> bool {
        self == IoClass::Shortage
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// K6 (R05, R31, K5-8): the server's own shortage is never the disk's fault; a read error is
    /// the medium's; a file that is not there is gone; a timeout is a timeout.
    #[test]
    fn k6_an_io_error_is_classed_by_what_it_says_about_the_disk() {
        let os = io::Error::from_raw_os_error;
        for (errno, what) in [
            (EMFILE, "EMFILE"),
            (ENFILE, "ENFILE"),
            (ENOMEM, "ENOMEM"),
            (EINTR, "EINTR"),
        ] {
            assert_eq!(IoClass::of(&os(errno)), IoClass::Shortage, "{what}");
        }
        assert_eq!(
            IoClass::of(&io::Error::from(io::ErrorKind::WouldBlock)),
            IoClass::Shortage
        );
        assert_eq!(
            IoClass::of(&io::Error::from(io::ErrorKind::OutOfMemory)),
            IoClass::Shortage
        );
        assert_eq!(IoClass::of(&os(EIO)), IoClass::Media);
        assert_eq!(
            IoClass::of(&io::Error::from(io::ErrorKind::NotFound)),
            IoClass::Gone
        );
        assert_eq!(
            IoClass::of(&io::Error::from(io::ErrorKind::PermissionDenied)),
            IoClass::Gone
        );
        assert_eq!(
            IoClass::of(&io::Error::from(io::ErrorKind::TimedOut)),
            IoClass::Timeout
        );
        assert!(IoClass::of(&os(EMFILE)).is_shortage());
        assert!(!IoClass::of(&os(EIO)).is_shortage());
    }
}
