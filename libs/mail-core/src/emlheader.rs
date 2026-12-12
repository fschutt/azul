//! Reading and changing single header lines of a message file (`.eml`) without touching anything else of it.
//!
//! AzMail keeps what it knows of a message - its category, its tags - in headers of the message's own file
//! (`X-Azlin-Category`, `X-Azlin-Tags`, see `categories.rs`), so the file is self-contained and no second store has to
//! agree with it. This module is the bytes side of that: find a header, set or remove one, and leave every other byte
//! of the message exactly as it was (the line ends, the folded lines of other headers, the body, an 8-bit body).
//!
//! A header block ends at the first empty line (`CRLF CRLF`, or `LF LF` in a file that was saved with bare line
//! feeds). A message that has no empty line is all header. The line end of the header block is the one the block
//! uses: a new line is written with it.
//!
//! Std only.

/// Where the header block ends: the offset of its last byte's end (the empty line's start), the offset where the body
/// starts, and the line end the block uses.
fn block(bytes: &[u8]) -> (usize, usize, &'static str) {
    let crlf = bytes.windows(4).position(|w| w == b"\r\n\r\n");
    let lf = bytes.windows(2).position(|w| w == b"\n\n");
    match (crlf, lf) {
        // A bare LF pair before the CRLF pair (or without one) ends the block; the line end is then LF.
        (Some(c), Some(l)) if l + 1 < c + 2 && l < c => (l + 1, l + 2, "\n"),
        (Some(c), _) => (c + 2, c + 4, "\r\n"),
        (None, Some(l)) => (l + 1, l + 2, "\n"),
        (None, None) => {
            let eol = if bytes.windows(2).any(|w| w == b"\r\n") { "\r\n" } else { "\n" };
            (bytes.len(), bytes.len(), eol)
        }
    }
}

/// The lines of the header block as (start, end, name) where a line includes its folded continuation lines and its
/// line end. `name` is the header's name in lower case; an empty name is a line that is none (kept as it is).
fn lines(bytes: &[u8], end: usize) -> Vec<(usize, usize, String)> {
    let mut out: Vec<(usize, usize, String)> = Vec::new();
    let mut at = 0;
    while at < end {
        let stop = bytes[at..end].iter().position(|b| *b == b'\n').map_or(end, |p| at + p + 1);
        let line = &bytes[at..stop];
        if line.first().is_some_and(|b| *b == b' ' || *b == b'\t') && !out.is_empty() {
            // A folded continuation belongs to the line before it.
            if let Some(last) = out.last_mut() {
                last.1 = stop;
            }
        } else {
            let name = line
                .iter()
                .position(|b| *b == b':')
                .map(|colon| String::from_utf8_lossy(&line[..colon]).trim().to_ascii_lowercase())
                .unwrap_or_default();
            out.push((at, stop, name));
        }
        at = stop;
    }
    out
}

/// The value of the first header called `name` (any case), unfolded and trimmed; `None` when there is none.
#[must_use]
pub fn get(bytes: &[u8], name: &str) -> Option<String> {
    let (end, _, _) = block(bytes);
    let wanted = name.to_ascii_lowercase();
    let (start, stop, _) = lines(bytes, end).into_iter().find(|(_, _, n)| *n == wanted)?;
    let text = String::from_utf8_lossy(&bytes[start..stop]).into_owned();
    let value = text.split_once(':')?.1;
    let unfolded: Vec<&str> = value.lines().map(str::trim).collect();
    Some(unfolded.join(" ").trim().to_string())
}

/// The message without the headers called any of `names`.
#[must_use]
pub fn remove(bytes: &[u8], names: &[&str]) -> Vec<u8> {
    let (end, _, _) = block(bytes);
    let wanted: Vec<String> = names.iter().map(|n| n.to_ascii_lowercase()).collect();
    let mut out = Vec::with_capacity(bytes.len());
    let mut kept_to = 0;
    for (start, stop, name) in lines(bytes, end) {
        if wanted.contains(&name) {
            out.extend_from_slice(&bytes[kept_to..start]);
            kept_to = stop;
        }
    }
    out.extend_from_slice(&bytes[kept_to..]);
    out
}

/// The message with the header `name: value` once, at the top of the header block, in place of every header of that
/// name it had. A line break in `value` becomes a space.
#[must_use]
pub fn set(bytes: &[u8], name: &str, value: &str) -> Vec<u8> {
    let (_, _, eol) = block(bytes);
    let without = remove(bytes, &[name]);
    let value = value.replace(['\r', '\n'], " ");
    let mut out = format!("{name}: {}{eol}", value.trim()).into_bytes();
    out.extend_from_slice(&without);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const CRLF: &[u8] = b"From: a@b.example\r\nSubject: a long\r\n subject\r\nX-Azlin-Category: social\r\n\r\nBody\r\n";

    #[test]
    fn a_header_is_found_by_any_case_and_its_folded_lines_are_joined() {
        assert_eq!(get(CRLF, "subject").as_deref(), Some("a long subject"));
        assert_eq!(get(CRLF, "x-AZLIN-category").as_deref(), Some("social"));
        assert_eq!(get(CRLF, "to"), None);
        // A header-looking line of the body is no header.
        assert_eq!(get(b"Subject: x\r\n\r\nX-Azlin-Category: social\r\n", "x-azlin-category"), None);
    }

    #[test]
    fn a_header_is_set_at_the_top_replacing_every_one_of_its_name() {
        let once = set(CRLF, "X-Azlin-Category", "promotions");
        assert_eq!(
            once,
            b"X-Azlin-Category: promotions\r\nFrom: a@b.example\r\nSubject: a long\r\n subject\r\n\r\nBody\r\n"
        );
        // Twice is the same as once.
        assert_eq!(set(&once, "X-Azlin-Category", "promotions"), once);
        assert_eq!(get(&set(&once, "X-Azlin-Category", "updates"), "x-azlin-category").as_deref(), Some("updates"));
        let twice = b"X-Azlin-Category: a\r\nFrom: x@y.example\r\nX-Azlin-Category: b\r\n\r\n".to_vec();
        let fixed = set(&twice, "X-Azlin-Category", "c");
        assert_eq!(fixed, b"X-Azlin-Category: c\r\nFrom: x@y.example\r\n\r\n");
    }

    #[test]
    fn a_header_is_removed_with_its_folded_lines_and_nothing_else_changes() {
        let with = b"X-Azlin-Tags: a,\r\n b, c\r\nFrom: a@b.example\r\n\r\nBody\r\n";
        assert_eq!(remove(with, &["x-azlin-tags"]), b"From: a@b.example\r\n\r\nBody\r\n");
        assert_eq!(remove(CRLF, &["to"]), CRLF, "nothing to remove: the same bytes");
        assert_eq!(
            remove(CRLF, &["x-azlin-category", "subject"]),
            b"From: a@b.example\r\n\r\nBody\r\n"
        );
    }

    #[test]
    fn a_file_with_bare_line_feeds_gets_bare_line_feeds() {
        let lf = b"From: a@b.example\nSubject: x\n\nBody\n";
        let set_lf = set(lf, "X-Azlin-Category", "forums");
        assert_eq!(set_lf, b"X-Azlin-Category: forums\nFrom: a@b.example\nSubject: x\n\nBody\n");
        assert_eq!(remove(&set_lf, &["x-azlin-category"]), lf);
    }

    #[test]
    fn the_body_is_never_touched_even_when_it_is_binary_or_has_header_looking_lines() {
        let mut msg = b"Subject: x\r\n\r\nX-Azlin-Category: in the body\r\n".to_vec();
        msg.extend_from_slice(&[0xff, 0xfe, 0x00, b'\r', b'\n', 0x80]);
        let set_one = set(&msg, "X-Azlin-Category", "social");
        assert!(set_one.ends_with(&msg[msg.len() - 12..]));
        assert_eq!(remove(&set_one, &["x-azlin-category"]), msg, "the body's own line stays");
    }

    #[test]
    fn a_message_that_is_all_header_and_an_empty_one_are_handled() {
        assert_eq!(set(b"Subject: x\r\n", "X-Azlin-Tags", "a"), b"X-Azlin-Tags: a\r\nSubject: x\r\n");
        assert_eq!(remove(b"X-Azlin-Tags: a\r\n", &["x-azlin-tags"]), b"");
        assert_eq!(set(b"", "X-Azlin-Tags", "a"), b"X-Azlin-Tags: a\n");
        assert_eq!(get(b"", "x"), None);
    }

    #[test]
    fn a_line_break_in_a_value_cannot_make_a_header() {
        let set_one = set(b"Subject: x\r\n\r\nBody", "X-Azlin-Tags", "a\r\nBcc: evil@example.net");
        assert_eq!(get(&set_one, "bcc"), None);
        assert_eq!(get(&set_one, "x-azlin-tags").as_deref(), Some("a  Bcc: evil@example.net"));
    }
}
