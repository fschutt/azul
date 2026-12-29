//! Words for a person. A command line prints the English sentence. A window looks up the key and shows the text in the language of the reader, for example
//! `mail-no-space` with `need_mb: 900` as "Es fehlen 900 MB."

use serde::{Deserialize, Serialize};

use crate::check::short;

/// What a step says.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Said {
    /// An English sentence alone.
    Text(String),
    /// The key and its values for a window, and the same in English.
    Key { key: String, args: Vec<(String, String)>, text: String },
}

impl Said {
    /// `text` is the whole English sentence, with its values filled in.
    #[must_use]
    pub fn key(key: &str, text: &str) -> Said {
        Said::Key { key: short(key), args: Vec::new(), text: short(text) }
    }

    /// Adds the value that a window puts at `name` in its text. A [`Said::Text`] has no key and stays as it is.
    #[must_use]
    pub fn with(self, name: &str, value: impl std::fmt::Display) -> Said {
        match self {
            Said::Text(text) => Said::Text(text),
            Said::Key { key, mut args, text } => {
                args.push((short(name), short(&value.to_string())));
                Said::Key { key, args, text }
            }
        }
    }
}

impl From<String> for Said {
    fn from(text: String) -> Said {
        Said::Text(short(&text))
    }
}

impl From<&str> for Said {
    fn from(text: &str) -> Said {
        Said::Text(short(text))
    }
}

/// The English sentence, for a log and a command line.
impl std::fmt::Display for Said {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Said::Text(text) | Said::Key { text, .. } => write!(f, "{text}"),
        }
    }
}

#[cfg(test)]
#[path = "said_test.rs"]
mod tests;
