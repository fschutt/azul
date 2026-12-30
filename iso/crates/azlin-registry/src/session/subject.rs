//! Who asks for a credential, and how he shows it (planning/architecture.md section 2.4, section 5.3,
//! section 5.11 "SSO attestation"; build unit S9, lane W1-S9b).
//!
//! It is a DEVICE, an APP PRINCIPAL (a member of kind `app`), or a RECOVERY WAY of a person who has no
//! working device and holds the key that comes out of his code. Each of them signs over the connection with
//! the key whose public half is in the registry. There is no other secret between a device and the servers.
//!
//! Everything here is the COMMAND's side: plain data that the leader fills in before the entry is logged
//! (a verified attestation, a number that it drew), so that every voter applies the same entry to the same
//! state.

use azlin_regbase::{CredentialNonce, DeviceId, LeaderTime, MemberId, SmallText, Way};

use crate::rows::ProofOnConnection;

/// Who asks for a credential.
///
/// Implements planning/architecture.md section 2.4 and section 5.3.
///
/// Caller: `RefreshCmd::subject`; `prepare_refresh` builds it from the frame of azlin-creds.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RefreshSubject {
    /// A device of the account.
    Device {
        /// Which device.
        device: DeviceId,
        /// Its signature (`AsksFrom::Device`), and the one of the key in its chip when it has one. `last` and
        /// `attempt` stand in the signed message.
        proof: ProofOnConnection,
        /// The credential that it got last, as it says. `None` when it has none. See
        /// [`last`](super::last).
        last: Option<CredentialNonce>,
        /// How often it has asked with this `last`, this question included.
        attempt: u32,
    },
    /// An app principal of the account (a member of kind `app`).
    App {
        /// The member id of the principal.
        member: MemberId,
        /// Its signature (`AsksFrom::App`).
        proof: ProofOnConnection,
    },
    /// Somebody who comes back with one of his recovery ways.
    Recovering {
        /// Whose way it is.
        member: MemberId,
        /// Which of his ways.
        way: Way,
        /// The signatures of the key of the way (`AsksFrom::Recovery`). It has no hardware key.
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
