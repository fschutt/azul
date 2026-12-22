//! What the window may do with a message, and what it says about it. The window draws the answer in its
//! own bar, outside the area of the message: text of a message can never look like it.
//!
//! The rules against EFAIL (a stolen encrypted text inside a new mail that sends the opened text away):
//!
//! | rule | who keeps it |
//! |---|---|
//! | nothing of a text is shown before its integrity was checked as a whole | the engine, [`crate::read`] |
//! | every opened part is a document of its own | [`crate::read::Section`] |
//! | no content from the net, not even with "Download pictures", until a second, separate step | [`Rules::remote`] |
//! | no forms, no links followed ahead, no read receipt, no automatic answer | [`Rules`] |
//! | an answer does not carry the opened text to somebody it was not from | [`Rules::quote`] |
//! | an answer is encrypted again, or the person is asked | [`Rules::answer_encrypted`] |
//! | the opened text goes into no file, index, preview, notification or model | [`Rules::keep_text`] |

use crate::{
    custody::OwnKey,
    engine::{Cert, Fingerprint, KeyId},
    keybook::KeyBook,
    read::{Closed, Content, Look, Reading, Section, Signature},
};

/// Pictures, styles, fonts and everything else from the net.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Remote {
    /// The app's usual rule for pictures.
    Usual,
    /// Off. The usual button and the usual "always for this sender" do not switch it on; a step of its own
    /// with a question does, for this one showing.
    SecondStep,
}

/// What an answer or a forward may quote.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Quote {
    All,
    /// Nothing by itself; the person can copy what they want to send.
    Nothing,
}

/// What the window and the rest of the app may do with a message.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rules {
    pub remote: Remote,
    /// Whether forms and their buttons work.
    pub forms: bool,
    /// Whether anything of a link is fetched before the person follows it.
    pub fetch_ahead: bool,
    /// Whether a read receipt or an automatic answer may be sent.
    pub answers_by_itself: bool,
    pub quote: Quote,
    /// Whether an answer starts encrypted; sending it unencrypted asks first.
    pub answer_encrypted: bool,
    /// Whether the opened text may leave the window: the search index, a preview line, a notification, the
    /// spam filter, a model, a file on disk that is not encrypted.
    pub keep_text: bool,
}

impl Rules {
    /// The rules for a message without encryption.
    pub const USUAL: Rules = Rules {
        remote: Remote::Usual,
        forms: false,
        fetch_ahead: false,
        answers_by_itself: true,
        quote: Quote::All,
        answer_encrypted: false,
        keep_text: true,
    };

    /// The rules before a message is opened, and for everything that runs in the background.
    #[must_use]
    pub fn from_outside(look: Look) -> Rules {
        if look.encrypted {
            Rules {
                remote: Remote::SecondStep,
                forms: false,
                fetch_ahead: false,
                answers_by_itself: false,
                quote: Quote::Nothing,
                answer_encrypted: true,
                keep_text: false,
            }
        } else {
            Rules::USUAL
        }
    }

    /// The rules for the message on the screen. `look` is the look at the same message: a part that is
    /// shown closed or as an attachment counts as well.
    #[must_use]
    pub fn of(reading: &Reading, look: Look) -> Rules {
        let encrypted = look.encrypted || reading.sections.iter().any(|s| s.encrypted);
        let mut rules = Rules::from_outside(Look { encrypted, ..look });
        // Quoted is an opened text only when it is the whole message and says itself who wrote it: by the signature of
        // the sender or by the sender's name inside. Somebody who sends on a text he cannot read has neither, and the
        // answer would bring him the text.
        if let [Section { content: Content::Message(_), encrypted: true, signature, other_sender: false, names_sender, .. }] = reading.sections.as_slice() {
            if matches!(signature, Signature::Sender(_)) || (*names_sender && !matches!(signature, Signature::Other(_) | Signature::Bad)) {
                rules.quote = Quote::All;
            }
        }
        rules
    }
}

/// What the bar says about encryption.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Lock {
    None,
    Encrypted,
    /// Some of what is shown was not encrypted.
    Partly,
    /// Not opened, and why.
    Closed(Closed),
}

/// What the bar says about signatures.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Seal {
    None,
    /// "Signed by NAME". `verified`: the person compared the fingerprint.
    Signed {
        address: String,
        verified: bool,
    },
    /// "Key changed": signed with another key than the one of the contact.
    KeyChanged {
        address: String,
        key: Fingerprint,
    },
    /// Signed by somebody who is not the sender.
    Other {
        address: String,
    },
    /// "Signature not valid".
    NotValid,
    /// "Unknown key".
    UnknownKey(Option<KeyId>),
    Expired {
        address: String,
    },
    Revoked {
        address: String,
    },
    /// Signed in a way that proves nothing any more, or that this build does not read.
    Weak,
}

/// The bar above a message.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Bar {
    pub lock: Lock,
    pub seal: Seal,
    /// Some of what is shown is not covered by the signature.
    pub partly_signed: bool,
    /// The text names another sender than the message.
    pub other_sender: bool,
}

/// Whose key it is, for a person: an address whose contact has exactly this key. The other user IDs of a key are
/// what its owner wrote into it, so a key that is nobody's is named by its ID.
fn name_of(cert: &Cert, sender: Option<&str>, book: &KeyBook, own: &[OwnKey]) -> String {
    // An own key signs for its one address, whatever others stand in it.
    if let Some(own) = own.iter().find(|own| own.cert.fingerprint == cert.fingerprint) {
        return own.address.clone();
    }
    let known = |address: &String| {
        book.contact(address).and_then(|c| c.key.as_ref()).is_some_and(|held| held.cert.fingerprint == cert.fingerprint)
    };
    let addresses = cert.user_ids.iter().filter_map(|id| crate::address::of_user_id(id));
    sender.map(str::to_string).into_iter().chain(addresses).find(known).unwrap_or_else(|| cert.fingerprint.key_id().hex())
}

/// What is said about the signature of one section. `own` are the own keys: a message to oneself is not
/// signed by a stranger. `sender` is the address the message is from ([`Reading::sender`]): only the key of that
/// contact makes a signature the sender's, whatever other user IDs a key has.
#[must_use]
pub fn seal_of(signature: &Signature, sender: Option<&str>, book: &KeyBook, own: &[OwnKey]) -> Seal {
    let name = |cert: &Cert| name_of(cert, sender, book, own);
    match signature {
        Signature::None => Seal::None,
        Signature::Sender(cert) => {
            let unknown = Seal::UnknownKey(Some(cert.fingerprint.key_id()));
            let Some(address) = sender.map(str::to_string) else {
                return unknown;
            };
            if own.iter().any(|own| own.cert.fingerprint == cert.fingerprint && crate::address::same(&own.address, &address)) {
                return Seal::Signed { address, verified: true };
            }
            match book.contact(&address).and_then(|contact| contact.key.as_ref()) {
                Some(held) if held.cert.fingerprint == cert.fingerprint => Seal::Signed { address, verified: held.verified.is_some() },
                Some(_) => Seal::KeyChanged { address, key: cert.fingerprint.clone() },
                None => unknown,
            }
        }
        Signature::Other(cert) => Seal::Other { address: name(cert) },
        Signature::Expired(cert) => Seal::Expired { address: name(cert) },
        Signature::Revoked(cert) => Seal::Revoked { address: name(cert) },
        Signature::Bad => Seal::NotValid,
        Signature::UnknownKey(id) => Seal::UnknownKey(*id),
        Signature::WeakHash | Signature::Unsupported => Seal::Weak,
    }
}

/// The bar of a message; `None` when there is nothing to say (no signature, no encryption).
#[must_use]
pub fn bar(reading: &Reading, book: &KeyBook, own: &[OwnKey]) -> Option<Bar> {
    let sections = &reading.sections;
    if !sections.iter().any(|s| s.encrypted || s.signature != Signature::None) {
        return None;
    }
    let closed = sections.iter().find_map(|s| match &s.content {
        Content::Closed(why) => Some(why.clone()),
        Content::Message(_) => None,
    });
    let encrypted = sections.iter().filter(|s| s.encrypted).count();
    let lock = match closed {
        Some(why) => Lock::Closed(why),
        None if encrypted == 0 => Lock::None,
        None if encrypted == sections.len() => Lock::Encrypted,
        None => Lock::Partly,
    };
    let seals: Vec<Seal> =
        sections.iter().filter(|s| s.signature != Signature::None).map(|s| seal_of(&s.signature, reading.sender.as_deref(), book, own)).collect();
    // With several signed sections the worst one speaks for the message.
    let seal = seals.iter().max_by_key(|seal| worry(seal)).cloned().unwrap_or(Seal::None);
    Some(Bar {
        lock,
        partly_signed: seals.iter().any(|s| matches!(s, Seal::Signed { .. })) && seals.len() < sections.len(),
        other_sender: sections.iter().any(|s| s.other_sender),
        seal,
    })
}

fn worry(seal: &Seal) -> u8 {
    match seal {
        Seal::None => 0,
        Seal::Signed { verified: true, .. } => 1,
        Seal::Signed { verified: false, .. } => 2,
        Seal::UnknownKey(_) => 3,
        Seal::Weak => 4,
        Seal::Expired { .. } => 5,
        Seal::Revoked { .. } => 6,
        Seal::Other { .. } => 7,
        Seal::KeyChanged { .. } => 8,
        Seal::NotValid => 9,
    }
}

#[cfg(test)]
#[path = "display_test.rs"]
mod display_test;
