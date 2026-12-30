//! Why a link is none, or ended: one name for each end that can happen. Text for people is made of it at the very edge and never read back.

use std::{fmt, io};

use azul_crypto::CryptoError;

use crate::proof::NoProof;

/// What came over a link and does not belong there.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Odd {
    /// A record that is longer than any may be. This server sends none either.
    LongRecord,
    /// A record of a kind that this version does not know.
    Kind,
    /// Something else where the other side has to say who it is.
    Unsaid,
    /// Something else where a question has to begin.
    NoQuestion,
    /// Records in an order that no answer has.
    NoAnswer,
    /// An answer with a longer body than was asked for.
    LongAnswer,
    /// Words that the program does not know. The crate never says this one: it is for what the program reads.
    Words,
}

impl fmt::Display for Odd {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        out.write_str(match self {
            Odd::LongRecord => "a record is too long",
            Odd::Kind => "a record is of no known kind",
            Odd::Unsaid => "the other side does not say who it is",
            Odd::NoQuestion => "a question does not start as one",
            Odd::NoAnswer => "the answer is not written as one",
            Odd::LongAnswer => "the answer is too long",
            Odd::Words => "the answer says something that this version does not know",
        })
    }
}

/// Why a link is none, or ended.
#[must_use]
#[derive(Debug)]
pub enum Fault {
    /// The list of this server does not name the other one: it never did, or it does no more.
    NotMember,
    /// This server cannot read its list, so it does not know whether the other one is in it, and lets nobody in.
    MemberNotKnown,
    /// Another server is at the address than the list names.
    OtherServer,
    /// What the other side says about itself proves nothing.
    NoProof(NoProof),
    /// The other side ended the link when it had read who calls: its list does not name this server, or another key of it.
    TurnedAway,
    /// The other side speaks something else, or another version of this.
    OtherVersion,
    /// The two sides did not agree on a TLS, for example because one of them has no hybrid key exchange.
    Tls(rustls::Error),
    /// The link is one of another network.
    OtherNetwork,
    /// The link is past its life and takes no question. A new one does.
    TooOld,
    /// Something went wrong on this link before, so it is of no use.
    Broken,
    /// It did not come, or did not go out, in time.
    Late,
    /// The other side ended the link.
    Closed,
    /// The other side sent something that does not belong there.
    Odd(Odd),
    /// This server could not make its own proof.
    Own(CryptoError),
    /// The system of this server.
    Io(io::Error),
}

impl fmt::Display for Fault {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Fault::NotMember => out.write_str("this is no other server of the network"),
            Fault::MemberNotKnown => out.write_str("the list of servers cannot be read here, so nobody is let in"),
            Fault::OtherServer => out.write_str("another server is at this address than the list names"),
            Fault::NoProof(why) => why.fmt(out),
            Fault::TurnedAway => out.write_str("the other server did not let this one in: its list may not name it, or it cannot read its list"),
            Fault::OtherVersion => out.write_str("the other side speaks another protocol, or another version of it"),
            Fault::Tls(error) => write!(out, "no TLS with the other side: {error}"),
            Fault::OtherNetwork => out.write_str("the link is one of another network"),
            Fault::TooOld => out.write_str("the link is too old for another question"),
            Fault::Broken => out.write_str("the link broke before"),
            Fault::Late => out.write_str("the other server did not answer in time"),
            Fault::Closed => out.write_str("the other server ended the link"),
            Fault::Odd(odd) => odd.fmt(out),
            Fault::Own(error) => write!(out, "this server could not say who it is: {error}"),
            Fault::Io(error) => error.fmt(out),
        }
    }
}

impl std::error::Error for Fault {}

impl From<NoProof> for Fault {
    fn from(why: NoProof) -> Fault {
        match why {
            NoProof::OtherForm => Fault::OtherVersion,
            NoProof::Malformed | NoProof::OtherKind(_) | NoProof::NotSigned => Fault::NoProof(why),
        }
    }
}

impl From<rustls::Error> for Fault {
    fn from(error: rustls::Error) -> Fault {
        match error {
            rustls::Error::NoApplicationProtocol | rustls::Error::AlertReceived(rustls::AlertDescription::NoApplicationProtocol) => Fault::OtherVersion,
            error => Fault::Tls(error),
        }
    }
}

/// A fault that went through an `io::Error` (a program that reads and writes on a link gives one) comes out as it was.
impl From<io::Error> for Fault {
    fn from(error: io::Error) -> Fault {
        let error = match error.downcast::<Fault>() {
            Ok(fault) => return fault,
            Err(error) => error,
        };
        let error = match error.downcast::<rustls::Error>() {
            Ok(tls) => return tls.into(),
            Err(error) => error,
        };
        match error.kind() {
            io::ErrorKind::TimedOut | io::ErrorKind::WouldBlock => Fault::Late,
            io::ErrorKind::UnexpectedEof | io::ErrorKind::ConnectionReset | io::ErrorKind::ConnectionAborted | io::ErrorKind::BrokenPipe | io::ErrorKind::NotConnected => Fault::Closed,
            _ => Fault::Io(error),
        }
    }
}

impl From<Fault> for io::Error {
    fn from(fault: Fault) -> io::Error {
        let kind = match &fault {
            Fault::NotMember | Fault::MemberNotKnown | Fault::OtherServer | Fault::NoProof(_) | Fault::TurnedAway => io::ErrorKind::PermissionDenied,
            Fault::OtherVersion | Fault::Tls(_) | Fault::Odd(_) => io::ErrorKind::InvalidData,
            Fault::OtherNetwork => io::ErrorKind::InvalidInput,
            Fault::TooOld | Fault::Late => io::ErrorKind::TimedOut,
            Fault::Broken => io::ErrorKind::NotConnected,
            Fault::Closed => io::ErrorKind::UnexpectedEof,
            Fault::Own(_) => io::ErrorKind::Other,
            Fault::Io(error) => error.kind(),
        };
        io::Error::new(kind, fault)
    }
}

#[cfg(test)]
#[path = "fault_test.rs"]
mod tests;
