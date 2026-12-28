//! The same on Windows, where a file is known by its handle.

#![allow(unsafe_code)]

use std::{
    fs::{DirBuilder, File, OpenOptions},
    io,
    os::windows::{ffi::OsStrExt, fs::OpenOptionsExt as _, io::AsRawHandle},
    path::Path,
    ptr,
};

use windows_sys::Win32::{
    Foundation::LocalFree,
    Security::{
        Authorization::{ConvertSidToStringSidW, GetNamedSecurityInfoW, SE_FILE_OBJECT},
        EqualSid, GetAce, ACCESS_ALLOWED_ACE, ACE_HEADER, ACL, DACL_SECURITY_INFORMATION, OWNER_SECURITY_INFORMATION, PSECURITY_DESCRIPTOR, PSID,
    },
    Storage::FileSystem::{GetDiskFreeSpaceExW, GetFileInformationByHandle, BY_HANDLE_FILE_INFORMATION, FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT},
};

use super::Identity;

/// The mode of a new folder, which Windows does not have (see [`super::super`]).
pub trait DirBuilderExt {
    fn mode(&mut self, mode: u32) -> &mut Self;
}

impl DirBuilderExt for DirBuilder {
    fn mode(&mut self, _mode: u32) -> &mut DirBuilder {
        self
    }
}

/// The mode of a new file, which Windows does not have (see [`super::super`]).
pub trait OpenOptionsExt {
    fn mode(&mut self, mode: u32) -> &mut Self;
}

impl OpenOptionsExt for OpenOptions {
    fn mode(&mut self, _mode: u32) -> &mut OpenOptions {
        self
    }
}

fn wide(path: &Path) -> Vec<u16> {
    path.as_os_str().encode_wide().chain([0]).collect()
}

/// # Errors
///
/// The one of the system.
pub fn identity_of(file: &File) -> io::Result<Identity> {
    let mut about = BY_HANDLE_FILE_INFORMATION::default();
    // SAFETY: the handle is open while `file` lives, and the pointer is to a local value.
    if unsafe { GetFileInformationByHandle(file.as_raw_handle(), &raw mut about) } == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok((u64::from(about.dwVolumeSerialNumber), u64::from(about.nFileIndexHigh) << 32 | u64::from(about.nFileIndexLow)))
}

/// # Errors
///
/// The one of the system.
pub fn identity(path: &Path) -> io::Result<Identity> {
    // No right to its content is asked for, and a link is opened itself.
    identity_of(&OpenOptions::new().access_mode(0).custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT).open(path)?)
}

#[must_use]
pub fn free(folder: &Path) -> Option<u64> {
    let (name, mut free) = (wide(folder), 0u64);
    // SAFETY: the name ends with a zero, and the pointer is to a local value; null stands for what is not wanted.
    (unsafe { GetDiskFreeSpaceExW(name.as_ptr(), &raw mut free, ptr::null_mut(), ptr::null_mut()) } != 0).then_some(free)
}

/// Memory that a call of Windows gave out.
struct Local(*mut core::ffi::c_void);

impl Drop for Local {
    fn drop(&mut self) {
        // SAFETY: Windows gave it out, and nothing else gives it back; null is taken too.
        unsafe { LocalFree(self.0) };
    }
}

/// `S-1-5-...`
fn text_of(sid: PSID) -> io::Result<String> {
    let mut text = ptr::null_mut();
    // SAFETY: the number is a whole one of a list that lives, and the pointer is to a local value.
    if unsafe { ConvertSidToStringSidW(sid, &raw mut text) } == 0 {
        return Err(io::Error::last_os_error());
    }
    let _text = Local(text.cast());
    // SAFETY: the text ends with a zero and lives until `_text` goes.
    let length = (0..).take_while(|at| unsafe { *text.add(*at) } != 0).count();
    // SAFETY: as above.
    Ok(String::from_utf16_lossy(unsafe { std::slice::from_raw_parts(text, length) }))
}

/// The system, the administrators, and what stands for the owner of a file.
static ALWAYS: [&str; 4] = ["S-1-5-18", "S-1-5-32-544", "S-1-3-0", "S-1-3-4"];
const ALLOWED: u8 = 0;
/// The kinds that refuse or only write down: they open nothing.
const OPENS_NOTHING: [u8; 2] = [1, 2];

/// Whether nobody but the owner of `folder`, the system and the administrators has a right to it: `Err` names the first one who has.
///
/// # Errors
///
/// A sentence with the number of the account, or with the error of the system.
pub fn closed_to_others(folder: &Path) -> Result<(), String> {
    let name = wide(folder);
    let (mut owner, mut list, mut about): (PSID, *mut ACL, PSECURITY_DESCRIPTOR) = (ptr::null_mut(), ptr::null_mut(), ptr::null_mut());
    // SAFETY: the name ends with a zero, and the pointers are to local values; `owner` and `list` point into `about`.
    let code = unsafe { GetNamedSecurityInfoW(name.as_ptr(), SE_FILE_OBJECT, OWNER_SECURITY_INFORMATION | DACL_SECURITY_INFORMATION, &raw mut owner, ptr::null_mut(), &raw mut list, ptr::null_mut(), &raw mut about) };
    let say = |error: &io::Error| format!("{}: its rights cannot be read: {error}", folder.display());
    if code != 0 {
        return Err(say(&io::Error::from_raw_os_error(code.cast_signed())));
    }
    let _about = Local(about);
    if list.is_null() || owner.is_null() {
        return Err(format!("{} is open to everybody", folder.display()));
    }
    // SAFETY: the list lives until `_about` goes.
    let count = unsafe { (*list).AceCount };
    for at in 0..u32::from(count) {
        let mut entry = ptr::null_mut();
        // SAFETY: `at` is below the number of entries, and the pointer is to a local value.
        if unsafe { GetAce(list, at, &raw mut entry) } == 0 {
            return Err(say(&io::Error::last_os_error()));
        }
        // SAFETY: every entry begins with this header.
        let kind = unsafe { (*entry.cast::<ACE_HEADER>()).AceType };
        if OPENS_NOTHING.contains(&kind) {
            continue;
        }
        if kind != ALLOWED {
            return Err(format!("{} has a right of a kind that this program does not know ({kind})", folder.display()));
        }
        // SAFETY: an entry of this kind has this layout, and its account begins at `SidStart`.
        let who: PSID = unsafe { &raw mut (*entry.cast::<ACCESS_ALLOWED_ACE>()).SidStart }.cast();
        let text = text_of(who).map_err(|error| say(&error))?;
        // SAFETY: both are whole numbers of `about`.
        if !ALWAYS.contains(&text.as_str()) && unsafe { EqualSid(who, owner) } == 0 {
            return Err(format!("{} is open to another account ({text})", folder.display()));
        }
    }
    Ok(())
}

#[cfg(test)]
#[path = "fs_windows_test.rs"]
mod tests;
