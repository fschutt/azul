//! The refusals and the answers of the keys module (planning/architecture.md section 2.5 "status
//! codes", section 1.4 rule 10 "every error has one class"; build unit S9, lane W1-S9f).
//!
//! A command of this module is done, or it is a repeat that changed nothing ([`KeyOutcome::Stale`]), or
//! it is refused with a word that names the lock it met. An `Err` of an apply function is a store that
//! did not answer or a broken invariant, never one of these.

use crate::apply::{Applied, Code, Refusal};

/// Why the keys module refuses a command. A refusal changes nothing.
///
/// Implements planning/architecture.md section 2.5 and section 1.4 rule 10.
///
/// Caller: `apply_key`; S9i maps it to the answer (`code`, `reason`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum KeyRefusal {
    /// The certificate names another metadata group than the one this entry belongs to:
    /// `bad_request`, `wrong_group`.
    WrongGroup,
    /// The registry holds no list of voters, so nobody can say to whom a key has to be sealed:
    /// `conflict`, `no_voters`. An empty list is never "sealed to everybody".
    NoVoters,
    /// The sealed copies are not exactly one for each voter: one is missing, one is for somebody who is
    /// no voter, or a voter has two: `conflict`, `seal_set`.
    SealSet,
    /// A sealed copy is longer than a sealed key can be: `bad_request`, `blob_too_big`.
    BlobTooBig,
    /// The signed cluster map does not name this identity key for the group now: `forbidden`,
    /// `identity_not_in_map`.
    IdentityNotInMap,
    /// The certificate of a credential key does not verify, or the identity key that signed it is not
    /// one this group holds and the map names: `forbidden`, `bad_certificate`.
    BadCertificate,
    /// The number of the key is not the next one: `conflict`, `epoch_order`.
    EpochOrder,
    /// The public key was used before under another number: `conflict`, `key_reused`. A new number
    /// always means a new key.
    KeyReused,
    /// A good key is waiting already: `conflict`, `already_staged`.
    AlreadyStaged,
    /// The key was not tried yet: `conflict`, `not_probed`.
    NotProbed,
    /// The key was tried and did not work: `conflict`, `probe_failed`.
    ProbeFailed,
    /// The signature that should prove the probe does not verify under the new key: `forbidden`,
    /// `bad_probe`.
    BadProbe,
    /// The leader's stamp lies outside the window of the certificate: `conflict`, `outside_window`.
    OutsideWindow,
    /// The key before the active one is still needed to check credentials that are out: `conflict`,
    /// `still_valid`.
    StillValid,
    /// The key is not in a state in which this can be done to it (a sealed copy for a key that ended, a
    /// probe of the active key): `conflict`, `not_in_that_state`.
    NotInThatState,
    /// The group has no key with this number: `not_found`, `no_such_epoch`.
    NoSuchEpoch,
}

impl KeyRefusal {
    /// Every refusal, in declaration order.
    pub const ALL: [KeyRefusal; 16] = [
        KeyRefusal::WrongGroup,
        KeyRefusal::NoVoters,
        KeyRefusal::SealSet,
        KeyRefusal::BlobTooBig,
        KeyRefusal::IdentityNotInMap,
        KeyRefusal::BadCertificate,
        KeyRefusal::EpochOrder,
        KeyRefusal::KeyReused,
        KeyRefusal::AlreadyStaged,
        KeyRefusal::NotProbed,
        KeyRefusal::ProbeFailed,
        KeyRefusal::BadProbe,
        KeyRefusal::OutsideWindow,
        KeyRefusal::StillValid,
        KeyRefusal::NotInThatState,
        KeyRefusal::NoSuchEpoch,
    ];
}

impl Refusal for KeyRefusal {
    fn code(&self) -> Code {
        match self {
            KeyRefusal::WrongGroup | KeyRefusal::BlobTooBig => Code::BadRequest,
            KeyRefusal::IdentityNotInMap | KeyRefusal::BadCertificate | KeyRefusal::BadProbe => {
                Code::Forbidden
            }
            KeyRefusal::NoVoters
            | KeyRefusal::SealSet
            | KeyRefusal::EpochOrder
            | KeyRefusal::KeyReused
            | KeyRefusal::AlreadyStaged
            | KeyRefusal::NotProbed
            | KeyRefusal::ProbeFailed
            | KeyRefusal::OutsideWindow
            | KeyRefusal::StillValid
            | KeyRefusal::NotInThatState => Code::Conflict,
            KeyRefusal::NoSuchEpoch => Code::NotFound,
        }
    }

    fn reason(&self) -> &'static str {
        match self {
            KeyRefusal::WrongGroup => "wrong_group",
            KeyRefusal::NoVoters => "no_voters",
            KeyRefusal::SealSet => "seal_set",
            KeyRefusal::BlobTooBig => "blob_too_big",
            KeyRefusal::IdentityNotInMap => "identity_not_in_map",
            KeyRefusal::BadCertificate => "bad_certificate",
            KeyRefusal::EpochOrder => "epoch_order",
            KeyRefusal::KeyReused => "key_reused",
            KeyRefusal::AlreadyStaged => "already_staged",
            KeyRefusal::NotProbed => "not_probed",
            KeyRefusal::ProbeFailed => "probe_failed",
            KeyRefusal::BadProbe => "bad_probe",
            KeyRefusal::OutsideWindow => "outside_window",
            KeyRefusal::StillValid => "still_valid",
            KeyRefusal::NotInThatState => "not_in_that_state",
            KeyRefusal::NoSuchEpoch => "no_such_epoch",
        }
    }

    /// A refused command of this module spent nothing: no token and no number.
    fn spent_nothing(&self) -> bool {
        true
    }
}

/// How a command of the keys module ended.
///
/// Caller: `apply_key`; S9i, the leader's rotation (it goes on after `Done` and `Stale`, and shows a
/// refusal).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KeyOutcome {
    /// Applied.
    Done,
    /// The registry says this already: a repeat, which changed nothing.
    Stale,
    /// Refused; nothing changed.
    Refused(KeyRefusal),
}

/// A refusal as an apply's answer: no change, no event, no effect.
pub(crate) fn refused(refusal: KeyRefusal) -> Applied<KeyOutcome> {
    Applied::nothing(KeyOutcome::Refused(refusal))
}

/// A repeat as an apply's answer.
pub(crate) fn stale() -> Applied<KeyOutcome> {
    Applied::nothing(KeyOutcome::Stale)
}
