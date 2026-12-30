//! Who refreshes and what they prove (planning/architecture.md section 2.4 "refresh: device key or
//! token -> short-lived credentials", section 5.3 "App principals never do: ... They
//! authenticate with a non-rotating, scoped, expiring key pair instead", section 5.11 "SSO
//! attestation"; build unit S9, lane W1-S9b).
//!
//! The subject of a refresh is a DEVICE (it holds a rotating token family and proves itself with
//! the token, or with its device key when the token is lost: DRIFT X-D-07), an APP PRINCIPAL (it
//! holds a key pair and no family, and proves itself with its key), or a RECOVERY WAY of a member
//! (somebody without a working device, who has the key that comes out of his code). Everything here is the
//! COMMAND's side: plain data the leader fills in before the entry is logged (a verified
//! attestation, a hash the leader drew) so that every voter applies the same entry to the same
//! state. A command carries no secret: a token travels as its hash.
//!
//! DRIFT X-DELTA-W1S9B-1: the brief's `Device { device, family, proof }` names a family also for a
//! key proof, but a key proof has none (the frame of azlin-creds carries none: the device lost its
//! token, and with it the family id); the family is part of the TOKEN proof here, and a key proof
//! resolves the device's live family from the registry.

use azlin_regbase::{DeviceId, FamilyId, LeaderTime, MemberId, SmallText, TokenHash, Way};

use crate::rows::ProofOnConnection;

/// What a device offers to prove it may refresh: its token (the family it names and the hash of the
/// secret) or a signature with its device key over the connection.
///
/// Implements planning/architecture.md section 2.4 ("device key or token") and DRIFT X-D-07.
///
/// Caller: `RefreshSubject::Device`; `prepare_refresh` builds it from the frame of azlin-creds.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DeviceProof {
    /// The token of a family: the family the token names and the hash of its secret. A hash that is
    /// not one of the family's is refused (`Unauthorized`), an old one is a reuse.
    Token {
        /// The family the token names.
        family: FamilyId,
        /// The hash of the token's secret (`token_hash`): never the secret.
        hash: TokenHash,
    },
    /// A signature with the device key over `proof_message(Refresh, account, device, exporter)`
    /// (azlin-regbase's `proof`). The registry checks it against the device's `sig_pub` and
    /// `hardware_key`.
    Key(ProofOnConnection),
}

/// What an app principal offers: a signature with its key over
/// `proof_message(AppRefresh, account, member, exporter)`. An app principal NEVER presents a token
/// (concurrent instances would trip reuse detection and revoke themselves: section 5.3).
///
/// Caller: `RefreshSubject::App`.
pub type AppProof = ProofOnConnection;

/// Who refreshes.
///
/// Implements planning/architecture.md section 2.4 and section 5.3.
///
/// Caller: `RefreshCmd::subject`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RefreshSubject {
    /// A device of the account.
    Device {
        /// The device that refreshes.
        device: DeviceId,
        /// Its proof.
        proof: DeviceProof,
    },
    /// An app principal of the account (a member of kind `app`).
    App {
        /// The member id of the principal.
        member: MemberId,
        /// Its key proof.
        proof: AppProof,
    },
    /// Somebody who comes back with one of his recovery ways.
    Recovering {
        /// Whose way it is.
        member: MemberId,
        /// Which of his ways.
        way: Way,
        /// The signatures of the key of the way (`ProofPurpose::Recovery`). It has no hardware key.
        proof: ProofOnConnection,
    },
}

/// The single sign-on facts the leader verified from an `azlin-sso-attest-v1` (section 5.11)
/// before it logged the entry: which identity provider vouched and when the person signed in
/// there. The registry compares the age with the policy's `sso_max_age`; the signature, the
/// subject and the attestation's own expiry are the leader's checks (the apply has no key to read
/// them with).
///
/// DRIFT X-DELTA-W1S9B-8: the plan gives `sso` no shape; this is azlin-creds' `SsoClaim` (a
/// provider word and an auth time) as plain facts.
///
/// Caller: `RefreshCmd::sso`, `GrantFacts::sso`; S9i's `claims_of` maps it to the claim.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SsoFacts {
    /// The identity provider that vouched (1 to 64 printable ASCII bytes, as the claim's).
    pub provider: SmallText,
    /// When the person signed in at the provider.
    pub auth_time: LeaderTime,
}

/// What the leader verified about an app principal's attestation evidence before it logged the
/// entry (section 6.8: `attestation_policy`): the policy word the evidence satisfies. The
/// registry compares the word with the principal's own `attestation_policy`.
///
/// DRIFT X-DELTA-W1S9B-9: the plan names the policy and gives no rule for it; a principal whose
/// row names a policy refreshes only with facts that name the same word.
///
/// Caller: `RefreshCmd::attestation`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AttestationFacts {
    /// The policy word the verified evidence satisfies.
    pub policy: SmallText,
}
