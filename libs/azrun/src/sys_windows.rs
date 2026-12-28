//! What Windows says about a process: who started it.

#![allow(unsafe_code)]

use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};

use windows_sys::Win32::{
    Foundation::INVALID_HANDLE_VALUE,
    System::Diagnostics::ToolHelp::{CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W, TH32CS_SNAPPROCESS},
};

/// The process that started `number`, also of another user; `None` for a process that is gone. That one may have ended by now.
#[must_use]
pub fn parent(number: u32) -> Option<u32> {
    // SAFETY: the call takes numbers.
    let handle = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) };
    if handle == INVALID_HANDLE_VALUE {
        return None;
    }
    // SAFETY: the call above made it, and nothing else closes it.
    let all = unsafe { OwnedHandle::from_raw_handle(handle) };
    let mut one = PROCESSENTRY32W { dwSize: u32::try_from(size_of::<PROCESSENTRY32W>()).ok()?, ..Default::default() };
    // SAFETY: the struct says its own size and lives until each call returns.
    let mut more = unsafe { Process32FirstW(all.as_raw_handle(), &raw mut one) };
    while more != 0 {
        if one.th32ProcessID == number {
            return Some(one.th32ParentProcessID);
        }
        // SAFETY: as above.
        more = unsafe { Process32NextW(all.as_raw_handle(), &raw mut one) };
    }
    None
}
