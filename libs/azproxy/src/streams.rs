//! The standard streams of the program, NOT locked: each read and write takes the lock for itself. A lock held for the whole run would make
//! every other thread that writes to the standard error stream (the notice `[tls]` of a weaker key exchange, which the thread of the
//! certificates of a server writes before its first request) wait for the main thread for ever, with no line anywhere.

//!
//! A terminal obeys what it is sent: a name of a file, of a branch or of a site on a server can hold the bytes that empty the screen or that turn a
//! line around. So what goes to a terminal passes [`Shown`], and what goes to a file or a program stays as it is.

use std::io::{self, IsTerminal, Write};

/// The colour of a warning ([`crate::cli::Env::colour`]) and its end: the two orders to a terminal that this program writes itself.
pub(crate) static RED: &str = "\u{1b}[31m";
pub(crate) static PLAIN: &str = "\u{1b}[0m";

/// The standard output and error streams, for the program to hand to the command line.
#[must_use]
pub fn standard_streams() -> (Shown<io::Stdout>, Shown<io::Stderr>) {
    let (out, err) = (io::stdout(), io::stderr());
    let (to, errors_to) = (To::of(out.is_terminal()), To::of(err.is_terminal()));
    (Shown::new(out, to), Shown::new(err, errors_to))
}

/// Who gets the output.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum To {
    Terminal,
    /// A file or another program.
    Another,
}

impl To {
    fn of(is_terminal: bool) -> To {
        if is_terminal { To::Terminal } else { To::Another }
    }
}

/// An output whose text cannot change the terminal: a control character other than a line end and a tab, and a mark that turns or hides text, is written
/// out as a word ([`azlin_sdt::text::visible_lines`]).
#[derive(Debug)]
pub struct Shown<W: Write> {
    out: W,
    to: To,
    /// The first bytes of a letter whose rest comes with the next piece.
    begun: Vec<u8>,
}

impl<W: Write> Shown<W> {
    pub fn new(out: W, to: To) -> Shown<W> {
        Shown { out, to, begun: Vec::new() }
    }
}

impl<W: Write> Write for Shown<W> {
    fn write(&mut self, piece: &[u8]) -> io::Result<usize> {
        if self.to == To::Another {
            return self.out.write(piece);
        }
        let mut bytes = std::mem::take(&mut self.begun);
        bytes.extend_from_slice(piece);
        // A letter has four bytes at most, so an end that is no whole letter yet is shorter than that.
        let whole = match std::str::from_utf8(&bytes) {
            Err(error) if error.error_len().is_none() => error.valid_up_to(),
            Ok(_) => bytes.len(),
            Err(_) => (bytes.len().saturating_sub(3)..bytes.len()).find(|at| std::str::from_utf8(&bytes[*at..]).is_err_and(|error| error.valid_up_to() == 0 && error.error_len().is_none())).unwrap_or(bytes.len()),
        };
        self.begun = bytes.split_off(whole);
        let shown = shown(&String::from_utf8_lossy(&bytes));
        self.out.write_all(shown.as_bytes())?;
        Ok(piece.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        self.out.flush()
    }
}

fn shown(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some((at, ours)) = [RED, PLAIN].into_iter().filter_map(|ours| Some((rest.find(ours)?, ours))).min() {
        out.push_str(&azlin_sdt::text::visible_lines(&rest[..at]));
        out.push_str(ours);
        rest = &rest[at + ours.len()..];
    }
    out.push_str(&azlin_sdt::text::visible_lines(rest));
    out
}

#[cfg(test)]
#[path = "streams_test.rs"]
mod tests;
