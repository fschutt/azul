//! The session plane of the metadata group: the refresh (planning/architecture.md section 2.4 "The
//! metadata group and the session plane": "refresh: device key -> short-lived credentials"; section 5.10
//! `credential_ttl_s`; section 5.11 "Credential v2"; build unit S9, lane W1-S9b).
//!
//! PURE functions over the registry: no I/O, no clock, no randomness (the leader draws the number of the
//! credential before it logs the entry).
//!
//! Nobody has a secret here that he could send. Whoever asks signs over the connection on which he asks, and
//! the credential that he gets names the key of that signature. So neither a message that somebody wrote down
//! nor a credential that somebody copied is good for anything without the key.
//!
//! | module | what |
//! |---|---|
//! | [`subject`] | who refreshes and what they prove: a device, an app principal or a recovery way; the verified SSO and attestation facts |
//! | [`refresh`] | `apply_refresh`: the signature, the standing checks and the grant |
//! | [`last`] | whether one computer asks with the key of a device, or two; whether a question is a late one |
//! | `rules` | the strictest rules of the account and of the groups of a person |
//! | [`expiry`] | the credential's lifetime |
//! | [`refusal`] | `RefreshRefusal`: every refusal's status and reason word |
//! | [`prepare`] | `prepare_refresh`: the leader's draw |
//!
//! The order of one refresh, across the units: the verb handler decodes the frame
//! (azlin-creds), the leader verifies what the apply cannot (the SSO
//! attestation), [`prepare_refresh`] draws the nonce, the entry is
//! logged, every voter runs [`apply_refresh`], and the leader signs the credential from the grant's
//! facts and answers.

pub mod expiry;
pub mod last;
pub mod prepare;
pub mod refresh;
pub mod refusal;
pub(crate) mod rules;
pub mod subject;

#[cfg(test)]
mod tests;

pub use expiry::{BANNED_CREDENTIAL_TTL, MAX_CREDENTIAL_TTL, MIN_CREDENTIAL_TTL};
pub use last::Match;
pub use prepare::{prepare_refresh, PrepareError, RefreshRequest};
pub use refresh::{apply_refresh, Grant, GrantFacts, Reaches, RefreshCmd, RefreshOutcome};
pub use refusal::RefreshRefusal;
pub use subject::{AttestationFacts, RefreshSubject, SsoFacts};
