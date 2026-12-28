//! The open folders of `step_read` on Windows: everything goes from the handle of a folder to a name in it. A junction or a link is opened itself and never
//! gone through, so no name that a job puts into the way leads out of its folder.

use std::{
    ffi::{OsStr, OsString},
    fs, io,
    os::windows::{
        ffi::{OsStrExt, OsStringExt},
        fs::{MetadataExt, OpenOptionsExt},
        io::{AsRawHandle, FromRawHandle},
    },
    path::{Path, PathBuf},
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
            FileDispositionInfoEx, FileFullDirectoryInfo, FileFullDirectoryRestartInfo, GetFileInformationByHandleEx, SetFileInformationByHandle, DELETE, FILE_ATTRIBUTE_REPARSE_POINT, FILE_DISPOSITION_FLAG_DELETE,
            FILE_DISPOSITION_FLAG_IGNORE_READONLY_ATTRIBUTE, FILE_DISPOSITION_FLAG_POSIX_SEMANTICS, FILE_DISPOSITION_INFO_EX, FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT, FILE_FULL_DIR_INFO,
            FILE_GENERIC_READ, FILE_READ_ATTRIBUTES, FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE, SYNCHRONIZE,
        },
        System::{
            Ioctl::FSCTL_GET_REPARSE_POINT,
            IO::{DeviceIoControl, IO_STATUS_BLOCK},
        },
    },
};

/// What an open handle is.
pub enum Is {
    Folder,
    File,
    Link,
    /// Something else that the file system keeps under a name: it is not read.
    Other,
}

const OF_ALL: u32 = FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE;

pub fn is(meta: &fs::Metadata) -> Is {
    let kind = meta.file_type();
    if kind.is_symlink() {
        Is::Link
    } else if meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
        // a socket, a file that is kept somewhere else
        Is::Other
    } else if meta.is_dir() {
        Is::Folder
    } else {
        Is::File
    }
}

/// Opens the folder where a way begins; `itself`: a link in its place is opened, and not what it names.
pub fn root(path: &Path, itself: bool) -> io::Result<fs::File> {
    let more = if itself { FILE_FLAG_OPEN_REPARSE_POINT } else { 0 };
    fs::OpenOptions::new().read(true).share_mode(OF_ALL).custom_flags(FILE_FLAG_BACKUP_SEMANTICS | more).open(path)
}

fn open(folder: &fs::File, name: &OsStr, rights: u32) -> io::Result<fs::File> {
    let mut wide: Vec<u16> = name.encode_wide().collect();
    // a backslash goes further down, and a colon to another stream of the file
    if wide.is_empty() || wide.iter().any(|unit| [0, u16::from(b'\\'), u16::from(b'/'), u16::from(b':')].contains(unit)) {
        return Err(io::ErrorKind::InvalidFilename.into());
    }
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
    Ok(unsafe { fs::File::from_raw_handle(handle) })
}

/// Opens what stands at a name in a folder, a link itself; `None`: the name is free.
pub fn look(folder: &fs::File, name: &OsStr) -> io::Result<Option<fs::File>> {
    match open(folder, name, FILE_GENERIC_READ) {
        Ok(file) => Ok(Some(file)),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
    }
}

/// The names in an open folder.
pub fn names(folder: &fs::File) -> io::Result<Vec<OsString>> {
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

/// Removes what stands at a name: a link itself, a folder when it is empty.
pub fn unlink(folder: &fs::File, name: &OsStr) -> io::Result<()> {
    let there = open(folder, name, DELETE | FILE_READ_ATTRIBUTES)?;
    let gone = FILE_DISPOSITION_INFO_EX { Flags: FILE_DISPOSITION_FLAG_DELETE | FILE_DISPOSITION_FLAG_POSIX_SEMANTICS | FILE_DISPOSITION_FLAG_IGNORE_READONLY_ATTRIBUTE };
    // SAFETY: the handle has the right to delete, and the struct is the one of its class.
    let done = unsafe { SetFileInformationByHandle(there.as_raw_handle(), FileDispositionInfoEx, (&raw const gone).cast(), size_of::<FILE_DISPOSITION_INFO_EX>() as u32) };
    if done == 0 { Err(io::Error::last_os_error()) } else { Ok(()) }
}

/// What an open link or junction names, for a message or a copy of the link.
pub fn leads(link: &fs::File) -> io::Result<PathBuf> {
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
    Ok(PathBuf::from(OsString::from_wide(shown)))
}
