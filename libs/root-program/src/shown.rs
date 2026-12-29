//! Words of others in an answer.

use serde::{Deserialize, Serialize};

/// Words that somebody else wrote, for example the name of an app password. They are shown as text and trusted with nothing. A longer text is cut after
/// 254 characters, and a control character is a space.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(from = "String", into = "String")]
pub struct Shown(String);

impl From<String> for Shown {
    fn from(text: String) -> Shown {
        Shown(text.chars().take(254).map(|letter| if letter.is_control() { ' ' } else { letter }).collect())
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
