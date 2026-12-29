//! The job object of Windows: a program and everything that it starts. Nobody in it can leave it.

use std::{
    io,
    os::windows::io::{AsHandle, AsRawHandle, BorrowedHandle, FromRawHandle, OwnedHandle},
    ptr,
};

use windows_sys::Win32::{
    Foundation::{HANDLE, INVALID_HANDLE_VALUE},
    System::JobObjects::{
        AssignProcessToJobObject, CreateJobObjectW, JobObjectExtendedLimitInformation, QueryInformationJobObject, SetInformationJobObject, TerminateJobObject,
        JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
    },
};

/// Its processes end when the last handle of it closes, also when that is because we crashed.
#[derive(Debug)]
pub struct Job(OwnedHandle);

const SIZE: u32 = size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32;

/// The error of the system for an answer that is 0.
fn done(answer: i32) -> io::Result<()> {
    if answer == 0 { Err(io::Error::last_os_error()) } else { Ok(()) }
}

/// Takes a handle that was just opened.
pub(crate) fn own(handle: HANDLE) -> io::Result<OwnedHandle> {
    if handle.is_null() || handle == INVALID_HANDLE_VALUE {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: the handle was just opened, and nobody else closes it.
    Ok(unsafe { OwnedHandle::from_raw_handle(handle) })
}

impl Job {
    /// An empty job.
    ///
    /// # Errors
    ///
    /// The one of the system.
    pub fn new() -> io::Result<Job> {
        // SAFETY: both pointers may be null: a job without a name and with the usual rights.
        let job = Job(own(unsafe { CreateJobObjectW(ptr::null(), ptr::null()) })?);
        let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
        limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        job.set_limits(&limits)?;
        Ok(job)
    }

    /// Puts a process into it. What the process starts from then on is in it too, so start the process suspended.
    ///
    /// # Errors
    ///
    /// The one of the system.
    pub fn take(&self, process: &impl AsRawHandle) -> io::Result<()> {
        // SAFETY: both handles are open.
        done(unsafe { AssignProcessToJobObject(self.0.as_raw_handle(), process.as_raw_handle()) })
    }

    /// Ends everybody in it now, with this exit code.
    ///
    /// # Errors
    ///
    /// The one of the system.
    pub fn end(&self, code: u32) -> io::Result<()> {
        // SAFETY: the handle is open.
        done(unsafe { TerminateJobObject(self.0.as_raw_handle(), code) })
    }

    /// What it is held to, and the most memory that it had.
    ///
    /// # Errors
    ///
    /// The one of the system.
    pub fn limits(&self) -> io::Result<JOBOBJECT_EXTENDED_LIMIT_INFORMATION> {
        let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
        // SAFETY: the struct is the one of its class, with its own size, and lives until the call returns.
        done(unsafe { QueryInformationJobObject(self.0.as_raw_handle(), JobObjectExtendedLimitInformation, (&raw mut limits).cast(), SIZE, ptr::null_mut()) })?;
        Ok(limits)
    }

    /// Holds it to these limits. Change what [`Job::limits`] gave: without `JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE` its processes live on after us.
    ///
    /// # Errors
    ///
    /// The one of the system.
    pub fn set_limits(&self, limits: &JOBOBJECT_EXTENDED_LIMIT_INFORMATION) -> io::Result<()> {
        // SAFETY: as in `limits`.
        done(unsafe { SetInformationJobObject(self.0.as_raw_handle(), JobObjectExtendedLimitInformation, ptr::from_ref(limits).cast(), SIZE) })
    }

    /// Its processes live on when its last handle closes.
    ///
    /// # Errors
    ///
    /// The one of the system.
    pub fn let_go(&self) -> io::Result<()> {
        let mut limits = self.limits()?;
        limits.BasicLimitInformation.LimitFlags &= !JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        self.set_limits(&limits)
    }

    /// A second handle. The job ends when both are closed.
    ///
    /// # Errors
    ///
    /// The one of the system.
    pub fn try_clone(&self) -> io::Result<Job> {
        self.0.try_clone().map(Job)
    }
}

impl AsHandle for Job {
    fn as_handle(&self) -> BorrowedHandle<'_> {
        self.0.as_handle()
    }
}
