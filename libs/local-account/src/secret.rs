//! How a program of ours reads a secret: the one way, for every command.
//!
//! A secret is never a value in an argument (every user of the computer can read the list of processes) and never an environment
//! variable (a program that looks at the process can read it). In this order:
//!
//! 1. `-` behind the flag: the standard input, for scripts (`printf %s "$KEY" | azproxy deploy public --key -`).
//! 2. The credential file of systemd, for a service: `LoadCredential=` puts it into the folder that the service gets.
//! 3. The keyring of the system, after the person was there (fingerprint or password). It stays unlocked for five minutes inside one
//!    running program; the next command asks again, and no file keeps a time.
//! 4. A prompt at the terminal that shows none of what is typed, as ssh does.
//!
//! The program gives the keyring, the question for the person and the prompt; this module decides which of them is asked.

use std::{
    fmt,
    io::{self, Read},
    path::PathBuf,
    time::{Duration, Instant},
};

use zeroize::Zeroizing;

use crate::terminal::{Terminal, Typed};

/// The longest secret that is read, from the standard input or a file. A private key in PEM form has a few thousand bytes.
pub const MOST_SECRET_BYTES: usize = 64 * 1024;

/// How long the keyring stays unlocked after the person was there.
pub const UNLOCKED_FOR: Duration = Duration::from_secs(5 * 60);

/// A secret. Its value is in no `Debug` output, and its bytes are zeroed when it is dropped.
pub struct Secret(Zeroizing<String>);

impl Secret {
    #[must_use]
    pub fn expose(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for Secret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Secret(..)")
    }
}

/// The name of a secret, in the keyring and as a credential file: `turso-token`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Name(String);

impl Name {
    /// `None` for a name that could mean another file: only small letters, digits, `-`, `_` and `.`, not at the start.
    #[must_use]
    pub fn parse(text: &str) -> Option<Name> {
        let fine =
            |c: char| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '-' | '_' | '.');
        (!text.is_empty() && text.len() <= 64 && !text.starts_with('.') && text.chars().all(fine))
            .then(|| Name(text.to_string()))
    }

    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// What the command line said about a secret.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Said {
    /// `-`: it comes on the standard input.
    Stdin,
    /// The flag was not given.
    NotSaid,
}

impl Said {
    /// Reads what stands behind a secret's flag.
    ///
    /// # Errors
    ///
    /// [`NoSecret::GivenAsArgument`] for anything but `-`: the value is not looked at.
    pub fn of_argument(value: Option<&str>) -> Result<Said, NoSecret> {
        match value {
            None => Ok(Said::NotSaid),
            Some("-") => Ok(Said::Stdin),
            Some(_) => Err(NoSecret::GivenAsArgument),
        }
    }
}

/// Where a secret was read from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
    Stdin,
    CredentialFile,
    Keyring,
    Prompt,
}

/// Why there is no secret.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NoSecret {
    /// A value stood in the argument list. It has to be taken as known to others: make a new one.
    GivenAsArgument,
    Empty(Source),
    TooLong(Source),
    /// Bytes that are no UTF-8 text.
    NotText(Source),
    /// It is there and cannot be read.
    Unreadable(Source, io::ErrorKind),
    /// The keyring failed; its words.
    KeyringFailed(String),
    /// The person was asked to show that they are there, and did not.
    NotConfirmed,
    /// Nobody can be asked here: no terminal.
    NobodyToAsk,
    /// The terminal cannot hide what is typed.
    CannotHide,
    /// Ctrl-C, Ctrl-D or an empty line at the prompt.
    Closed,
    NoAnswer,
}

impl fmt::Display for NoSecret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            NoSecret::GivenAsArgument => f.write_str("a secret is not taken as an argument: write - and give it on the standard input"),
            NoSecret::Empty(from) => write!(f, "the secret from {from} is empty"),
            NoSecret::TooLong(from) => write!(f, "the secret from {from} is longer than {MOST_SECRET_BYTES} bytes"),
            NoSecret::NotText(from) => write!(f, "the secret from {from} is no text"),
            NoSecret::Unreadable(from, kind) => write!(f, "{from} cannot be read: {kind}"),
            NoSecret::KeyringFailed(words) => write!(f, "the keyring failed: {words}"),
            NoSecret::NotConfirmed => f.write_str("it was not confirmed that you are there"),
            NoSecret::NobodyToAsk => f.write_str("there is no terminal to ask on: write - and give the secret on the standard input"),
            NoSecret::CannotHide => f.write_str("this terminal cannot hide what is typed: write - and give the secret on the standard input"),
            NoSecret::Closed => f.write_str("no secret was typed"),
            NoSecret::NoAnswer => f.write_str("nobody answered the question"),
        }
    }
}

impl fmt::Display for Source {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Source::Stdin => "the standard input",
            Source::CredentialFile => "the credential file",
            Source::Keyring => "the keyring",
            Source::Prompt => "the prompt",
        })
    }
}

/// What the keyring has under a name.
pub enum Kept {
    Found(Zeroizing<String>),
    Missing,
    /// It could not be asked or read. This is not the same as [`Kept::Missing`]: nobody is prompted over it.
    Failed(String),
}

pub trait Keyring {
    /// Whether there is an entry of this name. Unlocks nothing and reads no value.
    fn has(&self, name: &Name) -> Result<bool, String>;
    fn read(&self, name: &Name) -> Kept;
}

/// Whether the person showed that they are there.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum There {
    Yes,
    No,
    /// This computer has no way to ask (no fingerprint reader and no password dialog): the secret is typed instead.
    NoWay,
}

pub trait Presence {
    /// Asks by fingerprint or password. `why` is shown to the person.
    fn confirm(&mut self, why: &str) -> There;
}

/// Until when the person does not have to be asked again. A program that lives longer than one command keeps one of these.
#[derive(Clone, Copy, Debug, Default)]
pub struct Unlocked(Option<Instant>);

impl Unlocked {
    #[must_use]
    pub fn holds(&self, now: Instant) -> bool {
        self.0
            .is_some_and(|since| now.saturating_duration_since(since) < UNLOCKED_FOR)
    }
}

pub trait Prompt {
    /// Asks for a line that is not shown.
    fn ask_hidden(&mut self, question: &str) -> Result<Zeroizing<String>, NoSecret>;
}

/// The terminal of this run; `None`: there is none.
pub struct AtTerminal {
    pub terminal: Option<Terminal>,
    pub patience: Duration,
}

impl Prompt for AtTerminal {
    fn ask_hidden(&mut self, question: &str) -> Result<Zeroizing<String>, NoSecret> {
        let Some(terminal) = self.terminal.as_mut() else {
            return Err(NoSecret::NobodyToAsk);
        };
        match terminal.ask_hidden(question, self.patience) {
            Typed::Password(text) => Ok(text),
            Typed::Closed => Err(NoSecret::Closed),
            Typed::NoAnswer => Err(NoSecret::NoAnswer),
            Typed::Broken => Err(NoSecret::CannotHide),
        }
    }
}

/// The standard input of the program.
pub struct Stdin<'a> {
    pub read: &'a mut dyn Read,
    /// A person types into it: what they type would be shown, so the hidden prompt asks instead.
    pub is_terminal: bool,
}

/// What a program has for reading secrets. It is made once, in `main`.
pub struct Ways<'a> {
    pub stdin: Stdin<'a>,
    /// The folder of the service's credentials, which systemd names in `CREDENTIALS_DIRECTORY` (a path, no secret).
    pub credentials: Option<PathBuf>,
    pub keyring: &'a dyn Keyring,
    pub presence: &'a mut dyn Presence,
    pub prompt: &'a mut dyn Prompt,
    pub unlocked: Unlocked,
}

impl Ways<'_> {
    /// The secret `name`. `what` is how a person calls it ("the token of the database"); `now` is this moment.
    ///
    /// # Errors
    ///
    /// Why there is none. A source that is there and fails ends the search: the next one is not asked in its place.
    pub fn read(
        &mut self,
        name: &Name,
        what: &str,
        said: Said,
        now: Instant,
    ) -> Result<(Secret, Source), NoSecret> {
        match said {
            Said::Stdin if self.stdin.is_terminal => return self.ask(what),
            Said::Stdin => return from_bytes(&mut *self.stdin.read, Source::Stdin),
            Said::NotSaid => {}
        }
        if let Some(folder) = &self.credentials {
            match std::fs::File::open(folder.join(name.as_str())) {
                Ok(mut file) => return from_bytes(&mut file, Source::CredentialFile),
                Err(e) if e.kind() == io::ErrorKind::NotFound => {}
                Err(e) => return Err(NoSecret::Unreadable(Source::CredentialFile, e.kind())),
            }
        }
        if self.keyring.has(name).map_err(NoSecret::KeyringFailed)? {
            let there = if self.unlocked.holds(now) {
                There::Yes
            } else {
                let there = self.presence.confirm(&format!("read {what}"));
                if there == There::Yes {
                    self.unlocked = Unlocked(Some(now));
                }
                there
            };
            match there {
                There::Yes => match self.keyring.read(name) {
                    Kept::Found(value) => return checked(value, Source::Keyring),
                    // gone since it was seen
                    Kept::Missing => {}
                    Kept::Failed(words) => return Err(NoSecret::KeyringFailed(words)),
                },
                There::No => return Err(NoSecret::NotConfirmed),
                There::NoWay => {}
            }
        }
        self.ask(what)
    }

    fn ask(&mut self, what: &str) -> Result<(Secret, Source), NoSecret> {
        let typed = self.prompt.ask_hidden(&format!("{what} (not shown): "))?;
        checked(typed, Source::Prompt)
    }
}

fn checked(value: Zeroizing<String>, from: Source) -> Result<(Secret, Source), NoSecret> {
    if value.is_empty() {
        Err(NoSecret::Empty(from))
    } else if value.len() > MOST_SECRET_BYTES {
        Err(NoSecret::TooLong(from))
    } else {
        Ok((Secret(value), from))
    }
}

/// Reads all of `read`, with one line end at the end taken off.
fn from_bytes(read: &mut dyn Read, from: Source) -> Result<(Secret, Source), NoSecret> {
    // the whole room from the start: a buffer that grows would leave copies behind
    let mut bytes = Zeroizing::new(vec![0_u8; MOST_SECRET_BYTES + 3]);
    let mut length = 0;
    loop {
        match read.read(&mut bytes[length..]) {
            Ok(0) => break,
            Ok(n) => length += n,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            Err(e) => return Err(NoSecret::Unreadable(from, e.kind())),
        }
        if length == bytes.len() {
            return Err(NoSecret::TooLong(from));
        }
    }
    let mut end = length;
    if bytes[..end].ends_with(b"\n") {
        end -= 1;
        if bytes[..end].ends_with(b"\r") {
            end -= 1;
        }
    }
    let text = std::str::from_utf8(&bytes[..end]).map_err(|_| NoSecret::NotText(from))?;
    checked(Zeroizing::new(text.to_string()), from)
}

#[cfg(test)]
#[path = "secret_test.rs"]
mod tests;
