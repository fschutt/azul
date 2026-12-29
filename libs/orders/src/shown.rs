//! Words of others in an answer.

use serde::{Deserialize, Serialize};

/// Letters that show nothing: a person reads the same words with and without them. The list is the property `Default_Ignorable_Code_Point` of Unicode.
/// Behind it come the line breaks of Unicode, the letters that turn the direction of the text round, and the marks for notes between the lines.
static NOTHING_TO_SEE: [(char, char); 22] = [
    ('\u{ad}', '\u{ad}'),
    ('\u{34f}', '\u{34f}'),
    ('\u{61c}', '\u{61c}'),
    ('\u{115f}', '\u{1160}'),
    ('\u{17b4}', '\u{17b5}'),
    ('\u{180b}', '\u{180f}'),
    ('\u{200b}', '\u{200f}'),
    ('\u{202a}', '\u{202e}'),
    ('\u{2060}', '\u{206f}'),
    ('\u{3164}', '\u{3164}'),
    ('\u{fe00}', '\u{fe0f}'),
    ('\u{feff}', '\u{feff}'),
    ('\u{ffa0}', '\u{ffa0}'),
    ('\u{fff0}', '\u{fff8}'),
    ('\u{1bca0}', '\u{1bca3}'),
    ('\u{1d173}', '\u{1d17a}'),
    ('\u{e0000}', '\u{e0fff}'),
    ('\u{2028}', '\u{2029}'),
    ('\u{fff9}', '\u{fffb}'),
    // spaces that look like none, or like many
    ('\u{2000}', '\u{200a}'),
    ('\u{202f}', '\u{202f}'),
    ('\u{205f}', '\u{205f}'),
];

/// Words that somebody else wrote, for example the name of an app password or of a partition. They are shown as text and trusted with nothing. A longer
/// text is cut after 254 letters. What is no letter to see is a space: a line break, a letter without width, one that turns the direction round. So a
/// partition with the name `EMPTY` and forty line breaks does not push the size of the disk out of the question that a person answers.
///
/// Both sides do this. The app does it again when it reads an answer, because the server can be one that somebody took over.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(from = "String", into = "String")]
pub struct Shown(String);

fn is_seen(letter: char) -> bool {
    !letter.is_control() && !NOTHING_TO_SEE.iter().any(|(first, last)| (*first..=*last).contains(&letter))
}

impl From<String> for Shown {
    fn from(text: String) -> Shown {
        Shown(text.chars().take(254).map(|letter| if is_seen(letter) { letter } else { ' ' }).collect())
    }
}

impl From<&str> for Shown {
    fn from(text: &str) -> Shown {
        Shown::from(text.to_string())
    }
}

impl From<Shown> for String {
    fn from(shown: Shown) -> String {
        shown.0
    }
}

impl Shown {
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

#[cfg(test)]
#[path = "shown_test.rs"]
mod shown_test;
