//! An answer, and whether it is one to our question (RFC 10049, sections 5.2 to 5.4).
//!
//! Two signatures lead from the key in the server list to the time. The long-term key signs a key for some days (`DELE`), and that one
//! signs the time (`SREP`). The time servers answer many questions with one signature: they put the hashes of all questions into a tree
//! and sign its top (`ROOT`). `PATH` and `INDX` are the way from our question to the top.
//!
//! [`verify`] checks all of it. An answer that fails is thrown away, and the server counts as one that did not answer. That is no reason
//! to report the server: section 7 asks servers to send a wrong answer now and then, so that clients that do not check are found.

use azlin_proto::units::Secs;
use azlin_regbase::LeaderTime;
use azul_crypto::compat::ed25519_verify_strict;

use super::message::{Message, MessageFault, Tag};
use super::packet::{unframe, PacketFault};
use super::request::Request;
use super::{hash, Hash32, VERSION};

/// The value of `TYPE` in an answer.
const ANSWER: u32 = 1;

/// The longest way through the tree (section 5.2.4), one hash for each bit of `INDX`.
const MAX_PATH: usize = 32;

/// The most versions that a server may name (section 5.2.5).
const MAX_VERSIONS: usize = 32;

/// What the key of these days signs, with the zero byte at its end (section 5.2.1).
const SIGNS_ANSWER: &[u8] = b"Roughtime v1 response signature\0";

/// What the long-term key signs (section 5.2.6).
const SIGNS_KEY: &[u8] = b"Roughtime v1 delegation signature\0";

/// 2026-01-01. This program was written later, so a time before that is wrong.
const EARLIEST: LeaderTime = LeaderTime::from_secs(1_767_225_600);

/// 2100-01-01.
const LATEST: LeaderTime = LeaderTime::from_secs(4_102_444_800);

/// Why an answer was thrown away.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum ResponseFault {
    /// The frame is wrong.
    #[error(transparent)]
    Packet(#[from] PacketFault),
    /// It is longer than the question, which section 9.7 forbids.
    #[error("the answer is longer than the question")]
    LongerThanTheQuestion,
    /// The table of the message, or of one inside it, is wrong.
    #[error(transparent)]
    Message(#[from] MessageFault),
    /// A value is not there.
    #[error("{0} is missing")]
    Missing(Tag),
    /// A value has a length that it cannot have.
    #[error("{0} has a wrong length")]
    WrongLength(Tag),
    /// It is not an answer.
    #[error("this is not an answer")]
    NotAnAnswer,
    /// It answers another question.
    #[error("this is an answer to another question")]
    AnotherQuestion,
    /// It is written in a version that was not asked for, or the server does not name that version among its own.
    #[error("the answer is in version {0}")]
    Version(u32),
    /// The long-term key did not sign the key of these days.
    #[error("the key of the answer is not signed by the server")]
    KeyNotSigned,
    /// The key of these days did not sign the time.
    #[error("the time is not signed")]
    TimeNotSigned,
    /// Our question is not in the tree that was signed.
    #[error("the signature does not cover the question")]
    NotInTheTree,
    /// The key of these days did not count at that time.
    #[error("the key of the answer was not valid at that time")]
    KeyOutOfDate,
    /// The server says that it knows the time exactly. Section 5.2.5 forbids a zero.
    #[error("the answer says how exact it is with a zero")]
    NoRadius,
    /// A time before this program was written, or after 2100.
    #[error("the answer names an impossible time")]
    ImpossibleTime,
}

/// The time that a server signed for one question.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Verified {
    midpoint: LeaderTime,
    radius: Secs,
}

impl Verified {
    /// The time when the server saw the question.
    #[must_use]
    pub const fn midpoint(&self) -> LeaderTime {
        self.midpoint
    }

    /// How far the true time can be from it, as the server says.
    #[must_use]
    pub const fn radius(&self) -> Secs {
        self.radius
    }
}

/// A value of a fixed length.
fn fixed<const N: usize>(message: &Message<'_>, tag: Tag) -> Result<[u8; N], ResponseFault> {
    let value = message.get(tag).ok_or(ResponseFault::Missing(tag))?;
    value
        .try_into()
        .map_err(|_| ResponseFault::WrongLength(tag))
}

/// A value of any length.
fn any<'a>(message: &Message<'a>, tag: Tag) -> Result<&'a [u8], ResponseFault> {
    message.get(tag).ok_or(ResponseFault::Missing(tag))
}

/// A number of four bytes.
fn number(message: &Message<'_>, tag: Tag) -> Result<u32, ResponseFault> {
    fixed(message, tag).map(u32::from_le_bytes)
}

/// A time: seconds since 1970 (section 4.1.4).
fn time(message: &Message<'_>, tag: Tag) -> Result<LeaderTime, ResponseFault> {
    fixed(message, tag).map(|bytes| LeaderTime::from_secs(u64::from_le_bytes(bytes)))
}

/// Whether `key` signed `value` for the purpose `text`.
fn signed(key: &[u8; 32], text: &[u8], value: &[u8], signature: &[u8; 64]) -> bool {
    ed25519_verify_strict(key, &[text, value].concat(), signature)
}

/// Checks an answer against the question it belongs to and the key of the server that was asked.
pub fn verify(packet: &[u8], request: &Request) -> Result<Verified, ResponseFault> {
    if packet.len() > request.packet().len() {
        return Err(ResponseFault::LongerThanTheQuestion);
    }
    let answer = Message::parse(unframe(packet)?)?;
    if number(&answer, Tag::TYPE)? != ANSWER {
        return Err(ResponseFault::NotAnAnswer);
    }
    if fixed::<32>(&answer, Tag::NONC)? != request.nonce().0 {
        return Err(ResponseFault::AnotherQuestion);
    }

    let signed_part = any(&answer, Tag::SREP)?;
    let says = Message::parse(signed_part)?;
    known_version(&says)?;

    // From the key in the list to the key of these days, and from that one to the time.
    let certificate = Message::parse(any(&answer, Tag::CERT)?)?;
    let delegation = any(&certificate, Tag::DELE)?;
    if !signed(
        request.server().as_bytes(),
        SIGNS_KEY,
        delegation,
        &fixed(&certificate, Tag::SIG)?,
    ) {
        return Err(ResponseFault::KeyNotSigned);
    }
    let delegation = Message::parse(delegation)?;
    if !signed(
        &fixed(&delegation, Tag::PUBK)?,
        SIGNS_ANSWER,
        signed_part,
        &fixed(&answer, Tag::SIG)?,
    ) {
        return Err(ResponseFault::TimeNotSigned);
    }

    in_the_tree(&answer, request, fixed(&says, Tag::ROOT)?)?;

    let midpoint = time(&says, Tag::MIDP)?;
    if midpoint < time(&delegation, Tag::MINT)? || midpoint > time(&delegation, Tag::MAXT)? {
        return Err(ResponseFault::KeyOutOfDate);
    }
    if !(EARLIEST..LATEST).contains(&midpoint) {
        return Err(ResponseFault::ImpossibleTime);
    }
    match number(&says, Tag::RADI)? {
        0 => Err(ResponseFault::NoRadius),
        radius => Ok(Verified {
            midpoint,
            radius: Secs::new(u64::from(radius)),
        }),
    }
}

/// The answer is in the version that was asked for, and the list of versions of the server has it (section 5.2.5). The list is signed, so
/// somebody on the way who takes a version out of our question is found out once there is a second version.
fn known_version(says: &Message<'_>) -> Result<(), ResponseFault> {
    let version = number(says, Tag::VER)?;
    if version != VERSION {
        return Err(ResponseFault::Version(version));
    }
    let list = any(says, Tag::VERS)?;
    let versions: Vec<u32> = list
        .chunks_exact(4)
        .filter_map(|word| word.try_into().ok().map(u32::from_le_bytes))
        .take(MAX_VERSIONS + 1)
        .collect();
    if !list.len().is_multiple_of(4)
        || versions.len() > MAX_VERSIONS
        || !versions.is_sorted_by(|one, next| one < next)
    {
        return Err(ResponseFault::WrongLength(Tag::VERS));
    }
    if versions.contains(&version) {
        Ok(())
    } else {
        Err(ResponseFault::Version(version))
    }
}

/// The way from the question to the top of the tree (section 5.3.1).
fn in_the_tree(answer: &Message<'_>, request: &Request, root: Hash32) -> Result<(), ResponseFault> {
    let path = any(answer, Tag::PATH)?;
    if !path.len().is_multiple_of(32) || path.len() / 32 > MAX_PATH {
        return Err(ResponseFault::WrongLength(Tag::PATH));
    }
    let mut index = number(answer, Tag::INDX)?;
    let mut here = hash(&[&[0x00], request.packet()]);
    for other in path.chunks_exact(32) {
        here = if index & 1 == 0 {
            hash(&[&[0x01], &here, other])
        } else {
            hash(&[&[0x01], other, &here])
        };
        index >>= 1;
    }
    if index == 0 && here == root {
        Ok(())
    } else {
        Err(ResponseFault::NotInTheTree)
    }
}

#[cfg(test)]
#[path = "response_test.rs"]
mod response_test;
