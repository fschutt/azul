//! The signs that a person does not see as what they are.
//!
//! A question holds words of others: the name of a folder, of a repository, of a program. A window draws some signs as a new line, some as nothing, and some
//! turn the text around them. Two hundred of the first kind in the name of a folder put the command behind it below the edge of the window, and the person
//! says yes to a question of which he saw the half.
//!
//! A log and a name in a list get a blank for them ([`seen`]). A question is stricter ([`written_out`]): it holds only letters whose width is known, so it is known
//! too how many lines it has. There is always one more sign that is wider than one thinks.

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

/// How wide a dialog draws a sign.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Width {
    /// In halves of the letter that is as wide as the letters of a sentence are on average.
    Halves(usize),
    NotKnown,
}

/// The letters that names in a question have. Measured with the font of macOS in 11 and 13 points, and rounded up; the widest of the last kind are \u{152} and \u{40a}.
pub fn width(sign: char) -> Width {
    match sign {
        'm' | 'w' | 'M' | 'W' | '@' | '%' => Width::Halves(4),
        'A'..='Z' | '0'..='9' | '#' | '$' | '&' | '+' | '<'..='>' | '^' | '~' => Width::Halves(3),
        ' '..='~' => Width::Halves(2),
        // Japanese, Chinese and Korean
        '\u{3001}' | '\u{3002}' | '\u{3041}'..='\u{3096}' | '\u{30a1}'..='\u{30fc}' | '\u{3400}'..='\u{4dbf}' | '\u{4e00}'..='\u{9fff}' | '\u{ac00}'..='\u{d7a3}' => Width::Halves(4),
        // the soft hyphen lies between the letters with accents
        '\u{ad}' => Width::NotKnown,
        // Latin letters with accents, and Cyrillic
        '\u{a1}'..='\u{17f}' | '\u{218}'..='\u{21b}' | '\u{1e00}'..='\u{1eff}' | '\u{400}'..='\u{45f}' | '\u{48a}'..='\u{4ff}' => Width::Halves(5),
        // Greek
        '\u{370}'..='\u{3ff}' if sign.is_alphanumeric() => Width::Halves(5),
        // the dashes, the quotation marks and the three dots of our own sentences
        '\u{2010}'..='\u{2014}' | '\u{2018}'..='\u{201a}' | '\u{201c}'..='\u{201e}' | '\u{2026}' => Width::Halves(5),
        _ => Width::NotKnown,
    }
}

/// `text` with the number of every sign whose width is not known in its place: `shop\u{2028}evil`. So is a line break. What is written out stays as it is the
/// second time.
pub fn written_out(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for sign in text.chars() {
        match width(sign) {
            Width::Halves(_) => out.push(sign),
            Width::NotKnown => out.extend(sign.escape_unicode()),
        }
    }
    out
}

/// A whole question on one line: its own line breaks are blanks, and every other sign is [`written_out`]. The words of others in it are written out before they
/// come into it.
pub fn question(text: &str) -> String {
    written_out(&text.split_ascii_whitespace().collect::<Vec<_>>().join(" "))
}

#[cfg(test)]
#[path = "signs_test.rs"]
mod tests;
