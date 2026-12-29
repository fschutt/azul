//! Text of somebody else, cut to what a line of a window has room for.
//!
//! A cut at a number of bytes can fall inside a letter (an "ü" has two bytes, an emoji four), and Rust ends the program there. A
//! DNS record did that to AzMail: whoever runs the DNS server of a domain chooses the text. So such cuts are made here only.

/// The first `most` letters of `text`, and "…" when there are more.
///
/// Example: `shortened("München", 2)` is "Mü…".
#[must_use]
pub fn shortened(text: &str, most: usize) -> String {
    match text.char_indices().nth(most) {
        None => text.to_string(),
        Some((end, _)) => format!("{}…", &text[..end]),
    }
}

#[cfg(test)]
#[path = "shortened_test.rs"]
mod shortened_test;
