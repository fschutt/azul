//! To whom a member assertion is shown.
//!
//! An assertion is a paper: whoever has a copy could show it. So it names the key of its holder, and the
//! holder signs, each time he shows it, the hash of the paper and TO WHOM. There are three cases, because
//! the receiver sees something else in each of them:
//!
//! - [`ShownTo::Connection`]: a computer in the same room, or a server, that is the other end of a
//!   connection. It compares the [`Exporter`] of the connection. Both ends have the same exporter, so the
//!   holder says as well which of the two he is ([`End`]). Without it Bob, who was shown Anna's paper,
//!   could send the paper and her signature back to her on the same connection and be taken for Anna.
//! - [`ShownTo::Room`]: a meeting. A signature over the room alone would be good for everybody in it: Carl
//!   could show Anna's paper to Dave and be taken for Anna. So it names the key of the holder in this room
//!   too, and the receiver compares it with the key of the one who wants to come in.
//! - [`ShownTo::Service`]: a service that runs behind the program of somebody else and sees no exporter. It
//!   draws a challenge.
//!
//! The receiver never reads the three from the message. He puts in what he sees himself, and the signature
//! fits or does not fit.

use azlin_cbor::Value;
use azlin_keys::Entropy;
use azlin_regbase::{
    signing_input, Challenge, DocumentKey, Exporter, KeyFault, ProofError, SignatureSet, SignerId,
    SignerPublic, SmallText, Written,
};
use azlin_seams::{hash48, Hash48, SignatureVerifier};

use crate::assertion::Assertion;
use crate::canon::{build, bytes_of, text_of, uint_of, write, PAYLOAD_LIMITS, SHOWN_V1};
use crate::error::CanonicalError;

/// The name under which a paper is hashed.
const PAPER: &str = "azlin-paper-v1";

/// One of the two ends of a connection.
///
/// Caller: [`ShownTo::Connection`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum End {
    /// The one that opened the connection.
    Caller,
    /// The one that took it.
    Answerer,
}

impl End {
    /// The other end. Whoever checks a paper asks for `own.other()`: it is the other one that shows it.
    pub const fn other(self) -> End {
        match self {
            End::Caller => End::Answerer,
            End::Answerer => End::Caller,
        }
    }

    const fn number(self) -> u64 {
        match self {
            End::Caller => 1,
            End::Answerer => 2,
        }
    }
}

/// To whom an assertion is shown.
///
/// Caller: the holder ([`sign_shown`]) and the receiver ([`ShownPaper::to`]), each with what he sees.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ShownTo {
    /// The other end of this connection.
    Connection {
        /// The value that only the two ends know.
        exporter: Exporter,
        /// Which end the holder is. Whoever checks puts in the end that he is NOT.
        by: End,
    },
    /// The people in a room.
    Room {
        /// The name of the room.
        room: SmallText,
        /// The hash of the public key with which the holder takes part in this room.
        key: Hash48,
    },
    /// A service.
    Service {
        /// Its name, for example `mail.azlin.io`.
        name: SmallText,
        /// What the service drew for this one time.
        challenge: Challenge,
    },
}

impl ShownTo {
    fn to_value(&self) -> Value {
        Value::Array(match self {
            ShownTo::Connection { exporter, by } => vec![
                uint_of(1),
                bytes_of(exporter.as_bytes()),
                uint_of(by.number()),
            ],
            ShownTo::Room { room, key } => {
                vec![uint_of(2), text_of(room.as_str()), key.to_value()]
            }
            ShownTo::Service { name, challenge } => {
                vec![
                    uint_of(3),
                    text_of(name.as_str()),
                    bytes_of(challenge.as_bytes()),
                ]
            }
        })
    }
}

/// What the holder sends beside the paper: his public key and his signatures.
///
/// Caller: [`sign_shown`]; whoever carries an assertion to a receiver.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HolderProof {
    /// The key. It counts only when it is the one that the paper names.
    pub public: SignerPublic,
    /// The signatures over the hash of the paper and to whom it is shown.
    pub signatures: SignatureSet,
}

/// A paper as it is shown: what the receiver sees, and what the holder sent.
///
/// Caller: `verify_assertion`.
#[derive(Clone, Copy, Debug)]
pub struct ShownPaper<'a> {
    /// Who the receiver is, as he sees it himself.
    pub to: &'a ShownTo,
    /// What came beside the paper.
    pub proof: &'a HolderProof,
}

/// What the holder signs: `{1: the hash of the paper, 2: to whom}`. The paper is its signed claims.
fn text(paper: &[u8], to: &ShownTo) -> Result<Vec<u8>, CanonicalError> {
    let value = build(
        azlin_cbor::IntMapBuilder::new()
            .put(1, hash48(PAPER, &[paper]).to_value())
            .put(2, to.to_value()),
    )?;
    write(&value, &PAYLOAD_LIMITS)
}

/// The signatures with which the holder shows `paper` to `to`.
///
/// # Errors
///
/// [`KeyFault`] when the key could not sign.
///
/// Caller: a device that comes into a room, asks a service, or fetches files from a computer beside it.
pub fn sign_shown(
    paper: &Assertion,
    to: &ShownTo,
    key: &DocumentKey,
    ent: &mut dyn Entropy,
) -> Result<HolderProof, KeyFault> {
    let text = text(paper.payload(), to).map_err(|_| KeyFault::Refused)?;
    Ok(HolderProof {
        public: key.public().clone(),
        signatures: key.sign(&SHOWN_V1, &text, ent)?,
    })
}

/// Whether the key `holder`, which the paper names, has signed that the paper is shown to `shown.to`.
pub(crate) fn check_shown(
    verifier: &dyn SignatureVerifier,
    paper: &[u8],
    holder: &SignerId,
    shown: &ShownPaper<'_>,
) -> Result<(), ProofError> {
    let proof = shown.proof;
    if proof.public.id() != *holder {
        return Err(ProofError::OtherKey);
    }
    let text = text(paper, shown.to).map_err(|_| ProofError::Bad)?;
    let message = signing_input(&SHOWN_V1, &text);
    proof
        .public
        .check(verifier, &message, &proof.signatures)
        .map_err(|_| ProofError::Bad)
}
