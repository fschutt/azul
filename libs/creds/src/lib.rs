//! Azlin credentials: the signed structures of the session plane, with issue and verify, and nothing about
//! the registry's state (planning/architecture.md section 2.4 "Credentials are verifiable on every
//! node", section 5.11 "Access: entitlements, credentials, assertions, attestations", section 2.5
//! "Signed structures, each with its own domain string"; build unit S9, lane W1-S9e).
//!
//! | module | what |
//! |---|---|
//! | [`canon`] | the five signature domains, the [`Canonical`] seam (the bytes that are signed), the codec's limits |
//! | [`cert`] | [`Certificate`]: the identity key certifies a credential key; `certify`, `verify_cert` |
//! | [`claims`] | [`CredentialClaims`], [`GrantClaims`], [`AssertionClaims`], [`SsoClaim`], [`Holder`] and their wire form |
//! | [`credential`] | [`Credential`], [`VerifiedCredential`], `verify_credential`; `verify_given_out` for the device that gets one |
//! | [`assertion`] | [`Assertion`], [`VerifiedAssertion`], `verify_assertion`: the member assertion services verify |
//! | [`entitlement`] | [`EntitlementClaims`], [`SignedEntitlement`], `sign_entitlement`, `verify_entitlement` |
//! | [`documents`] | `sign_team_head`, `sign_space_head`, `sign_time`, `sign_ends`: the documents of azlin-chain that a metadata group signs |
//! | [`refresh`] | [`RefreshRequest`] and [`RefreshAnswerWire`]: the frames of a refresh (a signature over the connection; a grant, a refusal, or "you have asked again since") |
//! | [`notice`] | [`AccountNotice`]: what the servers say about the account itself beside a new credential |
//! | [`scopes`] | [`Scopes`]: what a credential may do at most (only narrows) |
//! | [`order`] | [`SignOrder`], [`SignFor`]: what a key is asked to sign: a typed document, never loose bytes |
//! | [`signer`] | [`Signer`], the seam of the key holder; [`SeedSigner`] |
//! | [`groups`] | [`AccountGroups`], [`InstalledAccount`]: which metadata group an account lives on, a required parameter of the verifiers (D-W1S9E3) |
//! | [`verify`] | [`VerifierNow`], [`ClockTrust`], [`VerifyRules`]: who judges time (D-12) |
//! | [`issuer`] | [`CredentialIssuer`], [`AssertionIssuer`]: made only after a probe verified (section 1.4 rule 9) |
//! | [`probe`] | [`KeyProbe`]: a new key of the metadata group proves that somebody holds it and that it signs |
//! | [`error`] | the typed refusals |
//!
//! THE SIGNING RULE: every document carries a signature SET, a classical signature (Ed25519) and a
//! post-quantum one (ML-DSA-87), and both must verify: a document with one of the two is refused when it
//! is read (`azlin_regbase::SignatureSet`). Each signature covers `domain || 0x00 || canonical CBOR`,
//! framed once by azlin-keys' `signing_input`. A [`Signer`] takes a typed [`SignOrder`] and never loose
//! bytes. The bytes are written and read with
//! `azlin-cbor`; a signed structure keeps the exact bytes its signature covers. A paper with a field that the
//! reader does not know is refused: an older server does not skip a "for this space only".
//!
//! THE CHAIN (section 2.4): the metadata group's long-lived IDENTITY key (named by the cluster map and
//! carried in the [`AnchorSet`](azlin_regbase::AnchorSet)) certifies each CREDENTIAL key, and every
//! credential carries that certificate. A node verifies a credential with two signature checks and no
//! registry read; whether the credential is revoked is the registry's question, asked by S9g. The chain
//! alone proves that SOME group of the map vouches for the account, so the verifiers are also GIVEN
//! where the account lives ([`AccountGroups`], required: a voter of another group is `GroupMismatch`,
//! an alarm), and an entitlement is refused when its payments key is revoked from its day (the anchors'
//! `KeyWindow::revoked_from`: `Revoked`, an alarm); decision D-W1S9E3.
//!
//! THE HARDWARE KEY: a device may have a second key inside its chip. Its credential then names that key,
//! and `verify_credential` refuses the credential without a good signature of it over the connection
//! ([`Shown`], a required parameter). The signature stands beside the device's signature set and never
//! replaces it.
//!
//! It is the crate the services link: pure (no clock, no file, no network, no randomness of its own: all
//! come in through seams), no unsafe code, and it builds for `wasm32-unknown-unknown`.

#![forbid(unsafe_code)]
#![cfg_attr(
    not(test),
    deny(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        clippy::unreachable,
        clippy::todo,
        clippy::unimplemented,
        clippy::indexing_slicing
    )
)]
#![warn(missing_docs)]

pub mod assertion;
pub mod canon;
pub mod cert;
pub mod claims;
pub mod credential;
pub mod documents;
pub mod entitlement;
pub mod error;
pub mod groups;
pub mod issuer;
pub mod notice;
pub mod order;
pub mod probe;
pub mod refresh;
pub mod scopes;
pub mod shown;
pub mod signer;
pub mod verify;

pub use assertion::{
    verify_assertion, verify_assertion_bytes, verify_assertion_with, Assertion, VerifiedAssertion,
};
pub use canon::{
    signing_preimage, Canonical, ALL_DOMAINS, CREDENTIAL_CERT_V1, CREDENTIAL_V3, DOCUMENT_MAX,
    ENTITLEMENT_V3, KEY_PROBE_V1, MEMBER_ASSERT_V2, SHOWN_V1,
};
pub use cert::{certify, verify_cert, CertBody, Certificate, MAX_CERT_SPAN};
pub use claims::{
    AssertionClaims, CredentialClaims, GrantClaims, Holder, SsoClaim, MAX_GROUPS, RECOVERY_LIFETIME,
};
pub use credential::{
    verify_credential, verify_credential_bytes, verify_credential_with, verify_given_out,
    Credential, Shown, VerifiedCredential,
};
pub use documents::{sign_ends, sign_space_head, sign_team_head, sign_time, DocumentError};
pub use entitlement::{
    sign_entitlement, verify_entitlement, verify_entitlement_with, EntitlementClaims,
    EntitlementFor, GenuineEntitlement, SignedEntitlement, VerifiedEntitlement, Waits, ISSUE_SKEW,
};
pub use error::{
    AssertError, CanonicalError, CertError, CredError, EntitlementError, IssueError, IssuerError,
    ProbeFailure, WireError,
};
pub use groups::{AccountGroups, InstalledAccount};
pub use issuer::{AssertionIssuer, CredentialIssuer};
pub use notice::AccountNotice;
pub use order::{SignFor, SignOrder};
pub use probe::{sign_probe, verify_probe, KeyProbe, ProbedKey};
pub use refresh::{
    OwnDevice, RefreshAnswerWire, RefreshFrom, RefreshRequest, CREDENTIAL_MAX, MAX_OWN,
};
pub use scopes::{
    AppPerms, AppScope, LinkRef, LogRef, RequestRef, Scope, ScopedOp, Scopes, ScopesError,
    MAX_SCOPES,
};
pub use shown::{sign_shown, End, HolderProof, ShownPaper, ShownTo};
pub use signer::{SeedSigner, SignError, Signer};
pub use verify::{ClockTrust, NodeTime, VerifierNow, VerifyRules};
