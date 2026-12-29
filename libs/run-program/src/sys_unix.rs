//! Sessions, groups and signals.

use std::{
    ffi::{CString, OsStr},
    io,
    os::unix::{ffi::OsStrExt, process::CommandExt},
    process::{Child, Command},
};

/// How long a program may live.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Life {
    /// As long as the thread that starts it. That thread waits for it, so on Linux the kernel ends the program when we crash.
    OfThisThread,
    /// As long as its [`Running`](crate::Running), which can go to another thread.
    OfTheValue,
    /// It stays in our session, because it reads from our terminal.
    InOurSession,
}

/// What ends with a program.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tree {
    /// Its group, which has its number.
    Group,
    /// Only the program: its group is ours, and a signal to the group would end us too.
    OnlyIt,
}

/// A program as the kernel takes it.
///
/// `Command` starts a file with `execvp` of the C library, and that hands a file which the kernel refuses to `/bin/sh`. A program for another processor
/// would be read as a shell script, and its caller would hear "not found". `execve` is the kernel's own call and says what is wrong.
struct Exec {
    file: CString,
    words: Texts,
    variables: Texts,
}

/// Texts with a zero byte behind each one, and the list of their addresses with a null at its end.
struct Texts {
    addresses: Vec<*const libc::c_char>,
    _texts: Vec<CString>,
}

// SAFETY: the addresses are those of the texts beside them, which nobody changes. A `CString` that is moved leaves its bytes where they are.
unsafe impl Send for Texts {}
// SAFETY: as above, all of it is only read.
unsafe impl Sync for Texts {}

impl Texts {
    fn of(texts: impl Iterator<Item = Vec<u8>>) -> io::Result<Texts> {
        let texts = texts.map(CString::new).collect::<Result<Vec<_>, _>>()?;
        Ok(Texts { addresses: texts.iter().map(|text| text.as_ptr()).chain([std::ptr::null()]).collect(), _texts: texts })
    }
}

impl Exec {
    /// `command` names every variable that the program gets: its list was empty at the beginning.
    fn of(command: &Command) -> io::Result<Exec> {
        let words = [command.get_program()].into_iter().chain(command.get_args());
        let variables = command.get_envs().filter_map(|(name, value)| Some([name.as_bytes(), b"=", value?.as_bytes()].concat()));
        Ok(Exec {
            file: CString::new(command.get_program().as_bytes())?,
            words: Texts::of(words.map(OsStr::as_bytes).map(<[u8]>::to_vec))?,
            variables: Texts::of(variables)?,
        })
    }

    /// This process becomes the program. It comes back only with the reason why not.
    fn become_it(&self) -> io::Error {
        // SAFETY: `self` holds the text and the two lists, and each list ends with a null.
        unsafe { libc::execve(self.file.as_ptr(), self.words.addresses.as_ptr(), self.variables.addresses.as_ptr()) };
        io::Error::last_os_error()
    }
}

pub fn start(command: &mut Command, life: Life) -> io::Result<(Child, Tree)> {
    let program = Exec::of(command)?;
    #[cfg(target_os = "linux")]
    let us = libc::pid_t::try_from(std::process::id()).unwrap_or(0);
    // SAFETY: between fork and exec only the calls that POSIX allows there: setsid, prctl, getppid, execve, and an error made of a number.
    unsafe {
        command.pre_exec(move || {
            // a second try after "Text file busy" comes here in a new process, so there is no session yet
            if life != Life::InOurSession && libc::setsid() == -1 {
                return Err(io::Error::last_os_error());
            }
            #[cfg(target_os = "linux")]
            if life == Life::OfThisThread {
                if libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL) == -1 {
                    return Err(io::Error::last_os_error());
                }
                // we ended before the line above
                if libc::getppid() != us {
                    return Err(io::ErrorKind::Interrupted.into());
                }
            }
            Err(program.become_it())
        });
    }
    let child = command.spawn()?;
    Ok((child, if life == Life::InOurSession { Tree::OnlyIt } else { Tree::Group }))
}

pub fn start_alone(command: &mut Command) -> io::Result<(Child, Tree)> {
    start(command, Life::OfTheValue)
}

/// Whether the program has ended. Its number stays taken until somebody waits for it.
#[cfg(any(target_os = "linux", target_os = "android", target_os = "macos", target_os = "ios"))]
pub fn has_ended(child: &mut Child) -> io::Result<bool> {
    // SAFETY: the struct holds numbers only, all zero is a value of it.
    let mut about: libc::siginfo_t = unsafe { std::mem::zeroed() };
    // SAFETY: the call writes into `about`, which lives until it returns. si_pid is 0 as long as the process runs, and set by the call otherwise.
    unsafe {
        if libc::waitid(libc::P_PID, child.id() as libc::id_t, &raw mut about, libc::WEXITED | libc::WNOHANG | libc::WNOWAIT) == -1 {
            let error = io::Error::last_os_error();
            return if error.kind() == io::ErrorKind::Interrupted { Ok(false) } else { Err(error) };
        }
        Ok(about.si_pid() != 0)
    }
}

#[cfg(not(any(target_os = "linux", target_os = "android", target_os = "macos", target_os = "ios")))]
pub fn has_ended(child: &mut Child) -> io::Result<bool> {
    Ok(child.try_wait()?.is_some())
}

pub fn is_for_another_machine(error: &io::Error) -> bool {
    // macOS has two more words for it: a processor and a file format that it does not know
    error.raw_os_error() == Some(libc::ENOEXEC) || (cfg!(any(target_os = "macos", target_os = "ios")) && matches!(error.raw_os_error(), Some(86 | 88)))
}

impl Tree {
    fn signal(self, child: &Child, signal: libc::c_int) {
        // nobody has waited for this child, so its number is its own, and it is no small one of the system
        let Some(number) = libc::pid_t::try_from(child.id()).ok().filter(|number| *number > 1) else { return };
        let to = match self {
            Tree::Group => -number,
            Tree::OnlyIt => number,
        };
        // SAFETY: a signal to our child or to the group that it leads. An error says that nobody is there.
        unsafe { libc::kill(to, signal) };
    }

    /// Sends SIGTERM, so that the program can end by itself. `true`: this system has such a signal.
    pub fn ask(self, child: &Child) -> bool {
        self.signal(child, libc::SIGTERM);
        // a program that was stopped with Ctrl+Z gets the signal only after SIGCONT
        self.signal(child, libc::SIGCONT);
        true
    }

    /// The programs that it started live on. A group stays as long as a process is in it.
    pub fn let_go(self) {}

    /// The end by force.
    pub fn end(self, child: &mut Child) {
        self.signal(child, libc::SIGKILL);
    }
}
