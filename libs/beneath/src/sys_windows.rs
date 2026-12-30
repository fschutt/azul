//! The steps from an open folder to one name in it, on Windows. `root::sys` has the same functions for Unix, and [`crate::theirs`] calls both by
//! the same names.
//!
//! Everything goes from the handle of a folder. A junction or a link is opened itself and never gone through. What opens, lists and removes comes
//! from azci's `step_read_windows.rs`.
//!
//! Three rules hold for every step:
//!
//! - It goes from the handle of the folder to one name ([`One`], [`New`]), never along a path: `NtCreateFile` with `RootDirectory`. Only
//!   [`open_dir_path`] and [`open_dir_itself`], where a way begins, take a path.
//! - Windows has many kinds of entries that stand for something else (reparse points): junctions, links, files that OneDrive has not loaded.
//!   None of them is a plain file or folder here ([`fstat`]).
//! - No handle is inherited: a program that this one starts does not get the open folders of others.
//!
//! Tried on 29 December 2026 on a Windows Server 2025 (build 26100, x86-64, NTFS), by the tests in `sys_windows_test.rs`:
//!
//! - Making, opening, listing, renaming and removing files and folders; none of these goes through a junction.
//! - A folder that is open here and that somebody turns into a junction meanwhile: every step from it ends with the error 1921, and the
//!   folder at the other end stays as it was.
//! - A folder that is swapped for a junction again and again while files in it are read and made.
//! - A rename over a read-only file, over a file that is open elsewhere, over a folder and over a junction.
//! - A file that Windows has compressed (`compact /exe`, XPRESS4K). Windows shows it as a plain file here too and gives its real text, so it is
//!   read like any other.
//! - Handles are not inherited.
//!
//! Only from Microsoft's documents, or not known:
//!
//! - Symbolic links, files of OneDrive and files that the server role "Data Deduplication" has stored in pieces. They are refused.
//! - Disks with another file system than NTFS. A rename on FAT is expected to answer `Unsupported`.
//! - A name that is about to go because another program still has it open (`STATUS_DELETE_PENDING`).
//! - Windows 10 and 11, older servers, Windows on ARM.

use std::{
    ffi::{OsStr, OsString},
    fs::{self, File},
    io,
    os::windows::{
        ffi::{OsStrExt, OsStringExt},
        fs::{MetadataExt, OpenOptionsExt},
        io::{AsRawHandle, FromRawHandle},
    },
    path::Path,
    ptr,
};

use windows_sys::{
    Wdk::{
        Foundation::OBJECT_ATTRIBUTES,
        Storage::FileSystem::{
            FileRenameInformationEx, NtCreateFile, NtSetInformationFile, FILE_CREATE, FILE_DIRECTORY_FILE, FILE_NON_DIRECTORY_FILE, FILE_OPEN, FILE_OPEN_FOR_BACKUP_INTENT,
            FILE_OPEN_REPARSE_POINT, FILE_RENAME_IGNORE_READONLY_ATTRIBUTE, FILE_RENAME_INFORMATION, FILE_RENAME_POSIX_SEMANTICS, FILE_RENAME_REPLACE_IF_EXISTS,
            FILE_SYNCHRONOUS_IO_NONALERT,
        },
    },
    Win32::{
        Foundation::{
            RtlNtStatusToDosError, ERROR_NO_MORE_FILES, NTSTATUS, OBJ_CASE_INSENSITIVE, OBJ_DONT_REPARSE, STATUS_DELETE_PENDING, STATUS_FILE_IS_A_DIRECTORY,
            STATUS_INVALID_DEVICE_REQUEST, STATUS_INVALID_INFO_CLASS, STATUS_INVALID_PARAMETER, STATUS_NOT_SUPPORTED, STATUS_OBJECT_NAME_INVALID,
            STATUS_REPARSE_POINT_ENCOUNTERED, UNICODE_STRING,
        },
        Storage::FileSystem::{
            FileAttributeTagInfo, FileDispositionInfoEx, FileFullDirectoryInfo, FileFullDirectoryRestartInfo, GetFileInformationByHandleEx, SetFileInformationByHandle,
            DELETE, FILE_ATTRIBUTE_TAG_INFO, FILE_DISPOSITION_FLAG_DELETE, FILE_DISPOSITION_FLAG_IGNORE_READONLY_ATTRIBUTE, FILE_DISPOSITION_FLAG_POSIX_SEMANTICS,
            FILE_DISPOSITION_INFO_EX, FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT, FILE_FULL_DIR_INFO, FILE_GENERIC_READ, FILE_GENERIC_WRITE,
            FILE_READ_ATTRIBUTES, FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE, SYNCHRONIZE,
        },
        System::{
            Ioctl::FSCTL_GET_REPARSE_POINT,
            IO::{DeviceIoControl, IO_STATUS_BLOCK},
        },
    },
};

use crate::{
    theirs::{New, One},
    win, Kind, Stat,
};

const OF_ALL: u32 = FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE;

/// `IO_REPARSE_TAG_SYMLINK` and `IO_REPARSE_TAG_MOUNT_POINT`, the tag of a junction: the two whose text [`readlinkat`] can read.
const SYMLINK: u32 = 0xA000_000C;
const JUNCTION: u32 = 0xA000_0003;

/// Opens the folder where a way begins; a link in its path is followed.
pub fn open_dir_path(path: &Path) -> io::Result<File> {
    a_folder(fs::OpenOptions::new().read(true).share_mode(OF_ALL).custom_flags(FILE_FLAG_BACKUP_SEMANTICS).open(path)?)
}

/// As [`open_dir_path`], but a link or a junction in the last place is an error.
pub fn open_dir_itself(path: &Path) -> io::Result<File> {
    a_folder(fs::OpenOptions::new().read(true).share_mode(OF_ALL).custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT).open(path)?)
}

fn a_folder(file: File) -> io::Result<File> {
    if fstat(&file)?.kind == Kind::Dir {
        Ok(file)
    } else {
        Err(io::ErrorKind::NotADirectory.into())
    }
}

/// One step from the open folder: opens `name` in it, or makes it. `what` says which of the two (`FILE_OPEN`, `FILE_CREATE`), and `kind` what
/// else is asked of the entry. No name at all is the folder itself.
fn step(folder: &File, name: &OsStr, rights: u32, what: u32, kind: u32) -> Result<File, NTSTATUS> {
    let mut wide: Vec<u16> = name.encode_wide().collect();
    let length = u16::try_from(wide.len() * 2).map_err(|_| STATUS_OBJECT_NAME_INVALID)?;
    let called = UNICODE_STRING { Length: length, MaximumLength: length, Buffer: wide.as_mut_ptr() };
    let about = OBJECT_ATTRIBUTES {
        Length: size_of::<OBJECT_ATTRIBUTES>() as u32,
        RootDirectory: folder.as_raw_handle(),
        ObjectName: &raw const called,
        // without OBJ_INHERIT, so no program that is started gets the handle
        Attributes: OBJ_CASE_INSENSITIVE | OBJ_DONT_REPARSE,
        ..Default::default()
    };
    let (mut handle, mut done) = (ptr::null_mut(), IO_STATUS_BLOCK::default());
    let how = FILE_OPEN_REPARSE_POINT | FILE_SYNCHRONOUS_IO_NONALERT | kind;
    // SAFETY: the folder is open, and the name and the structs live until the call returns.
    let status = unsafe { NtCreateFile(&raw mut handle, rights | SYNCHRONIZE, &raw const about, &raw mut done, ptr::null(), 0, OF_ALL, what, how, ptr::null(), 0) };
    if status < 0 {
        return Err(status);
    }
    // SAFETY: the call gave out the handle, and only this file owns it.
    Ok(unsafe { File::from_raw_handle(handle) })
}

/// The error of a step. What `theirs` tells apart is decided here, because the older numbers of Windows make one of several: a folder in the
/// place of a file, a file that is about to go and a missing right are all 5 there, "access denied".
fn error(status: NTSTATUS) -> io::Error {
    match status {
        STATUS_FILE_IS_A_DIRECTORY => io::ErrorKind::IsADirectory.into(),
        STATUS_REPARSE_POINT_ENCOUNTERED => io::ErrorKind::NotADirectory.into(),
        // somebody removed it, and it goes when the last program that has it open closes it
        STATUS_DELETE_PENDING => io::ErrorKind::NotFound.into(),
        // SAFETY: the call takes a number.
        status => io::Error::from_raw_os_error(unsafe { RtlNtStatusToDosError(status) }.cast_signed()),
    }
}

/// The error of a step that makes something: whatever has the name, the name is taken.
fn error_of_new(status: NTSTATUS) -> io::Error {
    match status {
        STATUS_FILE_IS_A_DIRECTORY | STATUS_DELETE_PENDING | STATUS_REPARSE_POINT_ENCOUNTERED => io::ErrorKind::AlreadyExists.into(),
        status => error(status),
    }
}

fn open(folder: &File, name: &One<'_>, rights: u32) -> io::Result<File> {
    step(folder, name, rights, FILE_OPEN, FILE_OPEN_FOR_BACKUP_INTENT).map_err(error)
}

/// The same folder with a place of its own for a listing. A copy of the handle would share that place, and two listings at the same time would
/// take names from each other.
pub fn open_again(folder: &File) -> io::Result<File> {
    step(folder, OsStr::new(""), FILE_GENERIC_READ, FILE_OPEN, FILE_OPEN_FOR_BACKUP_INTENT | FILE_DIRECTORY_FILE).map_err(error)
}

/// Opens the folder `name`; a link, a junction or a file is an error.
pub fn openat_dir(folder: &File, name: &One<'_>) -> io::Result<File> {
    a_folder(open(folder, name, FILE_GENERIC_READ)?)
}

/// Opens `name` for reading, whatever it is, itself.
pub fn open_read(folder: &File, name: &One<'_>) -> io::Result<File> {
    open(folder, name, FILE_GENERIC_READ)
}

pub fn clone_file(_from: &File, _folder: &File, _name: &New<'_>) -> io::Result<()> {
    Err(io::ErrorKind::Unsupported.into())
}

/// An open of Windows does not wait for a writer, so there is nothing to take back.
pub fn clear_nonblock(_file: &File) -> io::Result<()> {
    Ok(())
}

/// What the open file or folder is. Of all reparse points only links and junctions have a name here, [`Kind::Link`]; every other one is
/// [`Kind::Other`], and `theirs` neither reads it nor goes into it. Example: a file that OneDrive has not loaded yet. It is opened as itself,
/// past the part of Windows that loads it, so its bytes need not be the ones that another program reads.
pub fn fstat(file: &File) -> io::Result<Stat> {
    let mut stat = win::fstat(file)?;
    if file.metadata()?.file_attributes() & win::ATTR_REPARSE_POINT != 0 {
        let mut about = FILE_ATTRIBUTE_TAG_INFO::default();
        // SAFETY: the handle is open, and the struct is the one of its class.
        if unsafe { GetFileInformationByHandleEx(file.as_raw_handle(), FileAttributeTagInfo, (&raw mut about).cast(), size_of::<FILE_ATTRIBUTE_TAG_INFO>() as u32) } == 0 {
            return Err(io::Error::last_os_error());
        }
        stat.kind = if matches!(about.ReparseTag, SYMLINK | JUNCTION) { Kind::Link } else { Kind::Other };
    }
    Ok(stat)
}

/// What `name` is. A link is a link, whatever it leads to.
pub fn fstatat(folder: &File, name: &One<'_>) -> io::Result<Stat> {
    fstat(&open(folder, name, FILE_READ_ATTRIBUTES)?)
}

/// Makes the folder `name`, which is not there yet, and gives it back open. A name that is taken is `AlreadyExists`.
///
/// Windows has no `mode`: what is made gets the rights that its folder hands down.
pub fn make_dir(folder: &File, name: &New<'_>, _mode: u32) -> io::Result<File> {
    step(folder, name, FILE_GENERIC_READ, FILE_CREATE, FILE_DIRECTORY_FILE).map_err(error_of_new)
}

/// Makes the file `name`, which is not there yet, and gives it back open for writing. A name that is taken is `AlreadyExists`.
pub fn create_new(folder: &File, name: &New<'_>, _mode: u32) -> io::Result<File> {
    step(folder, name, FILE_GENERIC_WRITE | FILE_READ_ATTRIBUTES, FILE_CREATE, FILE_NON_DIRECTORY_FILE).map_err(error_of_new)
}

/// Gives the entry `name` the name `to` in the open folder `other`; a file or a link of that name is replaced, as on Unix also one that is
/// read-only or that another program has open and shares.
pub fn renameat(folder: &File, name: &One<'_>, other: &File, to: &New<'_>) -> io::Result<()> {
    let replace = FILE_RENAME_POSIX_SEMANTICS | FILE_RENAME_REPLACE_IF_EXISTS | FILE_RENAME_IGNORE_READONLY_ATTRIBUTE;
    let there = open(folder, name, DELETE | FILE_READ_ATTRIBUTES)?;
    match rename(&there, other, to, replace) {
        // For Windows a junction is a folder, and no file takes its place. So it goes first; a real folder stays, and that is the error then.
        Err(why) if why.kind() == io::ErrorKind::IsADirectory => {
            unlinkat(other, to, false)?;
            rename(&there, other, to, replace)
        }
        done => done,
    }
}

/// As [`renameat`], but a name that is taken is `AlreadyExists`.
pub fn renameat_noreplace(folder: &File, name: &One<'_>, other: &File, to: &New<'_>) -> io::Result<()> {
    rename(&open(folder, name, DELETE | FILE_READ_ATTRIBUTES)?, other, to, FILE_RENAME_POSIX_SEMANTICS)
}

/// Gives what is open the name `to` in the open folder `other`. The call of Win32 for this, `SetFileInformationByHandle`, takes no open folder.
fn rename(there: &File, other: &File, to: &New<'_>, flags: u32) -> io::Result<()> {
    let wide: Vec<u16> = to.encode_wide().collect();
    // numbers of 8 bytes, because the struct begins at such a place; the name stands behind it
    let mut room = vec![0u64; (size_of::<FILE_RENAME_INFORMATION>() + wide.len() * 2).div_ceil(8)];
    let about = room.as_mut_ptr().cast::<FILE_RENAME_INFORMATION>();
    let mut done = IO_STATUS_BLOCK::default();
    // SAFETY: the room holds the struct and the whole name, both handles are open, and everything lives until the call returns.
    let status = unsafe {
        (*about).Anonymous.Flags = flags;
        (*about).RootDirectory = other.as_raw_handle();
        (*about).FileNameLength = (wide.len() * 2) as u32;
        ptr::copy_nonoverlapping(wide.as_ptr(), (&raw mut (*about).FileName).cast::<u16>(), wide.len());
        NtSetInformationFile(there.as_raw_handle(), &raw mut done, about.cast(), (room.len() * 8) as u32, FileRenameInformationEx)
    };
    match status {
        0.. => Ok(()),
        // the disk of a USB stick (FAT) does not know this way to rename
        STATUS_INVALID_PARAMETER | STATUS_INVALID_INFO_CLASS | STATUS_INVALID_DEVICE_REQUEST | STATUS_NOT_SUPPORTED => Err(io::ErrorKind::Unsupported.into()),
        status => Err(error(status)),
    }
}

/// A link of a job does not come back on Windows: making one needs a right that a usual user does not have.
pub fn symlinkat(_text: &OsStr, _folder: &File, _name: &New<'_>) -> io::Result<()> {
    Err(io::ErrorKind::Unsupported.into())
}

/// Removes what stands at a name: a link itself, a folder when it is empty.
pub fn unlinkat(folder: &File, name: &One<'_>, is_folder: bool) -> io::Result<()> {
    let there = open(folder, name, DELETE | FILE_READ_ATTRIBUTES)?;
    match (fstat(&there)?.kind == Kind::Dir, is_folder) {
        (true, false) => return Err(io::ErrorKind::IsADirectory.into()),
        (false, true) => return Err(io::ErrorKind::NotADirectory.into()),
        (true, true) | (false, false) => {}
    }
    let gone = FILE_DISPOSITION_INFO_EX { Flags: FILE_DISPOSITION_FLAG_DELETE | FILE_DISPOSITION_FLAG_POSIX_SEMANTICS | FILE_DISPOSITION_FLAG_IGNORE_READONLY_ATTRIBUTE };
    // SAFETY: the handle has the right to delete, and the struct is the one of its class.
    let done = unsafe { SetFileInformationByHandle(there.as_raw_handle(), FileDispositionInfoEx, (&raw const gone).cast(), size_of::<FILE_DISPOSITION_INFO_EX>() as u32) };
    if done == 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(())
    }
}

/// The names of a folder, one after the other.
///
/// The first call reads all of them. The folders of websites, which can have a million names, are on servers with Unix.
#[derive(Debug)]
pub struct List(std::vec::IntoIter<OsString>);

impl List {
    pub fn over(folder: File) -> io::Result<List> {
        names(&folder).map(|names| List(names.into_iter()))
    }
}

impl Iterator for List {
    type Item = io::Result<OsString>;

    fn next(&mut self) -> Option<io::Result<OsString>> {
        self.0.next().map(Ok)
    }
}

/// What a folder needs to be emptied is a matter of its access list, and the list of the folder above holds for it.
pub fn chmod(_folder: &File, _mode: u32) -> io::Result<()> {
    Ok(())
}

/// Nobody but the owner of a folder can open it to him again, and this file changes no access list.
pub fn chmod_itself(_folder: &File, _name: &One<'_>, _mode: u32) -> io::Result<()> {
    Err(io::ErrorKind::PermissionDenied.into())
}

fn names(folder: &File) -> io::Result<Vec<OsString>> {
    const HEAD: usize = std::mem::offset_of!(FILE_FULL_DIR_INFO, FileName);
    // numbers of 8 bytes: the entries begin at such places
    let mut room = vec![0u64; 8192];
    let (mut names, mut class) = (Vec::new(), FileFullDirectoryRestartInfo);
    loop {
        // SAFETY: the folder is open, and the room is as large as it is said to be.
        if unsafe { GetFileInformationByHandleEx(folder.as_raw_handle(), class, room.as_mut_ptr().cast(), (room.len() * 8) as u32) } == 0 {
            let why = io::Error::last_os_error();
            return if why.raw_os_error() == Some(ERROR_NO_MORE_FILES.cast_signed()) { Ok(names) } else { Err(why) };
        }
        class = FileFullDirectoryInfo;
        // SAFETY: the numbers are plain bytes as well.
        let bytes: &[u8] = unsafe { std::slice::from_raw_parts(room.as_ptr().cast(), room.len() * 8) };
        let number = |at: usize| bytes.get(at..at + 4).map(|four| u32::from_ne_bytes([four[0], four[1], four[2], four[3]]) as usize).ok_or(io::ErrorKind::InvalidData);
        let mut at = 0;
        loop {
            let length = number(at + std::mem::offset_of!(FILE_FULL_DIR_INFO, FileNameLength))?;
            let name = bytes.get(at + HEAD..at + HEAD + length).ok_or(io::ErrorKind::InvalidData)?;
            let name = OsString::from_wide(&name.chunks_exact(2).map(|two| u16::from_ne_bytes([two[0], two[1]])).collect::<Vec<u16>>());
            if name != "." && name != ".." {
                names.push(name);
            }
            match number(at)? {
                0 => break,
                next => at += next,
            }
        }
    }
}

/// The text of the link or junction `name`. Another kind of entry is `InvalidInput`, as on Unix.
pub fn readlinkat(folder: &File, name: &One<'_>) -> io::Result<OsString> {
    let link = open(folder, name, FILE_READ_ATTRIBUTES)?;
    let (mut room, mut length) = (vec![0u16; 8192], 0);
    // SAFETY: the handle is open, and the room is as large as it is said to be.
    if unsafe { DeviceIoControl(link.as_raw_handle(), FSCTL_GET_REPARSE_POINT, ptr::null(), 0, room.as_mut_ptr().cast(), (room.len() * 2) as u32, &raw mut length, ptr::null_mut()) } == 0 {
        return Err(io::Error::last_os_error());
    }
    // the kind and a length take 4 numbers of 16 bits, then come the places and lengths of the two names; a symbolic link has 2 numbers of flags more
    let names = match u32::from(room[0]) | u32::from(room[1]) << 16 {
        SYMLINK => 10,
        JUNCTION => 8,
        _ => return Err(io::ErrorKind::InvalidInput.into()),
    };
    let part = |place: usize| room.get(names + usize::from(room[place]) / 2..names + (usize::from(room[place]) + usize::from(room[place + 1])) / 2).ok_or(io::ErrorKind::InvalidData);
    let shown = match part(6)? {
        [] => part(4)?,
        shown => shown,
    };
    Ok(OsString::from_wide(shown))
}

#[cfg(test)]
#[path = "sys_windows_test.rs"]
mod sys_windows_test;
