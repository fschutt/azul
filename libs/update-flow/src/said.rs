//! Words for a person: a text as it is, or the key of a text that the window has in the language of the reader.

use serde::{Deserialize, Serialize};

use crate::check::short;

/// What a step says.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Said {
    Text(String),
    Key { key: String, args: Vec<(String, String)> },
}

impl Said {
    #[must_use]
    pub fn key(key: &str) -> Said {
        Said::Key { key: short(key), args: Vec::new() }
    }

    /// Adds what stands in the text as `name`. A plain text has no such place and stays as it is.
    #[must_use]
    pub fn with(self, name: &str, value: impl std::fmt::Display) -> Said {
        match self {
            Said::Text(text) => Said::Text(text),
            Said::Key { key, mut args } => {
                args.push((short(name), short(&value.to_string())));
                Said::Key { key, args }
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

/// For a log and a command line. A window looks the key up.
impl std::fmt::Display for Said {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Said::Text(text) => write!(f, "{text}"),
            Said::Key { key, args } => {
                write!(f, "{key}")?;
                args.iter().try_for_each(|(name, value)| write!(f, ", {name}: {value}"))
            }
        }
    }
}

#[cfg(test)]
#[path = "said_test.rs"]
mod tests;
