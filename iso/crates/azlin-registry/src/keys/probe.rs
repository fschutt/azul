//! Trying a new credential key before it is used (planning/architecture.md section 1.4 rule 9: "New
//! credentials are tested before they are used. ... Until the test passes the old one stays, and the
//! failure shows in the status line"; build unit S9, lane W1-S9f).
//!
//! The leader does what a node would do with the key: it issues a credential with it and checks that
//! credential against the anchors of the group, certificate, windows and both signatures. Only then it
//! signs the probe, which every voter checks when it applies `KeyCmd::ProbeOk`.

use azlin_creds::{
    sign_probe, Certificate, CredError, CredentialIssuer, IssuerError, ProbeFailure, ProbedKey,
    Signer,
};
use azlin_keys::Entropy;
use azlin_regbase::{AnchorSet, LeaderTime, SignatureSet};

use crate::rows::KeyFailure;

/// Tries the key behind `signer` under its certificate: a credential issued with it verifies at `now`.
/// The answer is the key's probe, or why the key cannot be used.
///
/// Caller: `holder::try_waiting_key`.
pub(crate) fn run_probe(
    signer: &dyn Signer,
    cert: &Certificate,
    anchors: &AnchorSet,
    now: LeaderTime,
    ent: &mut dyn Entropy,
) -> Result<SignatureSet, KeyFailure> {
    if let Err(IssuerError::ProbeFailed(why)) =
        CredentialIssuer::new(signer, cert.clone(), anchors, now, ent)
    {
        return Err(failure_of(why));
    }
    sign_probe(signer, ProbedKey::Credential, cert.group, cert.epoch, ent).map_err(failure_of)
}

/// The word a row stores for a probe that failed.
pub(crate) fn failure_of(why: ProbeFailure) -> KeyFailure {
    match why {
        ProbeFailure::Sign(_) => KeyFailure::SignFailed,
        ProbeFailure::SignerFault => KeyFailure::VerifyFailed,
        ProbeFailure::Encode(_) | ProbeFailure::Assertion(_) => KeyFailure::Other,
        ProbeFailure::Credential(refused) => match refused {
            CredError::CertMalformed
            | CredError::CertMismatch
            | CredError::CertWindow
            | CredError::UnknownIdentity
            | CredError::IdentityWindow
            | CredError::BadCert
            | CredError::GroupMismatch => KeyFailure::CertificateRefused,
            CredError::BadSignature => KeyFailure::VerifyFailed,
            CredError::ClockUntrusted
            | CredError::Malformed
            | CredError::LifetimeTooLong
            | CredError::NotYetValid
            | CredError::Expired
            | CredError::UnknownAccount
            | CredError::Proof(_)
            | CredError::UnknownScope => KeyFailure::Other,
        },
    }
}
