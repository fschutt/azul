//! What an app writes to its output about somebody's links and words.
//!
//! The output of a program is kept: Linux puts it into the journal, a person sends it in when something is broken. So a link is
//! written there without the part behind `#` (the secret that opens the room or the share), an address out of a mail only with its
//! server (the rest says who opened the mail), and what somebody wrote only with its length:
//!
//! ```text
//! AZMEET_LINK azlin://meet/7f3a#...
//! AZMEET_CHAT Ada: (23 characters)
//! ```
//!
//! A test script steers the app and reads whole links and texts from these lines. It starts the app with `AZ_DEBUG` or `AZ_E2E`, as it
//! needs one of the two to press a button at all: then the lines are whole.

/// The longest link in a log, in characters.
const LINK_MAX: usize = 200;

/// Who reads the lines an app writes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reader {
    /// A test script: links and texts are whole.
    Script,
    /// Everything else: secrets and texts stay out.
    Log,
}

impl Reader {
    /// The reader of this run: a script when `AZ_DEBUG` or `AZ_E2E` is set.
    #[must_use]
    pub fn now() -> Self {
        Self::of(["AZ_DEBUG", "AZ_E2E"].into_iter().any(|name| std::env::var_os(name).is_some()))
    }

    const fn of(steered: bool) -> Self {
        if steered {
            Self::Script
        } else {
            Self::Log
        }
    }

    /// A link of a room, a share or a meeting: for a log without what stands behind `#` or `?`.
    #[must_use]
    pub fn link(self, link: &str) -> String {
        match self {
            Self::Script => one_line(link),
            Self::Log => {
                let open = link.find(['#', '?']).map_or(link, |end| &link[..end]);
                let mut said: String = one_line(open).chars().take(LINK_MAX).collect();
                if open.len() < link.len() {
                    said.push_str("#...");
                }
                said
            }
        }
    }

    /// An address that a mail names (a picture, a font): for a log only its server.
    #[must_use]
    pub fn address(self, address: &str) -> String {
        match self {
            Self::Script => one_line(address),
            Self::Log => match address.split_once("://") {
                Some((scheme, rest)) => {
                    let place = rest.split(['/', '\\', '?', '#']).next().unwrap_or_default();
                    // `name:password@server`
                    let server = place.rsplit('@').next().unwrap_or_default();
                    let said: String = one_line(&format!("{scheme}://{server}")).chars().take(LINK_MAX).collect();
                    format!("{said}/...")
                }
                None => length(address),
            },
        }
    }

    /// What somebody wrote (a message, a title): for a log only how long it is.
    #[must_use]
    pub fn words(self, words: &str) -> String {
        match self {
            Self::Script => one_line(words),
            Self::Log => length(words),
        }
    }
}

/// [`Reader::link`] for the reader of this run.
#[must_use]
pub fn link(link: &str) -> String {
    Reader::now().link(link)
}

/// [`Reader::address`] for the reader of this run.
#[must_use]
pub fn address(address: &str) -> String {
    Reader::now().address(address)
}

/// [`Reader::words`] for the reader of this run.
#[must_use]
pub fn words(words: &str) -> String {
    Reader::now().words(words)
}

fn length(text: &str) -> String {
    format!("({} characters)", text.chars().count())
}

/// `text` with its control characters written out (`\n`, `\u{1b}`): a message cannot begin a line of its own, which a script would take
/// for a line of the app, and cannot send orders to the terminal.
fn one_line(text: &str) -> String {
    let mut line = String::with_capacity(text.len());
    for c in text.chars() {
        if c.is_control() {
            line.extend(c.escape_default());
        } else {
            line.push(c);
        }
    }
    line
}

#[cfg(test)]
#[path = "said_test.rs"]
mod tests;
