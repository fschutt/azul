//! What became of a mail that the app of a site handed over.

use serde_json::{json, Value};

use crate::visitor::mail::{Fault, Step};

/// A limit of the proxy.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Limit {
    /// The recipients of a site in one hour.
    Hour,
    /// The recipients of one mail.
    Recipients,
    /// The bytes of one mail.
    Size,
}

/// What the proxy itself does not take.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reason {
    /// The address of a recipient is none.
    Address,
    /// The head of the mail, or a line of it, is longer than a mail has.
    Form,
}

/// Who said no, and why.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum No {
    /// The proxy.
    Door(Reason),
    /// The mail server of the owner: its code and its words.
    Server { step: Step, code: u16, words: String },
}

/// What became of a mail. Only [`Outcome::Unknown`] leaves open whether somebody got it; the proxy never sends such a mail a second time.
#[derive(Clone, Debug, PartialEq, Eq)]
#[must_use]
pub enum Outcome {
    /// The mail server has it, with its answer.
    Sent { answer: String },
    /// It is a mail of a preview: nobody gets it. The app gets the code of a mail that was sent. `to` is the address of its last recipient, for
    /// the owner; it is in no log.
    Held { to: String },
    /// The version goes from a preview to the site or back at this moment, so nobody knows whether a visitor of the site waits for the mail. It
    /// was not sent.
    Changing,
    Refused(No),
    /// The mail server is not reached or broke off before it had the mail.
    Away { step: Step, why: String },
    /// The owner has not set a mail server.
    NotSetUp,
    /// The settings of the owner cannot be read.
    Unreadable { why: String },
    LimitReached(Limit),
    /// The mail server had the mail and did not say what it did with it.
    Unknown { why: String },
    /// The app left before the end of the mail. It was not sent.
    GivenUp,
}

impl From<Fault> for Outcome {
    fn from(fault: Fault) -> Outcome {
        match fault {
            Fault::Away { step, why } => Outcome::Away { step, why },
            Fault::Refused { step, code, words } => Outcome::Refused(No::Server { step, code, words }),
            Fault::Unknown { why } => Outcome::Unknown { why },
        }
    }
}

/// The kinds of [`Outcome`], for a file and for another program.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Sent,
    Held,
    Changing,
    RefusedHere,
    RefusedByServer,
    Away,
    NotSetUp,
    Unreadable,
    LimitHour,
    LimitRecipients,
    LimitSize,
    Unknown,
    GivenUp,
}

impl Kind {
    pub const ALL: [Kind; 13] = [Kind::Sent, Kind::Held, Kind::Changing, Kind::RefusedHere, Kind::RefusedByServer, Kind::Away, Kind::NotSetUp, Kind::Unreadable, Kind::LimitHour, Kind::LimitRecipients, Kind::LimitSize, Kind::Unknown, Kind::GivenUp];

    #[must_use]
    pub const fn word(self) -> &'static str {
        match self {
            Kind::Sent => "sent",
            Kind::Held => "held",
            Kind::Changing => "changing",
            Kind::RefusedHere => "refused-here",
            Kind::RefusedByServer => "refused-by-server",
            Kind::Away => "away",
            Kind::NotSetUp => "not-set-up",
            Kind::Unreadable => "unreadable",
            Kind::LimitHour => "limit-hour",
            Kind::LimitRecipients => "limit-recipients",
            Kind::LimitSize => "limit-size",
            Kind::Unknown => "unknown",
            Kind::GivenUp => "given-up",
        }
    }

    /// The one with this word; `None` is a word that this version does not know, and never a good answer.
    #[must_use]
    pub fn of_word(word: &str) -> Option<Kind> {
        Kind::ALL.into_iter().find(|kind| kind.word() == word)
    }
}

impl Outcome {
    #[must_use]
    pub fn kind(&self) -> Kind {
        match self {
            Outcome::Sent { .. } => Kind::Sent,
            Outcome::Held { .. } => Kind::Held,
            Outcome::Changing => Kind::Changing,
            Outcome::Refused(No::Door(_)) => Kind::RefusedHere,
            Outcome::Refused(No::Server { .. }) => Kind::RefusedByServer,
            Outcome::Away { .. } => Kind::Away,
            Outcome::NotSetUp => Kind::NotSetUp,
            Outcome::Unreadable { .. } => Kind::Unreadable,
            Outcome::LimitReached(Limit::Hour) => Kind::LimitHour,
            Outcome::LimitReached(Limit::Recipients) => Kind::LimitRecipients,
            Outcome::LimitReached(Limit::Size) => Kind::LimitSize,
            Outcome::Unknown { .. } => Kind::Unknown,
            Outcome::GivenUp => Kind::GivenUp,
        }
    }

    /// The outcome for another program: its kind, and the words behind it for a person.
    #[must_use]
    pub fn to_json(&self) -> Value {
        json!({ "is": self.kind().word(), "words": self.detail() })
    }

    /// What the mail server or this computer said about it; empty when the word says all.
    #[must_use]
    pub fn detail(&self) -> String {
        match self {
            Outcome::Sent { answer } => answer.clone(),
            Outcome::Held { .. } => "it is a mail of a preview, and nobody gets it".to_string(),
            Outcome::Changing => "the version goes from a preview to the site or back, and its app starts again".to_string(),
            Outcome::Refused(No::Server { step, code, words }) => Fault::Refused { step: *step, code: *code, words: words.clone() }.to_string(),
            Outcome::Refused(No::Door(Reason::Address)) => "a recipient is no mail address".to_string(),
            Outcome::Refused(No::Door(Reason::Form)) => "the head of the mail or one of its lines is too long".to_string(),
            Outcome::Away { why, .. } | Outcome::Unreadable { why } | Outcome::Unknown { why } => why.clone(),
            Outcome::NotSetUp | Outcome::LimitReached(_) | Outcome::GivenUp => String::new(),
        }
    }

    /// The answer to the app: a code of SMTP and a sentence. What the server said about the login is for the owner and not for the app.
    #[must_use]
    pub fn reply(&self) -> String {
        match self {
            Outcome::Sent { answer } => match answer.split_once(' ').map_or("", |(_, words)| words) {
                words if words.starts_with("2.") => format!("250 {words}"),
                words => format!("250 2.0.0 {words}"),
            },
            Outcome::Held { .. } => "250 2.0.0 Taken. This is a preview, so nobody gets the mail".to_string(),
            Outcome::Changing => "451 4.3.2 This version goes from a preview to the site or back: try again in a minute".to_string(),
            Outcome::Refused(No::Server { step: Step::Recipient | Step::Text | Step::Sender, code, words }) if (400..600).contains(code) => format!("{code} {words} (the mail server of this site)"),
            Outcome::Refused(No::Server { .. }) => "451 4.3.0 The mail server of this site does not take mails from it".to_string(),
            Outcome::Refused(No::Door(Reason::Address)) => "553 5.1.3 This is no mail address".to_string(),
            Outcome::Refused(No::Door(Reason::Form)) => "554 5.6.0 The head of the mail or one of its lines is too long".to_string(),
            Outcome::Away { .. } => "451 4.4.1 The mail server of this site does not answer".to_string(),
            Outcome::NotSetUp => "554 5.3.5 Mail is not set up for this site".to_string(),
            Outcome::Unreadable { .. } => "451 4.3.5 The mail settings of this site cannot be read".to_string(),
            Outcome::LimitReached(Limit::Hour) => "451 4.7.1 This site has sent as many mails as it may in one hour".to_string(),
            Outcome::LimitReached(Limit::Recipients) => "452 4.5.3 Too many recipients in one mail".to_string(),
            Outcome::LimitReached(Limit::Size) => "552 5.3.4 The mail is too large".to_string(),
            // A code that says "for good": an app that keeps its mails for later would send this one a second time after another one.
            Outcome::Unknown { .. } => "554 5.4.2 It is not known whether the mail was sent, and it is not sent a second time".to_string(),
            Outcome::GivenUp => "421 4.4.2 The mail had no end".to_string(),
        }
    }
}

#[cfg(test)]
#[path = "outcome_test.rs"]
mod tests;
