//! Why a question has no answer, one name for each case.
//!
//! The difference that counts is whether the node may have done what was asked:
//!
//! | what the caller hears | was it done by this attempt? |
//! |---|---|
//! | [`NotDone::NoNode`], [`NotDone::NoMapYet`], [`NotDone::Map`] | no: the question never left this device |
//! | [`NotDone::Refused`], [`NotDone::NoRightAnyMore`], [`NotDone::Later`] | no: a node said so |
//! | [`NotDone::NoAnswer`] | no: it only asked for something, and no answer came |
//! | [`NotDone::Unknown`] | nobody knows: a write left, and no answer came |
//! | [`NotDone::Stopped`], [`NotDone::Disk`] | nobody knows, when it was on its way |
//!
//! When an earlier attempt of a write got lost, most of these become [`NotDone::Unknown`]. A reason that
//! a person has to do something about stays as it is: [`NotDone::Refused`], [`NotDone::NoRightAnyMore`],
//! and for an upload that is older than this call also the final ones
//! ([`NotDone::is_final`]) among [`NotDone::NoNode`] and [`NotDone::Map`]. An example: objects are deleted,
//! the answer gets lost, and the repeat hears `revoked`. The last attempt has done nothing, and the one
//! before it has.

use std::{fmt, io, time::Duration};

use azlin_cluster_map::open::Refused as NoMap;
use azlin_contract::native::{Status, StatusClass};
use azlin_mesh::proof::NoProof;
use azlin_wire::{
    claimed::Claimed,
    open::End,
    refuse::{Refusal, RetryAfter, WhyWait},
};
use noq::{ConnectError, ConnectionError};

use crate::{disk::Trouble, never::NoWord};

/// Why there is no connection to a node. Nothing of a question, no name and no credential has left
/// this device.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NoLink {
    /// No node is known.
    NoneKnown,
    /// Another node answers at the address than the one that was looked for.
    OtherNode,
    /// What the other side says about itself proves nothing.
    NoProof(NoProof),
    /// Nobody answered in time.
    Silent,
    /// The node takes no new connection now.
    Full,
    /// The other side speaks something else, or another version of this.
    OtherVersion,
    /// The connection ended before the node had said who it is.
    Ended,
    /// The node read our `hello` and did not let this device in, for the reason that it gives: the
    /// credential ran out, for example.
    Refused(Claimed<Refusal>),
    /// The node ended the connection with this status before it answered.
    TurnedAway(Status),
    /// This device could not say who it is, for example because its key cannot be read.
    NoCredential,
    /// The network of this device.
    Network(io::ErrorKind),
    /// This address cannot be reached from any socket, for example port 0.
    BadAddress,
}

/// The words for a storage that waits for one of its own servers. A person would not guess that from the name
/// of the status.
fn waits_for_a_server(why: &Claimed<Refusal>) -> Option<&'static str> {
    let Refusal::RetryAfter(RetryAfter { why, .. }) = why.to_show() else {
        return None;
    };
    match why {
        WhyWait::TooFew => {
            Some("too few storage servers are there now; it goes on when one is back")
        }
        WhyWait::NoRoomWhileAway => Some(
            "a storage server is away, and the others have no room for new files; it goes on when it is back",
        ),
        WhyWait::Time => {
            Some("the servers do not know the time right now; try again later")
        }
        WhyWait::SetBack => {
            Some("the files of this folder are being set back right now; it goes on by itself")
        }
        WhyWait::Uploads | WhyWait::Questions | WhyWait::Node => None,
    }
}

/// The name of the status of a refusal, for a log or a person who asks for help.
fn name_of(why: &Claimed<Refusal>) -> &'static str {
    why.to_show().status().name()
}

impl fmt::Display for NoLink {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            NoLink::NoneKnown => out.write_str("no storage server is known"),
            NoLink::OtherNode => {
                out.write_str("another server answers at the address of the storage server")
            }
            NoLink::NoProof(NoProof::OtherKind(_)) => {
                out.write_str("the server at this address is no storage server")
            }
            NoLink::NoProof(why) => write!(out, "the server at this address: {why}"),
            NoLink::Silent => out.write_str("the storage server did not answer in time"),
            NoLink::Full => out.write_str("the storage server takes no new connection now"),
            NoLink::OtherVersion => {
                out.write_str("the server speaks another protocol, or another version of it")
            }
            NoLink::Ended => out.write_str("the server ended the connection at once"),
            NoLink::Refused(why) => match waits_for_a_server(why) {
                Some(words) => out.write_str(words),
                None => refused(name_of(why), out),
            },
            NoLink::TurnedAway(status) => refused(status.name(), out),
            NoLink::NoCredential => out.write_str("this device could not say who it is"),
            NoLink::Network(kind) => write!(out, "the network of this device: {kind}"),
            NoLink::BadAddress => out.write_str("the address of the storage server cannot be used"),
        }
    }
}

fn refused(status: &str, out: &mut fmt::Formatter<'_>) -> fmt::Result {
    write!(
        out,
        "the storage server did not let this device in: {status}"
    )
}

impl std::error::Error for NoLink {}

impl From<ConnectError> for NoLink {
    fn from(error: ConnectError) -> NoLink {
        match error {
            ConnectError::InvalidRemoteAddress(_) => NoLink::BadAddress,
            ConnectError::EndpointStopping
            | ConnectError::CidsExhausted
            | ConnectError::InvalidServerName(_)
            | ConnectError::NoDefaultClientConfig
            | ConnectError::UnsupportedVersion => NoLink::Network(io::ErrorKind::Other),
        }
    }
}

impl From<ConnectionError> for NoLink {
    fn from(error: ConnectionError) -> NoLink {
        match error {
            ConnectionError::TimedOut => NoLink::Silent,
            ConnectionError::VersionMismatch => NoLink::OtherVersion,
            ConnectionError::ConnectionClosed(close) => {
                if close.error_code == noq::TransportErrorCode::CONNECTION_REFUSED {
                    NoLink::Full
                } else if close.error_code == noq::TransportErrorCode::crypto(NO_PROTOCOL) {
                    NoLink::OtherVersion
                } else {
                    NoLink::Ended
                }
            }
            ConnectionError::ApplicationClosed(close) => match status_of(close.error_code) {
                Some(status) => NoLink::TurnedAway(status),
                None => NoLink::Ended,
            },
            // Raised on this side, for example when the node picked no protocol.
            ConnectionError::TransportError(error)
                if error.code == noq::TransportErrorCode::crypto(NO_PROTOCOL) =>
            {
                NoLink::OtherVersion
            }
            ConnectionError::TransportError(_)
            | ConnectionError::Reset
            | ConnectionError::LocallyClosed
            | ConnectionError::CidsExhausted => NoLink::Ended,
        }
    }
}

/// The alert of TLS for "we have no protocol in common".
const NO_PROTOCOL: u8 = 120;

/// The status that a node gave as the code of a close, a reset or a stop. 0 is the ordinary end.
pub(crate) fn status_of(code: noq::VarInt) -> Option<Status> {
    match End::from_number(code.into_inner())? {
        End::Ordinary => None,
        End::Refused(status) => Some(status),
    }
}

/// What became of a question that left this device and got no answer. The node may have done what
/// was asked.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Lost {
    /// No answer in time.
    Late,
    /// The connection ended first.
    Ended,
    /// The answer began and was cut off.
    Cut,
    /// Something came that is no answer to this question.
    Odd,
    /// The answer is longer than any answer to this question may be.
    TooLong,
    /// The node answered that it cannot say now whether it was done, for example because its group
    /// chooses a new leader.
    NotSaid,
    /// The same was sent before, by an earlier call or before a restart of the program, and nobody
    /// heard what became of it.
    Earlier,
}

impl fmt::Display for Lost {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        out.write_str(match self {
            Lost::Late => "the storage server did not answer in time",
            Lost::Ended => "the connection ended before the answer came",
            Lost::Cut => "the answer was cut off",
            Lost::Odd => "the storage server sent something that is no answer",
            Lost::TooLong => "the answer of the storage server is too long",
            Lost::NotSaid => "the storage server cannot say now what became of it",
            Lost::Earlier => "it was sent before, and no answer came",
        })
    }
}

impl std::error::Error for Lost {}

/// Why something was not done, or may not have been done.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NotDone {
    /// No node could be reached, for the reason of the last one. Nothing was done.
    NoNode(NoLink),
    /// A node refused, and it will refuse the same question again. This attempt has done nothing. An
    /// earlier one whose answer got lost may have. The refusal has what the node said about it: which
    /// line of the plan is used up, until when an object is locked. It is the word of that node, so nothing
    /// is deleted on this device because of it.
    Refused(Claimed<Refusal>),
    /// This device, or its person, had a right in the space, and it has ended. Nothing is tried
    /// again, and whatever was not sent stays on the device as it is. This attempt has done nothing. An
    /// earlier one whose answer got lost may have.
    NoRightAnyMore,
    /// The storage cannot do it now. Nothing was done. `after` is the time that it asked for.
    Later {
        why: Claimed<Refusal>,
        after: Duration,
    },
    /// A question that only reads got no answer, also after every repeat that is allowed. The storage is
    /// as it was, and the same call can be made again at any time. A server may still have counted the
    /// question, for example as a download of a link that allows ten of them.
    NoAnswer(Lost),
    /// A write left this device and no answer came, also after every repeat that is allowed. It may
    /// have been done. The journal and the next look at the head find out.
    Unknown(Lost),
    /// A node has sent a map of the storage that this device does not take.
    /// [`NoMap::NewerThanThisProgram`] is the one that a person can do something about: this program
    /// needs its update.
    Map(NoMap),
    /// No signed map of the storage has come yet, and this cannot be done without one.
    NoMapYet,
    /// The answer goes by something that the metadata group has to sign, for example the end of a log, and its signature does not count
    /// here. Another server or a new credential may bring one that does.
    NoWord(NoWord),
    /// The client was stopped.
    Stopped,
    /// The folder of the client cannot be read or written, so the next step was not taken.
    Disk(Trouble),
}

impl NotDone {
    /// Whether the same question will fail again until a person or a program does something: signs
    /// in again, makes room, installs an update.
    #[must_use]
    pub fn is_final(&self) -> bool {
        match self {
            NotDone::NoRightAnyMore => true,
            NotDone::Refused(why) | NotDone::NoNode(NoLink::Refused(why)) => {
                why.to_ask_next().status().class() == Some(StatusClass::Fatal)
            }
            // The node closed the connection before its answer to the `hello` was here. The status
            // is the same.
            NotDone::NoNode(NoLink::TurnedAway(status)) => {
                status.class() == Some(StatusClass::Fatal)
            }
            NotDone::Map(why) => match why {
                NoMap::NewerThanThisProgram { .. }
                | NoMap::NotSigned
                | NoMap::OtherCluster { .. }
                | NoMap::Fork { .. } => true,
                // Another node can have the right one.
                NoMap::Older { .. } | NoMap::ReplacedKey { .. } | NoMap::Unreadable { .. } => false,
            },
            NotDone::NoNode(_)
            | NotDone::Later { .. }
            | NotDone::NoAnswer(_)
            | NotDone::Unknown(_)
            | NotDone::NoMapYet
            | NotDone::NoWord(_)
            | NotDone::Stopped
            | NotDone::Disk(_) => false,
        }
    }
}

impl fmt::Display for NotDone {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            NotDone::NoNode(why) => why.fmt(out),
            NotDone::Refused(why) => {
                write!(out, "the storage server refused it: {}", name_of(why))
            }
            NotDone::NoRightAnyMore => {
                out.write_str("this device may not read or write in this space any more")
            }
            NotDone::Later { why, after } => match waits_for_a_server(why) {
                Some(words) => out.write_str(words),
                None => write!(
                    out,
                    "the storage server asks to come back in {} s: {}",
                    after.as_secs(),
                    name_of(why)
                ),
            },
            NotDone::NoAnswer(lost) => lost.fmt(out),
            NotDone::Unknown(lost) => write!(out, "{lost}; whether it was done is not known"),
            NotDone::Map(why) => why.fmt(out),
            NotDone::NoMapYet => out.write_str("the list of the storage servers has not come yet"),
            NotDone::NoWord(why) => why.fmt(out),
            NotDone::Stopped => out.write_str("the storage client was stopped"),
            NotDone::Disk(trouble) => trouble.fmt(out),
        }
    }
}

impl std::error::Error for NotDone {}

impl From<Trouble> for NotDone {
    fn from(trouble: Trouble) -> NotDone {
        NotDone::Disk(trouble)
    }
}
