//! The script that runs on the server, the line that starts it, and what its answer means.

use zeroize::Zeroizing;

/// The part that is the same for every server.
pub(crate) const SETUP: &str = include_str!("setup.ps1");
/// Stands between the script and its data.
const MARK: &str = "#data";

/// What is typed on the server. PowerShell reads the script out of our folder and runs the part before the data. `iex` runs a text, so the setting
/// that forbids script FILES is of no matter.
pub(crate) const START: &str = "iex (([IO.File]::ReadAllText('\\\\tsclient\\azci\\azci.ps1') -split '#data')[0])";

/// [`START`] as it is typed into "Run" or into a console.
#[must_use]
pub fn typed_line() -> String {
    format!("powershell -NoProfile -Command \"{START}\"")
}

/// A line that ends the script early would count as its own end: at most this many bytes go into the file.
const MOST_LINE: usize = 4096;

/// What the server has to do.
#[derive(Clone)]
pub struct Job {
    /// One line of PowerShell. It runs with the rights of the administrator.
    line: String,
    /// Another password for the account that is signed in, set before the line runs.
    new_password: Option<Zeroizing<String>>,
    /// After this many seconds the line is ended.
    seconds: u32,
}

impl std::fmt::Debug for Job {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let password = if self.new_password.is_some() { "(a new one)" } else { "(stays)" };
        f.debug_struct("Job").field("line", &self.line).field("password", &password).field("seconds", &self.seconds).finish()
    }
}

/// Why a [`Job`] is none.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NoJob {
    /// The line is empty, longer than 4096 bytes, or has a line break in it.
    Line,
    /// The new password is empty, longer than 127 signs, or has a control sign in it.
    Password,
}

impl Job {
    /// # Errors
    ///
    /// [`NoJob`]: what the server could not take.
    pub fn new(line: &str, new_password: Option<Zeroizing<String>>, seconds: u32) -> Result<Job, NoJob> {
        if line.trim().is_empty() || line.len() > MOST_LINE || line.chars().any(char::is_control) {
            return Err(NoJob::Line);
        }
        if new_password.as_ref().is_some_and(|new| new.is_empty() || new.chars().count() > 127 || new.chars().any(char::is_control)) {
            return Err(NoJob::Password);
        }
        Ok(Job { line: line.to_string(), new_password, seconds })
    }

    /// The file `azci.ps1` for this job. `secret` is false after the server has said what it did with the new password.
    pub(crate) fn file(&self, secret: bool) -> Zeroizing<Vec<u8>> {
        let mut file = Zeroizing::new(Vec::with_capacity(SETUP.len() + 2 * MOST_LINE + 1024));
        file.extend_from_slice(SETUP.as_bytes());
        file.extend_from_slice(MARK.as_bytes());
        let mut value = |name: &str, text: &str| {
            file.extend_from_slice(b"\n");
            file.extend_from_slice(name.as_bytes());
            file.extend_from_slice(b"=");
            let coded = Zeroizing::new(base64(text.as_bytes()));
            file.extend_from_slice(coded.as_bytes());
        };
        value("start", START);
        value("line", &self.line);
        value("seconds", &self.seconds.to_string());
        if let Some(new) = self.new_password.as_ref().filter(|_| secret) {
            value("new", new);
        }
        file.extend_from_slice(b"\n");
        file
    }

    /// How long the line may run.
    pub(crate) fn seconds(&self) -> u32 {
        self.seconds
    }

    #[must_use]
    pub(crate) fn has_new_password(&self) -> bool {
        self.new_password.is_some()
    }
}

/// Base64 with the usual signs and `=` at the end. The text it is made of can be a password, so no other crate gets to see it.
pub(crate) fn base64(bytes: &[u8]) -> String {
    const SIGNS: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut text = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for part in bytes.chunks(3) {
        let number = part.iter().fold(0u32, |number, byte| (number << 8) | u32::from(*byte)) << (8 * (3 - part.len()));
        for place in 0..4 {
            if place <= part.len() {
                let six = (number >> (18 - 6 * place)) & 63;
                text.push(char::from(SIGNS[six as usize]));
            } else {
                text.push('=');
            }
        }
    }
    text
}

/// One line of the answer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Said {
    Started,
    /// Windows asks whether the script may have the rights of the administrator.
    Asking,
    /// That question was answered with no.
    Refused,
    NotAdmin,
    NewPasswordDone,
    NewPasswordRefused,
    Running,
    /// Something that the line printed.
    Text(String),
    End(i32),
    Late,
    Broken,
    /// A line that the script does not write.
    Unknown,
}

/// The longest text of one line that is passed on.
const MOST_TEXT: usize = 1000;

/// One line that a server wrote, for a terminal or a window: signs that move the cursor or change colours are taken out.
fn plain(text: &str) -> String {
    text.chars().filter(|sign| !sign.is_control() && !is_format(*sign)).take(MOST_TEXT).collect()
}

/// Signs that are not seen but turn the order of the text around them, for example U+202E.
fn is_format(sign: char) -> bool {
    matches!(sign, '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{feff}')
}

impl Said {
    pub(crate) fn of(line: &str) -> Said {
        let line = line.trim_end_matches('\r');
        if let Some(text) = line.strip_prefix("| ") {
            return Said::Text(plain(text));
        }
        if let Some(code) = line.strip_prefix("AZ-RDP=end ") {
            return code.parse().map_or(Said::Unknown, Said::End);
        }
        match line {
            "AZ-RDP=started" => Said::Started,
            "AZ-RDP=asking" => Said::Asking,
            "AZ-RDP=refused" => Said::Refused,
            "AZ-RDP=not-admin" => Said::NotAdmin,
            "AZ-NEW=done" => Said::NewPasswordDone,
            "AZ-NEW=refused" => Said::NewPasswordRefused,
            "AZ-RDP=running" => Said::Running,
            "AZ-RDP=late" => Said::Late,
            "AZ-RDP=broken" => Said::Broken,
            _ => Said::Unknown,
        }
    }
}

/// Reads the answer as it grows. A line counts when its end is there.
#[derive(Debug, Default)]
pub(crate) struct Reader {
    at: usize,
}

impl Reader {
    pub(crate) fn next(&mut self, answer: &[u8]) -> Option<Said> {
        let rest = answer.get(self.at..)?;
        let end = rest.iter().position(|byte| *byte == b'\n')?;
        self.at += end + 1;
        Some(Said::of(&String::from_utf8_lossy(&rest[..end])))
    }
}

#[cfg(test)]
#[path = "script_test.rs"]
mod script_test;
