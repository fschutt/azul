//! Text for a terminal. What a workflow, a job or a node wrote (a step name, a job id, the last line of a log) is shown as plain text.

use std::{
    io::{self, IsTerminal, Write},
    iter::Peekable,
    str::Chars,
};

/// What of the escape sequences stays.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Keep {
    Nothing,
    /// Colours and bold, as the programs of a job write them into its log.
    Colours,
}

/// The most characters of a sequence for a colour.
const LONGEST_COLOUR: usize = 64;
/// A line of a log that is longer than this many bytes is shown in pieces.
const LONGEST_LINE: usize = 64 << 10;

/// `text` as plain text: an escape sequence is dropped (CSI, the string forms OSC, DCS, SOS, PM and APC up to BEL or ST, and the short
/// forms of two characters), and any other control character except the newline and the tab becomes `?`, as do the other signs that end a line and a
/// mark that turns the direction of the text. A sequence ends at the end of its line at the latest, so one that is never closed does not take the lines
/// after it.
pub fn plain(text: &str) -> String {
    without(text, Keep::Nothing)
}

fn without(text: &str, keep: Keep) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\u{1b}' => skip_sequence(&mut chars, &mut out, keep),
            // a line that is written over the one before it (a progress bar) is a line of its own: nothing that a job wrote is hidden
            '\r' if keep == Keep::Colours => {
                if chars.peek().is_some_and(|c| *c != '\n') {
                    out.push('\n');
                }
            }
            '\n' | '\t' => out.push(c),
            c if crate::textfmt::is_no_part_of_a_line(c) => out.push('?'),
            c => out.push(c),
        }
    }
    out
}

/// Past the escape character: drops the rest of the sequence, or keeps it when `keep` says so. A newline that ends the sequence is kept.
fn skip_sequence(chars: &mut Peekable<Chars<'_>>, out: &mut String, keep: Keep) {
    match chars.peek().copied() {
        Some('[') => {
            chars.next();
            let mut colour = String::new();
            for c in chars.by_ref() {
                if c == 'm' && keep == Keep::Colours && colour.len() < LONGEST_COLOUR && colour.bytes().all(|b| b.is_ascii_digit() || matches!(b, b';' | b':')) {
                    out.push_str("\u{1b}[");
                    out.push_str(&colour);
                    out.push(c);
                    break;
                }
                if colour.len() < LONGEST_COLOUR {
                    colour.push(c);
                }
                if c == '\n' {
                    out.push(c);
                    break;
                }
                if ('\u{40}'..='\u{7e}').contains(&c) {
                    break;
                }
            }
        }
        Some(']' | 'P' | 'X' | '^' | '_') => {
            chars.next();
            while let Some(c) = chars.next() {
                match c {
                    '\u{7}' => break,
                    '\u{1b}' => {
                        if chars.peek() == Some(&'\\') {
                            chars.next();
                        }
                        break;
                    }
                    '\n' => {
                        out.push(c);
                        break;
                    }
                    _ => {}
                }
            }
        }
        Some('\n') | None => {}
        Some(_) => {
            // `ESC c`, `ESC =`, and the forms with intermediate characters (`ESC ( B`)
            while chars.next_if(|c| ('\u{20}'..='\u{2f}').contains(c)).is_some() {}
            chars.next_if(|c| *c != '\n' && *c != '\u{1b}');
        }
    }
}

/// Where the log of a job goes that a person asks for. At a terminal its colours stay, and no other sequence of it reaches the terminal: one could write
/// the clipboard, or show another text than the log has. A file or a pipe gets the bytes as they are.
pub fn log_out() -> Box<dyn Write> {
    let out = io::stdout();
    if out.is_terminal() { Box::new(Shown { out, line: Vec::new() }) } else { Box::new(out) }
}

/// A log on its way to a terminal, line by line.
struct Shown<W: Write> {
    out: W,
    /// What came of the line that has not ended yet.
    line: Vec<u8>,
}

impl<W: Write> Shown<W> {
    fn give(&mut self) -> io::Result<()> {
        let text = without(&String::from_utf8_lossy(&self.line), Keep::Colours);
        self.line.clear();
        self.out.write_all(text.as_bytes())
    }
}

impl<W: Write> Write for Shown<W> {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        for piece in bytes.split_inclusive(|byte| *byte == b'\n') {
            self.line.extend_from_slice(piece);
            if piece.ends_with(b"\n") || self.line.len() > LONGEST_LINE {
                self.give()?;
            }
        }
        Ok(bytes.len())
    }

    /// What has come so far of a line stays here until its end.
    fn flush(&mut self) -> io::Result<()> {
        self.out.flush()
    }
}

impl<W: Write> Drop for Shown<W> {
    fn drop(&mut self) {
        // drop: the terminal is gone, and there is nobody to tell. The sequence ends a colour that the log left on.
        let _ = self.give().and_then(|()| self.out.write_all(b"\x1b[0m")).and_then(|()| self.out.flush());
    }
}

#[cfg(test)]
#[path = "terminal_test.rs"]
mod tests;
