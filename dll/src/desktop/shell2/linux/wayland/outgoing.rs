//! What another program pastes from us: the bytes go into its pipe on a thread of their own.
//!
//! The other program decides how fast it reads, and whether it reads at all. A pipe holds 64 KB, so a longer text would stop the
//! thread of the window until that program goes on. Here it only costs a thread, and that one ends by itself ([`Limits`]).

use std::{
    os::fd::{AsRawFd, OwnedFd},
    sync::Arc,
    time::{Duration, Instant},
};

/// How long another program may take.
#[derive(Debug, Clone, Copy)]
pub(super) struct Limits {
    /// Without reading a byte.
    pub(super) without_progress: Duration,
    /// For all of it.
    pub(super) in_all: Duration,
}

/// For a paste of a person: seconds, also of a large picture.
const PASTE: Limits = Limits {
    without_progress: Duration::from_secs(5),
    in_all: Duration::from_secs(60),
};

/// How many pastes one window serves at the same time. A clipboard manager asks for a few kinds at once.
const AT_ONCE: usize = 16;

/// What became of a request to paste.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Request {
    /// A thread writes the bytes.
    Served,
    /// So many are not read to their end that this one gets nothing.
    TooMany,
    /// The system has no thread left.
    NoThread,
}

/// How the writing ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Written {
    All,
    /// The other program closed the pipe before the end.
    NoReader,
    /// It took too long ([`Limits`]).
    TooSlow,
}

/// The pastes that one window serves.
#[derive(Debug, Default)]
pub(super) struct Outgoing {
    /// Every thread that writes holds one more reference.
    running: Arc<()>,
}

impl Outgoing {
    /// Writes `bytes` into `pipe` and closes it, which tells the reader that this was all. It is closed in every other case too,
    /// or the reader would wait for ever.
    pub(super) fn serve(&self, pipe: OwnedFd, bytes: Vec<u8>) -> Request {
        self.serve_within(pipe, bytes, PASTE)
    }

    fn serve_within(&self, pipe: OwnedFd, bytes: Vec<u8>, limits: Limits) -> Request {
        if Arc::strong_count(&self.running) > AT_ONCE {
            return Request::TooMany;
        }
        let running = Arc::clone(&self.running);
        let thread = std::thread::Builder::new()
            .name("azul-wayland-paste".to_string())
            .spawn(move || {
                let _running = running;
                no_signal_for_a_closed_pipe();
                match write_to_the_end(&pipe, &bytes, limits) {
                    Written::All => {}
                    ended @ (Written::NoReader | Written::TooSlow) => crate::plog_info!(
                        "[wl-clipboard] the other program did not take all {} byte(s): {ended:?}",
                        bytes.len()
                    ),
                }
            });
        match thread {
            Ok(_) => Request::Served,
            Err(_) => Request::NoThread,
        }
    }
}

/// A write into a pipe that nobody reads any more sends SIGPIPE, which ends a program that does not expect it. Rust programs
/// ignore it, an app in C does not. Blocked here it stays with this thread and goes with it.
fn no_signal_for_a_closed_pipe() {
    unsafe {
        let mut only_pipe: libc::sigset_t = std::mem::zeroed();
        libc::sigemptyset(&mut only_pipe);
        libc::sigaddset(&mut only_pipe, libc::SIGPIPE);
        libc::pthread_sigmask(libc::SIG_BLOCK, &only_pipe, std::ptr::null_mut());
    }
}

/// Writes all of `bytes`. Both limits are asked before every write.
fn write_to_the_end(pipe: &OwnedFd, bytes: &[u8], limits: Limits) -> Written {
    let fd = pipe.as_raw_fd();
    // Without it one write waits until ALL its bytes are taken, and no limit is asked in between.
    unsafe {
        let flags = libc::fcntl(fd, libc::F_GETFL, 0);
        if flags >= 0 {
            libc::fcntl(fd, libc::F_SETFL, flags | libc::O_NONBLOCK);
        }
    }
    let end = Instant::now() + limits.in_all;
    let mut progress = Instant::now();
    let mut left = bytes;
    while !left.is_empty() {
        let now = Instant::now();
        let wait = end
            .saturating_duration_since(now)
            .min((progress + limits.without_progress).saturating_duration_since(now));
        if wait.is_zero() {
            return Written::TooSlow;
        }
        let mut asked = libc::pollfd {
            fd,
            events: libc::POLLOUT,
            revents: 0,
        };
        let ready = unsafe {
            libc::poll(
                &mut asked,
                1,
                wait.as_millis().clamp(1, i32::MAX as u128) as i32,
            )
        };
        if ready < 0 {
            match std::io::Error::last_os_error().kind() {
                std::io::ErrorKind::Interrupted => continue,
                _other => return Written::NoReader,
            }
        }
        if ready == 0 {
            continue; // the limits above end it
        }
        let wrote = unsafe { libc::write(fd, left.as_ptr().cast(), left.len()) };
        match usize::try_from(wrote) {
            Ok(0) => {}
            Ok(taken) => {
                left = &left[taken.min(left.len())..];
                progress = Instant::now();
            }
            Err(_) => match std::io::Error::last_os_error().kind() {
                std::io::ErrorKind::Interrupted | std::io::ErrorKind::WouldBlock => {}
                _other => return Written::NoReader,
            },
        }
    }
    Written::All
}

#[cfg(test)]
#[path = "outgoing_test.rs"]
mod tests;
