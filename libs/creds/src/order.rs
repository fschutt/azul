//! What a key is asked to sign: a typed document, never loose bytes (planning/architecture.md section
//! 2.4 "The voters hold the identity key and the credential key"; section 2.5 "Signed structures, each
//! with its own domain string").
//!
//! A [`SignOrder`] says what the signature is FOR, WHOM it is about and WHICH NUMBER it has
//! ([`SignFor`]), and carries the canonical bytes of exactly that document. Only this crate makes one,
//! from the typed claims, so whoever holds a [`crate::Signer`] can ask for a credential of an account
//! and cannot ask for "a signature over these bytes". A holder that lives in a program of its own reads
//! the three facts and can refuse: a certificate for a key epoch it has passed, an entitlement with a
//! version below the last one.
//!
//! ```compile_fail,E0624
//! // there is no public way to an order over bytes of one's own
//! let _ = azlin_creds::SignOrder::of(todo!());
//! ```

use core::fmt;

use azlin_chain::{Document, NoDocument};
use azlin_regbase::{
    signing_input, AccountId, CredentialNonce, Domain, KeyEpoch, LeaderTime, MemberId, MetaGroupId,
    Place, PolicyEpoch, SpaceId,
};

use crate::canon::{domain_of, Canonical, Short};
use crate::entitlement::EntitlementFor;
use crate::error::CanonicalError;
use crate::probe::ProbedKey;

/// What a signature is for, about whom, and which number it has.
///
/// Caller: `SignOrder::what` (a key holder that shows a prompt, logs or refuses).
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum SignFor {
    /// The certificate of a credential key.
    Certificate {
        /// The metadata group whose credential key it is.
        group: MetaGroupId,
        /// The number of the credential key: it only grows.
        epoch: KeyEpoch,
    },
    /// A credential.
    Credential {
        /// The account the credential is about.
        account: AccountId,
        /// The number of the account's last cut: a cut (a removed device, a changed policy) raises it.
        policy_epoch: PolicyEpoch,
        /// The number of this one credential. The row of the device keeps the numbers of those that never reached it, and those do not count.
        nonce: CredentialNonce,
    },
    /// A member assertion.
    Assertion {
        /// The account.
        account: AccountId,
        /// The member the group vouches for.
        member: MemberId,
        /// The leader's stamp: an assertion has no other number, and it lives ten minutes.
        issued: LeaderTime,
    },
    /// An entitlement.
    Entitlement {
        /// Who may use it.
        whom: EntitlementFor,
        /// The version: it grows with every entitlement of the account.
        version: u64,
    },
    /// The probe of a new key of a metadata group, signed by that key itself.
    Probe {
        /// Which key of the group.
        of: ProbedKey,
        /// The metadata group.
        group: MetaGroupId,
        /// The number of the key.
        epoch: KeyEpoch,
    },
    /// The head of a team log.
    TeamHead {
        /// The account that the log belongs to.
        account: AccountId,
        /// The newest entry: it only goes back after a restore, and then the number of the restore is higher.
        place: Place,
    },
    /// The head of a space.
    SpaceHead {
        /// The account that the space belongs to.
        account: AccountId,
        /// The space.
        space: SpaceId,
        /// The newest entry of its member list.
        place: Place,
    },
    /// The time.
    Time {
        /// The metadata group that says it.
        group: MetaGroupId,
        /// The leader's time.
        time: LeaderTime,
    },
    /// The ends of the logs of a space.
    LogEnds {
        /// The account that the space belongs to.
        account: AccountId,
        /// The space.
        space: SpaceId,
        /// The leader's time. The ends have no other number.
        at: LeaderTime,
    },
}

/// The ids as four bytes and `..`.
impl fmt::Debug for SignFor {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            SignFor::Certificate { group, epoch } => {
                write!(f, "Certificate({group:?}, {epoch:?})")
            }
            SignFor::Credential {
                account,
                policy_epoch,
                nonce,
            } => write!(
                f,
                "Credential({:?}, {policy_epoch:?}, {nonce:?})",
                Short(account.as_bytes())
            ),
            SignFor::Assertion {
                account,
                member,
                issued,
            } => write!(
                f,
                "Assertion({:?}, {:?}, {issued:?})",
                Short(account.as_bytes()),
                Short(member.as_bytes())
            ),
            SignFor::Entitlement { whom, version } => {
                write!(f, "Entitlement({whom:?}, version {version})")
            }
            SignFor::Probe { of, group, epoch } => {
                write!(f, "Probe({of:?}, {group:?}, {epoch:?})")
            }
            SignFor::TeamHead { account, place } => write!(
                f,
                "TeamHead({:?}, {:?})",
                Short(account.as_bytes()),
                place.seq
            ),
            SignFor::SpaceHead {
                account,
                space,
                place,
            } => write!(
                f,
                "SpaceHead({:?}, {:?}, {:?})",
                Short(account.as_bytes()),
                Short(space.as_bytes()),
                place.seq
            ),
            SignFor::Time { group, time } => write!(f, "Time({group:?}, {time:?})"),
            SignFor::LogEnds { account, space, at } => write!(
                f,
                "LogEnds({:?}, {:?}, {at:?})",
                Short(account.as_bytes()),
                Short(space.as_bytes())
            ),
        }
    }
}

/// One document to sign: what it is, and its canonical bytes.
///
/// Caller: `Signer::sign`; made by `certify`, `sign_entitlement`, `sign_probe`, the issuers and the four
/// functions of [`crate::documents`].
pub struct SignOrder {
    what: SignFor,
    domain: Domain,
    payload: Vec<u8>,
}

impl SignOrder {
    /// The order of a typed document.
    pub(crate) fn of<T: Canonical>(document: &T) -> Result<SignOrder, CanonicalError> {
        Ok(SignOrder {
            what: document.signs(),
            domain: domain_of::<T>(),
            payload: document.canonical_bytes()?,
        })
    }

    /// The order of one of the four documents of azlin-chain. [`crate::documents`] names what it is for.
    pub(crate) fn of_document<D: Document>(
        what: SignFor,
        document: &D,
    ) -> Result<SignOrder, NoDocument> {
        Ok(SignOrder {
            what,
            domain: D::DOMAIN,
            payload: document.text()?,
        })
    }

    /// What the signature is for, about whom, and which number it has.
    pub fn what(&self) -> &SignFor {
        &self.what
    }

    /// The signature domain of the document.
    pub fn domain(&self) -> &Domain {
        &self.domain
    }

    /// The canonical bytes of the document. The signature covers `domain || 0x00 || payload`.
    pub fn payload(&self) -> &[u8] {
        &self.payload
    }

    /// The bytes every algorithm of the signature set covers: `domain || 0x00 || payload`.
    ///
    /// Caller: `sign_checked`, the tests that pin the signing input.
    pub fn preimage(&self) -> Vec<u8> {
        signing_input(&self.domain, &self.payload)
    }

    /// The payload, for the document that carries it.
    pub(crate) fn into_payload(self) -> Vec<u8> {
        self.payload
    }
}

/// What it is for and the length of the payload.
impl fmt::Debug for SignOrder {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SignOrder")
            .field("what", &self.what)
            .field("payload_len", &self.payload.len())
            .finish()
    }
}
