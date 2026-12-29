//! The signed structures and their domain strings (planning/architecture.md 2.5 "Signed structures, each
//! with its own domain string"). A signature is made over `domain || 0x00 || the structure's bytes`, so a
//! signature of one structure is no signature of another; the construction itself is the CBOR codec's and
//! the signing helpers' (azlin-cbor, azlin-keys). This is the list. A test looks through the sources: each
//! domain that a program signs with stands here, so nobody takes one for a second structure.

/// Where a domain string comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DomainSource {
    /// Written in 2.5's list.
    Plan,
    /// Proposed by the units that build the structure, because the plan gives it a signature and no domain
    /// (X-DELTA-W1S5-9): it moves to `Plan` when 2.5's list names it.
    Proposed,
}

/// One signed structure.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SignedDomain {
    pub domain: &'static str,
    /// What the structure is, and where the plan describes it.
    pub structure: &'static str,
    pub source: DomainSource,
}

const fn plan(domain: &'static str, structure: &'static str) -> SignedDomain {
    SignedDomain {
        domain,
        structure,
        source: DomainSource::Plan,
    }
}

const fn proposed(domain: &'static str, structure: &'static str) -> SignedDomain {
    SignedDomain {
        domain,
        structure,
        source: DomainSource::Proposed,
    }
}

/// 2.5's list, in its order, then the proposals. "...plus the map, delegation and seed-list formats" are
/// not strings here: the plan names those formats without a domain (X-DELTA-W1S5-5).
pub const SIGNED_DOMAINS: &[SignedDomain] = &[
    plan(
        "azlin-entitlement-v2",
        "entitlement v2 (5.11), signed by the payments key",
    ),
    plan("azlin-team-log-v1", "a team log entry (5.9)"),
    plan("azlin-space-chain-v1", "a space chain entry (5.9)"),
    plan(
        "azlin-sso-attest-v1",
        "an SSO attestation (5.11), signed by the identity service",
    ),
    plan(
        "azlin-member-assert-v1",
        "a member assertion (5.11), signed by the metadata group",
    ),
    plan("azlin-audit-seg-v1", "an audit segment (5.14)"),
    plan(
        "azlin-credential-v2",
        "a credential (5.11), signed by the metadata group's credential key",
    ),
    plan(
        "azlin-credential-cert-v1",
        "the certificate of the key that signs credentials (2.4), signed by the identity key of the metadata group, which the map names",
    ),
    plan(
        "azlin-key-probe-v1",
        "a new identity key or credential key of a metadata group shows that it signs, before it is used (2.4)",
    ),
    proposed(
        "azlin-envelope-v2",
        "an envelope's `sig` (5.5): `signer`, `sig`",
    ),
    proposed(
        "azlin-pointer-v2",
        "a pointer's `sig` (5.7): `author_device`, `sig`",
    ),
    proposed(
        "azlin-log-record-v1",
        "an append-log record's signature (5.13): `author_device`",
    ),
    proposed(
        "azlin-refresh-v1",
        "a device shows its key to renew its credential (2.4)",
    ),
    proposed(
        "azlin-enroll-finish-v1",
        "a new device shows its keys to get its first credential (5.3)",
    ),
    proposed(
        "azlin-app-refresh-v1",
        "an app shows its key to renew its credential (5.3)",
    ),
    proposed(
        "azlin-hello-v1",
        "a device shows its key on a new connection, over the exporter of the connection (2.5)",
    ),
    proposed(
        "azlin-app-hello-v1",
        "an app shows its key on a new connection, over the exporter of the connection (2.5)",
    ),
    proposed(
        "azlin-key-v1",
        "the certificate of a key that signs the map, signed by the offline root",
    ),
    proposed(
        "azlin-key-revoke-v1",
        "takes such a certificate back, signed by the offline root",
    ),
    proposed(
        "azlin-space-entry-v1",
        "an entry of the log of a space (5.13): the files, and who changed them",
    ),
    proposed(
        "azlin-restore-record-v1",
        "the record of a restore: its number, the time and the root over its rows (2.17), signed by the operator with the map key",
    ),
    proposed(
        "azlin-promote-order-v1",
        "the order that makes another region the home of a space, `space_promote` (2.10)",
    ),
    proposed(
        "azlin-space-kit-people-v1",
        "space-kit: a change of who may use a space",
    ),
    proposed("azlin-space-kit-log-v1", "space-kit: a line of a log"),
    proposed(
        "azlin-space-kit-upload-v1",
        "space-kit: an upload that waits for its approval",
    ),
    proposed("azlin-space-kit-link-v1", "space-kit: a link"),
    proposed(
        "azlin-space-kit-link-caller-v1",
        "space-kit: who asks through a link",
    ),
    proposed(
        "azlin-space-kit-second-use-v1",
        "space-kit: a code that was used a second time",
    ),
    proposed(
        "azlin-space-kit-document-line-v1",
        "space-kit: a change of a document that several people have open",
    ),
    proposed(
        "azlin-space-kit-document-guests-v1",
        "space-kit: the guests of such a document",
    ),
    proposed(
        "azlin-space-kit-document-here-v1",
        "space-kit: a device says that it has such a document open",
    ),
    proposed(
        "azlin-space-kit-document-proof-v1",
        "space-kit: two devices that have such a document open and are connected directly show who they are",
    ),
];
