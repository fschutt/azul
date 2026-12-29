//! Starts a program inside of a job object.

use std::{
    io,
    os::windows::{io::AsRawHandle, process::CommandExt},
    process::{Child, Command},
};

use windows_sys::Win32::{
    Foundation::{ERROR_BAD_EXE_FORMAT, ERROR_EXE_MACHINE_TYPE_MISMATCH},
    System::{
        Diagnostics::ToolHelp::{CreateToolhelp32Snapshot, Thread32First, Thread32Next, TH32CS_SNAPTHREAD, THREADENTRY32},
        Threading::{OpenThread, ResumeThread, CREATE_NO_WINDOW, CREATE_SUSPENDED, THREAD_SUSPEND_RESUME},
    },
};

use crate::job::{own, Job};

/// How long a program may live. A job ends with its last handle, so on Windows it ends with us in every case.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Life {
    OfThisThread,
    OfTheValue,
    /// It uses our console.
    InOurSession,
}

/// The job that holds a program and all that it starts; none for a program that lives on without us.
pub struct Tree {
    job: Option<Job>,
}

/// Lets a process run that was started suspended. The standard library does not hand out its thread, so it is looked up by the number of the process.
fn resume(process: u32) -> io::Result<()> {
    // SAFETY: a list of all threads; the call takes numbers only.
    let list = own(unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPTHREAD, 0) })?;
    // SAFETY: the struct holds numbers only, all zero is a value of it.
    let mut entry: THREADENTRY32 = unsafe { std::mem::zeroed() };
    entry.dwSize = size_of::<THREADENTRY32>() as u32;
    let mut resumed = 0;
    // SAFETY: `entry` has its size set and lives until the calls return.
    let mut more = unsafe { Thread32First(list.as_raw_handle(), &raw mut entry) } != 0;
    while more {
        if entry.th32OwnerProcessID == process {
            // SAFETY: the call takes numbers only.
            let thread = own(unsafe { OpenThread(THREAD_SUSPEND_RESUME, 0, entry.th32ThreadID) })?;
            // SAFETY: the handle is open.
            if unsafe { ResumeThread(thread.as_raw_handle()) } == u32::MAX {
                return Err(io::Error::last_os_error());
            }
            resumed += 1;
        }
        // SAFETY: as above.
        more = unsafe { Thread32Next(list.as_raw_handle(), &raw mut entry) } != 0;
    }
    if resumed == 0 { Err(io::ErrorKind::NotFound.into()) } else { Ok(()) }
}

/// It starts suspended and runs when it is in the job, so it cannot start a child before that.
pub fn start(command: &mut Command, life: Life) -> io::Result<(Child, Tree)> {
    let job = Job::new()?;
    let window = if life == Life::InOurSession { 0 } else { CREATE_NO_WINDOW };
    let mut child = command.creation_flags(CREATE_SUSPENDED | window).spawn()?;
    if let Err(error) = job.take(&child).and_then(|()| resume(child.id())) {
        let _ = child.kill();
        let _ = child.wait();
        return Err(error);
    }
    Ok((child, Tree { job: Some(job) }))
}

/// Outside of a job, so that it lives on when we end.
pub fn start_alone(command: &mut Command) -> io::Result<(Child, Tree)> {
    Ok((command.creation_flags(CREATE_NO_WINDOW).spawn()?, Tree { job: None }))
}

pub fn has_ended(child: &mut Child) -> io::Result<bool> {
    // the handle in `child` keeps the number taken
    Ok(child.try_wait()?.is_some())
}

pub fn is_for_another_machine(error: &io::Error) -> bool {
    error.raw_os_error().and_then(|code| u32::try_from(code).ok()).is_some_and(|code| [ERROR_BAD_EXE_FORMAT, ERROR_EXE_MACHINE_TYPE_MISMATCH].contains(&code))
}

impl Tree {
    /// `false`: Windows has no SIGTERM, so the caller ends the program by force.
    pub fn ask(&self, _child: &Child) -> bool {
        false
    }

    /// The programs that it started live on after the last handle of the job is closed.
    pub fn let_go(&self) {
        if let Some(job) = &self.job {
            // when the system refuses this, they end with the job
            drop(job.let_go());
        }
    }

    pub fn end(&self, child: &mut Child) {
        match &self.job {
            // a job that nobody is in any more has nobody to end
            Some(job) => drop(job.end(1)),
            None => drop(child.kill()),
        }
    }
}
