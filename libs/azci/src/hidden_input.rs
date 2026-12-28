//! A password that a person types: the letters are not shown, and the text is wiped when it is dropped. It is read from the terminal itself, not from the
//! standard input, so that no pipe and no file of a script is taken for a person.

use azlin_secrets::Zeroizing;

/// The longest password that is taken.
const MOST: usize = 512;

/// What one byte of the terminal did.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Step {
    More,
    Done,
    /// Ctrl-C, Ctrl-D, Escape, or the end of the terminal.
    GaveUp,
    TooLong,
}

fn take(text: &mut Zeroizing<Vec<u8>>, byte: u8) -> Step {
    match byte {
        b'\r' | b'\n' => return Step::Done,
        3 | 4 | 27 => return Step::GaveUp,
        // a letter of several bytes goes as one
        8 | 127 => while text.pop().is_some_and(|last| last & 0xc0 == 0x80) {},
        21 => text.clear(),
        byte if text.len() < MOST => text.push(byte),
        _ => return Step::TooLong,
    }
    Step::More
}

/// Asks `question` at the terminal and reads the answer.
///
/// # Errors
///
/// There is no terminal, or the person gave up.
pub fn ask(question: &str) -> Result<Zeroizing<String>, String> {
    let mut terminal = system::Terminal::open().ok_or("azci asks for a password at a terminal, and there is none here")?;
    terminal.show(question)?;
    // the full size from the start: a buffer that grows leaves its old bytes behind
    let mut text = Zeroizing::new(Vec::with_capacity(MOST));
    let end = loop {
        match terminal.byte().map_or(Step::GaveUp, |byte| take(&mut text, byte)) {
            Step::More => {}
            end => break end,
        }
    };
    terminal.show("\r\n")?;
    match end {
        Step::Done if text.is_empty() => Err("no password was typed".to_string()),
        Step::Done => std::str::from_utf8(&text).map(|text| Zeroizing::new(text.to_string())).map_err(|_| "the password is no text".to_string()),
        Step::TooLong => Err(format!("azci takes a password of up to {MOST} bytes")),
        Step::GaveUp | Step::More => Err("nothing was typed, and nothing was changed".to_string()),
    }
}

#[cfg(unix)]
mod system {
    use std::{
        fs::File,
        io::{Read, Write},
        os::fd::AsRawFd,
    };

    pub struct Terminal {
        file: File,
        before: libc::termios,
    }

    impl Terminal {
        pub fn open() -> Option<Terminal> {
            let file = File::options().read(true).write(true).open("/dev/tty").ok()?;
            // SAFETY: a termios of zeros is a valid value, and the call fills it for a file that is open.
            let mut before: libc::termios = unsafe { std::mem::zeroed() };
            // SAFETY: the file is open and the pointer is to a local value.
            if unsafe { libc::tcgetattr(file.as_raw_fd(), &raw mut before) } != 0 {
                return None;
            }
            let mut quiet = before;
            quiet.c_lflag &= !(libc::ECHO | libc::ECHONL | libc::ICANON | libc::ISIG);
            quiet.c_cc[libc::VMIN] = 1;
            quiet.c_cc[libc::VTIME] = 0;
            // SAFETY: as above.
            if unsafe { libc::tcsetattr(file.as_raw_fd(), libc::TCSAFLUSH, &raw const quiet) } != 0 {
                return None;
            }
            Some(Terminal { file, before })
        }

        pub fn show(&mut self, text: &str) -> Result<(), String> {
            self.file.write_all(text.as_bytes()).and_then(|()| self.file.flush()).map_err(|e| format!("the terminal: {e}"))
        }

        pub fn byte(&mut self) -> Option<u8> {
            let mut one = [0u8];
            self.file.read_exact(&mut one).ok()?;
            Some(one[0])
        }
    }

    impl Drop for Terminal {
        fn drop(&mut self) {
            // SAFETY: the file is open until after this, and the settings are those that the system gave.
            unsafe { libc::tcsetattr(self.file.as_raw_fd(), libc::TCSAFLUSH, &raw const self.before) };
        }
    }
}

#[cfg(windows)]
mod system {
    use std::{
        fs::File,
        io::{Read, Write},
        os::windows::io::AsRawHandle,
    };

    use windows_sys::Win32::System::Console::{GetConsoleMode, SetConsoleMode, ENABLE_ECHO_INPUT, ENABLE_LINE_INPUT, ENABLE_PROCESSED_INPUT};

    pub struct Terminal {
        keys: File,
        screen: File,
        before: u32,
    }

    impl Terminal {
        pub fn open() -> Option<Terminal> {
            let keys = File::options().read(true).write(true).open("CONIN$").ok()?;
            let screen = File::options().read(true).write(true).open("CONOUT$").ok()?;
            let mut before = 0u32;
            // SAFETY: the handle is open and the pointer is to a local value.
            if unsafe { GetConsoleMode(keys.as_raw_handle(), &raw mut before) } == 0 {
                return None;
            }
            // SAFETY: the handle is open.
            if unsafe { SetConsoleMode(keys.as_raw_handle(), before & !(ENABLE_ECHO_INPUT | ENABLE_LINE_INPUT | ENABLE_PROCESSED_INPUT)) } == 0 {
                return None;
            }
            Some(Terminal { keys, screen, before })
        }

        pub fn show(&mut self, text: &str) -> Result<(), String> {
            self.screen.write_all(text.as_bytes()).map_err(|e| format!("the terminal: {e}"))
        }

        pub fn byte(&mut self) -> Option<u8> {
            let mut one = [0u8];
            self.keys.read_exact(&mut one).ok()?;
            Some(one[0])
        }
    }

    impl Drop for Terminal {
        fn drop(&mut self) {
            // SAFETY: the handle is open until after this.
            unsafe { SetConsoleMode(self.keys.as_raw_handle(), self.before) };
        }
    }
}

#[cfg(test)]
#[path = "hidden_input_test.rs"]
mod tests;
