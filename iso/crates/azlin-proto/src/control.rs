//! Rows of the control database (§4.6) and the snapshot a node caches (`control-cache.json`).
//!
//! Secrets stay sealed in these structs; unsealing happens in the node, in memory only.

use std::borrow::Borrow;

use serde::{Deserialize, Serialize};

use crate::units::{ByteSize, Days, DbClock, Millis, NodeClock, OperatorClock, Secs, UnixSecs};

/// Why a bucket takes no writes (the contract's): each reason has its node code.
pub use azlin_contract::ReadOnlyWhy;
/// What each state of a drive takes (the contract's one table, [`DriveAccess::permits`], which
/// the nodes refuse by and the apps offer by), whose credential a request carries, and an
/// encrypted drive's index with the allowance a frozen drive's owner commits it within
/// ([`DriveAccess::takes_index_commit`]).
pub use azlin_contract::{
    is_index_key, BucketOp, CredentialKind, DriveAccess, INDEX_ALLOWANCE, INDEX_OBJECT_MAX,
    INDEX_PREFIX,
};
/// An unpaid drive's times (the contract's): writable for the grace after its period, read-only
/// for the read-only time, then locked (its files moved to one offline copy, kept with no
/// promised time); paid through `pay_through` (three months after its old period end) before it
/// comes back.
pub use azlin_contract::{
    pay_through, LOCK_AFTER_SECS, READ_ONLY_SECS, RESTORE_OWED_SECS, WRITABLE_GRACE_SECS,
};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Block {
    pub id: i64,
    pub name: String,
    pub endpoint: String,
    pub box_pubkey: String,
    pub k: u32,
    pub m: u32,
    pub created_at: i64,
    /// `local` (volumes + erasure coding) or `remote-s3` (the overflow block's bucket at an
    /// S3-compatible service, §7.10).
    #[serde(default = "default_backend")]
    pub backend: String,
}

fn default_backend() -> String {
    "local".into()
}

impl Block {
    /// One node per piece of a chunk: k + m slots (§4.2). A block never grows by a node: more
    /// servers are a new block (§7.3, RC11).
    pub fn slots(&self) -> u32 {
        self.k.saturating_add(self.m)
    }

    pub fn has_slot(&self, slot: u32) -> bool {
        slot < self.slots()
    }
}

/// A place where servers stand (§7.14): a provider's location or our own rack. Placement of new buckets
/// prefers sites by `weight`; `draining` sites take no new buckets and `site drain --move` empties them.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Site {
    pub name: String,
    pub provider: String,
    pub location: Option<String>,
    /// The hardware profile servers here have by default (a profile slug); empty: none, and
    /// `server add` asks for one. Serialized as `target`, the name `azctl --json` contract 1 and
    /// the nodes' control caches have.
    #[serde(rename = "target", alias = "profile")]
    pub profile: String,
    pub weight: i64,
    pub draining: bool,
    pub notes: Option<String>,
    pub created_at: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Node {
    pub id: i64,
    pub block_id: i64,
    pub slot: u32,
    pub name: String,
    pub sign_pubkey: String,
    /// Which server it is on the links between the servers: the digest of its signing keys there
    /// ([`crate::keys::Seed::mesh_keys`]), 96 hexadecimal digits. A server whose row names none gets
    /// no link to the others.
    #[serde(default)]
    pub mesh_id: String,
    pub box_pubkey: String,
    pub cluster_addr: String,
    pub public_url: String,
    #[serde(default)]
    pub desired_release: Option<String>,
    pub created_at: i64,
    /// Public IPs for the credential refresh's node list (§7.11 layer 4).
    #[serde(default)]
    pub ipv4: Option<String>,
    #[serde(default)]
    pub ipv6: Option<String>,
    /// §7.14: the site (a `sites` row) this server stands at.
    #[serde(default)]
    pub site: Option<String>,
    /// The hardware profile of this server (a slug of `hw_profiles`): which image it runs. Signed
    /// with the row, in the place the image target had.
    /// Serialized as `target`, the name of contract 1 and of the control caches on the nodes' disks.
    #[serde(default, rename = "target", alias = "profile")]
    pub profile: Option<String>,
    /// The building the server stands in, as its provider names it (`DC-A-14`): with the site,
    /// the failure domain of [`placement`].
    #[serde(default)]
    pub datacenter: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct BlockKey {
    pub block_id: i64,
    pub node_id: i64,
    pub sealed_key: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Bucket {
    pub name: String,
    pub block_id: i64,
    pub quota_bytes: ByteSize,
    pub read_only: bool,
    pub canary: bool,
    pub created_at: i64,
    #[serde(default)]
    pub deleted_at: Option<i64>,
    /// Retention add-on in days (14 included; 60 / 90; 365+ cold), D48/D58.
    #[serde(default = "default_retention")]
    pub retention_days: Days,
    /// Lockdown (§18.7): deletes and overwrites refused for everyone else until this time.
    #[serde(default)]
    pub lockdown_until: Option<i64>,
    /// A ban (CONTRACT ban v1): from now on no writes and no presigned links, from this time on
    /// nothing. Signed only when set (`rowsig::bucket_msg`), so an unbanned row signs as before.
    #[serde(default)]
    pub ban_until: Option<i64>,
    /// Why it is read-only, while `read_only` is set: a node refuses writes with that reason's
    /// code. A row from before the column reads as unpaid, the only reason there was. Signed only
    /// when it is another (`rowsig::bucket_msg`).
    #[serde(default)]
    pub read_only_reason: ReadOnlyWhy,
}

impl Bucket {
    /// Read-only for `why`, or writable again (`None`). A locked bucket stays locked: a payment,
    /// a lockdown or an operator's freeze cannot open it by the way, because its files may be
    /// in offline storage and not here; only [`Bucket::unlock_archived`] opens it.
    pub fn set_read_only(&mut self, why: Option<ReadOnlyWhy>) {
        if self.is_archived() {
            return;
        }
        self.read_only = why.is_some();
        self.read_only_reason = why.unwrap_or_default();
    }

    /// Locked: an unpaid drive past its read-only time. Nodes serve nothing of it to anyone
    /// but the operator who moves its files to offline storage and back.
    pub fn lock_archived(&mut self) {
        self.read_only = true;
        self.read_only_reason = ReadOnlyWhy::Archived;
    }

    /// Open again after its files are back and checked: writable, as its paid drive is.
    pub fn unlock_archived(&mut self) {
        if self.is_archived() {
            self.read_only = false;
            self.read_only_reason = ReadOnlyWhy::default();
        }
    }

    /// Whether it is locked ([`Bucket::lock_archived`]).
    pub fn is_archived(&self) -> bool {
        self.read_only && self.read_only_reason == ReadOnlyWhy::Archived
    }
}

fn default_retention() -> Days {
    Days::new(14)
}

/// Who holds a bucket read-only (ARCH27 K1-1): each owner of a reason sets and lifts only its own
/// the operator's freeze ([`ReadOnlyWhy::Operator`]), the unpaid period
/// ([`ReadOnlyWhy::Unpaid`]), a pending recovery lockdown ([`ReadOnlyWhy::LockdownPending`]) and
/// the lock of an unpaid drive ([`ReadOnlyWhy::Archived`]) - so a payment never lifts an
/// operator's freeze, nor a lockdown's end an unpaid period. The row's signed `read_only` and
/// `read_only_reason` are what the holds add up to ([`Holds::effective`]); the holds themselves
/// are the writers' bookkeeping (`buckets.read_only_holds`), which no node reads.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Holds(Vec<ReadOnlyWhy>);

impl Holds {
    /// The order [`Holds::effective`] names a reason in: the one that allows least first (a
    /// locked drive serves nothing; a pending lockdown and a closing take no deletes either; an operator's
    /// freeze and an unpaid period allow the same), so the row never allows more than any hold.
    pub const ORDER: [ReadOnlyWhy; 6] = [
        ReadOnlyWhy::Archived,
        ReadOnlyWhy::LockdownPending,
        ReadOnlyWhy::Closing,
        ReadOnlyWhy::Operator,
        ReadOnlyWhy::Unpaid,
        ReadOnlyWhy::Moving,
    ];

    /// The holds of a bucket row: its `read_only_holds` column (`column`, reasons comma-separated)
    /// when they add up to the row's signed `read_only` and `reason`, else the signed reason
    /// alone. That reads a row from before the column, and one a writer of an older build changed
    /// (it wrote no holds), as its signed state says; a column a database writer changed against
    /// the signed state is not believed either.
    pub fn of_row(read_only: bool, reason: ReadOnlyWhy, column: Option<&str>) -> Holds {
        let signed = if read_only {
            Holds(vec![reason])
        } else {
            Holds::default()
        };
        let Some(text) = column else {
            return signed;
        };
        let mut listed = Holds::default();
        for word in text.split(',').map(str::trim).filter(|w| !w.is_empty()) {
            listed.hold(ReadOnlyWhy::from_wire(word));
        }
        let effective = if read_only { Some(reason) } else { None };
        if listed.effective() == effective {
            listed
        } else {
            signed
        }
    }

    /// `why` holds it read-only (again: once only).
    pub fn hold(&mut self, why: ReadOnlyWhy) {
        if !self.0.contains(&why) {
            self.0.push(why);
            self.0.sort_by_key(|w| Self::rank(*w));
        }
    }

    /// `why` holds it no longer; every other hold stays.
    pub fn lift(&mut self, why: ReadOnlyWhy) {
        self.0.retain(|w| *w != why);
    }

    /// `why` held (`true`) or lifted.
    pub fn set(&mut self, why: ReadOnlyWhy, on: bool) {
        if on {
            self.hold(why);
        } else {
            self.lift(why);
        }
    }

    /// Whether `why` holds it.
    pub fn has(&self, why: ReadOnlyWhy) -> bool {
        self.0.contains(&why)
    }

    /// What the row says: read-only for the hold that allows least, or writable (`None`).
    pub fn effective(&self) -> Option<ReadOnlyWhy> {
        self.0.iter().copied().min_by_key(|w| Self::rank(*w))
    }

    /// Whether a reason of a newer build is among them ([`ReadOnlyWhy::Unknown`]): this build
    /// must not write such a row, it would lose it.
    pub fn has_unknown(&self) -> bool {
        self.0.contains(&ReadOnlyWhy::Unknown)
    }

    /// The `read_only_holds` column: the reasons comma-separated, none when nothing holds it.
    pub fn column(&self) -> Option<String> {
        (!self.0.is_empty()).then(|| {
            self.0
                .iter()
                .map(|w| w.as_str())
                .collect::<Vec<_>>()
                .join(",")
        })
    }

    /// `b`'s `read_only` and `read_only_reason` as these holds add them up.
    pub fn apply_to(&self, b: &mut Bucket) {
        match self.effective() {
            Some(why) => {
                b.read_only = true;
                b.read_only_reason = why;
            }
            None => {
                b.read_only = false;
                b.read_only_reason = ReadOnlyWhy::default();
            }
        }
    }

    fn rank(why: ReadOnlyWhy) -> usize {
        Self::ORDER
            .iter()
            .position(|w| *w == why)
            .unwrap_or(Self::ORDER.len())
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct BlockSecret {
    pub block_id: i64,
    /// The epoch word: the epoch and the token-master generation (§4.9 "Generations").
    pub epoch: i64,
    pub sealed: String,
    pub not_before: i64,
    pub not_after: i64,
    /// The generation key's signature over the row (none on rows from before generations).
    #[serde(default)]
    pub sig: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Revocation {
    pub drive: String,
    #[serde(default)]
    pub member: Option<String>,
    pub not_before: i64,
    pub created_at: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct AccessKey {
    pub id: String,
    pub bucket: String,
    pub secret_sealed: String,
    pub perms: String,
    pub created_at: i64,
    pub expires_at: i64,
    #[serde(default)]
    pub revoked_at: Option<i64>,
    /// A token-master generation's signature over the row (§4.9 "Generations").
    #[serde(default)]
    pub sig: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct TlsCert {
    pub block_id: i64,
    pub cert_pem: String,
    pub key_sealed: String,
    pub not_after: i64,
}

/// A certificate for an extra domain of a block (`tls_domain_certs`, D36: the failover domain's),
/// served to a handshake whose SNI is in `domain`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct TlsDomainCert {
    pub block_id: i64,
    /// The domain (`azlin-dns-failover.com`): it covers `*.<domain>` and `<domain>`.
    pub domain: String,
    pub cert_pem: String,
    pub key_sealed: String,
    pub not_after: i64,
}

impl TlsDomainCert {
    /// The same certificate as a `tls_certs` row (what the node checks and unseals).
    pub fn as_cert(&self) -> TlsCert {
        TlsCert {
            block_id: self.block_id,
            cert_pem: self.cert_pem.clone(),
            key_sealed: self.key_sealed.clone(),
            not_after: self.not_after,
        }
    }
}

/// The `node_config` key of the failover domain (D36, §7.12): its value is the domain on which
/// every node is `n<ID>.<domain>` too (empty: off). Set by `azctl failover enable`.
pub const FAILOVER_DOMAIN_KEY: &str = "failover_domain";

/// Whether `d` can be a DNS domain: two or more labels of letters, digits and hyphens.
pub fn valid_domain(d: &str) -> bool {
    let labels: Vec<&str> = d.split('.').collect();
    d.len() <= 253
        && labels.len() >= 2
        && labels.iter().all(|l| {
            !l.is_empty()
                && l.len() <= 63
                && !l.starts_with('-')
                && !l.ends_with('-')
                && l.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
        })
}

/// A node's URL on the failover domain: its public URL's scheme and port, the host
/// `<node name>.<domain>` (`https://n1.s3.azlin.io` -> `https://n1.azlin-dns-failover.com`). None
/// for a node addressed by IP or a domain that cannot be one.
pub fn failover_url(public_url: &str, node_name: &str, domain: &str) -> Option<String> {
    let domain = domain.trim().trim_end_matches('.').to_ascii_lowercase();
    if !valid_domain(&domain) || !valid_domain(&format!("{node_name}.{domain}")) {
        return None;
    }
    let (scheme, rest) = public_url.split_once("://")?;
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    let authority = authority
        .rsplit_once('@')
        .map(|(_, h)| h)
        .unwrap_or(authority);
    if authority.starts_with('[') {
        return None; // an IPv6 address
    }
    let (host, port) = match authority.rsplit_once(':') {
        Some((h, p)) if !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()) => (h, Some(p)),
        _ => (authority, None),
    };
    if host.is_empty() || host.parse::<std::net::IpAddr>().is_ok() {
        return None;
    }
    let port = port.map(|p| format!(":{p}")).unwrap_or_default();
    Some(format!(
        "{scheme}://{}.{domain}{port}",
        node_name.to_ascii_lowercase()
    ))
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Release {
    pub version: String,
    pub target: String,
    pub url: String,
    pub sha256: String,
    pub sig: String,
    pub created_at: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct PublicLink {
    pub id: String,
    pub bucket: String,
    pub object_key: String,
    #[serde(default)]
    pub expires_at: Option<i64>,
    #[serde(default)]
    pub max_downloads: Option<i64>,
    #[serde(default)]
    pub bandwidth_cap_bytes: Option<ByteSize>,
    pub downloads: i64,
    pub created_at: i64,
    #[serde(default)]
    pub revoked_at: Option<i64>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct LinkBlock {
    pub id: i64,
    pub bucket: String,
    #[serde(default)]
    pub link_id: Option<String>,
    #[serde(default)]
    pub object_key: Option<String>,
    pub reason: String,
    #[serde(default)]
    pub report_id: Option<i64>,
    pub created_at: i64,
    #[serde(default)]
    pub lifted_at: Option<i64>,
}

/// A prefix of a drive's bucket shared with another drive (S14, `share_grants`). The grantee's
/// devices get credentials for the prefix (member `share:<id>`, see [`share_of_member`]); what
/// they write there counts against the share and fits in `cap_bytes`, which the grantee's own
/// quota gives up while the share is accepted, so it never fills the owner's quota.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ShareGrant {
    pub id: String,
    /// The owner's bucket and the shared prefix in it (ends in `/`).
    pub bucket: String,
    pub prefix: String,
    pub owner_drive: String,
    pub grantee_drive: String,
    /// `ro` or `rw`.
    pub perms: String,
    /// The most bytes the grantee's writes may store under the prefix (rw).
    pub cap_bytes: ByteSize,
    pub created_at: i64,
    /// When the grantee took the share (its cap reserved from the grantee's quota).
    #[serde(default)]
    pub accepted_at: Option<i64>,
    #[serde(default)]
    pub revoked_at: Option<i64>,
}

impl ShareGrant {
    /// Accepted and not revoked: its credentials count.
    pub fn live(&self) -> bool {
        self.accepted_at.is_some() && self.revoked_at.is_none()
    }

    /// Live, and its grantee may write.
    pub fn writable(&self) -> bool {
        self.live() && self.perms == "rw"
    }
}

/// The member of a share's credentials: `share:<grant id>`.
pub const SHARE_MEMBER_PREFIX: &str = "share:";

/// The grant id a credential's member names, when it is a share's.
pub fn share_of_member(member: Option<&str>) -> Option<&str> {
    member?
        .strip_prefix(SHARE_MEMBER_PREFIX)
        .filter(|id| !id.is_empty())
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Report {
    pub id: i64,
    pub received_at: i64,
    pub url: String,
    pub reason: String,
    pub category: String,
    #[serde(default)]
    pub reporter_name: Option<String>,
    #[serde(default)]
    pub reporter_email: Option<String>,
    #[serde(default)]
    pub key_material: Option<String>,
    pub status: String,
    #[serde(default)]
    pub decided_at: Option<i64>,
    #[serde(default)]
    pub decision: Option<String>,
    #[serde(default)]
    pub statement_sent_at: Option<i64>,
    #[serde(default)]
    pub appeal_at: Option<i64>,
    #[serde(default)]
    pub appeal_decision: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct NodeEvent {
    pub id: i64,
    pub node_id: i64,
    pub at: i64,
    pub level: String,
    pub kind: String,
    pub message: String,
    pub count: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
pub struct DiskHealth {
    pub node_id: i64,
    pub disk: String,
    pub at: i64,
    pub healthy: bool,
    #[serde(default)]
    pub reallocated: Option<i64>,
    #[serde(default)]
    pub pending: Option<i64>,
    #[serde(default)]
    pub temp_c: Option<i64>,
    #[serde(default)]
    pub power_on_hours: Option<i64>,
    #[serde(default)]
    pub io_errors: Option<i64>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct EventRollup {
    pub day: String,
    pub node_id: i64,
    pub level: String,
    pub kind: String,
    pub count: i64,
    #[serde(default)]
    pub first_at: Option<i64>,
    #[serde(default)]
    pub last_at: Option<i64>,
    #[serde(default)]
    pub sample: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
pub struct BlockStats {
    pub block_id: i64,
    pub at: i64,
    pub stored_bytes: ByteSize,
    pub objects: i64,
    pub garbage_bytes: ByteSize,
    pub requests: i64,
    pub errors: i64,
    pub p50_ms: Millis,
    pub p99_ms: Millis,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
pub struct StatsRollup {
    pub block_id: i64,
    pub period: String,
    pub at: i64,
    pub stored_bytes: ByteSize,
    pub objects: i64,
    pub garbage_bytes: ByteSize,
    pub requests: i64,
    pub errors: i64,
    pub p99_ms_max: Millis,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct AuthorityRequest {
    pub id: i64,
    pub received_at: i64,
    pub authority: String,
    pub legal_basis: String,
    pub scope: String,
    #[serde(default)]
    pub deadline: Option<i64>,
    pub gag_order: bool,
    #[serde(default)]
    pub decision: Option<String>,
    #[serde(default)]
    pub provided: Option<String>,
    #[serde(default)]
    pub responded_at: Option<i64>,
    #[serde(default)]
    pub notes: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct PaymentEvent {
    pub id: i64,
    pub at: i64,
    pub checkout_id: String,
    pub kind: String,
    pub amount_cents: i64,
    #[serde(default)]
    pub vat_country: Option<String>,
    #[serde(default)]
    pub provider_ref: Option<String>,
    #[serde(default)]
    pub reason: Option<String>,
    #[serde(default)]
    pub action: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Voucher {
    pub code_hash: String,
    #[serde(default)]
    pub tier: Option<String>,
    #[serde(default)]
    pub months: Option<i64>,
    #[serde(default)]
    pub value_cents: Option<i64>,
    pub channel: String,
    pub redeemed: bool,
    #[serde(default)]
    pub voided: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct RolloutLog {
    pub id: i64,
    pub at: i64,
    pub actor: String,
    pub action: String,
    #[serde(default)]
    pub detail: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
pub struct NodeStatus {
    pub node_id: i64,
    #[serde(default)]
    pub release: Option<String>,
    #[serde(default)]
    pub role: Option<String>,
    #[serde(default)]
    pub term: Option<i64>,
    #[serde(default)]
    pub applied_index: Option<i64>,
    #[serde(default)]
    pub missing_pieces: Option<i64>,
    #[serde(default)]
    pub repair_bytes_left: Option<i64>,
    #[serde(default)]
    pub repair_rate: Option<i64>,
    #[serde(default)]
    pub repair_eta: Option<i64>,
    #[serde(default)]
    pub last_scrub_at: Option<i64>,
    #[serde(default)]
    pub disk_used: Option<i64>,
    #[serde(default)]
    pub disk_total: Option<i64>,
    #[serde(default)]
    pub started_at: Option<i64>,
    #[serde(default)]
    pub ready: bool,
    #[serde(default)]
    pub reported_at: Option<i64>,
    /// Disks the node considers failed, comma-separated labels.
    #[serde(default)]
    pub failed_disks: Option<String>,
    /// When the control database took the node's last heartbeat, by the database's own clock
    /// ([`DB_NOW_SQL`] in the node's `update`); none from a node of a release before it. Read
    /// against [`DB_NOW_SQL`] alone ([`Heard`]).
    #[serde(default)]
    pub received_at: Option<i64>,
    /// The placement groups its PG engine counts short of shards (`pg_health`'s histogram below
    /// 6); none from a node without placed storage, [`MISSING_UNKNOWN`] for a report that does
    /// not decode. Its own fact beside `missing_pieces` (ARCH27 K1-10: the heartbeat added the two,
    /// and every reader took the sum for its own unit).
    #[serde(default)]
    pub pg_short_groups: Option<i64>,
    /// How long ago the control database took this heartbeat, by its own clock, when the row was
    /// read with [`DB_NOW_SQL`] as `db_now` ([`Heard::age_or_reported`]); none otherwise.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub heard_age: Option<Secs>,
}

impl NodeStatus {
    /// Seconds since this heartbeat at `now`: on the control database's clock when the row
    /// carries it ([`NodeStatus::heard_age`], ARCH27 K8 PATTERN: `now` is the reader's clock, an
    /// operator's computer or a Worker), else `now` minus the node's own stamp.
    pub fn age_at(&self, now: i64) -> Option<i64> {
        match self.heard_age {
            Some(age) => Some(age.to_i64()),
            None => self.reported_at.map(|t| now.saturating_sub(t)),
        }
    }
}

/// The control database's clock in its own SQL (`unixepoch()` from SQLite 3.38 on; this form in
/// every SQLite and libSQL): what a heartbeat's `received_at` is stamped with and read against,
/// so a node's clock and the reader's (an operator's computer, a Worker) never meet in one
/// comparison (ARCH27 K8-5, K8-9).
pub const DB_NOW_SQL: &str = "cast(strftime('%s','now') as integer)";

/// A node's last heartbeat as one clock sees it (ARCH27 K8-5, K8-9): the control database's
/// clock when the row was read, when the database took the heartbeat, and what the node's clock
/// said then. `azctl map apply` read a node's own `reported_at` against the operator's
/// computer: one ten minutes ahead dropped every node from the settled gate, and a node whose
/// clock ran ahead and that died held every map change. The watcher read it against its own: a
/// node 700 s behind paged node-down while it reported, and its clock was never said to be off.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Heard {
    /// The control database's clock at the read ([`DB_NOW_SQL`]).
    pub db_now: UnixSecs<DbClock>,
    /// When the database took the node's last heartbeat; none from a node of a release before
    /// `received_at`.
    pub received_at: Option<UnixSecs<DbClock>>,
    /// What the node's clock said at that heartbeat.
    pub reported_at: Option<UnixSecs<NodeClock>>,
}

impl Heard {
    /// From a `node_status` row read with [`DB_NOW_SQL`] beside it.
    pub fn new(db_now: i64, received_at: Option<i64>, reported_at: Option<i64>) -> Heard {
        Heard {
            db_now: UnixSecs::new(db_now),
            received_at: received_at.map(UnixSecs::new),
            reported_at: reported_at.map(UnixSecs::new),
        }
    }

    /// How long ago the database took the node's last heartbeat, by its own clock; none when it
    /// never did (or stamped it later than this read: its clock stepped back).
    pub fn age(&self) -> Option<Secs> {
        self.db_now.since(self.received_at?)
    }

    /// [`Heard::age`], or for a node of a release before `received_at` its `reported_at` taken
    /// on the database's clock (nodes keep theirs in step by SNTP, and a clock that is off
    /// raises time-sync). A stamp up to [`crate::alerts::CLOCK_AHEAD_SECS`] in the database's
    /// future is 0 s old (a node a second or two ahead dropped out just after each heartbeat,
    /// TESTREVIEW27); one further ahead is none, never 0 s old.
    pub fn age_or_reported(&self) -> Option<Secs> {
        match self.received_at {
            Some(_) => self.age(),
            None => {
                #[expect(
                    clippy::disallowed_methods,
                    reason = "X-ARCH30-1: a node of a release before received_at stamps reported_at on its own clock, read on the database's by design (SNTP; time-sync pages a clock that is off)"
                )]
                let reported = self.reported_at?.on::<DbClock>();
                self.db_now.since(reported).or_else(|| {
                    (reported.distance(self.db_now)
                        <= Secs::new(crate::alerts::CLOCK_AHEAD_SECS.to_i64().unsigned_abs()))
                    .then_some(Secs::ZERO)
                })
            }
        }
    }

    /// Whether the node was heard within `fresh`.
    pub fn within(&self, fresh: Secs) -> bool {
        self.age_or_reported().is_some_and(|a| a <= fresh)
    }

    /// How far the node's clock ran ahead of the database's at its last heartbeat (negative:
    /// behind; a round trip's time is in it); none without both stamps.
    pub fn clock_offset(&self) -> Option<i64> {
        let node = self.reported_at?.get();
        Some(node.saturating_sub(self.received_at?.get()))
    }
}

/// What a node's heartbeat says of its missing pieces when its meta.db did not read them (K5-2):
/// unknown, as `/admin/status` shows it. Never 0: a 0 silenced the pieces-missing and repair-stuck
/// pages and opened the rollout gate. The failure itself pages as `meta_corrupt`.
pub const MISSING_UNKNOWN: i64 = -1;

/// A count a node reports in its heartbeat, as the rules read it (REVIEW28 X-AR3-N9, X-AR3-ND2): the
/// wire says three things - a number, [`MISSING_UNKNOWN`], and no value at all - and `unwrap_or(0)` made
/// all three "0 missing", so a node that did not report, or could not read its own meta.db, counted as
/// a node with nothing to repair. The nested sentinel is a type; the wire is unchanged.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Count {
    /// The node reported no count (a release before it, a node without that engine).
    #[default]
    NotReported,
    /// The node tried to read it and could not ([`MISSING_UNKNOWN`] on the wire).
    Unreadable,
    /// A count the node read.
    Known(u64),
}

impl Count {
    /// A count as the wire holds it: none is not reported, a negative number (only
    /// [`MISSING_UNKNOWN`] is written) does not read, any other number is the count.
    pub fn from_wire(v: Option<i64>) -> Count {
        match v {
            None => Count::NotReported,
            Some(n) => u64::try_from(n).map_or(Count::Unreadable, Count::Known),
        }
    }

    /// The number, when the node read one: a visible choice at each site that goes on without it.
    pub fn known(self) -> Option<u64> {
        match self {
            Count::Known(n) => Some(n),
            Count::NotReported | Count::Unreadable => None,
        }
    }
}

/// What repair still has to do at a node, from its two counts: known when the pieces count is known and the
/// groups count is known or not reported (a node without placed storage reports no groups, and none are
/// short); unreadable when either count is; not reported when the pieces count is not.
pub fn repair_of(missing: Count, pg_short: Count) -> Count {
    match (missing, pg_short) {
        (Count::Unreadable, _) | (_, Count::Unreadable) => Count::Unreadable,
        (Count::NotReported, _) => Count::NotReported,
        (Count::Known(m), Count::NotReported) => Count::Known(m),
        (Count::Known(m), Count::Known(p)) => Count::Known(m.saturating_add(p)),
    }
}

impl NodeStatus {
    /// Whether the node reported that nothing is missing: only a reported 0. A count it could not
    /// read ([`MISSING_UNKNOWN`]) or did not report is not "nothing" (K5-2).
    pub fn nothing_missing(&self) -> bool {
        self.missing_pieces == Some(0)
    }

    /// What holds a rollout at this node, by its heartbeat ([`rollout_blockers`]); empty: the
    /// gate is open here.
    pub fn rollout_blockers(&self) -> Vec<String> {
        let mut out = Vec::new();
        if !self.ready {
            out.push("not ready".to_string());
        }
        out.extend(rollout_blockers(self.missing_pieces, self.pg_short_groups));
        out
    }

    /// The missing pieces it can rebuild, as the node reported them ([`Count`]).
    pub fn missing(&self) -> Count {
        Count::from_wire(self.missing_pieces)
    }

    /// Its placement groups short of shards, as the node reported them ([`Count`]).
    pub fn pg_short(&self) -> Count {
        Count::from_wire(self.pg_short_groups)
    }

    /// What repair still has to do here: the missing pieces it can rebuild and the placement
    /// groups short of shards, each going down is progress (the repair-stuck alert). A count the
    /// node did not report or could not read is unknown, never 0 (X-AR3-N9; it pages as
    /// `meta_corrupt` when it cannot read its own meta.db): see [`repair_of`].
    pub fn repair_left(&self) -> Count {
        repair_of(self.missing(), self.pg_short())
    }
}

/// The one rollout rule for the node's own upgrade gate and `azctl release` (ARCH27 K1-5, RF6):
/// a missing piece repair can still rebuild (`missing`, [`NodeStatus::missing_pieces`]) or a
/// placement group short of shards (`pg_short`) holds it, and so does a count that is unknown
/// ([`MISSING_UNKNOWN`]) or, for the pieces, not reported. A block-store chunk that is lost never
/// holds it: no wait brings it back, and a rollout that stopped at it stopped for good, security
/// releases too. A placement group's lost chunk waits for the off-site copy, and its group counts
/// among the short ones until it is back.
pub fn rollout_blockers(missing: Option<i64>, pg_short: Option<i64>) -> Vec<String> {
    let mut out = Vec::new();
    match missing {
        Some(0) => {}
        Some(n) if n > 0 => out.push(format!("{n} missing piece(s) repair can rebuild")),
        Some(_) => out.push("its missing pieces do not read".to_string()),
        None => out.push("no missing-pieces count reported".to_string()),
    }
    match pg_short {
        None | Some(0) => {}
        Some(n) if n > 0 => out.push(format!("{n} placement group(s) short of shards")),
        Some(_) => out.push("its placement-group report does not read".to_string()),
    }
    out
}

/// What repair still has to do ([`NodeStatus::repair_left`]): `missing` rebuildable pieces and
/// `pg_short` groups, each counted only when known.
pub fn repair_left(missing: i64, pg_short: i64) -> i64 {
    missing.max(0).saturating_add(pg_short.max(0))
}

/// The placement groups short of shards in a heartbeat's `pg_health` JSON
/// ([`NodeStatus::pg_short_groups`]): none without one, [`MISSING_UNKNOWN`] when it does not
/// decode.
pub fn pg_short_groups(pg_health: Option<&str>) -> Option<i64> {
    let text = pg_health?;
    Some(
        match serde_json::from_str::<crate::pghealth::PgHealth>(text) {
            Ok(h) => i64::try_from(h.histogram.below(6)).unwrap_or(i64::MAX),
            Err(_) => MISSING_UNKNOWN,
        },
    )
}

/// Everything a node reads from Turso, in one struct, written to `control-cache.json` (§4.6).
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct ControlSnapshot {
    /// When this snapshot was fetched (unix seconds, the node's clock).
    pub fetched_at: i64,
    pub block: Option<Block>,
    pub nodes: Vec<Node>,
    pub block_key_sealed: Option<String>,
    pub block_secrets: Vec<BlockSecret>,
    pub buckets: Vec<Bucket>,
    pub revocations: Vec<Revocation>,
    pub access_keys: Vec<AccessKey>,
    pub link_blocks: Vec<LinkBlock>,
    pub tls_cert: Option<TlsCert>,
    /// The block's certificates for extra domains (D36: the failover domain); none in a cache from
    /// before, or a database without the table.
    #[serde(default)]
    pub tls_domain_certs: Vec<TlsDomainCert>,
    pub node_config: std::collections::BTreeMap<String, String>,
    /// Buckets moved away from this block (`bucket move`, §7.10) whose old copy is still here: reads
    /// and lists keep working for the 7 days, writes answer `PermanentRedirect`.
    #[serde(default)]
    pub moved_away: Vec<String>,
    /// Buckets moving here from another block (`bucket move`, RC4): before the switch the mover
    /// copies into them; kept only with a signed `bucket_move` knob naming this block.
    #[serde(default)]
    pub moving_in: Vec<String>,
    /// `master_generations` (§4.9 "Generations"): the vouch chain of the token master.
    #[serde(default)]
    pub master_generations: Vec<crate::master::GenerationRow>,
    /// The `sig` and `version` of every signed row above, by [`crate::rowsig`] key (AZLINSEC17
    /// fix 5); none in a cache from before.
    #[serde(default)]
    pub sigs: std::collections::BTreeMap<String, crate::rowsig::RowSig>,
    /// The shares of this block's buckets (S14), signed; none in a cache from before.
    #[serde(default)]
    pub share_grants: Vec<ShareGrant>,
    /// The other blocks of this node's cluster (REVIEW27 R03): those of the servers its cluster
    /// map lists. Their buckets, long-lived keys, shares, revocations, link blocks and block
    /// secrets are in the fields above, beside this block's: one metadata group holds every bucket
    /// of the cluster, so its leader stamps their quota wherever it stands, and every server of
    /// the cluster fronts S3 for them (planning/architecture.md §2.16). None in a cluster of one block, and
    /// in a cache from before.
    #[serde(default)]
    pub cluster_blocks: Vec<ClusterBlock>,
    /// The signed `nodes` rows of the map's servers in other blocks than this node's: with
    /// [`Self::nodes`] all the servers it has links to.
    #[serde(default)]
    pub cluster_nodes: Vec<Node>,
    /// The held buckets' stored bytes when they turned read-only, as their blocks' leader
    /// recorded them (`bucket_frozen`, sealed); none in a cache from before.
    #[serde(default)]
    pub frozen: Vec<FrozenBytes>,
}

/// A read-only bucket's stored bytes when it turned read-only, as its block's leader recorded
/// them once (`bucket_frozen`): the decimal bytes sealed to the bucket's block key, so the
/// control database keeps no bucket's usage in the clear ([`crate::usage`]). An owner's index
/// commits on the drive may go a fixed allowance past them.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct FrozenBytes {
    pub bucket: String,
    pub sealed: String,
    /// The node that recorded it and signed the record ([`crate::nodesig::FrozenRecord`]), and when,
    /// on its clock; none on a row from before the signature columns, and on one a writer made.
    #[serde(default)]
    pub node_id: Option<i64>,
    #[serde(default)]
    pub at: Option<crate::units::UnixSecs<crate::units::NodeClock>>,
    /// Its signature (base64), checked by [`crate::nodesig::judge_frozen`].
    #[serde(default)]
    pub sig: Option<String>,
}

/// Another block of a node's cluster ([`ControlSnapshot::cluster_blocks`]).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ClusterBlock {
    /// Its signed `blocks` row: the public half its key must match.
    pub block: Block,
    /// Its box key sealed to this node (`block_keys`), which opens its block secrets and its
    /// buckets' long-lived keys; none until `azctl` sealed it (`map apply` does).
    #[serde(default)]
    pub key_sealed: Option<String>,
}

/// A node's failure domain: its site and its datacenter (`site-a/DC-A-14`); `None` when no
/// datacenter is recorded.
pub fn failure_domain(n: &Node) -> Option<String> {
    let dc = n.datacenter.as_deref().filter(|d| !d.is_empty())?;
    Some(match n.site.as_deref() {
        Some(site) if !site.is_empty() => format!("{site}/{dc}"),
        _ => dc.to_string(),
    })
}

/// One piece position of a block and where its node stands.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct SlotPlace {
    pub slot: u32,
    pub node: Option<String>,
    pub site: Option<String>,
    pub datacenter: Option<String>,
}

/// Where a block's pieces live (`azctl block placement`): one piece of every chunk per slot, so the
/// slots' datacenters decide whether a chunk survives the loss of one building.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Placement {
    pub block: String,
    pub k: u32,
    pub m: u32,
    pub slots: Vec<SlotPlace>,
    /// Pieces of every chunk per failure domain (`unknown` for slots without a datacenter or a node).
    pub per_datacenter: std::collections::BTreeMap<String, u32>,
    pub max_per_datacenter: u32,
    /// Losing any one datacenter leaves every complete chunk readable (k pieces outside it) and a
    /// Raft majority of the block's voters.
    pub survives_datacenter_loss: bool,
    pub verdict: String,
}

/// The placement of `block` from its node rows (any order; rows of other blocks are ignored).
pub fn placement<N: Borrow<Node>>(block: &Block, nodes: &[N]) -> Placement {
    let n = block.slots();
    let mut slots = Vec::new();
    let mut per: std::collections::BTreeMap<String, u32> = Default::default();
    let mut unknown: Vec<String> = Vec::new();
    for slot in 0..n {
        let row = nodes
            .iter()
            .map(|r| -> &Node { r.borrow() })
            .find(|r| r.block_id == block.id && r.slot == slot);
        let domain = row.and_then(failure_domain);
        match (&domain, row) {
            (Some(d), _) => *per.entry(d.clone()).or_insert(0) += 1,
            (None, Some(r)) => {
                unknown.push(format!("slot {slot} ({})", r.name));
                *per.entry("unknown".into()).or_insert(0) += 1;
            }
            (None, None) => {
                unknown.push(format!("slot {slot} (no node)"));
                *per.entry("unknown".into()).or_insert(0) += 1;
            }
        }
        slots.push(SlotPlace {
            slot,
            node: row.map(|r| r.name.clone()),
            site: row.and_then(|r| r.site.clone()),
            datacenter: row.and_then(|r| r.datacenter.clone()),
        });
    }
    let (worst, max) = per
        .iter()
        .filter(|(d, _)| d.as_str() != "unknown")
        .max_by_key(|(_, c)| **c)
        .map(|(d, c)| (d.clone(), *c))
        .unwrap_or_default();
    let left = n.saturating_sub(max);
    let verdict = if block.m == 0 {
        format!(
            "a {}+0 block has no parity: losing any piece loses data",
            block.k
        )
    } else if !unknown.is_empty() {
        format!(
            "datacenter unknown for {}: no claim of datacenter redundancy (`azctl node sync-datacenters`)",
            unknown.join(", ")
        )
    } else if max > block.m {
        format!(
            "{worst} holds {max} of the {n} pieces of every chunk; losing it leaves {left}, fewer than the {} a chunk needs: unreadable until it is back, gone if the building is lost",
            block.k
        )
    } else if left.saturating_mul(2) <= n {
        format!(
            "losing {worst} leaves {left} of {n} Raft voters, no majority: the pieces would do, the metadata would stop"
        )
    } else {
        format!(
            "every datacenter holds at most {max} of {n} pieces (m = {}): losing any one leaves {left}, at least the {} a chunk needs, and a Raft majority",
            block.m, block.k
        )
    };
    let survives =
        block.m > 0 && unknown.is_empty() && max <= block.m && left.saturating_mul(2) > n;
    Placement {
        block: block.name.clone(),
        k: block.k,
        m: block.m,
        slots,
        per_datacenter: per,
        max_per_datacenter: max,
        survives_datacenter_loss: survives,
        verdict,
    }
}

/// What the watcher claims about losing one datacenter, from the block's and its servers' rows:
/// `Some(false)` when it certainly loses the block, `Some(true)` when it certainly does not, none
/// when the rows do not say (REVIEW28 P2-2).
///
/// A laid-out block (`m` > 0) puts one piece of every chunk in each slot, so the slots'
/// datacenters decide ([`placement`]). A block with no parity (stage 0's 1+0, which a cluster's
/// servers join past its slots, or the dev stack's N+0) has no such layout: the cluster map places
/// 4+2 over ALL the block's servers, with at most 2 shards of a group in a datacenter. Fewer than
/// three datacenters among them certainly cannot survive one lost (some datacenter holds 3 of a
/// group's 6 shards, 3 left of the 4 a chunk needs); three or more depends on the map's rule,
/// which the watcher does not read: no claim.
pub fn dc_loss_claim<N: Borrow<Node>>(block: &Block, nodes: &[N]) -> Option<bool> {
    if block.m > 0 {
        let p = placement(block, nodes);
        // a slot without a known datacenter makes no claim either way
        return (!p.per_datacenter.contains_key("unknown")).then_some(p.survives_datacenter_loss);
    }
    let servers: Vec<&Node> = nodes
        .iter()
        .map(|n| -> &Node { n.borrow() })
        .filter(|n| n.block_id == block.id)
        .collect();
    let domains: std::collections::BTreeSet<String> =
        servers.iter().filter_map(|n| failure_domain(n)).collect();
    let all_known = servers.iter().all(|n| failure_domain(n).is_some());
    let needed = crate::placement::SHARDS.div_ceil(crate::placement::PARITY_SHARDS);
    (!servers.is_empty() && all_known && domains.len() < needed).then_some(false)
}

/// The value of a bucket move's `node_config` knob `bucket_move:<bucket>` (§7.14, RC4): the source
/// block, the time (the switch, once done), the destination block.
pub fn bucket_move_value(src: i64, at: i64, dst: i64) -> String {
    format!("{src}:{at}:{dst}")
}

/// The `node_config` key that lets a block's leader drop the live copy of a locked bucket:
/// an operator exported its files to offline storage and read every one of them back there
/// (`azctl archive release-live`). Signed as every knob; a node takes no other permission.
pub fn bucket_archive_key(bucket: &str) -> String {
    format!("bucket_archive:{bucket}")
}

/// How long after `archive verify` a live copy may still be dropped on it (B4-16): the read-back
/// is of the offline disk as it was then, and a disk that was moved since may be damaged, with the
/// live copy and the off-site copy gone for good once the purge has run. Written into the knob as
/// its end ([`ArchiveKnob::valid_until`]), which is what a node judges by; a knob from before the
/// end was written (`v1`) is given this window from its verification.
pub const ARCHIVE_VERIFY_MAX_AGE: Secs = Secs::hours(48);

/// How far ahead of a node's clock a knob's verification may stand: past it, a clock runs ahead
/// (the operator's or the node's), and the knob is not taken.
pub const ARCHIVE_STAMP_AHEAD_MAX: Secs = Secs::hours(1);

/// The signed knob [`bucket_archive_key`] holds, read: the operator's word that an export was
/// read back whole from the offline disk, against which manifest, and until when a live copy may
/// be dropped on it. The times are the operator's computer's.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ArchiveKnob {
    /// When the export was read back (`azctl archive verify`).
    pub verified: UnixSecs<OperatorClock>,
    /// The last moment a node takes the knob (a purge after it is refused: verify again).
    pub valid_until: UnixSecs<OperatorClock>,
    /// The BLAKE3 of the archive's manifest, lower-case hex.
    pub manifest_blake3: String,
}

/// The value of [`bucket_archive_key`]: `v2:<verified at>:<valid until>:<the archive manifest's
/// BLAKE3>`, what the export was checked against and until when a purge may rest on it (B4-16);
/// the window is [`ARCHIVE_VERIFY_MAX_AGE`] from `verified_at`. A node that reads only `v1` -
/// `v1:<verified at>:<manifest>` - refuses it: the purge waits for the node's upgrade, it never
/// runs unbounded.
pub fn bucket_archive_value(verified_at: i64, manifest_blake3: &str) -> String {
    let until = UnixSecs::<OperatorClock>::new(verified_at).plus(ARCHIVE_VERIFY_MAX_AGE);
    format!("v2:{verified_at}:{}:{manifest_blake3}", until.get())
}

/// `(verified at, manifest BLAKE3)` of a [`bucket_archive_value`]; `None` for anything else.
pub fn parse_bucket_archive(v: &str) -> Option<(i64, String)> {
    parse_archive_knob(v).map(|k| (k.verified.get(), k.manifest_blake3))
}

/// The knob `v` holds: `v2` as written ([`bucket_archive_value`]), or a `v1` from before the end
/// was written, whose end is [`ARCHIVE_VERIFY_MAX_AGE`] after its verification. `None` for
/// anything else, and for an end that is not after the verification.
pub fn parse_archive_knob(v: &str) -> Option<ArchiveKnob> {
    let mut it = v.split(':');
    let version = it.next()?;
    let verified = it.next()?.parse::<i64>().ok().filter(|t| *t > 0)?;
    let verified = UnixSecs::<OperatorClock>::new(verified);
    let valid_until = match version {
        "v1" => verified.plus(ARCHIVE_VERIFY_MAX_AGE),
        "v2" => {
            let until = it.next()?.parse::<i64>().ok()?;
            UnixSecs::new(until)
        }
        _ => return None,
    };
    let hash = it.next()?;
    let hex = hash.len() == 64 && hash.bytes().all(|b| b.is_ascii_hexdigit());
    if !hex || it.next().is_some() || valid_until.get() <= verified.get() {
        return None;
    }
    Some(ArchiveKnob {
        verified,
        valid_until,
        manifest_blake3: hash.to_ascii_lowercase(),
    })
}

/// Whether a node whose clock reads `now` takes `knob` (B4-16): its end has not passed and its
/// verification is not further ahead of the node's clock than [`ARCHIVE_STAMP_AHEAD_MAX`]. The
/// operator's and the node's clocks are two clocks; the 48-hour window and the hour of tolerance
/// are what makes the comparison honest. The error says what to do.
pub fn archive_knob_current(knob: &ArchiveKnob, now: UnixSecs<NodeClock>) -> Result<(), String> {
    #[expect(
        clippy::disallowed_methods,
        reason = "X-ARCH30-1 (B4-16): the knob's stamps are the operator's, judged on the node's clock inside a 48-hour window with an hour of tolerance"
    )]
    let (verified, until) = (
        knob.verified.on::<NodeClock>(),
        knob.valid_until.on::<NodeClock>(),
    );
    if verified > now.plus(ARCHIVE_STAMP_AHEAD_MAX) {
        return Err(format!(
            "the archive knob says it was read back at {}, which is ahead of this node's clock ({}): a clock runs ahead; `azctl archive verify` again once the clocks agree",
            crate::time::rfc3339(verified.get()),
            crate::time::rfc3339(now.get())
        ));
    }
    if now > until {
        return Err(format!(
            "the archive was read back on {} and the knob was good until {}: `azctl archive verify` again, then `release-live`",
            crate::time::rfc3339(verified.get()),
            crate::time::rfc3339(until.get())
        ));
    }
    Ok(())
}

/// `(source, time, destination)` of a knob; a knob from before RC4 has no destination.
pub fn parse_bucket_move(v: &str) -> Option<(i64, i64, Option<i64>)> {
    let mut it = v.split(':');
    let src = it.next()?.parse().ok()?;
    let at = it.next()?.parse().ok()?;
    let dst = match it.next() {
        Some(d) => Some(d.parse().ok()?),
        None => None,
    };
    if it.next().is_some() {
        return None;
    }
    Some((src, at, dst))
}

/// The `node_config` key of a bucket move's write freeze (OD21): a knob of its own, signed as
/// every knob, never the bucket row's read-only state, so an operator's freeze, a lockdown or
/// an unpaid drive's reason in the row stays what it is. Its value names the source block and
/// when the freeze began ([`bucket_freeze_value`]); the source block's nodes hold writes while
/// it is there, and once the bucket switched blocks it says the move's sweep is still pending.
pub fn bucket_freeze_key(bucket: &str) -> String {
    format!("bucket_move_freeze:{bucket}")
}

/// The value of [`bucket_freeze_key`]: `<source block>:<freeze time on the source's clock>`.
pub fn bucket_freeze_value(src: i64, since: i64) -> String {
    format!("{src}:{since}")
}

/// `(source block, freeze time)` of a [`bucket_freeze_value`]; `None` for anything else.
pub fn parse_bucket_freeze(v: &str) -> Option<(i64, i64)> {
    let mut it = v.split(':');
    let src = it.next()?.parse().ok()?;
    let since = it.next()?.parse().ok()?;
    if it.next().is_some() {
        return None;
    }
    Some((src, since))
}

/// The bucket of a drive: the token server names a drive `d_<x>` and its bucket `d-<x>`.
pub fn drive_bucket(drive: &str) -> Option<String> {
    drive.strip_prefix("d_").map(|rest| format!("d-{rest}"))
}

impl ControlSnapshot {
    /// Keeps the revocations of drives whose bucket this node holds (its block's, its cluster's
    /// other blocks', and the old copies of moved ones): a node caches no other drive's
    /// (AZLINSEC17 F19).
    pub fn scope_revocations(&mut self) {
        let buckets = &self.buckets;
        let held = |b: String| buckets.iter().any(|x| x.name == b);
        self.revocations
            .retain(|r| drive_bucket(&r.drive).is_some_and(held));
    }

    pub fn bucket(&self, name: &str) -> Option<&Bucket> {
        self.buckets.iter().find(|b| b.name == name)
    }

    /// Whether `block` is another block of this node's cluster ([`Self::cluster_blocks`]).
    pub fn in_cluster(&self, block: i64) -> bool {
        self.cluster_blocks.iter().any(|c| c.block.id == block)
    }

    /// Share grant `id` (S14).
    pub fn share_grant(&self, id: &str) -> Option<&ShareGrant> {
        self.share_grants.iter().find(|g| g.id == id)
    }

    pub fn moved_away(&self, name: &str) -> bool {
        self.moved_away.iter().any(|b| b == name)
    }

    /// Whether the leader recorded `name`'s bytes at its freeze ([`FrozenBytes`]).
    pub fn frozen_recorded(&self, name: &str) -> bool {
        self.frozen.iter().any(|f| f.bucket == name)
    }

    pub fn moving_in(&self, name: &str) -> bool {
        self.moving_in.iter().any(|b| b == name)
    }

    /// The write freeze of a move of bucket `name` ([`bucket_freeze_key`]): `(source block,
    /// freeze time)` while there is one, absent without, failed for a knob that does not parse
    /// (K5: read as "no freeze", the move's final pass missed the writes made during it).
    pub fn move_freeze(&self, name: &str) -> crate::outcome::Read<(i64, i64)> {
        use crate::outcome::Read;
        match self.node_config.get(&bucket_freeze_key(name)) {
            None => Read::Absent,
            Some(v) => match parse_bucket_freeze(v) {
                Some(f) => Read::Found(f),
                None => Read::Failed(format!(
                    "{}: {v:?} is not <source block>:<freeze time>",
                    bucket_freeze_key(name)
                )),
            },
        }
    }

    /// Whether a move's freeze holds the writes of bucket `name`, whose row names `block_id`:
    /// while the row is still on the move's source block. A knob that does not parse holds them
    /// too (K5): a write refused for a while is retried; one taken during a move is lost with the
    /// old copy.
    pub fn move_frozen(&self, name: &str, block_id: i64) -> bool {
        use crate::outcome::Read;
        match self.move_freeze(name) {
            Read::Found((src, _)) => src == block_id,
            Read::Absent => false,
            Read::Failed(_) => true,
        }
    }

    pub fn node(&self, id: i64) -> Option<&Node> {
        self.nodes.iter().find(|n| n.id == id)
    }

    pub fn node_by_slot(&self, slot: u32) -> Option<&Node> {
        self.nodes.iter().find(|n| n.slot == slot)
    }

    /// The node list (hostnames + IPs) the credential refresh returns, ordered for canary routing (D53):
    /// test drives get the newest release first, normal drives the oldest stable release first.
    pub fn ordered_nodes<'a>(
        nodes: &'a [Node],
        statuses: &[NodeStatus],
        canary: bool,
    ) -> Vec<&'a Node> {
        let release_of = |n: &Node| {
            statuses
                .iter()
                .find(|s| s.node_id == n.id)
                .and_then(|s| s.release.clone())
                .unwrap_or_default()
        };
        let mut v: Vec<&Node> = nodes.iter().collect();
        v.sort_by(|a, b| {
            let (ra, rb) = (semver_key(&release_of(a)), semver_key(&release_of(b)));
            let ord = if canary { rb.cmp(&ra) } else { ra.cmp(&rb) };
            ord.then(a.slot.cmp(&b.slot))
        });
        v
    }
}

/// `v1.2.3` / `1.2.3` -> `(1, 2, 3)`; anything unparsable sorts first (oldest).
pub fn semver_key(s: &str) -> (u64, u64, u64) {
    let s = s.trim_start_matches('v');
    let mut it = s
        .split(['.', '-', '+'])
        .map(|p| p.parse::<u64>().unwrap_or(0));
    (
        it.next().unwrap_or(0),
        it.next().unwrap_or(0),
        it.next().unwrap_or(0),
    )
}

/// Shares of the 80 % fill target that trigger capacity actions (§7.3).
pub const FILL_TARGET: f64 = 0.80;
pub const CAPACITY_WARN: f64 = 0.40;
pub const CAPACITY_ORDER: f64 = 0.50;
pub const CAPACITY_STOP_PLACING: f64 = 0.85;

#[cfg(test)]
mod tests {
    use super::*;

    /// A reason that `ORDER` lacks ranks last: a drive held for it and unpaid would take deletes.
    #[test]
    fn every_reason_for_read_only_has_its_place_in_the_order() {
        for why in ReadOnlyWhy::ALL {
            assert!(Holds::ORDER.contains(&why), "{why:?}");
        }
        assert_eq!(Holds::ORDER.len(), ReadOnlyWhy::ALL.len());
    }

    #[test]
    fn a_node_s_failover_url_keeps_its_scheme_and_port_on_the_failover_domain() {
        assert_eq!(
            failover_url("https://n1.s3.azlin.io", "n1", "azlin-dns-failover.com").as_deref(),
            Some("https://n1.azlin-dns-failover.com")
        );
        assert_eq!(
            failover_url(
                "https://n2.s3-trial.azlin.io:8443/",
                "n2",
                "Failover.Example"
            )
            .as_deref(),
            Some("https://n2.failover.example:8443")
        );
        assert_eq!(
            failover_url("http://127.0.0.1:9001", "n1", "failover.example"),
            None,
            "a node addressed by IP has no name to move"
        );
        assert_eq!(
            failover_url("https://n1.s3.azlin.io", "n1", "not a domain"),
            None
        );
        assert_eq!(failover_url("https://n1.s3.azlin.io", "n1", ""), None);
        assert!(valid_domain("azlin-dns-failover.com"));
        assert!(!valid_domain("com"), "one label");
        assert!(!valid_domain("-x.com") && !valid_domain("x..com") && !valid_domain("x.com/"));
    }

    #[test]
    fn a_control_cache_from_before_the_failover_certificates_still_loads() {
        let old = serde_json::json!({
            "fetched_at": 1, "block": null, "nodes": [], "block_key_sealed": null,
            "block_secrets": [], "buckets": [], "revocations": [], "access_keys": [],
            "link_blocks": [], "tls_cert": null, "node_config": {}
        });
        let snap: ControlSnapshot = serde_json::from_value(old).unwrap();
        assert!(snap.tls_domain_certs.is_empty());
    }

    fn node(id: i64, slot: u32) -> Node {
        Node {
            id,
            block_id: 1,
            slot,
            name: format!("n{id}"),
            sign_pubkey: String::new(),
            mesh_id: String::new(),
            box_pubkey: String::new(),
            cluster_addr: String::new(),
            public_url: String::new(),
            desired_release: None,
            created_at: 0,
            ipv4: None,
            ipv6: None,
            site: None,
            profile: None,
            datacenter: None,
        }
    }

    fn bucket(name: &str) -> Bucket {
        Bucket {
            name: name.into(),
            block_id: 1,
            quota_bytes: ByteSize::new(1),
            read_only: false,
            canary: false,
            created_at: 0,
            deleted_at: None,
            retention_days: crate::units::Days::new(14),
            lockdown_until: None,
            ban_until: None,
            read_only_reason: ReadOnlyWhy::Unpaid,
        }
    }

    #[test]
    fn the_archive_knob_names_when_the_export_was_verified_and_against_which_manifest() {
        let hash = "ab".repeat(32);
        let v = bucket_archive_value(1_800_000_000, &hash);
        assert_eq!(
            parse_bucket_archive(&v),
            Some((1_800_000_000, hash.clone()))
        );
        assert_eq!(bucket_archive_key("d-x"), "bucket_archive:d-x");
        assert_eq!(parse_bucket_archive("v1:0:ab"), None);
        assert_eq!(parse_bucket_archive(&format!("v2:1:{hash}")), None);
        assert_eq!(parse_bucket_archive(&format!("v1:1:{hash}:x")), None);
        assert_eq!(parse_bucket_archive("v1:1:not-hex"), None);
    }

    /// B4-16: the knob carries the end of its validity - `v2:<verified>:<valid until>:<manifest>` -
    /// which a node of the old reader refuses (it reads `v1` only), and a `v1` knob from before the
    /// end was written is read with the default window from its verification.
    #[test]
    fn b4_16_the_archive_knob_v2_names_the_end_of_its_validity_and_a_v1_reader_refuses_it() {
        let hash = "ab".repeat(32);
        let v = bucket_archive_value(1_800_000_000, &hash);
        let end = 1_800_000_000 + ARCHIVE_VERIFY_MAX_AGE.to_i64();
        assert_eq!(v, format!("v2:1800000000:{end}:{hash}"));
        let k = parse_archive_knob(&v).expect("v2 reads");
        assert_eq!(
            (
                k.verified.get(),
                k.valid_until.get(),
                k.manifest_blake3.as_str()
            ),
            (1_800_000_000, end, hash.as_str())
        );
        // the reader of the nodes already deployed - `v1:<verified>:<manifest>` and nothing else -
        // does not take a v2 value (it is that reader's code, as it was)
        let v1_reader = |s: &str| -> Option<(i64, String)> {
            let mut it = s.split(':');
            if it.next()? != "v1" {
                return None;
            }
            let at = it.next()?.parse::<i64>().ok().filter(|t| *t > 0)?;
            let hash = it.next()?;
            let hex = hash.len() == 64 && hash.bytes().all(|b| b.is_ascii_hexdigit());
            if !hex || it.next().is_some() {
                return None;
            }
            Some((at, hash.to_ascii_lowercase()))
        };
        assert_eq!(v1_reader(&v), None, "a v1 reader took a v2 knob");
        assert_eq!(
            v1_reader(&format!("v1:1800000000:{hash}")),
            Some((1_800_000_000, hash.clone())),
            "and it still reads its own"
        );
        // a v1 knob reads, its end the default window after its verification
        let old = parse_archive_knob(&format!("v1:1800000000:{hash}")).expect("v1 reads");
        assert_eq!(old.valid_until.get(), end);
        // an end that is not after the verification, a non-number and a missing field do not read
        assert_eq!(parse_archive_knob(&format!("v2:5:5:{hash}")), None);
        assert_eq!(parse_archive_knob(&format!("v2:5:4:{hash}")), None);
        assert_eq!(parse_archive_knob(&format!("v2:5:x:{hash}")), None);
        assert_eq!(parse_archive_knob(&format!("v2:5:{hash}")), None);
        assert_eq!(parse_archive_knob(&format!("v3:5:9:{hash}")), None);
        assert_eq!(parse_archive_knob(&format!("v2:5:9:{hash}:x")), None);
    }

    /// B4-16: a node takes the knob until its end and not after, and not one stamped further ahead
    /// of its clock than the tolerance (a clock that runs ahead).
    #[test]
    fn b4_16_a_node_takes_the_archive_knob_until_its_end_and_not_one_from_the_future() {
        let hash = "cd".repeat(32);
        let knob = parse_archive_knob(&bucket_archive_value(1_800_000_000, &hash)).unwrap();
        let at = |secs: i64| UnixSecs::<NodeClock>::new(1_800_000_000 + secs);
        let end = ARCHIVE_VERIFY_MAX_AGE.to_i64();
        assert!(archive_knob_current(&knob, at(60)).is_ok());
        assert!(
            archive_knob_current(&knob, at(end)).is_ok(),
            "the last second"
        );
        let late = archive_knob_current(&knob, at(end + 1)).unwrap_err();
        assert!(late.contains("`azctl archive verify` again"), "{late}");
        let three_days = archive_knob_current(&knob, at(3 * 86_400)).unwrap_err();
        assert!(three_days.contains("read back on"), "{three_days}");
        // the node's clock behind the operator's by a little: taken; by more than the hour: not
        assert!(archive_knob_current(&knob, at(-3_600)).is_ok());
        let ahead = archive_knob_current(&knob, at(-3_601)).unwrap_err();
        assert!(ahead.contains("ahead of this node's clock"), "{ahead}");
    }

    #[test]
    fn a_locked_bucket_stays_locked_until_it_is_unlocked_on_purpose() {
        let mut b = bucket("d-x");
        b.lock_archived();
        assert!(b.is_archived());
        // a payment, a lockdown, an operator's freeze: none opens it by the way, because its
        // files may be in offline storage and not on the block
        for why in [
            None,
            Some(ReadOnlyWhy::Unpaid),
            Some(ReadOnlyWhy::LockdownPending),
            Some(ReadOnlyWhy::Operator),
        ] {
            b.set_read_only(why);
            assert!(b.is_archived(), "{why:?}");
            assert_eq!(b.read_only_reason, ReadOnlyWhy::Archived);
        }
        b.unlock_archived();
        assert!(!b.read_only && !b.is_archived());
        // an open bucket takes its flags as before, and an unlock of one that is not locked
        // changes nothing
        b.set_read_only(Some(ReadOnlyWhy::Operator));
        b.unlock_archived();
        assert!(b.read_only);
        assert_eq!(b.read_only_reason, ReadOnlyWhy::Operator);
    }

    /// ARCH27 K1-1: an operator's freeze is lifted by nothing but the operator. Before the holds,
    /// the customer's next payment (`set_read_only(None)` on the paid path) made the bucket
    /// writable again under the operator's freeze; now each writer lifts its own hold only.
    #[test]
    fn k1_1_a_payment_lifts_only_the_unpaid_hold_and_the_operators_freeze_stays() {
        let mut b = bucket("d-x");
        let mut holds = Holds::default();
        holds.hold(ReadOnlyWhy::Unpaid);
        holds.hold(ReadOnlyWhy::Operator);
        holds.apply_to(&mut b);
        assert!(b.read_only);
        assert_eq!(
            b.read_only_reason,
            ReadOnlyWhy::Operator,
            "the hold that allows least names the row"
        );
        // the payment's writer lifts its own hold
        holds.lift(ReadOnlyWhy::Unpaid);
        holds.apply_to(&mut b);
        assert!(b.read_only, "the operator's freeze holds on: {holds:?}");
        assert_eq!(b.read_only_reason, ReadOnlyWhy::Operator);
        // a lockdown that ends lifts its own, never the operator's either
        holds.hold(ReadOnlyWhy::LockdownPending);
        holds.apply_to(&mut b);
        assert_eq!(b.read_only_reason, ReadOnlyWhy::LockdownPending);
        holds.lift(ReadOnlyWhy::LockdownPending);
        holds.apply_to(&mut b);
        assert_eq!(
            (b.read_only, b.read_only_reason),
            (true, ReadOnlyWhy::Operator)
        );
        // only the operator's own lift opens it
        holds.lift(ReadOnlyWhy::Operator);
        holds.apply_to(&mut b);
        assert!(!b.read_only, "{holds:?}");
        assert_eq!(holds.column(), None, "nothing holds it: the column is null");
    }

    /// The holds a row's column lists count only while they add up to its signed state: a row
    /// from before the column, or one an older build wrote (no holds), reads as its signed
    /// reason; a column a database writer changed against the signature is not believed.
    #[test]
    fn k1_1_the_holds_column_counts_only_while_it_adds_up_to_the_signed_row() {
        let both = "operator,unpaid";
        let kept = Holds::of_row(true, ReadOnlyWhy::Operator, Some(both));
        assert!(kept.has(ReadOnlyWhy::Operator) && kept.has(ReadOnlyWhy::Unpaid));
        assert_eq!(kept.column().as_deref(), Some("operator,unpaid"));
        // no column: the signed reason alone
        let old = Holds::of_row(true, ReadOnlyWhy::Unpaid, None);
        assert_eq!(old.effective(), Some(ReadOnlyWhy::Unpaid));
        assert!(!old.has(ReadOnlyWhy::Operator));
        // an older build made the row writable without touching the column: writable
        let lifted = Holds::of_row(false, ReadOnlyWhy::Unpaid, Some(both));
        assert_eq!(lifted.effective(), None, "{lifted:?}");
        // a writer dropped the operator's hold from the column: the signed reason wins
        let forged = Holds::of_row(true, ReadOnlyWhy::Operator, Some("unpaid"));
        assert!(forged.has(ReadOnlyWhy::Operator), "{forged:?}");
        assert_eq!(forged.effective(), Some(ReadOnlyWhy::Operator));
        // a reason of a newer build is kept, and no writer of this build writes over it
        let newer = Holds::of_row(true, ReadOnlyWhy::Unknown, Some("thawing"));
        assert!(newer.has_unknown());
    }

    fn revocation(drive: &str) -> Revocation {
        Revocation {
            drive: drive.into(),
            member: None,
            not_before: 5,
            created_at: 5,
        }
    }

    #[test]
    fn a_node_keeps_only_the_revocations_of_drives_on_its_block() {
        assert_eq!(drive_bucket("d_abc").as_deref(), Some("d-abc"));
        assert_eq!(drive_bucket("ctl"), None);
        let mut snap = ControlSnapshot {
            buckets: vec![bucket("d-here"), bucket("d-moved")],
            moved_away: vec!["d-moved".into()],
            revocations: vec![
                revocation("d_here"),
                revocation("d_elsewhere"),
                revocation("d_moved"),
            ],
            ..Default::default()
        };
        snap.scope_revocations();
        let kept: Vec<&str> = snap.revocations.iter().map(|r| r.drive.as_str()).collect();
        assert_eq!(kept, vec!["d_here", "d_moved"]);
    }

    fn block_kn(k: u32, m: u32) -> Block {
        Block {
            id: 1,
            name: "b1".into(),
            endpoint: String::new(),
            box_pubkey: String::new(),
            k,
            m,
            created_at: 0,
            backend: "local".into(),
        }
    }

    fn placed(slots: &[Option<&str>]) -> Vec<Node> {
        slots
            .iter()
            .enumerate()
            .map(|(i, dc)| Node {
                site: Some("site-a".into()),
                datacenter: dc.map(String::from),
                ..node(i as i64 + 1, i as u32)
            })
            .collect()
    }

    #[test]
    fn a_block_survives_a_datacenter_loss_only_with_at_most_m_pieces_in_each() {
        // 2+1 over three buildings: any one may go
        let p = placement(
            &block_kn(2, 1),
            &placed(&[Some("DC1"), Some("DC2"), Some("DC3")]),
        );
        assert!(p.survives_datacenter_loss, "{}", p.verdict);
        assert_eq!(p.max_per_datacenter, 1);
        // two of three in one building: losing it leaves one piece of a chunk that needs two
        let p = placement(
            &block_kn(2, 1),
            &placed(&[Some("DC1"), Some("DC1"), Some("DC2")]),
        );
        assert!(!p.survives_datacenter_loss);
        assert!(p.verdict.contains("site-a/DC1"), "{}", p.verdict);
        // 4+2 split 3+3 over two buildings: 3 left < 4 needed (the user's question)
        let two = [
            Some("A"),
            Some("A"),
            Some("A"),
            Some("B"),
            Some("B"),
            Some("B"),
        ];
        let p = placement(&block_kn(4, 2), &placed(&two));
        assert!(!p.survives_datacenter_loss, "{}", p.verdict);
        assert_eq!(p.per_datacenter.get("site-a/A"), Some(&3));
        // 4+2 over three buildings, two each: 4 left, and 4 of 6 Raft voters
        let three = [
            Some("A"),
            Some("A"),
            Some("B"),
            Some("B"),
            Some("C"),
            Some("C"),
        ];
        assert!(placement(&block_kn(4, 2), &placed(&three)).survives_datacenter_loss);
        // 2+2 over two buildings: the pieces would do, but 2 of 4 voters are no majority
        let p = placement(
            &block_kn(2, 2),
            &placed(&[Some("A"), Some("A"), Some("B"), Some("B")]),
        );
        assert!(
            !p.survives_datacenter_loss && p.verdict.contains("Raft"),
            "{}",
            p.verdict
        );
        // a building nobody recorded is not a claim of redundancy
        let p = placement(&block_kn(2, 1), &placed(&[Some("DC1"), None, Some("DC3")]));
        assert!(
            !p.survives_datacenter_loss && p.verdict.contains("unknown"),
            "{}",
            p.verdict
        );
        // a slot without a node, and a block without parity
        let p = placement(&block_kn(2, 1), &placed(&[Some("DC1"), Some("DC2")]));
        assert!(!p.survives_datacenter_loss);
        assert!(!placement(&block_kn(1, 0), &placed(&[Some("DC1")])).survives_datacenter_loss);
    }

    /// REVIEW28 P2-2: the static datacenter verdict of a block with no parity read only the slots of its
    /// layout (`k` + 0 = 1 slot for the stage-0 block), so once the first server's datacenter was
    /// recorded it was `Some(false)` for the cluster's whole life, and a lie from the first cluster of
    /// three datacenters on. It reads every server of the block now.
    #[test]
    fn p2_2_the_dc_claim_of_a_block_without_parity_reads_every_server_not_the_slots() {
        let claim = |dcs: &[Option<&str>]| dc_loss_claim(&block_kn(1, 0), &placed(dcs));
        assert_eq!(claim(&[Some("DC1")]), Some(false), "stage 0");
        assert_eq!(
            claim(&[Some("A"), Some("A"), Some("A")]),
            Some(false),
            "stage 1: one datacenter"
        );
        assert_eq!(
            claim(&[Some("A"), Some("B"), Some("B")]),
            Some(false),
            "two datacenters"
        );
        assert_eq!(
            claim(&[Some("A"), Some("B"), Some("C")]),
            None,
            "stage 1': the map's rule decides (before: Some(false))"
        );
        assert_eq!(
            claim(&[Some("A"), None, Some("C")]),
            None,
            "a datacenter unknown"
        );
        assert_eq!(claim(&[None]), None);
        assert_eq!(claim(&[]), None);
        // another block's servers are not its servers
        let mut other = placed(&[Some("A"), Some("B"), Some("C")]);
        for n in &mut other {
            n.block_id = 2;
        }
        assert_eq!(dc_loss_claim(&block_kn(1, 0), &other), None);
        // laid-out blocks: as before
        let laid = placed(&[Some("A"), Some("B"), Some("C")]);
        assert_eq!(dc_loss_claim(&block_kn(2, 1), &laid), Some(true));
        assert_eq!(
            dc_loss_claim(&block_kn(2, 1), &placed(&[Some("A"), Some("A"), Some("B")])),
            Some(false)
        );
        assert_eq!(
            dc_loss_claim(&block_kn(2, 1), &placed(&[Some("A"), None, Some("C")])),
            None
        );
    }

    #[test]
    fn a_block_has_one_slot_per_piece_of_its_layout() {
        let b = Block {
            id: 1,
            name: "b1".into(),
            endpoint: String::new(),
            box_pubkey: String::new(),
            k: 2,
            m: 1,
            created_at: 0,
            backend: "local".into(),
        };
        assert_eq!(b.slots(), 3);
        assert!(b.has_slot(0) && b.has_slot(2));
        assert!(!b.has_slot(3), "a 4th node in a 2+1 block has no slot");
    }

    #[test]
    fn a_bucket_move_knob_names_source_time_and_destination() {
        let v = bucket_move_value(1, 1_800_000_000, 2);
        assert_eq!(v, "1:1800000000:2");
        assert_eq!(parse_bucket_move(&v), Some((1, 1_800_000_000, Some(2))));
        // a knob written before RC4 names no destination
        assert_eq!(
            parse_bucket_move("1:1800000000"),
            Some((1, 1_800_000_000, None))
        );
        assert_eq!(parse_bucket_move("1:x:2"), None);
        assert_eq!(parse_bucket_move("1:2:3:4"), None);
        assert_eq!(parse_bucket_move(""), None);
        let snap = ControlSnapshot {
            moving_in: vec!["d-in".into()],
            ..Default::default()
        };
        assert!(snap.moving_in("d-in") && !snap.moving_in("d-other"));
    }

    /// A bucket move's write freeze is a knob of its own (`bucket_move_freeze:<b>` = `<source
    /// block>:<freeze time>`), never the bucket row's read-only reason, so an operator's freeze
    /// or a lockdown in the row stays what it is (OD21). It holds on the source block only;
    /// after the switch it says the move's sweep is still pending.
    #[test]
    fn a_move_s_freeze_is_its_own_knob_on_the_source_block() {
        assert_eq!(bucket_freeze_key("d-x"), "bucket_move_freeze:d-x");
        let v = bucket_freeze_value(3, 1_800_000_000);
        assert_eq!(v, "3:1800000000");
        assert_eq!(parse_bucket_freeze(&v), Some((3, 1_800_000_000)));
        assert_eq!(parse_bucket_freeze("3"), None);
        assert_eq!(parse_bucket_freeze("3:x"), None);
        assert_eq!(parse_bucket_freeze("3:1:2"), None);
        let snap = ControlSnapshot {
            node_config: [(bucket_freeze_key("d-x"), v)].into_iter().collect(),
            ..Default::default()
        };
        assert_eq!(
            snap.move_freeze("d-x"),
            crate::outcome::Read::Found((3, 1_800_000_000))
        );
        assert!(snap.move_frozen("d-x", 3), "on the source block");
        assert!(
            !snap.move_frozen("d-x", 4),
            "not on the destination after the switch"
        );
        assert!(!snap.move_frozen("d-y", 3));
    }

    /// K5 (ARCH27 PATTERN control.rs:881): a freeze knob that does not parse holds the bucket's
    /// writes instead of reading as "no freeze": a write taken during a move's final pass is lost
    /// with the old copy, one refused for a while is retried.
    #[test]
    fn k5_a_move_freeze_knob_that_does_not_parse_holds_the_writes() {
        let snap = ControlSnapshot {
            node_config: [(bucket_freeze_key("d-x"), "3:soon".to_string())]
                .into_iter()
                .collect(),
            ..Default::default()
        };
        assert!(
            snap.move_freeze("d-x").is_failed(),
            "setup: the knob does not parse"
        );
        assert!(
            snap.move_frozen("d-x", 3) && snap.move_frozen("d-x", 4),
            "K5: an unparsable freeze reads as none"
        );
        assert!(!snap.move_frozen("d-y", 3), "no knob: no freeze");
    }

    #[test]
    fn a_cache_from_before_generations_still_loads() {
        let old = r#"{"fetched_at":1,"block":null,"nodes":[],"block_key_sealed":null,
            "block_secrets":[{"block_id":1,"epoch":9,"sealed":"x","not_before":0,"not_after":2}],
            "buckets":[],"revocations":[],"access_keys":[],"link_blocks":[],"tls_cert":null,
            "node_config":{}}"#;
        let snap: ControlSnapshot = serde_json::from_str(old).unwrap();
        assert_eq!(snap.block_secrets[0].sig, None);
        assert!(snap.master_generations.is_empty());
    }

    #[test]
    fn canary_ordering() {
        let nodes = vec![node(1, 0), node(2, 1), node(3, 2)];
        let st = |id, r: &str| NodeStatus {
            node_id: id,
            release: Some(r.into()),
            ..Default::default()
        };
        let statuses = vec![st(1, "0.1.0"), st(2, "0.2.0"), st(3, "0.1.0")];
        let canary: Vec<i64> = ControlSnapshot::ordered_nodes(&nodes, &statuses, true)
            .iter()
            .map(|n| n.id)
            .collect();
        assert_eq!(canary, vec![2, 1, 3]);
        let normal: Vec<i64> = ControlSnapshot::ordered_nodes(&nodes, &statuses, false)
            .iter()
            .map(|n| n.id)
            .collect();
        assert_eq!(normal, vec![1, 3, 2]);
    }
}

/// Hrana row mappers for the control tables (the node, `ctl`, the token server and the watcher).
pub mod rows {
    use super::*;
    use crate::hrana::Row;

    pub fn row_block(r: Row<'_>) -> Block {
        Block {
            id: r.i64("id"),
            name: r.str("name"),
            endpoint: r.str("endpoint"),
            box_pubkey: r.str("box_pubkey"),
            k: r.i64("k") as u32,
            m: r.i64("m") as u32,
            created_at: r.i64("created_at"),
            backend: r.opt_str("backend").unwrap_or_else(|| "local".into()),
        }
    }

    pub fn row_node(r: Row<'_>) -> Node {
        Node {
            id: r.i64("id"),
            block_id: r.i64("block_id"),
            slot: r.i64("slot") as u32,
            name: r.str("name"),
            sign_pubkey: r.str("sign_pubkey"),
            mesh_id: r.str("mesh_id"),
            box_pubkey: r.str("box_pubkey"),
            cluster_addr: r.str("cluster_addr"),
            public_url: r.str("public_url"),
            desired_release: r.opt_str("desired_release"),
            created_at: r.i64("created_at"),
            ipv4: r.opt_str("ipv4"),
            ipv6: r.opt_str("ipv6"),
            site: r.opt_str("site"),
            // `target` until `schema apply` renames the column
            profile: r.opt_str("profile").or_else(|| r.opt_str("target")),
            datacenter: r.opt_str("datacenter").filter(|d| !d.is_empty()),
        }
    }

    pub fn row_site(r: Row<'_>) -> Site {
        Site {
            name: r.str("name"),
            provider: r.opt_str("provider").unwrap_or_default(),
            location: r.opt_str("location"),
            // none recorded: a server there needs --profile
            profile: r
                .opt_str("profile")
                .or_else(|| r.opt_str("target"))
                .unwrap_or_default(),
            weight: r.opt_i64("weight").unwrap_or(100),
            draining: r.bool("draining"),
            notes: r.opt_str("notes"),
            created_at: r.i64("created_at"),
        }
    }

    pub fn row_bucket(r: Row<'_>) -> Bucket {
        Bucket {
            name: r.str("name"),
            block_id: r.i64("block_id"),
            // a quota below zero (no writer makes one) has room for nothing
            quota_bytes: ByteSize::from_i64(r.i64("quota_bytes")).unwrap_or_default(),
            read_only: r.bool("read_only"),
            canary: r.bool("canary"),
            created_at: r.i64("created_at"),
            deleted_at: r.opt_i64("deleted_at"),
            retention_days: r
                .opt_i64("retention_days")
                .and_then(Days::from_i64)
                .unwrap_or_else(default_retention),
            lockdown_until: r.opt_i64("lockdown_until"),
            ban_until: r.opt_i64("ban_until"),
            read_only_reason: r
                .opt_str("read_only_reason")
                .map(|why| ReadOnlyWhy::from_wire(&why))
                .unwrap_or_default(),
        }
    }

    pub fn row_revocation(r: Row<'_>) -> Revocation {
        Revocation {
            drive: r.str("drive"),
            member: r.opt_str("member"),
            not_before: r.i64("not_before"),
            created_at: r.i64("created_at"),
        }
    }

    pub fn row_link_block(r: Row<'_>) -> LinkBlock {
        LinkBlock {
            id: r.i64("id"),
            bucket: r.str("bucket"),
            link_id: r.opt_str("link_id"),
            object_key: r.opt_str("object_key"),
            reason: r.str("reason"),
            report_id: r.opt_i64("report_id"),
            created_at: r.i64("created_at"),
            lifted_at: r.opt_i64("lifted_at"),
        }
    }

    pub fn row_share_grant(r: Row<'_>) -> ShareGrant {
        ShareGrant {
            id: r.str("id"),
            bucket: r.str("bucket"),
            prefix: r.str("prefix"),
            owner_drive: r.str("owner_drive"),
            grantee_drive: r.str("grantee_drive"),
            perms: r.str("perms"),
            cap_bytes: ByteSize::from_i64(r.i64("cap_bytes")).unwrap_or_default(),
            created_at: r.i64("created_at"),
            accepted_at: r.opt_i64("accepted_at"),
            revoked_at: r.opt_i64("revoked_at"),
        }
    }

    /// A row's `sig` and `version` (AZLINSEC17 fix 5; `version` 0 where the table has none).
    pub fn row_sig(r: Row<'_>) -> crate::rowsig::RowSig {
        crate::rowsig::RowSig {
            sig: r.opt_str("sig"),
            version: r.opt_i64("version").unwrap_or(0),
        }
    }

    /// The generation in a row of `master_generations` or of `map_keys` (§4.9 "Generations"); none
    /// for a row whose number is no number of a generation. Such a row is somebody else's: -1 was
    /// once read as 4294967295, the newest of all, while it stood first in the table.
    pub fn row_generation(r: Row<'_>) -> Option<crate::master::GenerationRow> {
        let vouched_by = match r.opt_i64("vouched_by") {
            Some(by) => Some(u32::try_from(by).ok()?),
            None => None,
        };
        Some(crate::master::GenerationRow {
            gen: u32::try_from(r.i64("gen")).ok()?,
            pubkey: r.str("pubkey"),
            vouched_by,
            vouch: r.opt_str("vouch"),
            activated_at: r.i64("activated_at"),
        })
    }

    pub fn row_status(r: Row<'_>) -> NodeStatus {
        NodeStatus {
            node_id: r.i64("node_id"),
            release: r.opt_str("release"),
            role: r.opt_str("role"),
            term: r.opt_i64("term"),
            applied_index: r.opt_i64("applied_index"),
            missing_pieces: r.opt_i64("missing_pieces"),
            repair_bytes_left: r.opt_i64("repair_bytes_left"),
            repair_rate: r.opt_i64("repair_rate"),
            repair_eta: r.opt_i64("repair_eta"),
            last_scrub_at: r.opt_i64("last_scrub_at"),
            disk_used: r.opt_i64("disk_used"),
            disk_total: r.opt_i64("disk_total"),
            started_at: r.opt_i64("started_at"),
            ready: r.bool("ready"),
            reported_at: r.opt_i64("reported_at"),
            failed_disks: r.opt_str("failed_disks"),
            received_at: r.opt_i64("received_at"),
            pg_short_groups: crate::control::pg_short_groups(r.opt_str("pg_health").as_deref()),
            heard_age: r.opt_i64("db_now").and_then(|db_now| {
                Heard::new(db_now, r.opt_i64("received_at"), r.opt_i64("reported_at"))
                    .age_or_reported()
            }),
        }
    }
}
