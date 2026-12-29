//! Words that a server wrote, for a terminal or a window.

use serde::{Deserialize, Serialize};

/// The longest text of one line.
const MOST: usize = 1000;

/// One line that the server printed, without the signs that move a cursor, change colours or turn the order of the text around them, and with at most 1000
/// signs. `"\u{1b}[31mred\u{202e}"` becomes `"[31mred"`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct Text(String);

/// The text is no [`Text`]: something on its way did not take the signs out.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NotPlain;

impl std::fmt::Display for NotPlain {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("a text with control signs, or a long one")
    }
}

impl Text {
    /// Takes out what does not belong, and cuts the rest.
    #[must_use]
    pub fn of(text: &str) -> Text {
        Text(text.chars().filter(|sign| is_plain(*sign)).take(MOST).collect())
    }

    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

fn is_plain(sign: char) -> bool {
    // the second part are signs that are not seen but turn the order of the text around them, for example U+202E
    !sign.is_control() && !matches!(sign, '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{feff}')
}

impl TryFrom<String> for Text {
    type Error = NotPlain;

    fn try_from(text: String) -> Result<Text, NotPlain> {
        if text.chars().all(is_plain) && text.chars().count() <= MOST { Ok(Text(text)) } else { Err(NotPlain) }
    }
}

impl From<Text> for String {
    fn from(text: Text) -> String {
        text.0
    }
}

impl std::fmt::Display for Text {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

#[cfg(test)]
#[path = "text_test.rs"]
mod tests;
