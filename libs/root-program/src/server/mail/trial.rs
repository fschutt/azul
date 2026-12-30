//! Whether a mailbox works: a message goes in where other mail servers hand theirs in, and is looked for in the mailbox with its own password.

use std::time::{Duration, Instant};

use azlin_orders::{
    server::{Carried, Place},
    Rng, SecretText,
};
use serde::Deserialize;
use serde_json::json;

use super::{basic, hand_in::HandedIn, random, Administered, MailServer, PASSWORD_MOST};
use crate::mail::{Address, Done, No, Tried};

/// How often it is looked for, with a second between two looks.
const LOOKS: usize = 30;
/// No new look begins after this time, also when each one takes long.
const LONGEST: Duration = Duration::from_secs(60);

const MAILBOX: &[&str] = &["urn:ietf:params:jmap:core", "urn:ietf:params:jmap:mail"];

/// The mailbox, with its password.
struct Mailbox<'a> {
    mail: Administered<'a>,
    id: String,
    login: zeroize::Zeroizing<String>,
    /// A word that no other message has.
    mark: String,
}

impl Mailbox<'_> {
    /// The ids of the messages with the mark in their subject.
    fn find(&self) -> Result<Vec<String>, No> {
        #[derive(Deserialize)]
        struct Found {
            ids: Vec<String>,
        }
        let asked = json!([["Email/query", { "accountId": self.id, "filter": { "subject": self.mark } }, "q"]]);
        self.mail.ask_as(&self.login, MAILBOX, &asked)?.take::<Found>("Email/query", "q").map(|found| found.ids)
    }

    fn delete(&self, messages: &[String]) -> Result<(), No> {
        self.mail.ask_as(&self.login, MAILBOX, &json!([["Email/set", { "accountId": self.id, "destroy": messages }, "d"]])).map(|_| ())
    }
}

fn message(to: &Address, mark: &str) -> String {
    [
        "From: probe@example.net",
        &format!("To: {to}"),
        &format!("Subject: Azlin test mail {mark}"),
        &format!("Message-ID: <{mark}@azlin.invalid>"),
        "",
        "This mail was sent by Azlin Workspace to try the mailbox. It is deleted again.",
        "",
    ]
    .join("\r\n")
}

pub(super) fn try_mailbox(server: &dyn MailServer, place: &Place, address: &Address, password: &SecretText, rng: &mut dyn Rng) -> Carried<Done, No> {
    let text = password.expose();
    if text.is_empty() || text.len() > PASSWORD_MOST || text.chars().any(char::is_control) {
        return Carried::No(No::NoPassword);
    }
    let mut ready = || -> Result<Mailbox<'_>, No> {
        let mail = Administered::new(server, place)?;
        let id = mail.mailbox(address)?.id;
        let mark = format!("azt{:016x}", u64::from_be_bytes(*random::<8>(rng)?));
        Ok(Mailbox { mail, id, login: basic(&address.to_string(), text), mark })
    };
    let mailbox = match ready() {
        Ok(mailbox) => mailbox,
        Err(no) => return Carried::No(no),
    };
    // before anything is sent: is this its password?
    match mailbox.find() {
        Ok(_) => {}
        Err(No::NotLetIn) => return Carried::Done(Done::Tried(Tried::NotLetIn)),
        Err(no) => return Carried::No(no),
    }
    match server.hand_in(mailbox.mail.user, address, &message(address, &mailbox.mark)) {
        // whether it took the message is seen in the mailbox
        HandedIn::Taken | HandedIn::NotKnown => {}
        HandedIn::NotTaken => return Carried::Done(Done::Tried(Tried::NotTaken)),
        HandedIn::No(no) => return Carried::No(no),
    }
    let sent = Instant::now();
    for _ in 0..LOOKS {
        // a look that fails is followed by the next one
        if let Some(found) = mailbox.find().ok().filter(|found| !found.is_empty()) {
            let seconds = sent.elapsed().as_secs();
            // drop: the question was whether it arrives. A message that cannot be deleted stays, and its text says what it is
            let _ = mailbox.delete(&found);
            return Carried::Done(Done::Tried(Tried::Arrived { seconds }));
        }
        if sent.elapsed() > LONGEST {
            break;
        }
        server.wait();
    }
    Carried::Done(Done::Tried(Tried::Late { seconds: sent.elapsed().as_secs() }))
}

#[cfg(test)]
#[path = "trial_test.rs"]
mod trial_test;
