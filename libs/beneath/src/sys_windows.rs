//! The steps from an open folder to one name in it, on Windows. `root::sys` has the same functions for Unix, and [`crate::theirs`] calls both by
//! the same names.
//!
//! Everything goes from the handle of a folder. A junction or a link is opened itself and never gone through. What opens, lists and removes comes
//! from azci's `step_read_windows.rs`.
//!
//! Three calls are not written yet: [`make_dir`], [`create_new`], and [`renameat`] with [`renameat_noreplace`]. They answer `Unsupported`. They
//! must not go by a path instead: a path is what somebody else can change between two steps.

use std::{
    ffi::{OsStr, OsString},
    fs::{self, File},
    io,
    os::windows::{
        ffi::{OsStrExt, OsStringExt},
        fs::OpenOptionsExt,
        io::{AsRawHandle, FromRawHandle},
    },
    path::Path,
    ptr,
};

use windows_sys::{
    Wdk::{
        Foundation::OBJECT_ATTRIBUTES,
        Storage::FileSystem::{NtCreateFile, FILE_OPEN, FILE_OPEN_FOR_BACKUP_INTENT, FILE_OPEN_REPARSE_POINT, FILE_SYNCHRONOUS_IO_NONALERT},
    },
    Win32::{
        Foundation::{RtlNtStatusToDosError, ERROR_NO_MORE_FILES, UNICODE_STRING},
        Storage::FileSystem::{
            FileDispositionInfoEx, FileFullDirectoryInfo, FileFullDirectoryRestartInfo, GetFileInformationByHandleEx, SetFileInformationByHandle, DELETE,
            FILE_DISPOSITION_FLAG_DELETE, FILE_DISPOSITION_FLAG_IGNORE_READONLY_ATTRIBUTE, FILE_DISPOSITION_FLAG_POSIX_SEMANTICS, FILE_DISPOSITION_INFO_EX,
            FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT, FILE_FULL_DIR_INFO, FILE_GENERIC_READ, FILE_READ_ATTRIBUTES, FILE_SHARE_DELETE, FILE_SHARE_READ,
            FILE_SHARE_WRITE, SYNCHRONIZE,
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

fn not_written_yet<T>() -> io::Result<T> {
    Err(io::ErrorKind::Unsupported.into())
}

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

fn open(folder: &File, name: &One<'_>, rights: u32) -> io::Result<File> {
    let mut wide: Vec<u16> = name.encode_wide().collect();
    let length = u16::try_from(wide.len() * 2).map_err(|_| io::Error::from(io::ErrorKind::InvalidFilename))?;
    let called = UNICODE_STRING { Length: length, MaximumLength: length, Buffer: wide.as_mut_ptr() };
    let about = OBJECT_ATTRIBUTES { Length: size_of::<OBJECT_ATTRIBUTES>() as u32, RootDirectory: folder.as_raw_handle(), ObjectName: &raw const called, ..Default::default() };
    let (mut handle, mut done) = (ptr::null_mut(), IO_STATUS_BLOCK::default());
    let how = FILE_OPEN_REPARSE_POINT | FILE_OPEN_FOR_BACKUP_INTENT | FILE_SYNCHRONOUS_IO_NONALERT;
    // SAFETY: the folder is open, the name and the structs live until the call returns, and the call only opens what is there.
    let status = unsafe { NtCreateFile(&raw mut handle, rights | SYNCHRONIZE, &raw const about, &raw mut done, ptr::null(), 0, OF_ALL, FILE_OPEN, how, ptr::null(), 0) };
    if status < 0 {
        // SAFETY: the call takes a number.
        return Err(io::Error::from_raw_os_error(unsafe { RtlNtStatusToDosError(status) }.cast_signed()));
    }
    // SAFETY: the call gave out the handle, and only this file owns it.
    Ok(unsafe { File::from_raw_handle(handle) })
}

/// The same folder with a place of its own for a listing.
///
/// Not finished: a copy of the handle shares that place, so two listings of one folder at the same time take names from each other.
pub fn open_again(folder: &File) -> io::Result<File> {
    folder.try_clone()
}

/// Opens the folder `name`; a link, a junction or a file is an error.
pub fn openat_dir(folder: &File, name: &One<'_>) -> io::Result<File> {
    a_folder(open(folder, name, FILE_GENERIC_READ)?)
}

/// Opens `name` for reading, whatever it is, itself.
pub fn open_read(folder: &File, name: &One<'_>) -> io::Result<File> {
    open(folder, name, FILE_GENERIC_READ)
}

/// An open of Windows does not wait for a writer, so there is nothing to take back.
pub fn clear_nonblock(_file: &File) -> io::Result<()> {
    Ok(())
}

/// What an open file is.
///
/// A file that Windows compressed, or that a cloud service holds, is [`Kind::Other`], so it is refused. This file opens every entry itself and not
/// what its filter makes of it. Whether a read then gives the text or the compressed bytes has not been tried.
pub fn fstat(file: &File) -> io::Result<Stat> {
    let info = win::info(file)?;
    let mut stat = info.stat();
    if stat.kind == Kind::File && info.attributes & win::ATTR_REPARSE_POINT != 0 {
        stat.kind = Kind::Other;
    }
    Ok(stat)
}

/// What `name` is. A link is a link, whatever it leads to.
pub fn fstatat(folder: &File, name: &One<'_>) -> io::Result<Stat> {
    fstat(&open(folder, name, FILE_READ_ATTRIBUTES)?)
}

/// Makes the folder `name`, which is not there yet, and gives it back open. A name that is taken is `AlreadyExists`.
pub fn make_dir(_folder: &File, _name: &New<'_>, _mode: u32) -> io::Result<File> {
    not_written_yet()
}

/// Makes the file `name`, which is not there yet, and gives it back open for writing. A name that is taken is `AlreadyExists`.
pub fn create_new(_folder: &File, _name: &New<'_>, _mode: u32) -> io::Result<File> {
    not_written_yet()
}

/// Gives the entry `name` the name `to` in the open folder `other`; a file or a link of that name is replaced.
pub fn renameat(_folder: &File, _name: &One<'_>, _other: &File, _to: &New<'_>) -> io::Result<()> {
    not_written_yet()
}

/// As [`renameat`], but a name that is taken is `AlreadyExists`.
pub fn renameat_noreplace(_folder: &File, _name: &One<'_>, _other: &File, _to: &New<'_>) -> io::Result<()> {
    not_written_yet()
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
/// The first call reads all of them: a handle has one place in its folder, and [`open_again`] gives no second one yet.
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

/// The text of the link or junction `name`.
pub fn readlinkat(folder: &File, name: &One<'_>) -> io::Result<OsString> {
    let link = open(folder, name, FILE_READ_ATTRIBUTES)?;
    let (mut room, mut length) = (vec![0u16; 8192], 0);
    // SAFETY: the handle is open, and the room is as large as it is said to be.
    if unsafe { DeviceIoControl(link.as_raw_handle(), FSCTL_GET_REPARSE_POINT, ptr::null(), 0, room.as_mut_ptr().cast(), (room.len() * 2) as u32, &raw mut length, ptr::null_mut()) } == 0 {
        return Err(io::Error::last_os_error());
    }
    // the kind and a length take 4 numbers of 16 bits, then come the places and lengths of the two names; a symbolic link has 2 numbers of flags more
    const SYMLINK: u32 = 0xA000_000C;
    let names = if u32::from(room[0]) | u32::from(room[1]) << 16 == SYMLINK { 10 } else { 8 };
    let part = |place: usize| room.get(names + usize::from(room[place]) / 2..names + (usize::from(room[place]) + usize::from(room[place + 1])) / 2).ok_or(io::ErrorKind::InvalidData);
    let shown = match part(6)? {
        [] => part(4)?,
        shown => shown,
    };
    Ok(OsString::from_wide(shown))
}
