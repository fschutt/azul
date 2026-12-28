//! The signals of the process above, and the bond between it and the service. The unsafe calls of this crate are here.

use std::{
    process::Child,
    time::{Duration, Instant},
};

/// What the process above wakes for.
#[must_use]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Got {
    /// The service may have ended.
    #[cfg_attr(not(unix), allow(dead_code))]
    Child,
    /// A signal that asks for the end.
    #[cfg_attr(not(unix), allow(dead_code))]
    Stop(i32),
    /// Another signal, for the service alone.
    #[cfg_attr(not(unix), allow(dead_code))]
    Other(i32),
    TimeOver,
    /// This system has no signals: there is nothing to do but to wait for the service.
    #[cfg_attr(unix, allow(dead_code))]
    Wait,
}

/// The names by number, as this system counts them.
#[cfg(any(target_os = "macos", target_os = "ios"))]
static NAMES: [(i32, &str); 17] = [
    (1, "SIGHUP"), (2, "SIGINT"), (3, "SIGQUIT"), (4, "SIGILL"), (5, "SIGTRAP"), (6, "SIGABRT"), (8, "SIGFPE"), (9, "SIGKILL"), (10, "SIGBUS"), (11, "SIGSEGV"),
    (12, "SIGSYS"), (13, "SIGPIPE"), (14, "SIGALRM"), (15, "SIGTERM"), (24, "SIGXCPU"), (30, "SIGUSR1"), (31, "SIGUSR2"),
];
#[cfg(not(any(target_os = "macos", target_os = "ios")))]
static NAMES: [(i32, &str); 17] = [
    (1, "SIGHUP"), (2, "SIGINT"), (3, "SIGQUIT"), (4, "SIGILL"), (5, "SIGTRAP"), (6, "SIGABRT"), (7, "SIGBUS"), (8, "SIGFPE"), (9, "SIGKILL"), (10, "SIGUSR1"),
    (11, "SIGSEGV"), (12, "SIGUSR2"), (13, "SIGPIPE"), (14, "SIGALRM"), (15, "SIGTERM"), (24, "SIGXCPU"), (31, "SIGSYS"),
];

/// The name of a signal that ends a program; `None` for a number that is none of them.
#[must_use]
pub fn signal_name(number: i32) -> Option<&'static str> {
    NAMES.iter().find(|(known, _)| *known == number).map(|(_, name)| *name)
}

/// A signal as its number and its name: `9 SIGKILL`; the number alone for one without a name here.
#[must_use]
pub fn signal_text(number: i32) -> String {
    signal_name(number).map_or_else(|| number.to_string(), |name| format!("{number} {name}"))
}

#[cfg(unix)]
pub(crate) use unix::{end_with, send, unblock, Signals};

#[cfg(unix)]
#[allow(unsafe_code)]
mod unix {
    use super::{Child, Duration, Got, Instant};

    /// How often a wait with an end looks.
    const LOOK: Duration = Duration::from_millis(20);
    /// Signals that end a service. The rest of the list goes to it and changes nothing here.
    const STOPS: [libc::c_int; 4] = [libc::SIGTERM, libc::SIGINT, libc::SIGHUP, libc::SIGQUIT];
    const OTHERS: [libc::c_int; 2] = [libc::SIGUSR1, libc::SIGUSR2];

    /// The signals of this process, which come out of [`Signals::next`] and do nothing by themselves.
    pub(crate) struct Signals(libc::sigset_t);

    extern "C" fn nothing(_signal: libc::c_int) {}

    impl Signals {
        /// Takes them. Called while the process has one thread. A handler does not outlive the start of another program, but the mask does: the
        /// service empties it first thing ([`unblock`]).
        pub(crate) fn take() -> Signals {
            // SAFETY: both structs are zeroed, which is a value of theirs, and set up by the calls before they are read. The handler does nothing.
            // `sigaction` without a new action only writes the present one.
            unsafe {
                let mut child: libc::sigaction = std::mem::zeroed();
                child.sa_sigaction = nothing as extern "C" fn(libc::c_int) as usize;
                libc::sigemptyset(&mut child.sa_mask);
                // With a handler the end of a child is kept for `sigwait`; without one some systems forget it.
                libc::sigaction(libc::SIGCHLD, &child, std::ptr::null_mut());
                let mut set: libc::sigset_t = std::mem::zeroed();
                libc::sigemptyset(&mut set);
                libc::sigaddset(&mut set, libc::SIGCHLD);
                for signal in STOPS.into_iter().chain(OTHERS) {
                    let mut now: libc::sigaction = std::mem::zeroed();
                    // `nohup`, and a shell without job control: what is ignored stays ignored, here and in the service.
                    if libc::sigaction(signal, std::ptr::null(), &mut now) == 0 && now.sa_sigaction != libc::SIG_IGN {
                        libc::sigaddset(&mut set, signal);
                    }
                }
                libc::pthread_sigmask(libc::SIG_BLOCK, &set, std::ptr::null_mut());
                Signals(set)
            }
        }

        /// Waits for the next signal, at most until `until`.
        pub(crate) fn next(&self, until: Option<Instant>) -> Got {
            if let Some(until) = until {
                while !self.is_one_there() {
                    let left = until.saturating_duration_since(Instant::now());
                    if left.is_zero() {
                        return Got::TimeOver;
                    }
                    std::thread::sleep(left.min(LOOK));
                }
            }
            let mut signal: libc::c_int = 0;
            // SAFETY: the set was made by `take`; the call writes one number.
            unsafe { libc::sigwait(&self.0, &mut signal) };
            match signal {
                libc::SIGCHLD => Got::Child,
                stop if STOPS.contains(&stop) => Got::Stop(stop),
                other => Got::Other(other),
            }
        }

        /// A signal for the end that comes within `pause`, or [`Got::TimeOver`].
        pub(crate) fn stop_within(&self, pause: Duration) -> Got {
            let until = Instant::now() + pause;
            loop {
                match self.next(Some(until)) {
                    Got::Child | Got::Other(_) => {}
                    end @ (Got::Stop(_) | Got::TimeOver | Got::Wait) => return end,
                }
            }
        }

        fn is_one_there(&self) -> bool {
            // SAFETY: the set is written by the call before it is read; both live until the calls return.
            unsafe {
                let mut there: libc::sigset_t = std::mem::zeroed();
                libc::sigpending(&mut there) == 0 && STOPS.into_iter().chain(OTHERS).chain([libc::SIGCHLD]).any(|signal| libc::sigismember(&there, signal) == 1 && libc::sigismember(&self.0, signal) == 1)
            }
        }
    }

    /// Empties the mask that the service has from the process above it. A signal that came in the meantime acts now, as it would have then.
    pub(crate) fn unblock() {
        // SAFETY: the set is filled by the first call before the second reads it.
        unsafe {
            let mut none: libc::sigset_t = std::mem::zeroed();
            libc::sigemptyset(&mut none);
            libc::pthread_sigmask(libc::SIG_SETMASK, &none, std::ptr::null_mut());
        }
    }

    pub(crate) fn send(child: &Child, signal: i32) {
        if let Ok(pid) = libc::pid_t::try_from(child.id()) {
            // SAFETY: the child has not been waited for, so the number is still its own.
            unsafe { libc::kill(pid, signal) };
        }
    }

    /// Binds this process to the one above it, `parent`. `false` when that one is gone already.
    pub(crate) fn end_with(parent: u32) -> bool {
        // SAFETY: the call sets one attribute of this process and takes no pointer.
        #[cfg(any(target_os = "linux", target_os = "android"))]
        unsafe {
            libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGTERM);
        }
        #[cfg(not(any(target_os = "linux", target_os = "android")))]
        let looks = std::thread::Builder::new().name("service-parent".to_string()).spawn(move || {
            // SAFETY: the set is filled by the first call, and the second changes the mask of this thread alone: the signals of the service
            // are not for it.
            unsafe {
                let mut all: libc::sigset_t = std::mem::zeroed();
                libc::sigfillset(&mut all);
                libc::pthread_sigmask(libc::SIG_BLOCK, &all, std::ptr::null_mut());
            }
            while std::os::unix::process::parent_id() == parent {
                std::thread::sleep(Duration::from_secs(1));
            }
            // SAFETY: a signal to this process itself; it ends as it would by the hand of a person.
            unsafe { libc::kill(libc::getpid(), libc::SIGTERM) };
        });
        #[cfg(not(any(target_os = "linux", target_os = "android")))]
        if looks.is_err() {
            return false;
        }
        std::os::unix::process::parent_id() == parent
    }
}

#[cfg(not(unix))]
pub(crate) use other::{end_with, send, unblock, Signals};

#[cfg(not(unix))]
mod other {
    use super::{Child, Duration, Got, Instant};

    /// Without signals there is only the end of the service.
    pub(crate) struct Signals;

    impl Signals {
        pub(crate) fn take() -> Signals {
            Signals
        }

        pub(crate) fn next(&self, _until: Option<Instant>) -> Got {
            Got::Wait
        }

        pub(crate) fn stop_within(&self, pause: Duration) -> Got {
            std::thread::sleep(pause);
            Got::TimeOver
        }
    }

    pub(crate) fn send(_child: &Child, _signal: i32) {}

    pub(crate) fn unblock() {}

    /// Binds this process to the one above it, `parent`. `false` when that one is gone already.
    #[cfg(windows)]
    #[allow(unsafe_code)]
    pub(crate) fn end_with(parent: u32) -> bool {
        use windows_sys::Win32::System::Threading::{OpenProcess, WaitForSingleObject, INFINITE, PROCESS_SYNCHRONIZE};
        // SAFETY: the call takes numbers and gives a handle, or null when there is no such process.
        let handle = unsafe { OpenProcess(PROCESS_SYNCHRONIZE, 0, parent) } as usize;
        handle != 0
            && std::thread::Builder::new()
                .name("service-parent".to_string())
                .spawn(move || {
                    // SAFETY: the handle is open until this process ends.
                    unsafe { WaitForSingleObject(handle as _, INFINITE) };
                    std::process::exit(crate::PARENT_GONE);
                })
                .is_ok()
    }

    #[cfg(not(windows))]
    pub(crate) fn end_with(_parent: u32) -> bool {
        true
    }
}
