//! The bridge as a device of an account on Azlin servers.
//!
//! Its folder decides which way it goes. A bridge that joined with a line of `azdrive cloud invite` serves the first space of that account over
//! azlin/1. Every other one serves the drive that it reaches through the token server ([`crate::account`]).

use std::{
    collections::BTreeMap,
    io::{BufRead, Read},
    path::Path,
    sync::{Arc, Mutex, PoisonError},
    time::{Duration, Instant},
};

use azcloud_kit::{
    devices::{AccountFolder, Fault, Shown},
    StateDir,
};
use azmail_core::{
    mail_in::{Stay, Stays},
    space_account::{self, Joined, Mailbox, NotIn, NotOpened, Program},
};
use azul_storage::keyring::KeyringStore;

use crate::store::{drive_error, Incoming};

/// What the bridge says about itself to a storage.
pub const PROGRAM: Program = Program {
    name: "Azlin Bridge",
    keys: "bridge",
    version: env!("CARGO_PKG_VERSION"),
};

/// The longest line that is read. The one for a device has about 300 characters.
const MOST_TEXT: u64 = 64 * 1024;

/// A mail comes in pieces, one after the other. When some of them are still missing after this time, the bridge says it.
const PIECES_COME_WITHIN: Duration = Duration::from_secs(60 * 60);

fn folder_of(state_dir: &StateDir, secrets: &Arc<dyn KeyringStore>) -> AccountFolder {
    AccountFolder::of(state_dir).with_keys(Arc::clone(secrets))
}

/// The mailbox of the account that the bridge is in. `None`: it is in none.
///
/// # Errors
///
/// The folder cannot be read, the servers do not take the bridge any more, or none of them answers.
pub fn open(state_dir: &StateDir, secrets: &Arc<dyn KeyringStore>) -> Result<Option<Mailbox>, NotOpened> {
    Mailbox::open(folder_of(state_dir, secrets), PROGRAM)
}

/// Brings the bridge into an account. `let_in` shows the code and the words to the person and gives the line of her other computer.
///
/// # Errors
///
/// See [`space_account::join`].
pub fn join(
    state_dir: &StateDir,
    secrets: &Arc<dyn KeyringStore>,
    let_in: impl FnOnce(&Shown) -> Result<String, String>,
) -> Result<Joined, NotIn> {
    // Before the other computer lets the bridge in: a key that cannot be kept would leave a device in the account that nobody can use.
    let protection = secrets.protection();
    if !protection.keeps_key_material() {
        return Err(Fault::PlainSecrets(protection.refusal()).into());
    }
    space_account::join(folder_of(state_dir, secrets), PROGRAM, let_in)
}

/// Shows the code on the command line, or puts it into the file `out`, and reads the line from `input`.
///
/// # Errors
///
/// The file cannot be written, or there is no line.
pub(crate) fn ask(shown: &Shown, out: Option<&Path>, input: impl BufRead) -> Result<String, String> {
    match out {
        Some(out) => {
            // Whole or not at all: whoever waits for this file never reads half a code.
            let text = serde_json::json!({"code": shown.code, "words": shown.words}).to_string();
            azcloud_kit::state::write_atomic(out, text.as_bytes(), true).map_err(|why| format!("{}: {why}", out.display()))?;
        }
        None => eprintln!(
            "On a computer that is in the account:\n  azdrive cloud invite --code-file FILE --words \"{}\"\nwith this code in FILE:\n\n{}\n\nThen paste \
             the line that it gives:",
            shown.words, shown.code
        ),
    }
    let mut line = String::new();
    input.take(MOST_TEXT).read_line(&mut line).map_err(|why| format!("the line of the other computer: {why}"))?;
    Ok(line)
}

/// Takes in what the mail servers have put into the space, before a folder is listed.
#[must_use]
pub fn incoming(mailbox: Arc<Mailbox>) -> Incoming {
    let told = Mutex::new(Told::default());
    Arc::new(move || {
        let taken = mailbox.receive().map_err(drive_error)?;
        let mut told = told.lock().unwrap_or_else(PoisonError::into_inner);
        for line in told.news(&taken.stay, Instant::now()) {
            eprintln!("[azul-bridge] {line}");
        }
        Ok(taken.delivered)
    })
}

/// What stays in the requests, and whether it was said. A mail program lists its folders every few seconds, and each thing is said once while it
/// lasts.
#[derive(Debug, Default)]
struct Told(BTreeMap<[u8; 16], Seen>);

#[derive(Debug)]
struct Seen {
    since: Instant,
    /// The line that was said last.
    said: Option<String>,
}

impl Told {
    /// The lines that are new now.
    fn news(&mut self, stay: &[Stay], now: Instant) -> Vec<String> {
        let mut before = std::mem::take(&mut self.0);
        let mut news = Vec::new();
        for one in stay {
            let mail = *one.first.as_bytes();
            let mut seen = before.remove(&mail).unwrap_or(Seen { since: now, said: None });
            let is_late = now.saturating_duration_since(seen.since) >= PIECES_COME_WITHIN;
            if let Some(line) = line_of(one, is_late) {
                if seen.said.as_ref() != Some(&line) {
                    news.push(line.clone());
                    seen.said = Some(line);
                }
            }
            self.0.insert(mail, seen);
        }
        news
    }
}

/// `None`: a person does not have to hear of it, or not yet.
fn line_of(stay: &Stay, is_late: bool) -> Option<String> {
    let why = match stay.why {
        Stays::NotComplete { .. } | Stays::NoFirst if !is_late => return None,
        Stays::FalseKey => {
            return Some(String::from(
                "ALARM: somebody gave the mail server a false key. A mail is sealed to a key that is not the one of this account, and somebody else \
                 may be able to read it. Check who has access to the mail server",
            ))
        }
        Stays::ByHand(why) => format!("the list of the space does not let it in by itself ({why:?}); somebody who manages the space decides"),
        Stays::NoSender => String::from("the place where it lies takes files from everybody, and a mail comes from the mail server only"),
        Stays::NotComplete { there, of: Some(of) } => format!("only {there} of its {of} pieces are there"),
        Stays::NotComplete { there, of: None } => format!("{there} of its pieces are there, and the last one is not"),
        Stays::NoFirst => String::from("its first piece is not there"),
        Stays::DoesNotFit => String::from("a piece of it belongs to another mail"),
        Stays::NotOpened => String::from("this device has no key that opens it"),
        Stays::Newer => String::from("a newer mail server sealed it; update the bridge"),
        Stays::NoMail => String::from("it opens, and it is no mail"),
        Stays::TooLong => String::from("it is longer than any mail of a mail server of Azlin"),
        Stays::Changed => String::from("the storage gives other bytes than the mail server signed"),
        Stays::NotGiven => String::from("the storage lists it and does not give it"),
        // The mail is in its folder.
        Stays::Kept => return None,
    };
    Some(format!("a mail waits in the storage: {why}"))
}

#[cfg(test)]
#[path = "space_test.rs"]
mod space_test;
