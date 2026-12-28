//! What Windows says about a process and about the memory of the machine.

#![allow(unsafe_code)]

use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};

use windows_sys::Win32::{
    Foundation::INVALID_HANDLE_VALUE,
    System::{
        Diagnostics::ToolHelp::{CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W, TH32CS_SNAPPROCESS},
        ProcessStatus::{K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS, PROCESS_MEMORY_COUNTERS_EX},
        SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX},
        Threading::{OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION},
    },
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

/// The bytes that a process holds; `None` for one that is gone or of another user.
#[must_use]
pub fn holds(number: u32) -> Option<u64> {
    // SAFETY: the call takes numbers.
    let handle = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, number) };
    if handle.is_null() {
        return None;
    }
    // SAFETY: the call above made it, and nothing else closes it.
    let process = unsafe { OwnedHandle::from_raw_handle(handle) };
    let mut about = PROCESS_MEMORY_COUNTERS_EX { cb: u32::try_from(size_of::<PROCESS_MEMORY_COUNTERS_EX>()).ok()?, ..Default::default() };
    // SAFETY: the handle is open, and the struct says its own size and begins as the one that the call names.
    let done = unsafe { K32GetProcessMemoryInfo(process.as_raw_handle(), (&raw mut about).cast::<PROCESS_MEMORY_COUNTERS>(), about.cb) };
    (done != 0).then_some(about.PrivateUsage as u64)
}

/// The memory of the machine in MiB.
#[derive(Clone, Copy, Debug)]
pub struct Memory {
    pub all: u64,
    pub free: u64,
    /// What Windows can still promise to programs, with its page file.
    pub free_with_swap: u64,
}

#[must_use]
pub fn memory_mib() -> Option<Memory> {
    let mut about = MEMORYSTATUSEX { dwLength: u32::try_from(size_of::<MEMORYSTATUSEX>()).ok()?, ..Default::default() };
    // SAFETY: the struct says its own size and lives until the call returns.
    let done = unsafe { GlobalMemoryStatusEx(&raw mut about) };
    (done != 0).then(|| Memory { all: about.ullTotalPhys >> 20, free: about.ullAvailPhys >> 20, free_with_swap: about.ullAvailPageFile >> 20 })
}
