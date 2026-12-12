//! The release of a share to an attested key agent: the officer's side.
//!
//! An officer's client does this, in this order:
//!
//! 1. It asks the agent for a report with a fresh nonce and checks the report
//!    ([`AttestationPolicy::check`]): the platform signed it, the nonce is the client's, the image is
//!    on the signed list. Nothing leaves the officer's device before this passes.
//! 2. It opens its own sealed share ([`crate::shares::open_share`]).
//! 3. It seals the share to the SESSION key of the report (a suite 4 KEM key), with a context that
//!    names the request id, the report digest, the officer and the share index.
//! 4. It signs a message over the request id, the report digest, the officer, the index and the hash
//!    of the sealed share.
//!
//! The agent checks the signature against its roster and opens the sealed share with its session
//! key. A release of one recovery fits no other request and no other report.

use azul_crypto::hash::{hash_role, HashRole};
use azul_crypto::kem::KemPublic;
use azul_crypto::seal::seal_to;
use azul_crypto::sig::{sign, SigSet};
use azul_crypto::{KeyId, Policy, Rng};

use crate::attest::{Attestation, AttestationPolicy};
use crate::error::EscrowError;
use crate::request::{put, RecoveryRequest};
use crate::shares::{open_share, OfficerSecrets, SealedShare, SeedShare};

/// The context label of a share sealed to the session key of an agent.
pub const RELEASE_CONTEXT: &[u8] = b"azlin-escrow/v1/release";

/// The label of the message an officer signs.
pub const RELEASE_MESSAGE_LABEL: &[u8] = b"azlin-escrow/v1/release-message";

/// The signature domain of a release.
pub const RELEASE_DOMAIN: &str = "azlin-escrow/v1/release-sig";

/// A share on its way to the agent: sealed to the session key and signed by the officer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShareRelease {
    /// The id of the officer: the id of the signing bundle.
    pub officer: KeyId,
    /// The share index of the officer.
    pub index: u8,
    /// The id of the request this release is for.
    pub request_id: Vec<u8>,
    /// The digest of the attestation report the officer checked.
    pub report_digest: Vec<u8>,
    /// The share, sealed to the session key (an AZX envelope of suite 4).
    pub sealed: Vec<u8>,
    /// The officer's signature set over [`release_message`].
    pub signature: SigSet,
}

/// The context the share is sealed with.
#[must_use]
pub fn release_context(request_id: &[u8], report_digest: &[u8], officer: &KeyId, index: u8) -> Vec<u8> {
    let mut ctx = Vec::with_capacity(RELEASE_CONTEXT.len() + 1 + 2 * 52 + 16 + 1);
    ctx.extend_from_slice(RELEASE_CONTEXT);
    ctx.push(0);
    put(&mut ctx, request_id);
    put(&mut ctx, report_digest);
    ctx.extend_from_slice(&officer.0);
    ctx.push(index);
    ctx
}

/// The message the officer signs: the request id, the report digest, the officer, the index and the
/// SHA-384 of the sealed share, each part with its length.
#[must_use]
pub fn release_message(request_id: &[u8], report_digest: &[u8], officer: &KeyId, index: u8, sealed: &[u8]) -> Vec<u8> {
    let mut message = Vec::with_capacity(RELEASE_MESSAGE_LABEL.len() + 1 + 3 * 56 + 16 + 1);
    message.extend_from_slice(RELEASE_MESSAGE_LABEL);
    message.push(0);
    put(&mut message, request_id);
    put(&mut message, report_digest);
    message.extend_from_slice(&officer.0);
    message.push(index);
    put(&mut message, &hash_role(HashRole::Content, sealed).bytes);
    message
}

/// Seals a share to the session key and signs the release. This is the part of the release that
/// needs no attestation check: [`release_share`] calls it after the checks.
///
/// # Errors
///
/// The errors of `seal_to` and `sign`.
pub fn release_seed_share(
    policy: &Policy,
    share: &SeedShare,
    request_id: &[u8],
    report_digest: &[u8],
    session_key: &KemPublic,
    officer: &OfficerSecrets,
    rng: &mut dyn Rng,
) -> Result<ShareRelease, EscrowError> {
    let officer_id = officer.sign.verify_keys().bundle_id();
    let ctx = release_context(request_id, report_digest, &officer_id, share.index());
    let sealed = seal_to(policy, session_key, &ctx, &share.to_bytes(), rng)?;
    let message = release_message(request_id, report_digest, &officer_id, share.index(), &sealed);
    let signature = sign(policy, &officer.sign, RELEASE_DOMAIN, &message, rng)?;
    Ok(ShareRelease { officer: officer_id, index: share.index(), request_id: request_id.to_vec(), report_digest: report_digest.to_vec(), sealed, signature })
}

/// What the officer's client checks a report against: the policy, the report and the nonce the
/// client asked with.
#[derive(Debug, Clone, Copy)]
pub struct ReportCheck<'a> {
    /// The platform root, the release keys and the signed list of measurements.
    pub policy: &'a AttestationPolicy,
    /// The report the agent gave.
    pub attestation: &'a Attestation,
    /// The nonce the client asked with.
    pub nonce: &'a [u8],
}

/// The officer's side of a release: checks the report, opens the officer's own sealed share, seals
/// it to the session key of the agent and signs.
///
/// # Errors
///
/// `WrongEscrowKey` and `StaleGeneration` for a stored share of another key or generation than the
/// request names, `Attestation` with the reason for a report that fails, and the errors of
/// `open_share`, `seal_to` and `sign`.
pub fn release_share(
    policy: &Policy,
    report: &ReportCheck<'_>,
    request: &RecoveryRequest,
    stored: &SealedShare,
    officer: &OfficerSecrets,
    rng: &mut dyn Rng,
) -> Result<ShareRelease, EscrowError> {
    if stored.escrow_key_id != *request.escrow_key_id() {
        return Err(EscrowError::WrongEscrowKey);
    }
    if stored.generation != request.generation() {
        return Err(EscrowError::StaleGeneration { got: stored.generation, want: request.generation() });
    }
    let digest = report.policy.check(policy, report.attestation, report.nonce)?;
    let share = open_share(policy, stored, &officer.kem)?;
    release_seed_share(policy, &share, &request.id(), &digest, &report.attestation.session_key, officer, rng)
}

#[cfg(test)]
#[path = "release_test.rs"]
mod release_test;
