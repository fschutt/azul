//! The login keychain of macOS through Apple's own command line tool, for a program that is not signed with a certificate of Apple.
//!
//! macOS names every program that uses a keychain entry: by its team when it is signed with a certificate of Apple, else by the hash of its
//! file (`partitionIdForProcess` in securityd/src/clientid.cpp of Apple's Security sources). So an entry that an ad hoc signed program made
//! belongs to that one build, and the next build gets a dialog instead of the entry. The tool `/usr/bin/security` has a name of its own
//! (`apple-tool:`) that stays, so an entry that it made is read by it without a dialog, whichever build of ours starts it.
//!
//! What this gives: the secret is encrypted on the disk and in backups, and other accounts of the computer do not get it. What it does not
//! give: a program of the same user can start the tool as well and ask it for the entry, as it could read a file with mode 0600 before.
//!
//! The secret goes to the tool over its standard input, as a line of its interactive mode, and comes back over its standard output. It is in no
//! argument, no variable of the environment and no message. The tool starts at its fixed path with an empty environment (its home folder
//! excepted). It gets [`DEADLINE`] to answer; one that shows a dialog is ended then and counts as a refusal. A keychain that is locked is not
//! asked at all ([`SecurityTool::new`]).
//!
//! Every call names the login keychain by its file ([`login_keychain_of`]). Without a name the tool writes into the default keychain and
//! searches the user's list of keychains, and a signing step of a build changes both: the key would go into a temporary keychain that the
//! build deletes afterwards, or would not be found any more.

use std::{
    ffi::OsString,
    io::{Read, Write},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::Arc,
    time::{Duration, Instant},
};

use zeroize::Zeroizing;

use crate::keyring::{hold_entry_of, KeyringError, KeyringStore, Protection, ENTRY_LOCK_WAIT};

/// Where the tool is.
pub const PROGRAM: &str = "/usr/bin/security";
/// How long the tool may take. An answer without a dialog comes in a fraction of a second.
pub const DEADLINE: Duration = Duration::from_secs(10);
/// The longest line of the interactive mode that is sent: the tool reads 4096 bytes.
const MAX_LINE: usize = 4000;
/// The most bytes of an answer that are read: two digits for each byte of an entry.
const MAX_ANSWER: u64 = 64 << 10;

/// The entries of one service, through the tool.
pub struct SecurityTool {
    /// The program, and in a test the script it runs.
    command: Vec<OsString>,
    home: Option<PathBuf>,
    /// The file of the login keychain.
    keychain: Option<PathBuf>,
    service: String,
    deadline: Duration,
    /// The entries are held in every process of this user. A test holds them in its own process and writes no lock into the folder of the user.
    held_everywhere: bool,
    /// Whether the keychain is open, asked without a dialog, before the entry of this name is asked for.
    is_open: IsOpen,
}

/// Says whether the login keychain is open, for the entry of the name it gets.
pub type IsOpen = Arc<dyn Fn(&str) -> bool + Send + Sync>;

/// The file of the login keychain in the home folder `home`.
#[must_use]
pub fn login_keychain_of(home: &Path) -> PathBuf {
    home.join("Library/Keychains/login.keychain-db")
}

/// `path` as one word of the interactive mode: in quotes, because a home folder may have a blank in its name. `None`: it has a character that
/// ends the word or the line.
fn quoted(path: &str) -> Option<String> {
    (!path.contains(['"', '\\']) && !path.chars().any(char::is_control)).then(|| format!("\"{path}\""))
}

/// What the tool said.
enum Said {
    Done(Zeroizing<Vec<u8>>),
    /// The exit status, the low byte of the answer of the system. `None`: it was ended.
    Refused(Option<i32>),
}

/// Whether the interactive mode reads `text` as one word as it is.
fn plain(text: &str) -> bool {
    !text.is_empty() && text.len() <= 200 && !text.starts_with('-') && text.bytes().all(|b| b.is_ascii_alphanumeric() || b"-_.:/".contains(&b))
}

/// What the exit status `code` means; `None`: there is no such entry. The tool ends with the low byte of the OSStatus.
fn meaning(code: Option<i32>) -> Option<KeyringError> {
    match code {
        // errSecItemNotFound, -25300
        Some(44) => None,
        // errSecInteractionNotAllowed -25308
        Some(36) => Some(KeyringError::NotAsked),
        // errSecAuthFailed -25293
        Some(51) => Some(KeyringError::WrongPassword),
        // errSecUserCanceled -128
        Some(128) => Some(KeyringError::Closed),
        // the tool was ended
        None => Some(KeyringError::Denied),
        // errSecNotAvailable -25291, errSecNoSuchKeychain -25294, errSecNoDefaultKeychain -25307
        Some(53 | 50 | 37) => Some(KeyringError::Unavailable),
        Some(other) => Some(KeyringError::Failed(format!("the login keychain answered {other}"))),
    }
}

/// The text of an entry from the answer of `find-generic-password -w`: the text and a line end, or two hexadecimal digits for each byte when a
/// byte of it cannot be printed (a line end, for example).
fn text_of(answer: &[u8]) -> Option<Zeroizing<String>> {
    let line = answer.strip_suffix(b"\n").unwrap_or(answer);
    let text = std::str::from_utf8(line).ok()?;
    let digits = !text.is_empty() && text.len() % 2 == 0 && text.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b));
    if digits {
        let bytes = Zeroizing::new(azul_crypto::vectors::decode_hex(text)?);
        // printable bytes would have come as they are: then the digits are the text
        if bytes.iter().any(|b| !(0x20..0x7F).contains(b)) {
            return std::str::from_utf8(&bytes).ok().map(|text| Zeroizing::new(text.to_string()));
        }
    }
    Some(Zeroizing::new(text.to_string()))
}

impl SecurityTool {
    /// The entries of `service`. `is_open` says whether the login keychain is open without showing a dialog: a locked one would make the tool
    /// ask for the password.
    #[must_use]
    pub fn new(service: &str, is_open: IsOpen) -> SecurityTool {
        let home = std::env::var_os("HOME").filter(|home| !home.is_empty()).map(PathBuf::from);
        SecurityTool {
            command: vec![PROGRAM.into()],
            keychain: home.as_deref().map(login_keychain_of),
            home,
            service: service.to_string(),
            deadline: DEADLINE,
            held_everywhere: true,
            is_open,
        }
    }

    /// Whether the entry `key` can be asked for: the file of the login keychain as text.
    fn check(&self, key: &str) -> Result<&str, KeyringError> {
        if !plain(&self.service) || !plain(key) {
            return Err(KeyringError::Failed(String::from("the name of the entry has characters that the login keychain is not asked with")));
        }
        // a keychain that is not there is no keychain with nothing in it, which is what the tool would say
        let keychain = self.keychain.as_deref().filter(|file| file.is_file()).ok_or(KeyringError::Unavailable)?;
        let keychain = keychain.to_str().ok_or(KeyringError::Unavailable)?;
        if (self.is_open)(key) {
            Ok(keychain)
        } else {
            Err(KeyringError::Denied)
        }
    }

    fn run(&self, args: &[&str], input: &[u8]) -> Result<Said, KeyringError> {
        let failed = |what: &str| KeyringError::Failed(format!("{PROGRAM} {what}"));
        let (program, before) = self.command.split_first().ok_or_else(|| failed("is not there"))?;
        let mut command = Command::new(program);
        command.args(before).args(args).env_clear().stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null());
        if let Some(home) = &self.home {
            command.env("HOME", home);
        }
        let mut child = command.spawn().map_err(|_| failed("could not be started"))?;
        let reader = child.stdout.take().map(|out| {
            std::thread::spawn(move || {
                // room from the start: a buffer that grows leaves copies behind
                let mut answer = Zeroizing::new(Vec::with_capacity(MAX_ANSWER as usize + 1));
                out.take(MAX_ANSWER + 1).read_to_end(&mut answer).map(|_| answer)
            })
        });
        // the pipe takes a line whole, and is closed when it goes out of scope: the end of the input ends the interactive mode
        let sent = child.stdin.take().is_some_and(|mut to| to.write_all(input).is_ok());
        let code = wait(&mut child, self.deadline);
        let answer = reader.and_then(|reader| reader.join().ok()).and_then(Result::ok);
        match (code, answer) {
            (Some(Some(0)), Some(answer)) if (sent || input.is_empty()) && answer.len() as u64 <= MAX_ANSWER => Ok(Said::Done(answer)),
            (Some(Some(0)), _) => Err(failed("did not answer whole")),
            (Some(code), _) => Ok(Said::Refused(code)),
            (None, _) => Ok(Said::Refused(None)),
        }
    }
}

/// The exit status of `child` (the inner `None`: a signal ended it); `None` when it was still there at the deadline and was ended.
fn wait(child: &mut Child, deadline: Duration) -> Option<Option<i32>> {
    let until = Instant::now() + deadline;
    loop {
        match child.try_wait() {
            Ok(Some(status)) => return Some(status.code()),
            Ok(None) if Instant::now() < until => std::thread::sleep(Duration::from_millis(10)),
            Ok(None) | Err(_) => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
        }
    }
}

impl KeyringStore for SecurityTool {
    fn get(&self, key: &str) -> Result<Option<String>, KeyringError> {
        let keychain = self.check(key)?;
        match self.run(&["find-generic-password", "-s", &self.service, "-a", key, "-w", keychain], b"")? {
            Said::Done(answer) => text_of(&answer)
                .map(|text| Some(text.to_string()))
                .ok_or_else(|| KeyringError::Failed(String::from("the entry in the login keychain is not text"))),
            Said::Refused(code) => meaning(code).map_or(Ok(None), Err),
        }
    }

    fn set(&self, key: &str, secret: &str) -> Result<(), KeyringError> {
        let keychain = self.check(key)?;
        let keychain = quoted(keychain).ok_or(KeyringError::Unavailable)?;
        let digits = Zeroizing::new(azul_crypto::vectors::encode_hex(secret.as_bytes()));
        let mut line = Zeroizing::new(String::with_capacity(MAX_LINE + digits.len() + keychain.len()));
        line.push_str(&format!("add-generic-password -U -s {} -a {key} -X ", self.service));
        line.push_str(&digits);
        line.push(' ');
        line.push_str(&keychain);
        line.push('\n');
        if line.len() > MAX_LINE {
            return Err(KeyringError::Failed(String::from("the secret is longer than the login keychain is given")));
        }
        match self.run(&["-i"], line.as_bytes())? {
            Said::Done(_) => Ok(()),
            Said::Refused(code) => Err(meaning(code).unwrap_or_else(|| KeyringError::Failed(String::from("the login keychain did not take the entry")))),
        }
    }

    fn delete(&self, key: &str) -> Result<(), KeyringError> {
        let keychain = self.check(key)?;
        match self.run(&["delete-generic-password", "-s", &self.service, "-a", key, keychain], b"")? {
            Said::Done(_) => Ok(()),
            Said::Refused(code) => meaning(code).map_or(Ok(()), Err),
        }
    }

    fn protection(&self) -> Protection {
        Protection::Os
    }

    fn hold(&self, key: &str) -> Result<crate::lock::HeldLock, KeyringError> {
        if self.held_everywhere {
            return hold_entry_of(&self.service, key);
        }
        crate::lock::in_process(key, ENTRY_LOCK_WAIT).map_err(|e| KeyringError::Failed(e.to_string()))
    }
}

#[cfg(all(test, unix))]
#[path = "security_tool_test.rs"]
mod tests;
