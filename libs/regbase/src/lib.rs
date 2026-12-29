//! Azlin registry vocabulary: the ids, times, bounded value types, shared enums, trust anchors,
//! signing rule and key proofs that the registry (azlin-registry, in azul-apps) and its clients
//! (azlin-creds, azlin-session, the services) share (planning/architecture.md section 5.3
//! "Registry: accounts, members, devices", section 2.4 "The metadata group and the session
//! plane"; build unit S9, lane W1-S9a).
//!
//! It is the vocabulary only: no I/O, no clock, no randomness of its own (an entropy source is a
//! parameter), no SQL, no Raft. It builds for `wasm32-unknown-unknown` and stays small, because the
//! services link it through azlin-creds.
//!
//! | module | what |
//! |---|---|
//! | [`ids`] | `FamilyId`, `CredentialNonce`, `TokenHash`, `VoterId`, `MetaGroupId`, `MetaGroupEpoch`, `LogIndex`, `KeyEpoch`, `Generation`; the ids of azlin-keys re-exported |
//! | [`time`] | `LeaderTime` (the leader's stamp), `LeaderClock`, `DayStart` ("Times are day starts", D37) |
//! | [`bytes`] | `SealedBlob`, `SignedBytes`, `SmallText`, `Features`, `RegionSet`, `UsedHashes`, `ClientVersion`: bounded, refusing, never truncating |
//! | [`enums`] | `AccountKind`, `AccountRole`, `MemberKind`, `PolicyEpoch` (from azlin-seams), `EntitlementState`, `RefusalWord` |
//! | [`anchors`] | `KeyWindow`, `AnchorSet`: the keys a verifier trusts, replicated state |
//! | [`sign`] | `signing_input` (azlin-keys' rule, re-exported), the domains of the proofs |
//! | [`document`] | `SignerPublic`, `SignerId`, `SignatureSet`, `DocumentKey`: a key with a classical and a post-quantum half, and the set of both signatures |
//! | [`hardware`] | `HardwareKey`, `HardwareSignature`, `check_hardware`: the second signature of a device, by a key inside its chip |
//! | [`strong`] | `StrongColumns`: the `kem_pub` and `sig_pub` columns of a member or a device, sized by the suite |
//! | [`proof`] | `Challenge` and `KeyProof` ("device key or token"), `Exporter` and `HelloProof` (a new connection) |
//! | [`error`] | the typed refusals |
//!
//! One vocabulary (COMMON-W1R R3): the ids of accounts, members, devices, spaces and user groups
//! are azlin-keys', the four shared enums and `PolicyEpoch` are azlin-seams', times and spans are
//! azlin-keys' `UnixTime` and `Span`, sizes are azlin-seams' `ByteCount`. The status codes of the
//! protocol are azlin-contract's; the registry crate imports them.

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

pub mod anchors;
pub mod bytes;
pub mod document;
pub mod enums;
pub mod error;
pub mod hardware;
pub mod ids;
pub mod proof;
pub mod sign;
pub mod strong;
pub mod time;

pub use anchors::{AnchorSet, KeyWindow, ANCHOR_WINDOWS_MAX};
pub use bytes::{
    ClientVersion, Features, RegionId, RegionSet, SealedBlob, SignedBytes, SmallText, UsedHashes,
    FEATURES_MAX, REGIONS_MAX, SEALED_BLOB_MAX, SIGNED_BYTES_MAX, SMALL_TEXT_MAX, USED_HASHES_KEPT,
};
pub use document::{
    document_verifier, new_key_suite, DocumentKey, SignatureSet, SignerId, SignerPublic, SuiteId,
};
pub use enums::{
    AccountKind, AccountRole, EntitlementState, MemberKind, PolicyEpoch, RefusalWord, UnknownWord,
};
pub use error::{
    BoundError, HardwareRefusal, IdParseError, KeyFault, ProofError, SetError, VersionError,
};
pub use hardware::{check_hardware, HardwareChip, HardwareKey, HardwareKind, HardwareSignature};
pub use ids::{
    AccountId, CredentialNonce, DeviceId, FamilyId, Generation, GroupId, KeyEpoch, LogIndex,
    MemberId, MetaGroupEpoch, MetaGroupId, SpaceId, TokenHash, UserGroupId, VoterId,
};
pub use proof::{
    hello_message, proof_message, sign_hello_proof, sign_key_proof, verify_hello_proof,
    verify_key_proof, Challenge, Exporter, HelloFrom, HelloProof, KeyProof, ProofKeys,
    ProofPurpose,
};
pub use sign::{signing_input, Domain};
pub use strong::{
    bundle_lens, strong_columns_len, strong_columns_len_max, SealPublic, StrongColumns,
};
pub use time::{DayStart, LeaderClock, LeaderTime};
