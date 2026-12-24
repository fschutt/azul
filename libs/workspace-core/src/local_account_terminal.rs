//! The terminal that a run was started in, and a password typed there: nothing of it is shown, and its copies are zeroed.

use std::{fs::File, io::Write, time::Duration};

use zeroize::Zeroizing;

/// What came of a question at the terminal.
#[must_use]
pub enum Typed {
    Password(Zeroizing<String>),
    /// Ctrl-C, Ctrl-D, or Enter without a password.
    Closed,
    NoAnswer,
    /// The terminal cannot hide what is typed, or gave an error.
    Broken,
}

pub struct Terminal(File);

impl Terminal {
    /// `None`: nobody can answer there. A run that a watcher started has the terminal of the watcher at most, and it is in the background of it: it
    /// would be stopped as soon as it touched it.
    #[must_use]
    pub fn of_this_run() -> Option<Terminal> {
        let name = if cfg!(windows) { "CONIN$" } else { "/dev/tty" };
        let file = File::options().read(true).write(true).open(name).ok()?;
        #[cfg(unix)]
        {
            use std::os::fd::AsRawFd;
            // SAFETY: the descriptor belongs to `file`, which lives longer than the calls
            if unsafe { libc::tcgetpgrp(file.as_raw_fd()) != libc::getpgrp() } {
                return None;
            }
        }
        Some(Terminal(file))
    }

    #[cfg(not(unix))]
    pub fn ask_hidden(&mut self, _question: &str, _patience: Duration) -> Typed {
        Typed::Broken
    }

    /// Asks, and waits so long for each key. Blocking.
    #[cfg(unix)]
    pub fn ask_hidden(&mut self, question: &str, patience: Duration) -> Typed {
        let Some(_hidden) = unix::Hidden::of(&self.0) else { return Typed::Broken };
        if self.0.write_all(question.as_bytes()).is_err() {
            return Typed::Broken;
        }
        let typed = unix::line(&self.0, patience);
        let _next_line = self.0.write_all(b"\r\n");
        typed
    }
}

#[cfg(unix)]
mod unix {
    use std::{
        fs::File,
        io::Read,
        os::fd::{AsRawFd, RawFd},
        time::Duration,
    };

    use zeroize::Zeroizing;

    use super::Typed;
    use crate::local_account::MOST_BYTES;

    const CTRL_C: u8 = 3;
    const CTRL_D: u8 = 4;
    const BACKSPACE: u8 = 8;
    const DELETE: u8 = 127;

    /// The terminal gives each key at once and shows none, as long as this is there. Ctrl-C is a key too, so that the program does not end before
    /// the terminal is as it was.
    pub(super) struct Hidden {
        fd: RawFd,
        before: libc::termios,
    }

    impl Hidden {
        pub(super) fn of(file: &File) -> Option<Hidden> {
            let fd = file.as_raw_fd();
            // SAFETY: `termios` is plain numbers, and the descriptor is open: the caller keeps the file
            let mut now = unsafe { std::mem::zeroed::<libc::termios>() };
            if unsafe { libc::tcgetattr(fd, &mut now) } != 0 {
                return None;
            }
            let before = now;
            now.c_lflag &= !(libc::ECHO | libc::ECHONL | libc::ICANON | libc::ISIG);
            now.c_cc[libc::VMIN] = 1;
            now.c_cc[libc::VTIME] = 0;
            // SAFETY: as above. What was typed before the question is no answer to it: it is thrown away.
            (unsafe { libc::tcsetattr(fd, libc::TCSAFLUSH, &now) } == 0).then_some(Hidden { fd, before })
        }
    }

    impl Drop for Hidden {
        fn drop(&mut self) {
            // SAFETY: the file outlives this
            unsafe { libc::tcsetattr(self.fd, libc::TCSAFLUSH, &self.before) };
        }
    }

    pub(super) fn line(mut file: &File, patience: Duration) -> Typed {
        // its whole room from the start: a longer one would leave a piece behind
        let mut typed = Zeroizing::new(Vec::with_capacity(MOST_BYTES));
        let wait = i32::try_from(patience.as_millis()).unwrap_or(i32::MAX);
        loop {
            let mut ready = libc::pollfd { fd: file.as_raw_fd(), events: libc::POLLIN, revents: 0 };
            // SAFETY: one entry, which lives here
            match unsafe { libc::poll(&mut ready, 1, wait) } {
                0 => return Typed::NoAnswer,
                1 => {}
                _ => return Typed::Broken,
            }
            let mut key = Zeroizing::new([0u8; 1]);
            match file.read(key.as_mut_slice()) {
                Ok(1) => {}
                Ok(_) => return Typed::Closed,
                Err(_) => return Typed::Broken,
            }
            match key[0] {
                b'\r' | b'\n' => break,
                CTRL_C | CTRL_D => return Typed::Closed,
                BACKSPACE | DELETE => {
                    // a letter can have more bytes than one
                    while typed.pop().is_some_and(|byte| byte & 0xC0 == 0x80) {}
                }
                // more than any password has
                _ if typed.len() == MOST_BYTES => return Typed::Closed,
                byte => typed.push(byte),
            }
        }
        match std::str::from_utf8(&typed) {
            Ok("") | Err(_) => Typed::Closed,
            Ok(text) => Typed::Password(Zeroizing::new(text.to_string())),
        }
    }
}

#[cfg(all(test, unix))]
#[path = "local_account_terminal_test.rs"]
mod local_account_terminal_test;
