//! The bridge as a device of an account on Azlin servers.
//!
//! Its folder decides which way it goes. A bridge that joined with a line of `azdrive cloud invite` serves the first space of that account over
//! azlin/1. Every other one serves the drive that it reaches through the token server ([`crate::account`]).

use std::{
    collections::BTreeMap,
    io::{BufRead, Read},
    path::Path,
    sync::{Arc, Mutex, PoisonError},
};

use azcloud_kit::{
    devices::{Fault, IfClosed, Shown},
    StateDir,
};
use azmail_core::{
    mail_in::{Stay, Stays},
    space_account::{self, Came, Left, Mailbox, NotIn, NotOpened, Program},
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

/// The mailbox of the account that the bridge is in. `None`: it is in none.
///
/// # Errors
///
/// The folder cannot be read, the bridge still has to wait, the servers do not take it any more, or none of them answers.
pub fn open(state_dir: &StateDir, secrets: &Arc<dyn KeyringStore>) -> Result<Option<Mailbox>, NotOpened> {
    Mailbox::open(state_dir, secrets, PROGRAM)
}

/// Brings the bridge into an account. `let_in` shows the code and the words to the person and gives the line of her other computer. A bridge that
/// was let in and had to wait goes on without it.
///
/// # Errors
///
/// See [`space_account::join`].
pub fn join(
    state_dir: &StateDir,
    secrets: &Arc<dyn KeyringStore>,
    let_in: impl FnOnce(&Shown) -> Result<String, String>,
) -> Result<Came, NotIn> {
    space_account::join(state_dir, secrets, PROGRAM, let_in)
}

/// Takes the bridge out of its account, and deletes its keys on this computer. No bridge may run on the folder.
///
/// # Errors
///
/// See [`space_account::leave`].
pub fn leave(state_dir: &StateDir, secrets: &Arc<dyn KeyringStore>, if_closed: IfClosed) -> Result<Left, Fault> {
    space_account::leave(state_dir, secrets, PROGRAM, if_closed)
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
        let keys = told.keys(mailbox.keys_say().map(|say| say.to_string()));
        for line in told.news(&taken.stay).into_iter().chain(keys) {
            eprintln!("[azul-bridge] {line}");
        }
        Ok(taken.delivered)
    })
}

/// The line that was said last about each mail that stays in the storage. A mail program lists its folders every few seconds, and each thing is
/// said once while it lasts.
#[derive(Debug, Default)]
struct Told {
    mails: BTreeMap<[u8; 16], String>,
    /// About the keys of the account.
    keys: Option<String>,
}

impl Told {
    /// The lines that are new now.
    fn news(&mut self, stay: &[Stay]) -> Vec<String> {
        let before = std::mem::take(&mut self.mails);
        let mut news = Vec::new();
        for one in stay {
            let mail = *one.first.as_bytes();
            let Some(line) = line_of(one.why) else {
                continue;
            };
            if before.get(&mail) != Some(&line) {
                news.push(line.clone());
            }
            self.mails.insert(mail, line);
        }
        news
    }

    /// The line about the keys, when it is another one than before.
    fn keys(&mut self, says: Option<String>) -> Option<String> {
        let is_news = self.keys != says;
        self.keys.clone_from(&says);
        says.filter(|_| is_news)
    }
}

/// `None`: a person does not have to hear of it.
fn line_of(why: Stays) -> Option<String> {
    let why = match why {
        // The mail server is still sending it, or the mail is in its folder.
        Stays::OnItsWay | Stays::Kept => return None,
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
    };
    Some(format!("a mail waits in the storage: {why}"))
}

#[cfg(test)]
#[path = "space_test.rs"]
mod space_test;
