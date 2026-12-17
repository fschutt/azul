//! Text of somebody else or a long id, cut to fit a line: one cut for every message, table and record of azci.

/// The first `most` bytes of `text`; the whole text when it is shorter or when `most` falls inside a character.
pub fn head(text: &str, most: usize) -> &str {
    text.get(..most).unwrap_or(text)
}

/// The first 12 characters of an id, a digest or a hash, as a line shows it.
pub fn id12(id: &str) -> &str {
    head(id, 12)
}

/// The first 8 characters of a commit hash or a digest, as a line shows it.
pub fn id8(id: &str) -> &str {
    head(id, 8)
}

/// The first `most` characters of `text` on one line: a control character is a space and the ends are trimmed.
pub fn one_line(text: &str, most: usize) -> String {
    let line: String = text.chars().take(most).map(|c| if c.is_control() { ' ' } else { c }).collect();
    line.trim().to_string()
}

/// `text` when it has at most `most` characters; else the first `most - 3` characters and three dots, `most` characters in all.
pub fn cut(text: &str, most: usize) -> String {
    if text.chars().count() <= most {
        return text.to_string();
    }
    if most <= 3 {
        return text.chars().take(most).collect();
    }
    let kept: String = text.chars().take(most - 3).collect();
    format!("{kept}...")
}

/// The same cut for a limit in bytes: the text itself when it has at most `most` bytes; else the longest start of it that leaves
/// room for three dots, cut at a character.
pub fn cut_bytes(text: &str, most: usize) -> String {
    if text.len() <= most {
        return text.to_string();
    }
    let mut end = if most <= 3 { most } else { most - 3 };
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    if most <= 3 {
        return text[..end].to_string();
    }
    format!("{}...", &text[..end])
}

/// The first line of a text for a table: at most `most` characters of it, and ` ...` when more of the text follows.
pub fn first_line(text: &str, most: usize) -> String {
    let mut lines = text.lines();
    let line = lines.next().unwrap_or("");
    let mut shown: String = line.chars().take(most).collect();
    if line.chars().count() > most || lines.any(|rest| !rest.trim().is_empty()) {
        shown.push_str(" ...");
    }
    shown
}

#[cfg(test)]
#[path = "textfmt_test.rs"]
mod tests;
