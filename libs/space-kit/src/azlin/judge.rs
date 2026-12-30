//! Whether a record of a log counts (planning/architecture.md section 5.13, "What counts").
//!
//! Every reader comes to the same answer, on every day, because it depends on nothing but the signed bytes and the signed lists:
//!
//! 1. The author is looked up at the place of the two lists that he names. He could write there, and the key of his device has signed the record.
//! 2. When the space got a new key, the entry of that key names the last record of each log. A record behind it whose author had not read the entry
//!    counts only when he still had the right then.
//!
//! Example: Bob is taken out of a project on Monday, and the project gets a new key. What he wrote on Sunday counts for ever. On Friday he puts a message
//! into the old part of the conversation, with the help of a hacked server and with the date of Sunday. It stands behind the end that the new key names, and
//! he had no right at the new key, so it counts for nobody.
//!
//! What does not count is shown as one line that says why ([`Why`]). What cannot be judged yet is not called wrong ([`Wait`]).

use std::fmt;

use azlin_known::Read;
use azlin_regbase::{document_verifier, Fits, LogName, SignerId};
use azlin_seams::{Epoch, Stamp};
use azlin_space_log::{Author, Home, Position, Writer};
use azlin_sync_node::{BeforeFits, BeforeRecord, DeviceAuthor, ReadLog, RecordAuthor, SignedRecord};

use super::{known::Knows, lines::Row};

/// Why a record counts for nobody.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Why {
    /// Its author could not write here at the place that he names.
    NoRight,
    /// He could, and he had been taken out when the space got this key.
    NoRightAtTheNewKey { epoch: Epoch },
    /// The lists do not have this member with this device.
    NobodyKnows,
    /// The key of the device did not sign it.
    NotSigned,
    /// It names an entry of the lists that they do not have, or one that a restore took away.
    OtherLists,
    /// A visitor of a link, or the servers themselves. Neither writes into the logs that this module reads.
    NotAMember,
}

/// Why nobody can say yet whether a record counts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Wait {
    /// It names a place that this device has not read, or whose record is missing.
    Lists,
    /// Its device was let in by an administrator and waits until then, so that the person can say "that is not mine".
    Until(Stamp),
    /// The table with the ends of the logs at this key has not come.
    Ends { epoch: Epoch },
}

impl fmt::Display for Why {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Why::NoRight => f.write_str("its author could not write here"),
            Why::NoRightAtTheNewKey { epoch } => write!(f, "its author had been taken out when the space got key {epoch}"),
            Why::NobodyKnows => f.write_str("nobody in the lists has this device"),
            Why::NotSigned => f.write_str("its device did not sign it"),
            Why::OtherLists => f.write_str("its author had read other lists of members"),
            Why::NotAMember => f.write_str("it is not from a member"),
        }
    }
}

impl fmt::Display for Wait {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Wait::Lists => f.write_str("the lists of the space have not come as far as this"),
            Wait::Until(_) => f.write_str("the device was let in a short time ago and has to wait"),
            Wait::Ends { epoch } => write!(f, "it is not known yet where the log ended at key {epoch}"),
        }
    }
}

/// What is known of a record before its words are opened.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Judged {
    Counts(DeviceAuthor),
    Not(Why),
    NotYet(Wait),
}

/// The author in the words of the lists. The hashes of his places are compared before ([`Knows::fits`]).
pub(crate) fn author_of(author: &DeviceAuthor) -> (Author, Position) {
    let home = match author.home {
        azlin_chain::Home::Here => Home::Here,
        azlin_chain::Home::Elsewhere { account, log } => Home::Elsewhere { account, log: log.seq },
    };
    let DeviceAuthor { member, device, signer, position, .. } = *author;
    let at = Position {
        space_chain: position.space_chain.seq,
        team_log: position.team_log.seq,
    };
    (Author { home, member, device, signer }, at)
}

/// Judges a record of a log that was read to its end. [`Row::signed`] is the key whose signature under it was checked before, and it is set when that is done
/// here: a signature does not change, and with 10,000 messages the checks take some seconds.
pub(crate) fn judge(row: &mut Row, log: &LogName, read: &ReadLog, knows: &dyn Knows) -> Judged {
    let author = match &row.record.text().author {
        RecordAuthor::Device(author) => *author,
        RecordAuthor::Group | RecordAuthor::Visitor { .. } => return Judged::Not(Why::NotAMember),
    };
    match knows.fits(&author.position, row.first_had) {
        Fits::Same => {}
        Fits::OtherHash | Fits::LostWithRestore => return Judged::Not(Why::OtherLists),
        Fits::NotReadYet | Fits::NotKnown => return Judged::NotYet(Wait::Lists),
    }
    let (who, at) = author_of(&author);
    let members = knows.members();
    let key = match members.writer(&who, &at) {
        Read::Known(Writer::May(key)) => key,
        Read::Known(Writer::NotYet { until }) => return Judged::NotYet(Wait::Until(until)),
        Read::Known(Writer::MayNot) => return Judged::Not(Why::NoRight),
        Read::NotThere => return Judged::Not(Why::NobodyKnows),
        Read::NotKnown(_) => return Judged::NotYet(Wait::Lists),
    };
    if row.signed != Some(key.id()) {
        if row.record.check_device(&key, &document_verifier()).is_err() {
            return Judged::Not(Why::NotSigned);
        }
        row.signed = Some(key.id());
    }
    let changes = match members.key_changes() {
        Read::Known(changes) => changes,
        Read::NotThere | Read::NotKnown(_) => return Judged::NotYet(Wait::Lists),
    };
    // He had read the entry of the other keys, so his right was looked up at a later place already.
    for change in changes.iter().filter(|change| !at.reaches(&change.at)) {
        let epoch = change.epoch;
        let is_behind = match knows.end(epoch, log) {
            // An end that does not fit what this device has read says nothing, as if it were not named.
            Read::Known(end) => row.place.number > end.number || read.fits(BeforeRecord::At { place: end }) != BeforeFits::Same,
            Read::NotThere => true,
            Read::NotKnown(_) => return Judged::NotYet(Wait::Ends { epoch }),
        };
        if !is_behind {
            continue;
        }
        match members.writer(&who, &at.later_of(change.at)) {
            Read::Known(Writer::May(_)) => {}
            Read::Known(Writer::MayNot) | Read::NotThere => return Judged::Not(Why::NoRightAtTheNewKey { epoch }),
            Read::Known(Writer::NotYet { until }) => return Judged::NotYet(Wait::Until(until)),
            Read::NotKnown(_) => return Judged::NotYet(Wait::Lists),
        }
    }
    Judged::Counts(author)
}

/// What stands under a record that comes out of a pack.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Under {
    /// A signature with this key, and it is the one of the author.
    Signed(SignerId),
    /// Something else. The running hash of a log leaves the signatures out, so whoever has made the pack could change them. Then an honest message would count
    /// for nobody.
    False,
    /// The lists here do not say with which key its author signs. [`judge`] says later whether it counts.
    NotKnown,
}

pub(crate) fn under(record: &SignedRecord, knows: &dyn Knows) -> Under {
    let author = match &record.text().author {
        RecordAuthor::Device(author) => author,
        RecordAuthor::Group | RecordAuthor::Visitor { .. } => return Under::NotKnown,
    };
    let (who, at) = author_of(author);
    match knows.members().writer(&who, &at) {
        Read::Known(Writer::May(key)) if record.check_device(&key, &document_verifier()).is_ok() => Under::Signed(key.id()),
        Read::Known(Writer::May(_)) => Under::False,
        Read::Known(Writer::NotYet { .. } | Writer::MayNot) | Read::NotThere | Read::NotKnown(_) => Under::NotKnown,
    }
}
