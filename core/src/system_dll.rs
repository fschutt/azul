//! Loads a library of Windows from the folder of Windows.
//!
//! Asked for `dxgi.dll` by its bare name, Windows looks beside the program first and in its own folder second. A program that a person
//! starts from the Downloads folder would then run a `dxgi.dll` that a web page put there. [`load`] asks for the file with its folder, for
//! example `C:\Windows\System32\dxgi.dll`. This works on every version of Windows; the flag that says the same,
//! `LOAD_LIBRARY_SEARCH_SYSTEM32`, is unknown to a Windows 7 without updates.

#[cfg(any(windows, test))]
use alloc::vec::Vec;
use core::fmt;

/// Why a library of Windows is not there.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NotLoaded {
    /// The name has a folder in it, or is no `.dll`.
    NoSuchName,
    /// Windows did not say where its folder is. The number is the error of Windows.
    NoSystemFolder(u32),
    /// Windows has no such library, or could not load it. The number is the error of Windows: 126 says that the file is not there.
    Refused(u32),
}

impl fmt::Display for NotLoaded {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NoSuchName => f.write_str("it is not the name of a library of Windows"),
            Self::NoSystemFolder(error) => write!(f, "Windows did not name its system folder (error {error})"),
            Self::Refused(error) => write!(f, "this Windows could not load it from its system folder (error {error})"),
        }
    }
}

/// `folder` and `name` as one path in UTF-16 with a zero at its end. `None` when `name` is more than the name of a `.dll`, for example
/// `..\evil.dll` or `C:evil.dll`.
#[cfg(any(windows, test))]
fn path_in(folder: &[u16], name: &str) -> Option<Vec<u16>> {
    let stem = name.len().checked_sub(4).and_then(|end| name.get(..end))?;
    let is_dll = name.get(stem.len()..).is_some_and(|ending| ending.eq_ignore_ascii_case(".dll"));
    let is_plain = !stem.is_empty() && name.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'));
    if !is_dll || !is_plain {
        return None;
    }
    let mut path = folder.to_vec();
    if path.last() != Some(&u16::from(b'\\')) {
        path.push(u16::from(b'\\'));
    }
    path.extend(name.encode_utf16());
    path.push(0);
    Some(path)
}

/// Loads the library `name` of Windows, for example `dxgi.dll`, and gives its module handle (`HMODULE`).
///
/// # Errors
/// This Windows does not have it, or `name` is no name of a library.
#[cfg(windows)]
pub fn load(name: &str) -> Result<core::ptr::NonNull<core::ffi::c_void>, NotLoaded> {
    use core::{ffi::c_void, ptr::NonNull};

    extern "system" {
        fn GetSystemDirectoryW(buffer: *mut u16, size: u32) -> u32;
        fn LoadLibraryExW(path: *const u16, reserved: *mut c_void, flags: u32) -> *mut c_void;
        fn GetLastError() -> u32;
    }
    /// What the library itself needs is looked for in its own folder first, not beside the program.
    const LOAD_WITH_ALTERED_SEARCH_PATH: u32 = 0x8;

    let mut folder = [0_u16; 512];
    // SAFETY: the buffer and its size. The answer is the length, or the size that is needed when the buffer is too small.
    let length = unsafe { GetSystemDirectoryW(folder.as_mut_ptr(), 512) } as usize;
    let folder = folder
        .get(..length)
        .filter(|folder| !folder.is_empty())
        // SAFETY: takes no argument.
        .ok_or_else(|| NotLoaded::NoSystemFolder(unsafe { GetLastError() }))?;
    let path = path_in(folder, name).ok_or(NotLoaded::NoSuchName)?;
    // SAFETY: a path that ends with a zero, and a flag for a full path.
    let module = unsafe { LoadLibraryExW(path.as_ptr(), core::ptr::null_mut(), LOAD_WITH_ALTERED_SEARCH_PATH) };
    // SAFETY: takes no argument; it is asked right after the call that failed.
    NonNull::new(module).ok_or_else(|| NotLoaded::Refused(unsafe { GetLastError() }))
}

#[cfg(test)]
#[path = "system_dll_test.rs"]
mod system_dll_test;
