//! The leader's side of a refresh, before the entry is logged (planning/architecture.md section 2.4
//! "refresh: device key or token -> short-lived credentials", section 5.3 `reg_family`; build unit
//! S9, lane W1-S9b).
//!
//! The apply is deterministic, so everything random is decided here, once, by the leader, and goes
//! into the command: the secret of the NEW token (the command carries its hash only), the
//! credential's nonce and, for a device that proves itself with its key, the id of a new family.
//! The new token's secret is hidden in [`PendingToken`], a witness: it is wiped when dropped, has no
//! `Clone`, no `Default`, no `From<&str>` and a `Debug` that prints `***`, and it leaves in exactly
//! one way, [`PendingToken::into_answer`], which pairs it with the grant the apply produced
//! (QUALITY rule 26: a secret exists in a `Secret` or a witness and nowhere else).
//!
//! What the leader does BEFORE this (not here, and not in the apply): verifies a single sign-on
//! attestation and an app's attestation evidence into [`SsoFacts`] and [`AttestationFacts`], and
//! keeps the request id so that a request sent twice is applied once. What it does AFTER the apply:
//! signs the credential from the grant's facts and sends the answer (S9i's `finish_refresh`).
//!
//! The randomness is a parameter: azlin-keys' `Entropy`, whose draw either fills the whole buffer or
//! fails; a failed draw is [`PrepareError::Entropy`] and there is no token (never a token of
//! zeroes).
//!
//! What the two witnesses of this file refuse, each with the control that compiles (rustc 1.99,
//! E0599):
//!
//! ```compile_fail,E0599
//! fn copy(p: azlin_registry::session::PendingToken) {
//!     let _again = p.clone();
//! }
//! ```
//!
//! ```compile_fail,E0599
//! fn copy(a: azlin_registry::session::RefreshAnswer) {
//!     let _again = a.clone();
//! }
//! ```
//!
//! The control reads what they may be asked:
//!
//! ```
//! fn family_of(a: &azlin_registry::session::RefreshAnswer) -> azlin_registry::base::FamilyId {
//!     a.token.family()
//! }
//! ```

use core::fmt;

use azlin_creds::{RefreshFrom, RefreshRequest as WireRequest};
use azlin_keys::{Entropy, EntropyError, Secret};
use azlin_regbase::{CredentialNonce, Exporter, FamilyId, KeyProof, TokenHash};
use azlin_seams::RestoreEpoch;
use zeroize::{Zeroize, ZeroizeOnDrop};

use super::refresh::{Grant, RefreshCmd};
use super::subject::{AttestationFacts, DeviceProof, RefreshSubject, SsoFacts};
use super::token::Token;
use crate::rows::ProofOnConnection;

/// How many bytes the secret of a token has.
const SECRET_LEN: usize = 32;

/// A refresh request as the leader holds it: the decoded frame of azlin-creds (the account, who
/// refreshes, the proof, the client's version) and the facts the leader verified beside it.
///
/// Implements planning/architecture.md section 2.4 and section 5.11 (the SSO attestation is
/// verified at the leader).
///
/// Caller: `prepare_refresh`; the verb handler of S6 builds it.
#[derive(Debug)]
pub struct RefreshRequest {
    /// The frame the client sent.
    pub wire: WireRequest,
    /// The connection on which it came, as the server that holds it computed it. It is not in the frame.
    pub exporter: Exporter,
    /// The number of the newest restore, from the operator's signed records.
    pub restores: RestoreEpoch,
    /// The verified single sign-on attestation, if one came with the request.
    pub sso: Option<SsoFacts>,
    /// The verified attestation evidence of an app principal, if any came.
    pub attestation: Option<AttestationFacts>,
}

/// Why a refresh could not be prepared.
///
/// Caller: `prepare_refresh`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum PrepareError {
    /// The random source failed: there is no new token, no nonce and no family id.
    #[error("the random source failed: {0}")]
    Entropy(#[from] EntropyError),
}

/// Why a pending token could not be paired with a grant.
///
/// Caller: `PendingToken::into_answer`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum AnswerError {
    /// The grant names no family: it is the grant of an app principal, which has no token.
    #[error("the grant names no family: it is no device's grant")]
    NoFamily,
}

/// The secret of the new token of a refresh, until the answer is made. A witness: `Secret<32>`
/// inside (wiped on drop), no `Clone`, no `Default`, no `From<&str>`, `Debug` prints `***`. It
/// exists only here and in the answer, so nothing that can fail may run between the entry's apply
/// and [`PendingToken::into_answer`].
///
/// Implements planning/architecture.md section 5.3 and QUALITY rule 26.
///
/// Caller: `Prepared::pending`; S9i's `finish_refresh`.
#[must_use = "the new token exists only in the answer"]
pub struct PendingToken(Secret<SECRET_LEN>);

azlin_proto::witness!(PendingToken);

impl PendingToken {
    /// The answer: the grant the apply produced and the token it was for, whose family is the
    /// FAMILY THE GRANT NAMES (the apply decided it: the family of the presented token, the live
    /// family a key proof continued, or the new family it made). The one way the token leaves.
    ///
    /// Caller: S9i's `finish_refresh`.
    pub fn into_answer(self, grant: Grant) -> Result<RefreshAnswer, AnswerError> {
        let family = grant.facts.family.ok_or(AnswerError::NoFamily)?;
        Ok(RefreshAnswer {
            token: Token::new(family, self.0),
            grant,
        })
    }
}

impl fmt::Debug for PendingToken {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("PendingToken(***)")
    }
}

impl Zeroize for PendingToken {
    fn zeroize(&mut self) {
        self.0.zeroize();
    }
}

impl ZeroizeOnDrop for PendingToken {}

/// The answer of a granted refresh: the new token (a device's) and the grant. No `Clone`, no
/// `Default` (a witness); `Debug` prints the token as `***`.
///
/// Caller: S9i's `finish_refresh` (it signs the credential from `grant.facts` and builds the frame
/// of azlin-creds); the tests of S9h.
pub struct RefreshAnswer {
    /// The new token of the device's family.
    pub token: Token,
    /// The grant the apply produced.
    pub grant: Grant,
}

azlin_proto::witness!(RefreshAnswer);

impl fmt::Debug for RefreshAnswer {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RefreshAnswer")
            .field("token", &self.token)
            .field("grant", &self.grant)
            .finish()
    }
}

/// A prepared refresh: the command to log and, for a device, the secret of its new token.
///
/// Caller: the verb handler of S6 and S9i (`Command::Refresh(prepared.cmd)`, then
/// `finish_refresh`).
#[derive(Debug)]
pub struct Prepared {
    /// The command: it carries the hash of the new token and no secret.
    pub cmd: RefreshCmd,
    /// The new token's secret; `None` for an app principal (nothing rotates).
    pub pending: Option<PendingToken>,
}

/// Draws what the apply may not and builds the command: the secret of the new token (hashed into
/// the command, hidden in the [`PendingToken`]), the credential's nonce, and for a device that
/// proves itself with its key the id of a new family (used only when the device has no live
/// family). The draws are made in that order, so a seeded source replays: secret, nonce, family.
///
/// A token the device presented is hashed ([`TokenHash::of_secret`]) and dropped at once (wiped).
/// A failed draw is [`PrepareError::Entropy`] and
/// nothing is returned: no half-made command, and the secret drawn before the failure is wiped.
///
/// Implements planning/architecture.md section 2.4 ("refresh: device key or token") and section
/// 1.4 rule 1 (randomness is a parameter).
///
/// Seam: the verb handler of S6 and S9i's `finish_refresh` pair; S9h's protocol test runs it.
pub fn prepare_refresh(
    entropy: &mut dyn Entropy,
    request: RefreshRequest,
) -> Result<Prepared, PrepareError> {
    let RefreshRequest {
        wire,
        exporter,
        restores,
        sso,
        attestation,
    } = request;
    let WireRequest {
        account,
        from,
        client,
    } = wire;
    let (subject, rotates, key_for_device) = match from {
        RefreshFrom::WithoutKey { device, token } => (
            RefreshSubject::Device {
                device,
                proof: DeviceProof::Token {
                    family: token.family(),
                    hash: TokenHash::of_secret(token.secret()),
                },
            },
            true,
            false,
        ),
        RefreshFrom::Device { device, proof } => (
            RefreshSubject::Device {
                device,
                proof: DeviceProof::Key(ProofOnConnection { exporter, proof }),
            },
            true,
            true,
        ),
        RefreshFrom::App { member, proof } => (
            RefreshSubject::App {
                member,
                proof: ProofOnConnection { exporter, proof },
            },
            false,
            false,
        ),
        RefreshFrom::Recovering {
            member,
            way,
            signatures,
        } => (
            RefreshSubject::Recovering {
                member,
                way,
                proof: ProofOnConnection {
                    exporter,
                    proof: KeyProof {
                        signature: signatures,
                        hardware: None,
                    },
                },
            },
            false,
            false,
        ),
    };
    let pending = if rotates {
        Some(PendingToken(Secret::<SECRET_LEN>::generate(entropy)?))
    } else {
        None
    };
    let new_hash = pending.as_ref().map(|token| TokenHash::of_secret(&token.0));
    let nonce = CredentialNonce::generate(entropy)?;
    let new_family = if key_for_device {
        Some(FamilyId::generate(entropy)?)
    } else {
        None
    };
    Ok(Prepared {
        cmd: RefreshCmd {
            account,
            subject,
            new_hash,
            new_family,
            nonce,
            client,
            restores,
            sso,
            attestation,
        },
        pending,
    })
}
