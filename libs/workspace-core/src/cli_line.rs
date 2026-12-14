//! A command as one line for a terminal: what a button of the window equals.
//!
//! Every action of the pages and runners screens that the programs `azproxy` and `azci` have a verb for
//! can show that verb, so that a person can do the same in a terminal. The line is made here from the plan of the
//! action (never from the screen), quoted for a POSIX shell, and holds no secret: a link of a preview, a key, a
//! token are never part of a command (a key is named by its file).

/// A command being written: words that are fixed, and arguments that are quoted when they need it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Line {
    parts: Vec<String>,
}

impl Line {
    /// A line for this program (`azproxy`).
    #[must_use]
    pub fn new(program: &str) -> Line {
        Line { parts: vec![program.to_string()] }
    }

    /// A fixed word: a verb or a flag (`rollout`, `--site`).
    #[must_use]
    pub fn word(mut self, word: &str) -> Line {
        self.parts.push(word.to_string());
        self
    }

    /// An argument that came from outside (a host, a file): quoted when it has to be.
    #[must_use]
    pub fn arg(mut self, text: &str) -> Line {
        self.parts.push(quote(text));
        self
    }

    /// A flag and its argument.
    #[must_use]
    pub fn flag(self, flag: &str, text: &str) -> Line {
        self.word(flag).arg(text)
    }

    /// A flag and a number.
    #[must_use]
    pub fn number(self, flag: &str, value: impl std::fmt::Display) -> Line {
        self.word(flag).word(&value.to_string())
    }

    /// The line.
    #[must_use]
    pub fn finish(&self) -> String {
        self.parts.join(" ")
    }
}

/// `text` as one word of a POSIX shell: as it is when it holds only plain characters, else in single quotes.
#[must_use]
pub fn quote(text: &str) -> String {
    let plain = !text.is_empty() && text.chars().all(|c| c.is_ascii_alphanumeric() || "_-./:@=%+,".contains(c));
    if plain {
        text.to_string()
    } else {
        format!("'{}'", text.replace('\'', "'\\''"))
    }
}

#[cfg(test)]
#[path = "cli_line_test.rs"]
mod cli_line_test;
