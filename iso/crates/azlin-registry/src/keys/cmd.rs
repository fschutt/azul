//! The commands of the keys module and the one function that applies them (planning/architecture.md
//! section 2.4 "The metadata group's keys"; build unit S9, lane W1-S9f).
//!
//! No command names its metadata group: a key belongs to the group whose log the entry is in
//! ([`ApplyCtx::group`]), and a certificate that names another one is refused.

use azlin_creds::Certificate;
use azlin_regbase::{KeyEpoch, SealedBlob, SignatureSet, SignerPublic, VoterId};

use super::custody::{install_identity, reseal, stage_credential, Seals};
use super::life::{activate, probe_failed, probe_ok, retire, revoke};
use super::pins::EpochPin;
use super::refusal::KeyOutcome;
use crate::apply::{Applied, ApplyCtx};
use crate::error::ApplyError;
use crate::rows::{KeyFailure, KeyKind, RevokeReason};
use crate::store::RegistryRead;

/// One step in the life of a metadata group's keys.
///
/// The leader makes all of them but `Revoke`, which is the operator's.
///
/// Caller: `apply_key`; S9i's dispatcher (`Command::Key`), the leader's rotation (`holder`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum KeyCmd {
    /// A new identity key, which the signed map names already.
    InstallIdentity {
        /// Its number.
        epoch: KeyEpoch,
        /// The public key.
        public: SignerPublic,
        /// The probe of the key: a signature only its holder can make.
        proof: SignatureSet,
        /// The secret key, sealed to each voter.
        sealed: Seals,
        /// The leader's pin of the identity key.
        seen: EpochPin,
    },
    /// A new credential key. Group, number and public key are the certificate's.
    StageCredential {
        /// The identity key's certificate.
        cert: Certificate,
        /// The secret key, sealed to each voter.
        sealed: Seals,
        /// The leader's pin of the credential key.
        seen: EpochPin,
    },
    /// The waiting key was tried and works.
    ProbeOk {
        /// Its number.
        epoch: KeyEpoch,
        /// The probe of the key.
        proof: SignatureSet,
    },
    /// The waiting key was tried and does not work. The active key stays.
    ProbeFailed {
        /// Its number.
        epoch: KeyEpoch,
        /// Why.
        why: KeyFailure,
    },
    /// The waiting key takes over.
    Activate {
        /// Its number.
        epoch: KeyEpoch,
    },
    /// One more voter gets its sealed copy.
    Reseal {
        /// The kind of key.
        kind: KeyKind,
        /// Its number.
        epoch: KeyEpoch,
        /// The voter.
        voter: VoterId,
        /// Its copy.
        blob: SealedBlob,
    },
    /// The credential key before the active one is over.
    Retire {
        /// Its number.
        epoch: KeyEpoch,
    },
    /// A key is stolen, or may be.
    Revoke {
        /// The kind of key.
        kind: KeyKind,
        /// Its number.
        epoch: KeyEpoch,
        /// Why.
        reason: RevokeReason,
    },
}

/// Applies one command to the group's keys. Pure: the same registry, entry and command give the same
/// changes on every voter. A refused command and a repeat change nothing.
///
/// Implements planning/architecture.md section 2.4 ("The voters hold the identity key and the credential
/// key ... The credential key rotates every 30 days"), section 1.4 rule 9 and section 2.19.
///
/// # Errors
///
/// The store did not answer, holds a damaged row, or an invariant is broken. Never a refusal.
///
/// Caller: S9i's dispatcher.
pub fn apply_key(
    view: &impl RegistryRead,
    ctx: &ApplyCtx,
    cmd: &KeyCmd,
) -> Result<Applied<KeyOutcome>, ApplyError> {
    match cmd {
        KeyCmd::InstallIdentity {
            epoch,
            public,
            proof,
            sealed,
            seen,
        } => install_identity(view, ctx, *epoch, public, proof, sealed, *seen),
        KeyCmd::StageCredential { cert, sealed, seen } => {
            stage_credential(view, ctx, cert, sealed, *seen)
        }
        KeyCmd::ProbeOk { epoch, proof } => probe_ok(view, ctx, *epoch, proof),
        KeyCmd::ProbeFailed { epoch, why } => probe_failed(view, ctx, *epoch, *why),
        KeyCmd::Activate { epoch } => activate(view, ctx, *epoch),
        KeyCmd::Reseal {
            kind,
            epoch,
            voter,
            blob,
        } => reseal(view, ctx, *kind, *epoch, *voter, blob),
        KeyCmd::Retire { epoch } => retire(view, ctx, *epoch),
        KeyCmd::Revoke {
            kind,
            epoch,
            reason,
        } => revoke(view, ctx, *kind, *epoch, *reason),
    }
}
