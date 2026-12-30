//! The leader's side of a refresh, before the entry is logged (planning/architecture.md section 2.4; build
//! unit S9, lane W1-S9b).
//!
//! The apply is deterministic, so what is random is decided here, once, by the leader, and goes into the
//! command: the number of the credential.
//!
//! What the leader does BEFORE this (not here, and not in the apply): verifies a single sign-on
//! attestation and an app's attestation evidence into [`SsoFacts`] and [`AttestationFacts`]. What it does
//! AFTER the apply: signs the credential from the grant's facts and sends the answer.

use azlin_creds::{RefreshFrom, RefreshRequest as WireRequest};
use azlin_keys::{Entropy, EntropyError};
use azlin_regbase::{CredentialNonce, Exporter, KeyProof};
use azlin_seams::RestoreEpoch;

use super::refresh::RefreshCmd;
use super::subject::{AttestationFacts, RefreshSubject, SsoFacts};
use crate::rows::ProofOnConnection;

/// A refresh request as the leader holds it: the decoded frame of azlin-creds (the account, who
/// refreshes, the proof, the client's version) and the facts the leader verified beside it.
///
/// Implements planning/architecture.md section 2.4 and section 5.11 (the SSO attestation is
/// verified at the leader).
///
/// Caller: `prepare_refresh`; the leader builds it.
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
    /// The random source failed, so the credential has no number.
    #[error("the random source failed: {0}")]
    Entropy(#[from] EntropyError),
}

/// Draws the number of the credential and builds the command.
///
/// Implements planning/architecture.md section 2.4 and section 1.4 rule 1 (randomness is a parameter).
///
/// # Errors
///
/// [`PrepareError::Entropy`].
///
/// Caller: the leader of the metadata group (`Command::Refresh`), the protocol tests.
pub fn prepare_refresh(
    entropy: &mut dyn Entropy,
    request: RefreshRequest,
) -> Result<RefreshCmd, PrepareError> {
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
    let subject = match from {
        RefreshFrom::Device {
            device,
            proof,
            last,
            attempt,
        } => RefreshSubject::Device {
            device,
            proof: ProofOnConnection { exporter, proof },
            last,
            attempt,
        },
        RefreshFrom::App { member, proof } => RefreshSubject::App {
            member,
            proof: ProofOnConnection { exporter, proof },
        },
        RefreshFrom::Recovering {
            member,
            way,
            signatures,
        } => RefreshSubject::Recovering {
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
    };
    Ok(RefreshCmd {
        account,
        subject,
        nonce: CredentialNonce::generate(entropy)?,
        client,
        restores,
        sso,
        attestation,
    })
}
