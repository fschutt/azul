//! macOS: the numbers of a process and of the ones it started, read from libproc. A spawn of `ps` costs 8 ms
//! and more on a hosted Mac, a libproc call answers in microseconds. The sums over the processes of a step are
//! in `metrics_proc.rs`; here are only the calls into the system.

use std::{
    collections::BTreeSet,
    ffi::CString,
    mem::{size_of, MaybeUninit},
    os::unix::ffi::OsStrExt,
    path::Path,
};

use libc::{c_int, c_void, proc_listchildpids, proc_pidinfo, proc_taskinfo, PROC_PIDTASKINFO};

use crate::metrics_proc::{Use, MOST_PROCESSES};

extern "C" {
    /// `mach_timebase_info` writes `numer` and `denom`, two `u32`.
    fn mach_timebase_info(info: *mut [u32; 2]) -> c_int;
}

/// The most children of one process that are listed in one call.
pub const MOST_CHILDREN: usize = 1024;

/// What libproc says of one process.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Task {
    pub rss_kb: u64,
    pub user_ms: u64,
    pub system_ms: u64,
    pub faults: u64,
    pub pageins: u64,
    pub threads: u32,
    pub running: u32,
}

/// The unit of the times of libproc: nanoseconds are `ticks * numer / denom` (125 and 3 on Apple silicon).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Clock {
    numer: u64,
    denom: u64,
}

impl Clock {
    /// Ticks are nanoseconds.
    pub const SAME: Clock = Clock { numer: 1, denom: 1 };

    pub fn read() -> Clock {
        let mut info = [0u32; 2];
        // SAFETY: the call writes two u32 into the array it is given.
        let ok = unsafe { mach_timebase_info(&mut info) } == 0;
        if ok && info[0] > 0 && info[1] > 0 {
            Clock { numer: u64::from(info[0]), denom: u64::from(info[1]) }
        } else {
            Clock::SAME
        }
    }

    pub fn ms(&self, ticks: u64) -> u64 {
        u64::try_from(u128::from(ticks) * u128::from(self.numer) / u128::from(self.denom.max(1)) / 1_000_000).unwrap_or(u64::MAX)
    }
}

/// The task info of one process, or `None` when it is gone or belongs to someone else.
pub fn task(pid: u32, clock: &Clock) -> Option<Task> {
    let pid = c_int::try_from(pid).ok()?;
    let size = c_int::try_from(size_of::<proc_taskinfo>()).ok()?;
    let mut info = MaybeUninit::<proc_taskinfo>::zeroed();
    // SAFETY: the buffer is as big as `size` says, libproc writes at most that many bytes into it.
    let got = unsafe { proc_pidinfo(pid, PROC_PIDTASKINFO, 0, info.as_mut_ptr().cast::<c_void>(), size) };
    if got < size {
        return None;
    }
    // SAFETY: libproc wrote the whole struct, and a zeroed one is a valid value of it anyway.
    let info = unsafe { info.assume_init() };
    let count = |n: i32| u64::try_from(n).unwrap_or(0);
    Some(Task {
        rss_kb: info.pti_resident_size / 1024,
        user_ms: clock.ms(info.pti_total_user),
        system_ms: clock.ms(info.pti_total_system),
        faults: count(info.pti_faults),
        pageins: count(info.pti_pageins),
        threads: u32::try_from(info.pti_threadnum).unwrap_or(0),
        running: u32::try_from(info.pti_numrunning).unwrap_or(0),
    })
}

/// The processes that `pid` started and that are alive, at most `MOST_CHILDREN`.
pub fn children(pid: u32) -> Vec<u32> {
    let Ok(parent) = c_int::try_from(pid) else { return Vec::new() };
    let mut pids: Vec<c_int> = vec![0; MOST_CHILDREN];
    let Ok(bytes) = c_int::try_from(pids.len() * size_of::<c_int>()) else { return Vec::new() };
    // SAFETY: the buffer holds `bytes` bytes, libproc writes at most that many into it.
    let got = unsafe { proc_listchildpids(parent, pids.as_mut_ptr().cast::<c_void>(), bytes) };
    if got <= 0 {
        return Vec::new();
    }
    // the buffer was zero, and the call may tell the bytes or the count: the numbers above zero are the pids
    pids.iter().take_while(|p| **p > 0).filter_map(|p| u32::try_from(*p).ok()).collect()
}

/// The process and everything it started, at most `MOST_PROCESSES`.
pub fn tree(root: u32) -> Vec<u32> {
    let mut found = vec![root];
    let mut seen = BTreeSet::from([root]);
    let mut at = 0;
    while at < found.len() && found.len() < MOST_PROCESSES {
        let parent = found[at];
        at += 1;
        for child in children(parent) {
            if found.len() < MOST_PROCESSES && seen.insert(child) {
                found.push(child);
            }
        }
    }
    found
}

/// The blocks (in kilobytes) and the inodes of the file system that holds `folder`.
pub fn space(folder: &Path) -> Option<(Use, Use)> {
    let path = CString::new(folder.as_os_str().as_bytes()).ok()?;
    let mut st = MaybeUninit::<libc::statvfs>::zeroed();
    // SAFETY: the path ends with a zero byte, the call writes one statvfs into the buffer.
    let done = unsafe { libc::statvfs(path.as_ptr(), st.as_mut_ptr()) };
    if done != 0 {
        return None;
    }
    // SAFETY: the call wrote the struct.
    let st = unsafe { st.assume_init() };
    let unit = (st.f_frsize as u64).max(1);
    let kb = |blocks: u64| blocks.saturating_mul(unit) / 1024;
    let (blocks, free_blocks, avail) = (st.f_blocks as u64, st.f_bfree as u64, st.f_bavail as u64);
    let (files, free_files) = (st.f_files as u64, st.f_ffree as u64);
    let blocks_use = Use { total: kb(blocks), used: kb(blocks.saturating_sub(free_blocks)), free: kb(avail) };
    let inodes_use = Use { total: files, used: files.saturating_sub(free_files), free: free_files };
    Some((blocks_use, inodes_use))
}

#[cfg(test)]
#[path = "metrics_mac_test.rs"]
mod tests;
