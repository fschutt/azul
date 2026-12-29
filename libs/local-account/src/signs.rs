//! The signs that a person does not see as what they are.
//!
//! A question holds words of others: the name of a folder, of a repository, of a program. A window draws some signs as a new line, some as nothing, and some
//! turn the text around them. Two hundred of the first kind in the name of a folder put the command behind it below the edge of the window, and the person
//! says yes to a question of which he saw the half. So a blank stands for each of them, and one blank for a row of them.

/// A control character (the line breaks of old printers and of mainframes are some: U+000B, U+000C, U+0085), and the two signs that Unicode has for the end of a line
/// and of a paragraph.
pub fn breaks(c: char) -> bool {
    c.is_control() || matches!(c, '\u{2028}' | '\u{2029}')
}

/// A mark that turns the direction of the text around it. With one a line can be shown in another order than it is read.
pub fn turns(c: char) -> bool {
    matches!(c, '\u{61c}' | '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
}

/// A sign without ink: it has no width, or it is a gap that is no space. These are the blanks of Unicode, what it lists as `Default_Ignorable_Code_Point`
/// (DerivedCoreProperties.txt), the marks of an annotation, and the Braille pattern without a dot.
pub fn has_no_ink(c: char) -> bool {
    let is_ignored = matches!(
        c,
        '\u{ad}' | '\u{34f}' | '\u{61c}' | '\u{115f}' | '\u{1160}' | '\u{17b4}' | '\u{17b5}' | '\u{180b}'..='\u{180f}' | '\u{200b}'..='\u{200f}'
            | '\u{202a}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{3164}' | '\u{fe00}'..='\u{fe0f}' | '\u{feff}' | '\u{ffa0}' | '\u{fff0}'..='\u{fff8}'
            | '\u{1bca0}'..='\u{1bca3}' | '\u{1d173}'..='\u{1d17a}' | '\u{e0000}'..='\u{e0fff}'
    );
    is_ignored || (c != ' ' && c.is_whitespace()) || matches!(c, '\u{fff9}'..='\u{fffb}' | '\u{2800}')
}

/// Whether a person does not see the sign as what it is.
pub fn is_unseen(c: char) -> bool {
    breaks(c) || turns(c) || has_no_ink(c)
}

/// The signs of `text`, with one blank for each row of those that are not seen.
pub fn seen(text: &str) -> impl Iterator<Item = char> + '_ {
    // whether the blank for such a row was the last one that came out
    let mut in_a_row = false;
    text.chars().filter_map(move |c| {
        let is_a_gap = is_unseen(c) || (in_a_row && c == ' ');
        let shown = match (is_a_gap, in_a_row) {
            (false, _) => Some(c),
            (true, false) => Some(' '),
            (true, true) => None,
        };
        in_a_row = is_a_gap;
        shown
    })
}

#[cfg(test)]
#[path = "signs_test.rs"]
mod tests;
