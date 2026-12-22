//! The session plane of the metadata group: the refresh and the token families (planning/
//! architecture.md section 2.4 "The metadata group and the session plane": "refresh: device key or
//! token -> short-lived credentials", "token families, reuse detection"; section 5.3 `reg_family`;
//! section 5.10 `credential_ttl_s`; section 5.11 "Credential v2"; build unit S9, lane W1-S9b).
//!
//! This is the part of the token server's session role that moves into the metadata group
//! (`azlin-token`'s `drives.rs` is the specification), as PURE functions over the registry: no I/O,
//! no clock, no randomness (the leader draws the secrets before it logs the entry).
//!
//! | module | what |
//! |---|---|
//! | [`token`] | the token (`dt_<family>.<secret>`), the strict `parse_token`, `token_hash`: the secret half lives only in witnesses |
//! | [`subject`] | who refreshes and what they prove: a device (token or key), an app principal (key); the verified SSO and attestation facts |
//! | [`refresh`] | `apply_refresh`: classification, reuse revocation, the standing checks, the rotation and the grant |
//! | [`expiry`] | the idle rule and the join deadline, the credential's lifetime, `sweep_families` |
//! | [`refusal`] | `RefreshRefusal`: every refusal's status, reason word and whether the token was spent |
//! | [`prepare`] | `prepare_refresh`: the leader's draws and the `PendingToken` that carries the new secret to the answer |
//!
//! The order of one refresh, across the units: the verb handler decodes the frame
//! (azlin-creds), the leader verifies what the apply cannot (a key proof's challenge, the SSO
//! attestation), [`prepare_refresh`] draws the new token, the nonce and a family id, the entry is
//! logged, every voter runs [`apply_refresh`], and the leader signs the credential from the grant's
//! facts and answers ([`PendingToken::into_answer`]: the one way the token leaves).

pub mod expiry;
pub mod prepare;
pub mod refresh;
pub mod refusal;
pub mod subject;
pub mod token;

#[cfg(test)]
mod tests;

pub use expiry::{
    family_expires_at, sweep_families, SweepReport, BANNED_CREDENTIAL_TTL, FAMILY_IDLE,
    JOIN_DEADLINE, MAX_CREDENTIAL_TTL, MIN_CREDENTIAL_TTL, SWEEP_WINDOW, WRITABLE_GRACE,
};
pub use prepare::{
    prepare_refresh, AnswerError, PendingToken, PrepareError, Prepared, RefreshAnswer,
    RefreshRequest,
};
pub use refresh::{apply_refresh, Grant, GrantFacts, RefreshCmd, RefreshOutcome};
pub use refusal::RefreshRefusal;
pub use subject::{AppProof, AttestationFacts, DeviceProof, RefreshSubject, SsoFacts};
pub use token::{
    parse_token, token_hash, PresentedSecret, Token, TokenError, TOKEN_FAMILY_LEN, TOKEN_PREFIX,
    TOKEN_SECRET_LEN, TOKEN_TEXT_LEN,
};
