//! The signed structures and their domain strings (planning/architecture.md 2.5 "Signed structures, each
//! with its own domain string"). A signature is made over `domain || 0x00 || the structure's bytes`, so a
//! signature of one structure is no signature of another; the construction itself is the CBOR codec's and
//! the signing helpers' (azlin-cbor, azlin-keys). This is the list. A test looks through the sources: each
//! domain that a program signs with stands here, so nobody takes one for a second structure.
//!
//! The rows of [`DomainSource::Program`] are not part of azlin/1. They stand here so that a name is taken once. A row
//! stays when its program is gone, because old signatures stay.
//!
//! Some structures are older than the rule above: there a line end follows the domain, or the first field follows it
//! without a byte between them, as in `azlin-receipt-v1`.

/// Where a domain string comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DomainSource {
    /// Written in 2.5's list.
    Plan,
    /// Proposed by the units that build the structure, because the plan gives it a signature and no domain
    /// (X-DELTA-W1S5-9): it moves to `Plan` when 2.5's list names it.
    Proposed,
    /// A program of ours signs with it, and it is not a structure of azlin/1: the image of a server, the groups
    /// of a workspace.
    Program,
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

const fn program(domain: &'static str, structure: &'static str) -> SignedDomain {
    SignedDomain {
        domain,
        structure,
        source: DomainSource::Program,
    }
}

/// 2.5's list, in its order, then the proposals, then the names of programs outside of azlin/1. The plan also
/// lists "the map, delegation and seed-list formats" without a domain (X-DELTA-W1S5-5): `azlin-map-v1`,
/// `azlin-key-v1` and `azlin-seeds-v1` are theirs.
pub const SIGNED_DOMAINS: &[SignedDomain] = &[
    plan(
        "azlin-entitlement-v3",
        "entitlement v3 (5.11), signed by the payments key",
    ),
    plan("azlin-team-log-v1", "a team log entry (5.9)"),
    plan(
        "azlin-space-chain-v2",
        "an entry of the list of the members of a space (5.9), with the place in the team log that its author had read",
    ),
    plan(
        "azlin-sso-attest-v1",
        "an SSO attestation (5.11), signed by the identity service",
    ),
    plan(
        "azlin-member-assert-v2",
        "a member assertion (5.11), signed by the metadata group",
    ),
    plan("azlin-audit-seg-v1", "an audit segment (5.14)"),
    plan(
        "azlin-credential-v3",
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
        "azlin-strong-envelope-v1",
        "an envelope that is sealed with P-384 and ML-KEM-1024 (5.5), signed over the signer, the context and the sealed body",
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
        "azlin-log-record-v2",
        "a record of a log (5.13): a message, the word that a pack has a part of the log, or an order such as `object_delete`",
    ),
    proposed(
        "azlin-refresh-v2",
        "a device shows its key to renew its credential (2.4)",
    ),
    proposed(
        "azlin-app-refresh-v2",
        "an app shows its key to renew its credential (5.3)",
    ),
    proposed(
        "azlin-recovery-v1",
        "somebody without a working device shows a way back into his account, the code on the paper or two contacts, over the exporter of the connection (5.5)",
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
        "azlin-shown-v1",
        "the holder of a member assertion shows it to one receiver: a connection, a room or a service (5.11)",
    ),
    proposed(
        "azlin-peer-v1",
        "the address at which a device answers other devices of the same people directly, for at most an hour",
    ),
    proposed(
        "azlin-drop-v1",
        "a file that somebody puts into a file request which takes files from him only, in `request_upload`",
    ),
    proposed("azlin-map-v1", "the map of a cluster, signed by a map key"),
    proposed(
        "azlin-seeds-v1",
        "the list of the first servers that a program asks, made from a map and signed by the same map key",
    ),
    proposed(
        "azlin-root-vouch-v2",
        "the root key says which map key has a generation in which cluster, what it may sign, from when, and which older ones end",
    ),
    proposed(
        "azlin-map-settle-v1",
        "the root key says which of two maps with one number counts, in a new map; signed by the root key",
    ),
    proposed(
        "azlin-key-v1",
        "the certificate of a key below the map keys, such as the payments key, signed by a map key",
    ),
    proposed(
        "azlin-key-revoke-v1",
        "takes such a certificate back, signed by a map key",
    ),
    proposed(
        "azlin-account-order-v1",
        "an order of the operator about an account: it is locked, its links are off, or its files are archived (4.1), signed with the map key",
    ),
    proposed(
        "azlin-group-identity-v1",
        "the public half of the first identity key of a metadata group, signed by the server that made it with the key of its links",
    ),
    proposed(
        "azlin-space-entry-v1",
        "an entry of the log of a space (5.13): the files, and who changed them",
    ),
    proposed(
        "azlin-space-chain-v1",
        "space-kit: an entry of the list of the members of a space",
    ),
    proposed(
        "azlin-team-head-v1",
        "the newest entry of a team log and the root over everybody who belongs to the account now (5.9), signed by the metadata group",
    ),
    proposed(
        "azlin-space-head-v1",
        "the newest entry of the list of the members of a space, and how far its files go (5.9), signed by the metadata group",
    ),
    proposed(
        "azlin-time-v1",
        "the time for whoever asked with a random number, in the answer to `ping`, signed by the metadata group",
    ),
    proposed(
        "azlin-log-ends-v1",
        "how far each log of a space goes, for a new key of the space (5.13), signed by the metadata group",
    ),
    proposed(
        "azlin-pack-receipt-v1",
        "a server says which parts of an object are on its disks, in the answer to `pack_commit`",
    ),
    proposed(
        "azlin-restore-record-v2",
        "the record of a restore: whether it is about one space or the whole storage, its number, the time and the root over its rows (2.17), signed by the operator with the map key",
    ),
    proposed(
        "azlin-meta-skip-v1",
        "every voter passes over one entry of the metadata group that none of them can apply (2.4), signed by the operator with the map key",
    ),
    proposed(
        "azlin-endpoints-v1",
        "where a server finds the databases of the operator, and with which token (4.1, 4.2), signed by the operator with the map key",
    ),
    proposed(
        "azlin-promote-order-v2",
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
    proposed(
        "azlin-operator-document-v1",
        "a document of the storage operator that is no map, such as its price list, which is the answer to `price_list`",
    ),
    proposed(
        "azlin-receipt-v1",
        "a server says that a shard is on its disk, in the answer to `shard_put`",
    ),
    program(
        "azlin-operator-card-v1",
        "the card that a storage operator hands out: its name, its servers and its price keys",
    ),
    program("azlin-tlog-note-log-v1", "the signature of a public log under the state of its tree"),
    program(
        "azlin-tlog-note-cosignature-v1",
        "the signature of a witness under the same state, with the time",
    ),
    program("azlin-image-v1", "the list of the files of a server image, signed by the release key"),
    program("azlin-downgrade-v1", "permits an older image, signed by the release key"),
    program("azlin-activate-v1", "a phone approves that an image goes live"),
    program("azlin-key-change-v1", "a phone approves another release key"),
    program("azlin-refuse-v1", "a phone says no to one of these requests"),
    program("azlin-approvers-sig-v1", "the list of the phones that may approve"),
    program(
        "azlin-row-v1",
        "a row of the control database: a server, a bucket, a setting, a price ladder",
    ),
    program("azlin-access-key-row-v1", "a row of an access key that reads, or reads and writes"),
    program(
        "azlin-access-key-row-v2",
        "a row of an access key with another right, such as only to add",
    ),
    program("azlin-block-secret-row-v1", "a row with the secret of a block of customers"),
    program(
        "azlin-control-token-v1",
        "the operator hands a server its token for the control database",
    ),
    program("azlin-master-vouch-v1", "a token master names the next one"),
    program(
        "azlin-admin-token-renewal-v1",
        "a new admin token for a server whose old one has ended",
    ),
    program(
        "azlin-audit-v1",
        "a line of the operator's log of actions; the signature covers its hash",
    ),
    program(
        "azlin-filing-anchor-v1",
        "a tax return as it was filed; the signature covers its hash",
    ),
    program(
        "azlin-period-v1",
        "a paid month, signed blind: the token server does not see for whom",
    ),
    program(
        "azlin-archive-restore-v1",
        "a device asks for the files of a drive that was put into the archive",
    ),
    program("azlin-device-key-v1", "a device shows the key that it registers for a drive"),
    program("azlin-credits-request-v1", "a machine asks for credits"),
    program("azlin-credits-hold-v1", "the ticket for credits that are set aside for a run"),
    program("azlin-groups-settings-v1", "the groups of a workspace"),
    program("azlin-workspace-login-v1", "a person shows the key of an account of a workspace"),
    program("azlin-workspace-recovery-v1", "the key of a recovery code belongs to this account"),
];
