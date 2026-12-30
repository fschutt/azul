//! Text of somebody else or a long id, cut to fit a line: one cut for every message, table and record of azci.

use azlin_local_account::signs;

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

/// A size for a line, one decimal in the unit that fits: `512 B`, `97.7 KiB`, `3.0 MiB`, `1.5 GiB`, `2.0 TiB`.
pub fn size(bytes: u64) -> String {
    let units = ["KiB", "MiB", "GiB", "TiB"];
    if bytes < 1024 {
        return format!("{bytes} B");
    }
    let mut value = bytes as f64 / 1024.0;
    let mut unit = 0;
    while unit + 1 < units.len() && (value * 10.0).round() >= 10_240.0 {
        value /= 1024.0;
        unit += 1;
    }
    format!("{value:.1} {}", units[unit])
}

/// Whether a text that has the character is more than one line, or can be shown in another order than it is read.
pub fn is_no_part_of_a_line(c: char) -> bool {
    signs::breaks(c) || signs::turns(c)
}

/// `text` on one line for a person, at most `most` characters of it: one space stands for a row of signs that are not seen as what they are
/// ([`signs::is_unseen`]), and the ends are trimmed. It is not the text any more: what azci reads back is a [`record_line`].
pub fn one_line(text: &str, most: usize) -> String {
    let line: String = signs::seen(text).take(most).collect();
    line.trim().to_string()
}

/// `text` as a line of a file that azci reads back: a control character is a space, and everything else stays, so the folder that it names is still that folder.
pub fn record_line(text: &str) -> String {
    text.replace(char::is_control, " ")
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
