//! The name of the program that started this one, as Windows tells it.

#![allow(unsafe_code)]

use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};

use windows_sys::Win32::{
    Foundation::INVALID_HANDLE_VALUE,
    System::Diagnostics::ToolHelp::{CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W, TH32CS_SNAPPROCESS},
};

/// The number and the name of the program above `own`; `None` when it has ended.
pub fn parent(own: u32) -> Option<(u32, String)> {
    // SAFETY: the call takes numbers.
    let handle = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) };
    if handle == INVALID_HANDLE_VALUE {
        return None;
    }
    // SAFETY: the call above made it, and nothing else closes it.
    let list = unsafe { OwnedHandle::from_raw_handle(handle) };
    let mut one = PROCESSENTRY32W { dwSize: u32::try_from(size_of::<PROCESSENTRY32W>()).ok()?, ..Default::default() };
    let mut all: Vec<(u32, u32, String)> = Vec::new();
    // SAFETY: the struct says its own size and lives until each call returns.
    let mut more = unsafe { Process32FirstW(list.as_raw_handle(), &raw mut one) };
    while more != 0 {
        let name = one.szExeFile.iter().position(|letter| *letter == 0).map_or(one.szExeFile.as_slice(), |end| &one.szExeFile[..end]);
        all.push((one.th32ProcessID, one.th32ParentProcessID, String::from_utf16_lossy(name)));
        // SAFETY: as above.
        more = unsafe { Process32NextW(list.as_raw_handle(), &raw mut one) };
    }
    let parent = all.iter().find(|(number, ..)| *number == own)?.1;
    all.into_iter().find(|(number, ..)| *number == parent).map(|(number, _, name)| (number, name))
}
