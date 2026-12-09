//! Lines read from a byte stream with a cap: a process that prints a line of a gigabyte (or none at all, only
//! bytes) cannot make the reader grow. Plain Rust.

use std::io::{self, BufRead};

/// The most bytes of one line that are kept (the rest of it is read and thrown away).
pub const MAX_LINE_BYTES: usize = 64 * 1024;

/// Calls `each` with every line of `reader` (without its `\n` or `\r\n`; invalid UTF-8 is replaced) until the
/// stream ends or `each` returns `false`. A line longer than [`MAX_LINE_BYTES`] is cut there; `each` is also
/// told how many of its bytes were left out (0 for a whole line).
///
/// # Errors
///
/// The stream's own read error (a process killed under it is the end of the stream, not an error here).
pub fn read_lines<R: BufRead>(mut reader: R, mut each: impl FnMut(String, usize) -> bool) -> io::Result<()> {
    let mut line: Vec<u8> = Vec::new();
    let mut left_out = 0usize;
    loop {
        let (used, ended) = {
            let chunk = match reader.fill_buf() {
                Ok(c) => c,
                Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                Err(e) => return Err(e),
            };
            if chunk.is_empty() {
                if !line.is_empty() || left_out > 0 {
                    each(finish(&mut line), std::mem::take(&mut left_out));
                }
                return Ok(());
            }
            match chunk.iter().position(|b| *b == b'\n') {
                Some(at) => {
                    keep(&mut line, &mut left_out, &chunk[..at]);
                    (at + 1, true)
                }
                None => {
                    keep(&mut line, &mut left_out, chunk);
                    (chunk.len(), false)
                }
            }
        };
        reader.consume(used);
        if ended && !each(finish(&mut line), std::mem::take(&mut left_out)) {
            return Ok(());
        }
    }
}

/// `bytes` added to `line` up to the cap; what does not fit is counted.
fn keep(line: &mut Vec<u8>, left_out: &mut usize, bytes: &[u8]) {
    let room = MAX_LINE_BYTES.saturating_sub(line.len());
    let take = bytes.len().min(room);
    line.extend_from_slice(&bytes[..take]);
    *left_out += bytes.len() - take;
}

/// The line as text, a `\r` at its end dropped; `line` is empty afterwards.
fn finish(line: &mut Vec<u8>) -> String {
    if line.last() == Some(&b'\r') {
        line.pop();
    }
    let text = String::from_utf8_lossy(line).into_owned();
    line.clear();
    text
}

#[cfg(test)]
#[path = "linereader_test.rs"]
mod tests;
