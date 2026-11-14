//! Signed rows (AZLINSEC17 fix 5, REVIEW-2026-10.md F4): every row a node trusts for an
//! authorization or routing decision carries the signature of a token-master generation, as
//! `block_secrets` and `access_keys` do since KEYROT16 (§4.9 "Generations").
//!
//! - **What is signed:** `blocks`, `nodes`, `buckets`, `node_config`, `revocations`,
//!   `link_blocks`, the revocation of an `access_keys` row (`revoked_sig`) and
//!   `restore_requests`. The message of a row is its table and every field a node uses, typed and
//!   length-prefixed ([`Msg`]).
//! - **Who signs:** whoever holds a master: `azctl` and the token server, with the newest active
//!   generation. Nodes only verify ([`Trust::check_row`]).
//! - **What a node does with a row that does not verify** (once it trusts a generation): a row
//!   that would GRANT something (a block, a node, a bucket, a config value, a restore) is refused,
//!   as if it were not there. A row that only takes access away (a revocation, a revoked key, a
//!   link block) is honoured signed or not, since a Turso writer can take access away anyway by
//!   deleting rows; what it must not do is undo one, so a node remembers every signed one
//!   ([`Sticky`]) until it is moot, whatever Turso says later.
//! - **Replays:** `nodes`, `buckets` and `node_config` rows carry a `version` inside the
//!   signature; a node remembers the highest version of each row it has accepted and refuses an
//!   older one (a signed row from before, put back). A refused older `node_config` row takes
//!   nothing away: the node keeps serving the newest value it accepted ([`Sticky::config`]), so a
//!   database rolled back to a snapshot cannot make an operator's `rollout_halt` read as not set
//!   (`planning/architecture.md` 2.4, 4.1; X-DELTA-DESYNC1-1).
//!
//! Everything here is pure except the write helpers at the end, which go through the Hrana client.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use crate::args;
use crate::control::rows::{row_block, row_bucket, row_link_block, row_node, row_revocation};
use crate::control::{Block, Bucket, ControlSnapshot, Holds, LinkBlock, Node, Revocation};
use crate::hrana::{Check, Client, HranaError, HttpPost, Row, Stmt, StmtKind, Tx, TxError, Value};
use crate::master::{MasterKey, Trust};

/// How long a node remembers a signed revocation after its `not_before`: the longest credential
/// (12 h) and an hour for clocks; then every credential it cut off has expired anyway.
pub const REVOCATION_MEMORY_SECS: crate::units::Secs =
    crate::units::Secs::new(crate::creds::TEMP_LIFETIME_SECS.get() + 3600);

/// The fields of one row as its signature covers them: the table, then each field typed and
/// length-prefixed, so no two tables and no two field lists sign the same bytes.
pub struct Msg(Vec<u8>);

impl Msg {
    pub fn new(table: &str) -> Msg {
        let mut m = b"azlin-row-v1".to_vec();
        push_str(&mut m, table);
        Msg(m)
    }
    pub fn text(mut self, s: &str) -> Msg {
        self.0.push(b's');
        push_str(&mut self.0, s);
        self
    }
    pub fn opt_text(self, s: Option<&str>) -> Msg {
        match s {
            Some(s) => self.text(s),
            None => self.null(),
        }
    }
    pub fn int(mut self, v: i64) -> Msg {
        self.0.push(b'i');
        self.0.extend_from_slice(&v.to_be_bytes());
        self
    }
    pub fn opt_int(self, v: Option<i64>) -> Msg {
        match v {
            Some(v) => self.int(v),
            None => self.null(),
        }
    }
    pub fn null(mut self) -> Msg {
        self.0.push(b'n');
        self
    }
    pub fn bytes(self) -> Vec<u8> {
        self.0
    }
}

fn push_str(m: &mut Vec<u8>, s: &str) {
    m.extend_from_slice(&(s.len() as u32).to_be_bytes());
    m.extend_from_slice(s.as_bytes());
}

/// A `blocks` row.
pub fn block_msg(b: &Block) -> Vec<u8> {
    Msg::new("blocks")
        .int(b.id)
        .text(&b.name)
        .text(&b.endpoint)
        .text(&b.box_pubkey)
        .int(b.k as i64)
        .int(b.m as i64)
        .text(&b.backend)
        .int(b.created_at)
        .bytes()
}

/// A `nodes` row at `version`.
pub fn node_msg(n: &Node, version: i64) -> Vec<u8> {
    let m = Msg::new("nodes")
        .int(n.id)
        .int(n.block_id)
        .int(n.slot as i64)
        .text(&n.name)
        .text(&n.sign_pubkey)
        .text(&n.box_pubkey)
        .text(&n.cluster_addr)
        .text(&n.public_url)
        .opt_text(n.ipv4.as_deref())
        .opt_text(n.ipv6.as_deref())
        .opt_text(n.desired_release.as_deref())
        .opt_text(n.site.as_deref())
        .opt_text(n.profile.as_deref())
        .int(n.created_at)
        .int(version);
    // the datacenter only when set: a row without one signs as before the field, so nodes from
    // before verify it as ever (and refuse a row with one they cannot verify)
    match n.datacenter.as_deref() {
        Some(dc) => m.text("datacenter").text(dc).bytes(),
        None => m.bytes(),
    }
}

/// A `buckets` row at `version`.
pub fn bucket_msg(b: &Bucket, version: i64) -> Vec<u8> {
    let m = Msg::new("buckets")
        .text(&b.name)
        .int(b.block_id)
        .int(b.quota_bytes.to_i64())
        .int(b.read_only as i64)
        .int(b.canary as i64)
        .int(b.retention_days.to_i64())
        .opt_int(b.lockdown_until)
        .int(b.created_at)
        .opt_int(b.deleted_at)
        .int(version);
    // a ban (CONTRACT ban v1) only when set: an unbanned row signs as before the field, so nodes
    // from before verify it as ever (and refuse a banned row they cannot verify)
    let m = match b.ban_until {
        Some(until) => m.text("ban_until").int(until),
        None => m,
    };
    // the read-only reason the same way: unpaid, the only one before the field, signs as before
    match b.read_only_reason {
        crate::control::ReadOnlyWhy::Unpaid => m.bytes(),
        why => m.text("read_only_reason").text(why.as_str()).bytes(),
    }
}

/// A `node_config` row at `version`.
pub fn config_msg(key: &str, value: &str, version: i64) -> Vec<u8> {
    Msg::new("node_config")
        .text(key)
        .text(value)
        .int(version)
        .bytes()
}

/// A `revocations` row (its id and `created_at` are not covered: neither decides anything).
pub fn revocation_msg(r: &Revocation) -> Vec<u8> {
    Msg::new("revocations")
        .text(&r.drive)
        .opt_text(r.member.as_deref())
        .int(r.not_before)
        .bytes()
}

/// The revocation of a long-lived key (`access_keys.revoked_sig`).
pub fn key_revocation_msg(id: &str, revoked_at: i64) -> Vec<u8> {
    Msg::new("access_key_revocations")
        .text(id)
        .int(revoked_at)
        .bytes()
}

/// A `link_blocks` row (its id is not covered: the writer signs before the insert).
pub fn link_block_msg(l: &LinkBlock) -> Vec<u8> {
    Msg::new("link_blocks")
        .text(&l.bucket)
        .opt_text(l.link_id.as_deref())
        .opt_text(l.object_key.as_deref())
        .text(&l.reason)
        .opt_int(l.report_id)
        .int(l.created_at)
        .opt_int(l.lifted_at)
        .bytes()
}

/// A `restore_requests` row (what the leader applies). Its status, done_at, objects and error are
/// a report any node token can write and no signature covers: the leader decides from its replica
/// ([`crate::restore_status::leader_next`], REVIEW28 X-AR2-A4), and the token server's poll
/// answers the stored report only for a row whose five signed columns still verify
/// ([`restore_signed`], X-DELTA-NODE5-1).
pub fn restore_msg(id: &str, bucket: &str, prefix: &str, as_of: i64, requested_at: i64) -> Vec<u8> {
    Msg::new("restore_requests")
        .text(id)
        .text(bucket)
        .text(prefix)
        .int(as_of)
        .int(requested_at)
        .bytes()
}

/// [`restore_msg`] of a `restore_requests` row as a reader holds it: the one place the five signed
/// columns are picked out of a row, for the leader's check, the re-signing of a rotation and the
/// token server's poll and cap. A column that is not of the type and size the token server writes (a node
/// token may store a BLOB, a NULL, a REAL or a megabyte in any column) makes the row no request: none, never a
/// default. The lenient reads read a BLOB `prefix` as `""`, which is the signed value of a whole-drive request, and
/// a BLOB `id` as `""` (X-DELTA-OFFSITE5-1: [`crate::restore_status::Request::of_row`]); a text that is no UTF-8 is
/// none as well (X-DELTA-OFFSITE6-6). The row is one the select lists of [`crate::restore_status`] made: their text
/// columns are the hex of the bytes.
pub fn restore_row_msg(r: &Row) -> Option<Vec<u8>> {
    crate::restore_status::Request::of_row(r).map(|q| q.msg())
}

/// Whether a `restore_requests` row carries the signature of one of `masters` over its five signed
/// columns: the token server asks it of a row it is about to report or to count. A row a node
/// token edited in a signed column, or in `sig`, or inserted without one, is not signed (the
/// columns the leader reports in, status, done_at, objects and error, are not covered: editing
/// those keeps the row signed). A `sig` that is no text is no signature, whatever its base64 would say.
pub fn restore_signed(masters: &[MasterKey], r: &Row) -> bool {
    restore_row_msg(r).is_some_and(|msg| {
        signed_by_any(masters, &msg, crate::restore_status::sig_of(r).as_deref())
    })
}

/// A `tls_certs` row at `version` (RCONTROL17 RC25): the block, the SHA-256 of the chain and of
/// the sealed key as stored, the certificate's end. A writer who puts back an older certificate
/// (one whose key a replaced node held) brings an older version, which a node refuses.
pub fn tls_cert_msg(
    block_id: i64,
    cert_pem: &str,
    key_sealed: &str,
    not_after: i64,
    version: i64,
) -> Vec<u8> {
    let chain = crate::hex(&crate::sha256(cert_pem.as_bytes()));
    let key = crate::hex(&crate::sha256(key_sealed.as_bytes()));
    Msg::new("tls_certs")
        .int(block_id)
        .int(version)
        .text(&chain)
        .text(&key)
        .int(not_after)
        .bytes()
}

/// A `tls_domain_certs` row at `version` (D36's failover domain, RC25): as [`tls_cert_msg`], with the
/// domain under the signature, so one domain's row cannot stand in for another's.
pub fn tls_domain_cert_msg(
    block_id: i64,
    domain: &str,
    cert_pem: &str,
    key_sealed: &str,
    not_after: i64,
    version: i64,
) -> Vec<u8> {
    let chain = crate::hex(&crate::sha256(cert_pem.as_bytes()));
    let key = crate::hex(&crate::sha256(key_sealed.as_bytes()));
    Msg::new("tls_domain_certs")
        .int(block_id)
        .text(domain)
        .int(version)
        .text(&chain)
        .text(&key)
        .int(not_after)
        .bytes()
}

/// A block's certificate row signed at `version` (`max(now, the stored version + 1)`, as for
/// nodes): what `azctl cert issue | renew | import` writes (RC25).
pub fn tls_cert_upsert(
    master: &MasterKey,
    block_id: i64,
    cert_pem: &str,
    key_sealed: &str,
    not_after: i64,
    version: i64,
) -> Stmt {
    let sig = master.sign_row(&tls_cert_msg(
        block_id, cert_pem, key_sealed, not_after, version,
    ));
    Stmt::new(
        "insert or replace into tls_certs(block_id, cert_pem, key_sealed, not_after, version, sig) values(?,?,?,?,?,?)",
        args![block_id, cert_pem, key_sealed, not_after, version, sig],
    )
}

/// A block's certificate for an extra domain, signed at `version` (as [`tls_cert_upsert`]).
pub fn tls_domain_cert_upsert(
    master: &MasterKey,
    block_id: i64,
    domain: &str,
    cert_pem: &str,
    key_sealed: &str,
    not_after: i64,
    version: i64,
) -> Stmt {
    let sig = master.sign_row(&tls_domain_cert_msg(
        block_id, domain, cert_pem, key_sealed, not_after, version,
    ));
    Stmt::new(
        "insert or replace into tls_domain_certs(block_id, domain, cert_pem, key_sealed, not_after, version, sig) values(?,?,?,?,?,?,?)",
        args![block_id, domain, cert_pem, key_sealed, not_after, version, sig],
    )
}

/// The key of a row in [`ControlSnapshot::sigs`].
pub fn block_key(id: i64) -> String {
    format!("blocks:{id}")
}
pub fn node_key(id: i64) -> String {
    format!("nodes:{id}")
}
pub fn bucket_key(name: &str) -> String {
    format!("buckets:{name}")
}
pub fn config_key(key: &str) -> String {
    format!("node_config:{key}")
}
pub fn revocation_key(r: &Revocation) -> String {
    let member = r.member.as_deref().unwrap_or("");
    format!("revocations:{}:{member}:{}", r.drive, r.not_before)
}
pub fn key_revocation_key(id: &str) -> String {
    format!("access_key_revocations:{id}")
}
pub fn link_block_key(id: i64) -> String {
    format!("link_blocks:{id}")
}
pub fn share_grant_key(id: &str) -> String {
    format!("share_grants:{id}")
}

/// A `share_grants` row at `version` (S14): every field a node acts on. A revocation is a newer
/// version, so a writer who puts back the row from before it brings an older version, which a
/// node refuses.
pub fn share_grant_msg(g: &crate::control::ShareGrant, version: i64) -> Vec<u8> {
    Msg::new("share_grants")
        .text(&g.id)
        .text(&g.bucket)
        .text(&g.prefix)
        .text(&g.owner_drive)
        .text(&g.grantee_drive)
        .text(&g.perms)
        .int(g.cap_bytes.to_i64())
        .int(g.created_at)
        .opt_int(g.accepted_at)
        .opt_int(g.revoked_at)
        .int(version)
        .bytes()
}
pub fn tls_cert_key(block_id: i64) -> String {
    format!("tls_certs:{block_id}")
}
pub fn tls_domain_cert_key(block_id: i64, domain: &str) -> String {
    format!("tls_domain_certs:{block_id}:{domain}")
}

/// A row's signature and version as stored (`sig`, `version`; `version` is 0 where the table has
/// none).
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct RowSig {
    #[serde(default)]
    pub sig: Option<String>,
    #[serde(default)]
    pub version: i64,
}

/// The newest signed `node_config` row a node accepted for one key: its value, version and signature, kept in [`Sticky::config`]
/// (X-DELTA-DESYNC1-1). The signature stays with the value and is checked again every time the value is served, like a polled row's:
/// a value no live generation signed any more is not served.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct HeldConfig {
    pub value: String,
    pub version: i64,
    pub sig: String,
}

/// What a node remembers between polls (persisted next to its control cache).
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct Sticky {
    /// Signed revocations seen, kept [`REVOCATION_MEMORY_SECS`] past their `not_before`.
    #[serde(default)]
    pub revocations: Vec<Revocation>,
    /// Long-lived keys a signed revocation revoked: id -> (revoked_at, the key's expires_at), kept
    /// until the key expires.
    #[serde(default)]
    pub revoked_keys: BTreeMap<String, (i64, i64)>,
    /// Signed link blocks seen and not lifted by a signed lift, by row id.
    #[serde(default)]
    pub link_blocks: BTreeMap<i64, LinkBlock>,
    /// The highest version accepted per row key (`nodes`, `buckets`, `node_config`).
    #[serde(default)]
    pub versions: BTreeMap<String, i64>,
    /// The newest signed `node_config` row accepted per row key (`node_config:<key>`), with its version and signature: what the node
    /// keeps serving when the database offers an OLDER version of the key (a rolled-back database, a signed row put back). The older
    /// row is refused as a replay and neither wins nor takes the key away: a `rollout_halt` the node had read does not read as not set
    /// (`planning/architecture.md` 2.4: signed items never expire, only a newer signed one replaces them). A row the database no longer
    /// holds was deleted by the operator (a knob ends by deleting its row): its entry goes, its version in [`Sticky::versions`] stays.
    #[serde(default)]
    pub config: BTreeMap<String, HeldConfig>,
    /// Each block's box key as its newest accepted row names it. A `blocks` row has no version;
    /// a rekey gives it a new key, and the one it replaced never comes back.
    #[serde(default)]
    pub block_keys: BTreeMap<i64, String>,
    /// Box keys a block's rekey replaced (key -> block): a signed row that names one again is
    /// the older row put back.
    #[serde(default)]
    pub retired_block_keys: BTreeMap<String, i64>,
}

impl Sticky {
    /// Takes in what `older` (another copy of this node's memory, e.g. a state home it moved
    /// from) remembers, without dropping anything either copy holds: revocations, revoked keys and
    /// link blocks are united (a revoked key keeps its latest end), each row key keeps its highest
    /// version, and a block's box key stays this copy's (`self` is the newer); a key only `older`
    /// names for a block is taken when no rekey retired it, and one it names in place of this
    /// copy's is retired (the newer row replaced it). Nothing a node once refused comes back
    /// through a merge (DURABLE27 round 2: a home flipping back dropped the older copy's
    /// revocations).
    pub fn merge_older(&mut self, older: &Sticky) {
        for r in &older.revocations {
            if !self.revocations.contains(r) {
                self.revocations.push(r.clone());
            }
        }
        for (id, (revoked_at, expires_at)) in &older.revoked_keys {
            let e = self
                .revoked_keys
                .entry(id.clone())
                .or_insert((*revoked_at, *expires_at));
            e.0 = e.0.min(*revoked_at);
            e.1 = e.1.max(*expires_at);
        }
        for (id, b) in &older.link_blocks {
            self.link_blocks.entry(*id).or_insert_with(|| b.clone());
        }
        for (k, v) in &older.versions {
            let e = self.versions.entry(k.clone()).or_insert(*v);
            *e = (*e).max(*v);
        }
        for (k, held) in &older.config {
            if self
                .config
                .get(k)
                .is_none_or(|mine| mine.version < held.version)
            {
                self.config.insert(k.clone(), held.clone());
            }
        }
        // a held value is the one of the newest version taken: one a higher version replaced and the database deleted since is not held
        let versions = &self.versions;
        self.config
            .retain(|k, held| versions.get(k).is_none_or(|v| *v <= held.version));
        for (key, block) in &older.retired_block_keys {
            self.retired_block_keys.entry(key.clone()).or_insert(*block);
        }
        for (block, key) in &older.block_keys {
            match self.block_keys.get(block) {
                Some(mine) if mine != key => {
                    self.retired_block_keys.entry(key.clone()).or_insert(*block);
                }
                Some(_) => {}
                None if self.retired_block_keys.contains_key(key) => {}
                None => {
                    self.block_keys.insert(*block, key.clone());
                }
            }
        }
    }
}

/// How a node judges a snapshot.
pub struct Policy<'a> {
    pub now: i64,
    /// The generations' overlap (§4.9).
    pub overlap: i64,
    /// Unsigned bucket rows it accepts anyway (the test hooks' own CreateBucket rows).
    pub unsigned_bucket: &'a dyn Fn(&str) -> bool,
}

/// What a node uses from a poll, what it remembers from now on, and the rows it refused.
///
/// [`verify_snapshot`] makes one and nothing else does: the fields are private, so the type is the witness that a poll was
/// judged (X-DELTA-NODE8-5). [`crate::nodesig::NodeSignKey::of`] takes the `nodes` rows of one as the master-verified ones;
/// with public fields a `Verified` built around any rows - a literal, or a poll taken as it is under legacy trust
/// ([`Verified::legacy`]) - gave a key of the builder's choice. A literal does not compile:
///
/// ```compile_fail,E0451
/// use azlin_proto::control::ControlSnapshot;
/// use azlin_proto::rowsig::{Sticky, Verified};
/// # fn forge(snap: ControlSnapshot) {
/// let _ = Verified {
///     snap,
///     sticky: Sticky::default(),
///     refused: Vec::new(),
///     legacy: false,
/// };
/// # }
/// ```
///
/// The one door, which compiles:
///
/// ```
/// use azlin_proto::control::ControlSnapshot;
/// use azlin_proto::master::{Trust, TrustMode};
/// use azlin_proto::rowsig::{verify_snapshot, Policy, Sticky};
/// fn none(_: &str) -> bool {
///     false
/// }
/// let trust = Trust {
///     mode: TrustMode::Legacy,
///     trusted: Vec::new(),
///     refused: Vec::new(),
/// };
/// let policy = Policy {
///     now: 0,
///     overlap: 0,
///     unsigned_bucket: &none,
/// };
/// let snap = ControlSnapshot::default();
/// let verified = verify_snapshot(snap, &trust, &Sticky::default(), &policy);
/// assert!(verified.legacy() && verified.refused().is_empty());
/// ```
pub struct Verified {
    snap: ControlSnapshot,
    sticky: Sticky,
    refused: Vec<String>,
    /// The poll was taken as it is (legacy trust: no generation known): none of its rows was checked against a signature.
    legacy: bool,
}

impl Verified {
    /// What the node uses from the poll: the rows that count.
    pub fn snap(&self) -> &ControlSnapshot {
        &self.snap
    }

    /// The rows it refused, each with its reason.
    pub fn refused(&self) -> &[String] {
        &self.refused
    }

    /// Whether the poll was taken as it is (legacy trust): none of its rows was checked against a signature, so no key
    /// among them is a master-verified one.
    pub fn legacy(&self) -> bool {
        self.legacy
    }

    /// The rows that count, what to remember and the refusals, by value.
    pub fn into_parts(self) -> (ControlSnapshot, Sticky, Vec<String>) {
        (self.snap, self.sticky, self.refused)
    }

    /// A verification of `snap` for a test of what reads one: every row of it counts as judged. (The production door is
    /// [`verify_snapshot`].)
    #[cfg(test)]
    pub(crate) fn for_test(snap: ControlSnapshot) -> Verified {
        Verified {
            snap,
            sticky: Sticky::default(),
            refused: Vec::new(),
            legacy: false,
        }
    }
}

/// Judges a polled snapshot: keeps the signed rows that grant, every row that takes away, the
/// remembered signed take-aways that are gone from Turso, and refuses replays. With legacy trust
/// (no generation known: a database from before) everything is taken as it is.
pub fn verify_snapshot(
    mut snap: ControlSnapshot,
    trust: &Trust,
    before: &Sticky,
    policy: &Policy<'_>,
) -> Verified {
    let mut sticky = before.clone();
    let mut refused = Vec::new();
    if trust.is_legacy() {
        return Verified {
            snap,
            sticky,
            refused,
            legacy: true,
        };
    }
    let sigs = std::mem::take(&mut snap.sigs);
    let mut j = Judge {
        trust,
        sigs: &sigs,
        policy,
        sticky: &mut sticky,
        refused: &mut refused,
    };
    // rows that grant: signed, by a live trusted generation, and no replay (a block row by its
    // box key: one a rekey replaced does not come back)
    if let Some(b) = snap.block.take() {
        let what = format!("block {}", b.id);
        if j.grant(&block_key(b.id), &block_msg(&b), false, &what) && j.block_key_current(&b) {
            snap.block = Some(b);
        }
    }
    // the cluster's other blocks (REVIEW27 R03): a row names the public half their keys must
    // match, so only a signed one counts
    for c in std::mem::take(&mut snap.cluster_blocks) {
        let what = format!("block {}", c.block.id);
        if j.grant(&block_key(c.block.id), &block_msg(&c.block), false, &what)
            && j.block_key_current(&c.block)
        {
            snap.cluster_blocks.push(c);
        }
    }
    for n in std::mem::take(&mut snap.nodes) {
        let key = node_key(n.id);
        let msg = node_msg(&n, j.version(&key));
        if j.grant(&key, &msg, true, &format!("node {}", n.id)) {
            snap.nodes.push(n);
        }
    }
    for b in std::mem::take(&mut snap.buckets) {
        let key = bucket_key(&b.name);
        let unsigned_ok = j.sig(&key).is_none() && (policy.unsigned_bucket)(&b.name);
        let msg = bucket_msg(&b, j.version(&key));
        if unsigned_ok || j.grant(&key, &msg, true, &format!("bucket {}", b.name)) {
            snap.buckets.push(b);
        }
    }
    // a value counts only signed and not older than the newest taken; an OLDER signed row (a rolled-back database, a row put back) is
    // refused and takes nothing away: the node keeps serving the newest value it took, never the older one and never "not set"
    let polled: BTreeSet<String> = snap.node_config.keys().map(|k| config_key(k)).collect();
    for (k, v) in std::mem::take(&mut snap.node_config) {
        let key = config_key(&k);
        let version = j.version(&key);
        let msg = config_msg(&k, &v, version);
        match j.judge(&key, &msg, true, &format!("node_config {k}")) {
            Judged::Taken => {
                if let Some(sig) = j.sig(&key) {
                    let held = HeldConfig {
                        value: v.clone(),
                        version,
                        sig: sig.to_string(),
                    };
                    j.sticky.config.insert(key, held);
                }
                snap.node_config.insert(k, v);
            }
            Judged::Replay => {
                if let Some(held) = j.held_config(&k, &key) {
                    snap.node_config.insert(k, held);
                }
            }
            Judged::Unsigned => {}
        }
    }
    // a row the database no longer holds was deleted (a knob ends by deleting its row): the copy of its value goes with it, its version
    // stays in `versions` so an older row put back later is still a replay
    j.sticky.config.retain(|key, _| polled.contains(key));
    // a bucket that moved away needs its own row and its signed `bucket_move` entry; without them
    // it is no bucket of this block at all
    let moved = std::mem::take(&mut snap.moved_away);
    for name in moved {
        let row = snap.buckets.iter().any(|b| b.name == name);
        if row
            && snap
                .node_config
                .contains_key(&format!("bucket_move:{name}"))
        {
            snap.moved_away.push(name);
        } else {
            snap.buckets.retain(|b| b.name != name);
        }
    }
    // a bucket moving here (RC4) needs its own row and a signed knob naming this block as the
    // destination; without them it is no bucket of this block either
    let my_block = snap.block.as_ref().map(|b| b.id);
    let incoming = std::mem::take(&mut snap.moving_in);
    for name in incoming {
        let row = snap.buckets.iter().any(|b| b.name == name);
        let to_me = snap
            .node_config
            .get(&format!("bucket_move:{name}"))
            .and_then(|v| crate::control::parse_bucket_move(v))
            .is_some_and(|(_, _, dst)| dst.is_some() && dst == my_block);
        if row && to_me {
            snap.moving_in.push(name);
        } else {
            snap.buckets.retain(|b| b.name != name);
        }
    }
    // RC25 (RCONTROL17): a certificate counts only signed and not older than the newest taken
    if let Some(c) = snap.tls_cert.take() {
        let key = tls_cert_key(c.block_id);
        let v = j.version(&key);
        let msg = tls_cert_msg(c.block_id, &c.cert_pem, &c.key_sealed, c.not_after, v);
        if j.grant(&key, &msg, true, &format!("tls_certs {}", c.block_id)) {
            snap.tls_cert = Some(c);
        }
    }
    for d in std::mem::take(&mut snap.tls_domain_certs) {
        let key = tls_domain_cert_key(d.block_id, &d.domain);
        let v = j.version(&key);
        let msg = tls_domain_cert_msg(
            d.block_id,
            &d.domain,
            &d.cert_pem,
            &d.key_sealed,
            d.not_after,
            v,
        );
        if j.grant(&key, &msg, true, &format!("tls_domain_certs {}", d.domain)) {
            snap.tls_domain_certs.push(d);
        }
    }
    // a share grants writes and a cap: signed, and never an older version (a revocation undone)
    for g in std::mem::take(&mut snap.share_grants) {
        let key = share_grant_key(&g.id);
        let msg = share_grant_msg(&g, j.version(&key));
        if j.grant(&key, &msg, true, &format!("share_grants {}", g.id)) {
            snap.share_grants.push(g);
        }
    }
    j.revocations(&mut snap.revocations);
    j.revoked_keys(&mut snap.access_keys);
    j.link_blocks(&mut snap.link_blocks);
    Verified {
        snap,
        sticky,
        refused,
        legacy: false,
    }
}

/// What [`Judge::judge`] found of a row that grants.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Judged {
    /// Signed by a live generation and not older than the newest taken: the row counts.
    Taken,
    /// No live generation signed it (or nobody did): refused.
    Unsigned,
    /// Signed, but older than the newest taken: an older row put back, refused.
    Replay,
}

/// One snapshot's judgement (see [`verify_snapshot`]).
struct Judge<'a> {
    trust: &'a Trust,
    sigs: &'a BTreeMap<String, RowSig>,
    policy: &'a Policy<'a>,
    sticky: &'a mut Sticky,
    refused: &'a mut Vec<String>,
}

impl Judge<'_> {
    fn sig(&self, key: &str) -> Option<&str> {
        self.sigs.get(key).and_then(|r| r.sig.as_deref())
    }

    fn version(&self, key: &str) -> i64 {
        self.sigs.get(key).map(|r| r.version).unwrap_or(0)
    }

    fn signed(&self, key: &str, msg: &[u8]) -> Result<(), String> {
        let (now, overlap) = (self.policy.now, self.policy.overlap);
        self.trust.check_row(msg, self.sig(key), now, overlap)
    }

    /// A row that grants: signed, and (`versioned`) not older than the newest accepted before.
    fn grant(&mut self, key: &str, msg: &[u8], versioned: bool, what: &str) -> bool {
        self.judge(key, msg, versioned, what) == Judged::Taken
    }

    /// [`Judge::grant`] with the reason a row was refused: a row that is no replay takes nothing the node holds away, and an
    /// older one is told apart from one nobody signed.
    fn judge(&mut self, key: &str, msg: &[u8], versioned: bool, what: &str) -> Judged {
        if let Err(why) = self.signed(key, msg) {
            self.refused.push(format!("{what}: {why}"));
            return Judged::Unsigned;
        }
        if versioned {
            let version = self.version(key);
            let seen = self.sticky.versions.get(key).copied().unwrap_or(i64::MIN);
            if version < seen {
                let why = format!("version {version} after {seen} (a signed row put back)");
                self.refused.push(format!("{what}: {why}"));
                return Judged::Replay;
            }
            self.sticky.versions.insert(key.to_string(), version);
        }
        Judged::Taken
    }

    /// The value the node took for `knob` (row key `key`) at the newest version, while it still verifies under a live generation:
    /// what it keeps serving when the database offers an older row of the knob ([`Sticky::config`]). None when it holds none (a node
    /// whose memory is from before the value was kept), and none when no live generation signs it any more (refused, listed).
    fn held_config(&mut self, knob: &str, key: &str) -> Option<String> {
        let held = self.sticky.config.get(key)?;
        let msg = config_msg(knob, &held.value, held.version);
        let (now, overlap) = (self.policy.now, self.policy.overlap);
        match self
            .trust
            .check_row(&msg, Some(held.sig.as_str()), now, overlap)
        {
            Ok(()) => Some(held.value.clone()),
            Err(why) => {
                self.refused.push(format!(
                    "node_config {knob}: the value held at version {} does not verify any more: {why}",
                    held.version
                ));
                None
            }
        }
    }

    /// Whether a signed `blocks` row names its block's current box key: not one a rekey replaced
    /// (that is the older row put back, which would have this node take a key a fenced node
    /// still holds). A new key retires the one before it.
    fn block_key_current(&mut self, b: &Block) -> bool {
        if self.sticky.retired_block_keys.contains_key(&b.box_pubkey) {
            self.refused.push(format!(
                "block {}: a box key its rekey replaced (a signed row put back)",
                b.id
            ));
            return false;
        }
        if let Some(before) = self.sticky.block_keys.insert(b.id, b.box_pubkey.clone()) {
            if before != b.box_pubkey {
                self.sticky.retired_block_keys.insert(before, b.id);
            }
        }
        true
    }

    /// Every revocation counts; the signed ones are remembered until moot.
    fn revocations(&mut self, rows: &mut Vec<Revocation>) {
        let now = self.policy.now;
        let live = |r: &Revocation| r.not_before + REVOCATION_MEMORY_SECS.to_i64() > now;
        self.sticky.revocations.retain(live);
        for r in rows.iter() {
            let seen = &self.sticky.revocations;
            let known = seen.iter().any(|x| same_revocation(x, r));
            if !known && live(r) && self.signed(&revocation_key(r), &revocation_msg(r)).is_ok() {
                self.sticky.revocations.push(r.clone());
            }
        }
        for r in &self.sticky.revocations {
            if !rows.iter().any(|x| same_revocation(x, r)) {
                rows.push(r.clone());
            }
        }
    }

    /// A key's `revoked_at` counts signed or not; a signed revocation is remembered until the key
    /// expires, so a row whose `revoked_at` was cleared stays revoked.
    fn revoked_keys(&mut self, keys: &mut [crate::control::AccessKey]) {
        let now = self.policy.now;
        let keys_seen = &mut self.sticky.revoked_keys;
        keys_seen.retain(|_, (_, expires)| *expires > now);
        for k in keys.iter() {
            let Some(at) = k.revoked_at else { continue };
            let msg = key_revocation_msg(&k.id, at);
            if k.expires_at > now && self.signed(&key_revocation_key(&k.id), &msg).is_ok() {
                let entry = (at, k.expires_at);
                self.sticky.revoked_keys.insert(k.id.clone(), entry);
            }
        }
        for k in keys.iter_mut() {
            if let (None, Some((at, _))) = (k.revoked_at, self.sticky.revoked_keys.get(&k.id)) {
                k.revoked_at = Some(*at);
            }
        }
    }

    /// Every unlifted block counts; a signed block is remembered until a signed lift.
    fn link_blocks(&mut self, rows: &mut Vec<LinkBlock>) {
        for l in rows.iter() {
            if self
                .signed(&link_block_key(l.id), &link_block_msg(l))
                .is_err()
            {
                continue;
            }
            match l.lifted_at {
                None => {
                    self.sticky.link_blocks.insert(l.id, l.clone());
                }
                Some(_) => {
                    self.sticky.link_blocks.remove(&l.id);
                }
            }
        }
        rows.retain(|l| l.lifted_at.is_none());
        for (id, l) in &self.sticky.link_blocks {
            if !rows.iter().any(|x| x.id == *id) {
                rows.push(l.clone());
            }
        }
        rows.sort_by_key(|l| l.id);
    }
}

fn same_revocation(a: &Revocation, b: &Revocation) -> bool {
    a.drive == b.drive && a.member == b.member && a.not_before == b.not_before
}

// ---- writing signed rows (`azctl`, the token server) -------------------------------------------

/// How often a compare-and-set write re-reads a row a concurrent writer changed (RF5): the
/// writers that loop over [`read_bucket`] themselves stop after as many tries too.
pub const CAS_TRIES: usize = 5;

/// The error of a compare-and-set that lost [`CAS_TRIES`] times in a row.
pub fn conflict(what: &str) -> HranaError {
    HranaError::Protocol(format!(
        "{what}: changed by others {CAS_TRIES} times in a row"
    ))
}

/// A new bucket row, signed at version 1.
pub fn bucket_insert(master: &MasterKey, b: &Bucket) -> Stmt {
    let sig = master.sign_row(&bucket_msg(b, 1));
    if let Some(until) = b.ban_until {
        return Stmt::new(
            "insert into buckets(name, block_id, quota_bytes, read_only, canary, retention_days, lockdown_until, created_at, deleted_at, ban_until, version, sig) values(?,?,?,?,?,?,?,?,?,?,1,?)",
            args![
                b.name.clone(),
                b.block_id,
                b.quota_bytes.to_i64(),
                b.read_only,
                b.canary,
                b.retention_days.to_i64(),
                b.lockdown_until,
                b.created_at,
                b.deleted_at,
                until,
                sig
            ],
        );
    }
    Stmt::new(
        "insert into buckets(name, block_id, quota_bytes, read_only, canary, retention_days, lockdown_until, created_at, deleted_at, version, sig) values(?,?,?,?,?,?,?,?,?,1,?)",
        args![
            b.name.clone(),
            b.block_id,
            b.quota_bytes.to_i64(),
            b.read_only,
            b.canary,
            b.retention_days.to_i64(),
            b.lockdown_until,
            b.created_at,
            b.deleted_at,
            sig
        ],
    )
}

/// A new `share_grants` row, signed at version 1.
pub fn share_grant_insert(master: &MasterKey, g: &crate::control::ShareGrant) -> Stmt {
    let sig = master.sign_row(&share_grant_msg(g, 1));
    Stmt::new(
        "insert into share_grants(id, bucket, prefix, owner_drive, grantee_drive, perms, cap_bytes, created_at, accepted_at, revoked_at, version, sig) values(?,?,?,?,?,?,?,?,?,?,1,?)",
        args![
            g.id.clone(),
            g.bucket.clone(),
            g.prefix.clone(),
            g.owner_drive.clone(),
            g.grantee_drive.clone(),
            g.perms.clone(),
            g.cap_bytes,
            g.created_at,
            g.accepted_at,
            g.revoked_at,
            sig
        ],
    )
}

/// Changes a `share_grants` row and signs it at the next version (compare-and-swap, as
/// [`update_bucket`]); the row after the change, none when there is no such grant.
pub async fn update_share_grant<H: HttpPost>(
    db: &Client<H>,
    master: &MasterKey,
    id: &str,
    change: impl Fn(&mut crate::control::ShareGrant),
) -> Result<Option<crate::control::ShareGrant>, HranaError> {
    match update_share_grant_with(db, master, id, &Tx::new(), change).await? {
        ShareWrite::Written(g) => Ok(Some(g)),
        ShareWrite::NoShare => Ok(None),
        // the empty transaction has no check of its own
        ShareWrite::Refused(why) => Err(HranaError::Protocol(why)),
    }
}

/// What [`update_share_grant_with`] did.
#[derive(Debug)]
pub enum ShareWrite {
    /// Written: the grant row as signed.
    Written(crate::control::ShareGrant),
    /// No such grant: nothing written.
    NoShare,
    /// A check of the transaction did not hold: nothing written. The check's reason.
    Refused(String),
}

/// [`update_share_grant`] in one transaction with `with` (RF5): its statements and checks first,
/// then the row's compare-and-set, so the grant changes only together with them and only while
/// every check holds - never a write decided on a read from before (check-then-act). A row a
/// writer changed meanwhile is read and changed again, up to [`CAS_TRIES`] times; a check of
/// `with` that does not hold is [`ShareWrite::Refused`].
pub async fn update_share_grant_with<H: HttpPost>(
    db: &Client<H>,
    master: &MasterKey,
    id: &str,
    with: &Tx,
    change: impl Fn(&mut crate::control::ShareGrant),
) -> Result<ShareWrite, HranaError> {
    let sql = "update share_grants set perms = ?, cap_bytes = ?, accepted_at = ?, revoked_at = ?, version = ?, sig = ? where id = ? and version = ?";
    let mine = format!("share grant {id}: changed by another writer");
    for _ in 0..CAS_TRIES {
        let rows = db
            .query("select * from share_grants where id = ?", args![id])
            .await?;
        let Some(r) = rows.first() else {
            return Ok(ShareWrite::NoShare);
        };
        let (mut g, version) = (crate::control::rows::row_share_grant(r), r.i64("version"));
        change(&mut g);
        let next = version + 1;
        let sig = master.sign_row(&share_grant_msg(&g, next));
        let values = args![
            g.perms.clone(),
            g.cap_bytes,
            g.accepted_at,
            g.revoked_at,
            next,
            sig,
            id,
            version
        ];
        let mut tx = with.clone();
        tx.cas(Stmt::new(sql, values), mine.clone());
        match db.commit(&tx).await {
            Ok(_) => return Ok(ShareWrite::Written(g)),
            Err(TxError::Refused(why)) if why == mine => continue,
            Err(TxError::Refused(why)) => return Ok(ShareWrite::Refused(why)),
            Err(TxError::Failed(e)) => return Err(e),
        }
    }
    Err(conflict(&format!("share grant {id}")))
}

/// A `buckets` row as read for a compare-and-set (RF5): what it says, its version, who holds it
/// read-only (K1-1) and which of the newer columns its table has.
#[derive(Debug, Clone)]
pub struct BucketRow {
    pub bucket: Bucket,
    pub version: i64,
    pub holds: Holds,
    has_ban: bool,
    has_reason: bool,
    has_holds: bool,
}

impl BucketRow {
    /// The row `r` of `select * from buckets`.
    pub fn of(r: &Row<'_>) -> BucketRow {
        // a database before `buckets.ban_until` (CONTRACT ban v1), `read_only_reason` or
        // `read_only_holds` keeps rows without them as before
        let has = |c: &str| r.cols.iter().any(|x| x == c);
        let bucket = row_bucket(*r);
        let holds = Holds::of_row(
            bucket.read_only,
            bucket.read_only_reason,
            r.opt_str("read_only_holds").as_deref(),
        );
        BucketRow {
            version: r.i64("version"),
            holds,
            has_ban: has("ban_until"),
            has_reason: has("read_only_reason"),
            has_holds: has("read_only_holds"),
            bucket,
        }
    }

    /// The row changed by `change`, signed at the next version, as the update that applies only
    /// while the row is still at the version read (push it with [`Tx::cas`]), and the row it
    /// writes. Its read-only state comes from the holds alone ([`Holds::apply_to`]): a change sets
    /// or lifts its own hold, never `read_only` itself. A change that changes nothing signs the
    /// row as it is again.
    pub fn change(
        &self,
        master: &MasterKey,
        change: impl FnOnce(&mut Bucket, &mut Holds),
    ) -> Result<(Bucket, Stmt), HranaError> {
        let (mut b, mut holds) = (self.bucket.clone(), self.holds.clone());
        change(&mut b, &mut holds);
        holds.apply_to(&mut b);
        if holds.has_unknown() {
            let why = format!(
                "bucket {}: a read-only reason of a newer build: update first",
                b.name
            );
            return Err(HranaError::Protocol(why));
        }
        if b.ban_until.is_some() && !self.has_ban {
            let why = "buckets has no ban_until column yet: `azctl schema apply`";
            return Err(HranaError::Protocol(why.to_string()));
        }
        if b.read_only_reason != crate::control::ReadOnlyWhy::Unpaid && !self.has_reason {
            let why = "buckets has no read_only_reason column yet: `azctl schema apply`";
            return Err(HranaError::Protocol(why.to_string()));
        }
        let next = self.version + 1;
        let sig = master.sign_row(&bucket_msg(&b, next));
        let mut sets = String::from("block_id = ?, quota_bytes = ?, read_only = ?, canary = ?, retention_days = ?, lockdown_until = ?, deleted_at = ?");
        let mut values = args![
            b.block_id,
            b.quota_bytes.to_i64(),
            b.read_only,
            b.canary,
            b.retention_days.to_i64(),
            b.lockdown_until,
            b.deleted_at
        ];
        if self.has_ban {
            sets.push_str(", ban_until = ?");
            values.push(crate::hrana::Value::from(b.ban_until));
        }
        if self.has_reason {
            sets.push_str(", read_only_reason = ?");
            values.push(crate::hrana::Value::from(b.read_only_reason.as_str()));
        }
        if self.has_holds {
            sets.push_str(", read_only_holds = ?");
            values.push(crate::hrana::Value::from(holds.column()));
        }
        values.extend(args![next, sig, b.name.clone(), self.version]);
        let statement = format!(
            "update buckets set {sets}, version = ?, sig = ? where name = ? and version = ?"
        );
        Ok((b, Stmt::new(statement, values)))
    }

    /// The check that the row is still at the version read, for a transaction that depends on
    /// the row without changing it.
    pub fn unchanged(&self) -> Check {
        Check::Exists(
            "select 1 from buckets where name = ? and version = ?".into(),
            args![self.bucket.name.clone(), self.version],
        )
    }
}

/// The bucket `name` as it is now, for a compare-and-set; none when there is no such bucket.
pub async fn read_bucket<H: HttpPost>(
    db: &Client<H>,
    name: &str,
) -> Result<Option<BucketRow>, HranaError> {
    let rows = db
        .query("select * from buckets where name = ?", args![name])
        .await?;
    Ok(rows.first().map(|r| BucketRow::of(&r)))
}

/// Changes a bucket row and signs it at the next version: compare-and-set on the version, so a
/// concurrent writer's change is neither lost nor left with a signature over other values. The
/// change sets or lifts its own read-only hold (K1-1), and the row says what the holds add up to.
/// `false` when there is no such bucket.
pub async fn update_bucket<H: HttpPost>(
    db: &Client<H>,
    master: &MasterKey,
    name: &str,
    change: impl Fn(&mut Bucket, &mut Holds),
) -> Result<bool, HranaError> {
    match update_bucket_with(db, master, name, &Tx::new(), change).await? {
        BucketWrite::Written { .. } => Ok(true),
        BucketWrite::NoBucket => Ok(false),
        // the empty transaction has no check of its own
        BucketWrite::Refused(why) => Err(HranaError::Protocol(why)),
    }
}

/// What [`update_bucket_with`] did.
#[derive(Debug)]
pub enum BucketWrite {
    /// Written: the bucket row as signed, and the rows of the transaction's own statements in
    /// order, the bucket's update last.
    Written {
        bucket: Bucket,
        rows: Vec<crate::hrana::Rows>,
    },
    /// No such bucket: nothing written.
    NoBucket,
    /// A check of the transaction did not hold: nothing written. The check's reason.
    Refused(String),
}

/// [`update_bucket`] in one transaction with `with` (RF5): its statements and checks first, then
/// the row's compare-and-set, so the bucket changes only together with them and only while every
/// check holds - never a write decided on a read from before (check-then-act, K2/K3). A row a
/// writer changed meanwhile is read and changed again, up to [`CAS_TRIES`] times; a check of
/// `with` that does not hold is [`BucketWrite::Refused`].
pub async fn update_bucket_with<H: HttpPost>(
    db: &Client<H>,
    master: &MasterKey,
    name: &str,
    with: &Tx,
    change: impl Fn(&mut Bucket, &mut Holds),
) -> Result<BucketWrite, HranaError> {
    let mine = format!("bucket {name}: changed by another writer");
    for _ in 0..CAS_TRIES {
        let Some(row) = read_bucket(db, name).await? else {
            return Ok(BucketWrite::NoBucket);
        };
        let (bucket, stmt) = row.change(master, &change)?;
        let mut tx = with.clone();
        tx.cas(stmt, mine.clone());
        match db.commit(&tx).await {
            Ok(rows) => return Ok(BucketWrite::Written { bucket, rows }),
            Err(TxError::Refused(why)) if why == mine => continue,
            Err(TxError::Refused(why)) => return Ok(BucketWrite::Refused(why)),
            Err(TxError::Failed(e)) => return Err(e),
        }
    }
    Err(conflict(&format!("bucket {name}")))
}

/// Changes a `nodes` row and signs it at the next version (`max(now, version + 1)`: a row that
/// replaces a deleted one with the same id is still newer), compare-and-swap. `false` when there
/// is no such node.
pub async fn update_node<H: HttpPost>(
    db: &Client<H>,
    master: &MasterKey,
    id: i64,
    now: i64,
    change: impl Fn(&mut Node),
) -> Result<bool, HranaError> {
    for _ in 0..CAS_TRIES {
        let rows = db
            .query("select * from nodes where id = ?", args![id])
            .await?;
        let Some(r) = rows.first() else {
            return Ok(false);
        };
        let (mut n, version) = (row_node(r), r.i64("version"));
        change(&mut n);
        let next = now.max(version + 1);
        let update = node_update(master, &n, id, version, next);
        if db.execute(&update.sql, update.args).await? == 1 {
            return Ok(true);
        }
    }
    Err(conflict(&format!("node {id}")))
}

/// The statement that writes `n` over the `nodes` row `id` at `version`, signed at `next`: it
/// changes the row only while the row is still at `version` (compare-and-swap).
fn node_update(master: &MasterKey, n: &Node, id: i64, version: i64, next: i64) -> Stmt {
    let sql = "update nodes set block_id = ?, slot = ?, name = ?, sign_pubkey = ?, box_pubkey = ?, cluster_addr = ?, public_url = ?, ipv4 = ?, ipv6 = ?, desired_release = ?, site = ?, profile = ?, datacenter = ?, version = ?, sig = ? where id = ? and version = ?";
    let sig = master.sign_row(&node_msg(n, next));
    Stmt::new(
        sql,
        args![
            n.block_id,
            n.slot,
            n.name.clone(),
            n.sign_pubkey.clone(),
            n.box_pubkey.clone(),
            n.cluster_addr.clone(),
            n.public_url.clone(),
            n.ipv4.clone(),
            n.ipv6.clone(),
            n.desired_release.clone(),
            n.site.clone(),
            n.profile.clone(),
            n.datacenter.clone(),
            next,
            sig,
            id,
            version
        ],
    )
}

/// What [`update_node_with`] did.
#[derive(Debug)]
pub enum NodeWrite {
    /// Written: the node row as signed.
    Written(Node),
    /// No such node: nothing written.
    NoNode,
    /// A check of the transaction did not hold: nothing written. The check's reason.
    Refused(String),
}

/// [`update_node`] in one transaction with `with` (RF23): its statements and checks first, then
/// the row's compare-and-swap, so the node changes only together with them and only while every
/// check holds - a conditional clear (the rollout's timeout clears `desired_release` only while
/// the row still names the version it rolled out: a [`Check::Exists`] in `with`), or the lease of
/// a node replace held when the row is written (a check on `leases`). A row a concurrent writer
/// changed meanwhile is read and changed again, up to [`CAS_TRIES`] times; a check of `with` that
/// does not hold is [`NodeWrite::Refused`] and nothing of the transaction is written.
pub async fn update_node_with<H: HttpPost>(
    db: &Client<H>,
    master: &MasterKey,
    id: i64,
    now: i64,
    with: &Tx,
    change: impl Fn(&mut Node),
) -> Result<NodeWrite, HranaError> {
    let mine = format!("node {id}: changed by another writer");
    for _ in 0..CAS_TRIES {
        let rows = db
            .query("select * from nodes where id = ?", args![id])
            .await?;
        let Some(r) = rows.first() else {
            return Ok(NodeWrite::NoNode);
        };
        let (mut n, version) = (row_node(r), r.i64("version"));
        change(&mut n);
        let next = now.max(version + 1);
        let mut tx = with.clone();
        tx.cas(node_update(master, &n, id, version, next), mine.clone());
        match db.commit(&tx).await {
            Ok(_) => return Ok(NodeWrite::Written(n)),
            Err(TxError::Refused(why)) if why == mine => continue,
            Err(TxError::Refused(why)) => return Ok(NodeWrite::Refused(why)),
            Err(TxError::Failed(e)) => return Err(e),
        }
    }
    Err(conflict(&format!("node {id}")))
}

/// Signs a `blocks` row as it stands (blocks never change after `block create`).
pub async fn sign_block<H: HttpPost>(
    db: &Client<H>,
    master: &MasterKey,
    id: i64,
) -> Result<(), HranaError> {
    let rows = db
        .query("select * from blocks where id = ?", args![id])
        .await?;
    if let Some(r) = rows.first() {
        let sig = master.sign_row(&block_msg(&row_block(r)));
        let sql = "update blocks set sig = ? where id = ?";
        db.execute(sql, args![sig, id]).await?;
    }
    Ok(())
}

/// Sets a `node_config` key, signed at the next version (`max(now, version + 1)`).
pub async fn set_config<H: HttpPost>(
    db: &Client<H>,
    master: &MasterKey,
    key: &str,
    value: &str,
    now: i64,
) -> Result<(), HranaError> {
    let rows = db
        .query("select version from node_config where key = ?", args![key])
        .await?;
    let version = rows.first().map(|r| r.i64("version")).unwrap_or(0);
    db.execute_many(&[config_stmt(master, key, value, version, now)])
        .await?;
    Ok(())
}

/// The signed `node_config` row [`set_config`] writes for `key` over a row at `version`: the next
/// version is `now` or `version + 1`, whichever is later (no overflow); several of them go into
/// one transaction when they belong together (a remote backend's endpoint, bucket and keys).
pub fn config_stmt(master: &MasterKey, key: &str, value: &str, version: i64, now: i64) -> Stmt {
    let next = now.max(version.saturating_add(1));
    let sig = master.sign_row(&config_msg(key, value, next));
    Stmt::new(
        "insert or replace into node_config(key, value, version, sig) values(?,?,?,?)",
        args![key, value, next, sig],
    )
}

/// A new `revocations` row, signed.
pub fn revocation_insert(master: &MasterKey, r: &Revocation) -> Stmt {
    let sig = master.sign_row(&revocation_msg(r));
    Stmt::new(
        "insert into revocations(drive, member, not_before, created_at, sig) values(?,?,?,?,?)",
        args![
            r.drive.clone(),
            r.member.clone(),
            r.not_before,
            r.created_at,
            sig
        ],
    )
}

/// Revokes every unrevoked long-lived key `filter` selects (`where revoked_at is null and
/// (filter)`), each with its signed revocation; how many.
pub async fn revoke_keys<H: HttpPost>(
    db: &Client<H>,
    master: &MasterKey,
    filter: &str,
    filter_args: Vec<Value>,
    revoked_at: i64,
) -> Result<usize, HranaError> {
    let select = format!("select id from access_keys where revoked_at is null and ({filter})");
    let rows = db.query(&select, filter_args).await?;
    let sql = "update access_keys set revoked_at = ?, revoked_sig = ? where id = ? and revoked_at is null";
    let mut stmts = Vec::new();
    for r in rows.iter() {
        let id = r.str("id");
        let sig = master.sign_row(&key_revocation_msg(&id, revoked_at));
        stmts.push(Stmt::new(sql, args![revoked_at, sig, id]));
    }
    let n = stmts.len();
    for chunk in stmts.chunks(100) {
        db.execute_many(chunk).await?;
    }
    Ok(n)
}

/// [`revoke_keys`] as part of the transaction `tx` (RF5): the revocation of every unrevoked
/// long-lived key `filter` selects now, each signed, and the check that none is left unrevoked
/// when `tx` commits - a key made after this read would outlive the revocation, so `tx` is
/// refused with `why` and planned again. How many it revokes.
pub async fn revoke_keys_in<H: HttpPost>(
    db: &Client<H>,
    master: &MasterKey,
    filter: &str,
    filter_args: Vec<Value>,
    revoked_at: i64,
    tx: &mut Tx,
    why: &str,
) -> Result<usize, HranaError> {
    let select = format!("select id from access_keys where revoked_at is null and ({filter})");
    let rows = db.query(&select, filter_args.clone()).await?;
    let sql = "update access_keys set revoked_at = ?, revoked_sig = ? where id = ? and revoked_at is null";
    for r in rows.iter() {
        let id = r.str("id");
        let sig = master.sign_row(&key_revocation_msg(&id, revoked_at));
        tx.push(Stmt::new(sql, args![revoked_at, sig, id]));
    }
    tx.check(Check::Absent(select, filter_args), why);
    Ok(rows.len())
}

/// [`lift_link_blocks`] as part of the transaction `tx` (RF5): every unlifted link block `filter`
/// selects now, each re-signed with its `lifted_at`, and the check that none is left unlifted
/// when `tx` commits (one added after this read is refused with `why`). How many it lifts.
pub async fn lift_link_blocks_in<H: HttpPost>(
    db: &Client<H>,
    master: &MasterKey,
    filter: &str,
    filter_args: Vec<Value>,
    lifted_at: i64,
    tx: &mut Tx,
    why: &str,
) -> Result<usize, HranaError> {
    let select = format!("select * from link_blocks where lifted_at is null and ({filter})");
    let rows = db.query(&select, filter_args.clone()).await?;
    let sql = "update link_blocks set lifted_at = ?, sig = ? where id = ? and lifted_at is null";
    for r in rows.iter() {
        let mut l = row_link_block(r);
        l.lifted_at = Some(lifted_at);
        let sig = master.sign_row(&link_block_msg(&l));
        tx.push(Stmt::new(sql, args![lifted_at, sig, l.id]));
    }
    let left = format!("select 1 from link_blocks where lifted_at is null and ({filter})");
    tx.check(Check::Absent(left, filter_args), why);
    Ok(rows.len())
}

/// A new `link_blocks` row, signed (its id is the database's).
pub fn link_block_insert(master: &MasterKey, l: &LinkBlock) -> Stmt {
    let sig = master.sign_row(&link_block_msg(l));
    Stmt::new(
        "insert into link_blocks(bucket, link_id, object_key, reason, report_id, created_at, lifted_at, sig) values(?,?,?,?,?,?,?,?)",
        args![
            l.bucket.clone(),
            l.link_id.clone(),
            l.object_key.clone(),
            l.reason.clone(),
            l.report_id,
            l.created_at,
            l.lifted_at,
            sig
        ],
    )
}

/// Lifts every unlifted link block `filter` selects, each re-signed with its `lifted_at`; how many.
pub async fn lift_link_blocks<H: HttpPost>(
    db: &Client<H>,
    master: &MasterKey,
    filter: &str,
    filter_args: Vec<Value>,
    lifted_at: i64,
) -> Result<usize, HranaError> {
    let select = format!("select * from link_blocks where lifted_at is null and ({filter})");
    let rows = db.query(&select, filter_args).await?;
    let sql = "update link_blocks set lifted_at = ?, sig = ? where id = ? and lifted_at is null";
    let mut n = 0;
    for r in rows.iter() {
        let mut l = row_link_block(r);
        l.lifted_at = Some(lifted_at);
        let sig = master.sign_row(&link_block_msg(&l));
        n += db.execute(sql, args![lifted_at, sig, l.id]).await? as usize;
    }
    Ok(n)
}

/// A new `restore_requests` row, signed.
pub fn restore_insert(
    master: &MasterKey,
    id: &str,
    bucket: &str,
    prefix: &str,
    as_of: i64,
    requested_at: i64,
) -> Stmt {
    let sig = master.sign_row(&restore_msg(id, bucket, prefix, as_of, requested_at));
    Stmt::new(
        "insert into restore_requests(id, bucket, prefix, as_of, requested_at, sig) values(?,?,?,?,?,?)",
        args![id, bucket, prefix, as_of, requested_at, sig],
    )
}

/// How many rows of `restore_requests` one read of [`resign_all`] takes: a page of the seven bounded columns is
/// about 115 KB for requests of the usual size and 0.53 MB at the very most, whatever the table holds.
pub const RESIGN_PAGE_ROWS: usize = 200;

/// What [`resign_all`] signed.
#[derive(Debug, Clone, Default, Serialize, PartialEq, Eq)]
pub struct Resigned {
    pub blocks: usize,
    pub nodes: usize,
    pub buckets: usize,
    pub node_config: usize,
    pub revocations: usize,
    pub revoked_keys: usize,
    pub link_blocks: usize,
    pub restores: usize,
    /// The latch rows of `restore_outcomes` (ARCH31-4R): a token master signs them, so a rotation signs them again.
    pub outcomes: usize,
    /// Share grants (S14) and restore announcements (V3).
    pub shares: usize,
    pub announcements: usize,
    /// Long-lived keys (`access_keys.sig`, AZLINSEC17 F35; signed by `azctl`, not by
    /// [`resign_all`]).
    pub access_keys: usize,
    /// Rows neither signed by a held generation nor adopted: left as they are, refused by the
    /// nodes (AZLINSEC17 F33; not in `total`).
    pub left: usize,
    /// The token server's rows, MAC'd (AZLINSEC17 F25, [`remac_token_rows`]; not in `total`).
    pub token_rows: Remaced,
}

impl Resigned {
    pub fn total(&self) -> usize {
        self.blocks
            + self.nodes
            + self.buckets
            + self.node_config
            + self.revocations
            + self.revoked_keys
            + self.link_blocks
            + self.restores
            + self.outcomes
            + self.shares
            + self.announcements
            + self.access_keys
    }
}

/// Whether signing again takes a row (AZLINSEC17 F33): its signature is one of `held`'s, or it
/// has none and this signing adopts the rows from before the signatures.
pub fn resign_ok(held: &[MasterKey], msg: &[u8], sig: Option<&str>, adopt: bool) -> bool {
    match sig.filter(|s| !s.is_empty()) {
        Some(_) => signed_by_any(held, msg, sig),
        None => adopt,
    }
}

/// Whether `sig` is the signature of `msg` by one of `masters` (the generations that count for
/// the caller: the token server's and `azctl`'s own check of a row, where a node uses
/// [`Trust::check_row`]). No signature never is.
pub fn signed_by_any(masters: &[MasterKey], msg: &[u8], sig: Option<&str>) -> bool {
    let Some(s) = sig.filter(|s| !s.is_empty()) else {
        return false;
    };
    masters
        .iter()
        .any(|m| crate::keys::ed::verify_b64(&m.public_b64(), msg, s).is_ok())
}

/// A `blocks` row signed by one of `masters`: its `box_pubkey` and `endpoint` are the ones a
/// master's holder wrote (RCONTROL17 RC1: nothing is sealed to, nor any client sent to, a block
/// row a Turso writer changed).
pub fn block_signed(masters: &[MasterKey], b: &Block, sig: &RowSig) -> bool {
    signed_by_any(masters, &block_msg(b), sig.sig.as_deref())
}

/// A `nodes` row signed by one of `masters` at its version (RCONTROL17 RC2: no Turso token is
/// sealed to, nor any client sent to, a node row a Turso writer added or changed).
pub fn node_signed(masters: &[MasterKey], n: &Node, sig: &RowSig) -> bool {
    signed_by_any(masters, &node_msg(n, sig.version), sig.sig.as_deref())
}

/// [`node_signed`] with the generations' public keys alone: what checks a row without the
/// masters themselves.
pub fn node_signed_by_pins(pins: &[crate::master::Pin], n: &Node, sig: &RowSig) -> bool {
    let Some(s) = sig.sig.as_deref().filter(|s| !s.is_empty()) else {
        return false;
    };
    let msg = node_msg(n, sig.version);
    pins.iter()
        .any(|p| crate::keys::ed::verify_b64(&p.pubkey, &msg, s).is_ok())
}

/// Signs again, with `master`, every row a node trusts that one of `held` signed (the first
/// generation, an anchor, a rollout, a rotation), and an unsigned one only when `adopt` (the rows
/// from before the signatures, once): a row a Turso writer forged or added unsigned stays as it
/// is, refused by the nodes, and is counted in `left` (AZLINSEC17 F33). The rows as they stand, at
/// their versions (compare-and-swap, so a concurrent change keeps its own signature). Revocations
/// of the last 3 days, revoked keys not expired yet, link blocks unlifted or lifted within 30
/// days, restore requests (every one the poll can still answer, finished ones too: a finished request
/// signed by a generation the token server later stops holding was told `altered` to a customer whose
/// restore had run, X-DELTA-OFFSITE4-4; an unsigned one is adopted only while it waits).
pub async fn resign_all<H: HttpPost>(
    db: &Client<H>,
    held: &[MasterKey],
    master: &MasterKey,
    now: i64,
    adopt: bool,
) -> Result<Resigned, HranaError> {
    let mut out = Resigned::default();
    let mut stmts = Vec::new();
    let take = |msg: &[u8], sig: Option<String>| resign_ok(held, msg, sig.as_deref(), adopt);
    for r in db.query("select * from blocks", vec![]).await?.iter() {
        let (b, old) = (row_block(r), r.opt_str("sig"));
        let msg = block_msg(&b);
        if !take(&msg, old) {
            out.left += 1;
            continue;
        }
        let sig = master.sign_row(&msg);
        stmts.push(Stmt::new(
            "update blocks set sig = ? where id = ?",
            args![sig, b.id],
        ));
        out.blocks += 1;
    }
    for r in db.query("select * from nodes", vec![]).await?.iter() {
        let (n, v, old) = (row_node(r), r.i64("version"), r.opt_str("sig"));
        let msg = node_msg(&n, v);
        if !take(&msg, old) {
            out.left += 1;
            continue;
        }
        let sig = master.sign_row(&msg);
        let sql = "update nodes set sig = ? where id = ? and version = ?";
        stmts.push(Stmt::new(sql, args![sig, n.id, v]));
        out.nodes += 1;
    }
    for r in db.query("select * from buckets", vec![]).await?.iter() {
        let (b, v, old) = (row_bucket(r), r.i64("version"), r.opt_str("sig"));
        let msg = bucket_msg(&b, v);
        if !take(&msg, old) {
            out.left += 1;
            continue;
        }
        let sig = master.sign_row(&msg);
        let sql = "update buckets set sig = ? where name = ? and version = ?";
        stmts.push(Stmt::new(sql, args![sig, b.name, v]));
        out.buckets += 1;
    }
    let config = db
        .query("select key, value, version, sig from node_config", vec![])
        .await?;
    for r in config.iter() {
        let (k, value, v) = (r.str("key"), r.str("value"), r.i64("version"));
        let msg = config_msg(&k, &value, v);
        if !take(&msg, r.opt_str("sig")) {
            out.left += 1;
            continue;
        }
        let sig = master.sign_row(&msg);
        let sql = "update node_config set sig = ? where key = ? and version = ?";
        stmts.push(Stmt::new(sql, args![sig, k, v]));
        out.node_config += 1;
    }
    let sql = "select * from revocations where created_at > ?";
    for r in db.query(sql, args![now - 3 * 86_400]).await?.iter() {
        let msg = revocation_msg(&row_revocation(r));
        if !take(&msg, r.opt_str("sig")) {
            out.left += 1;
            continue;
        }
        let sig = master.sign_row(&msg);
        let update = "update revocations set sig = ? where id = ?";
        stmts.push(Stmt::new(update, args![sig, r.i64("id")]));
        out.revocations += 1;
    }
    let sql = "select id, revoked_at, revoked_sig from access_keys where revoked_at is not null and expires_at > ?";
    for r in db.query(sql, args![now]).await?.iter() {
        let id = r.str("id");
        let msg = key_revocation_msg(&id, r.i64("revoked_at"));
        if !take(&msg, r.opt_str("revoked_sig")) {
            out.left += 1;
            continue;
        }
        let sig = master.sign_row(&msg);
        let update = "update access_keys set revoked_sig = ? where id = ?";
        stmts.push(Stmt::new(update, args![sig, id]));
        out.revoked_keys += 1;
    }
    let sql = "select * from link_blocks where lifted_at is null or lifted_at > ?";
    for r in db.query(sql, args![now - 30 * 86_400]).await?.iter() {
        let l = row_link_block(r);
        let msg = link_block_msg(&l);
        if !take(&msg, r.opt_str("sig")) {
            out.left += 1;
            continue;
        }
        let sig = master.sign_row(&msg);
        stmts.push(Stmt::new(
            "update link_blocks set sig = ? where id = ?",
            args![sig, l.id],
        ));
        out.link_blocks += 1;
    }
    // created by the token server on its first restore; a database without one has none to sign. EVERY row,
    // not the queued ones only (X-DELTA-OFFSITE4-4): the poll re-verifies a request before it answers, so a
    // finished one signed by a generation that is no longer held at the token server reads `refused` to a
    // customer whose restore ran. The table is small (finished rows go after 30 days). A row is signed again
    // only if a held generation signed it as it stands (a node's edit is no row to sign), and an unsigned one
    // is adopted only while it waits: a finished row is the leader's report, and no adoption turns a row a
    // node wrote into a signed one.
    //
    // Read in pages by KEY, the hex of the id ([`crate::restore_status::key_sql`]): the columns the message needs and the
    // word and the signature, each bounded in SQL (X-DELTA-OFFSITE5-5): `select *` of the whole table made one row the control
    // database cannot answer (ten of a megabyte against its answer limit) or the client does not read stop the rotation for good,
    // before a single row was signed. A row that does not read as a request is counted in `left` and passed over, never an
    // abort. The pages went by `rowid` (X-DELTA-OFFSITE7-1), the one key of a row a node token can change with a plain UPDATE: a
    // signed request it renumbered behind the page being read was never read, never signed again and never counted - and read
    // `refused` to its customer once its generation retired. The key is a function of the id, which is signed: the order of the
    // rows of the id shape (a text of 1 to 64 bytes, unique) is total and no write of a node token moves a SIGNED row across a page
    // boundary, so every row the loop can sign that there was when it began is read once (the node token's own rows move; nothing
    // is signed for them). A row of no id shape (a BLOB or NULL id, an id of
    // a megabyte) has no key and no request to sign: it is counted in `left` by one count, never read.
    let key = crate::restore_status::key_sql("r");
    let shaped = crate::restore_status::id_shape_sql("r.id");
    let sql = format!(
        "select {} from restore_requests r where {shaped} and {key} > ? order by {key} limit {RESIGN_PAGE_ROWS}",
        crate::restore_status::leader_columns_sql("r")
    );
    // from the empty key: every key of a row of the shape has bytes, so it is below them all
    let mut from = String::new();
    let mut table = true;
    loop {
        let rows = match db.query(&sql, args![from.as_str()]).await {
            Ok(rows) => rows,
            // no table, no request ever queued: nothing to sign (a rotation re-signs what exists)
            Err(e) if e.kind() == Some(StmtKind::NoSuchTable) => {
                table = false;
                break;
            }
            Err(e) => return Err(e),
        };
        let mut last = None;
        for r in rows.iter() {
            last = crate::restore_status::key_of(&r).ok();
            let Some(request) = crate::restore_status::Request::of_row(&r) else {
                out.left += 1;
                continue;
            };
            let msg = request.msg();
            let waiting =
                crate::restore_status::RestoreStatus::parse(&crate::restore_status::status_of(&r))
                    .is_some_and(crate::restore_status::RestoreStatus::waiting);
            let old = crate::restore_status::sig_of(&r);
            let taken = if waiting {
                take(&msg, old)
            } else {
                resign_ok(held, &msg, old.as_deref(), false)
            };
            if !taken {
                out.left += 1;
                continue;
            }
            let sig = master.sign_row(&msg);
            let update = "update restore_requests set sig = ? where id = ?";
            stmts.push(Stmt::new(update, args![sig, request.id]));
            out.restores += 1;
        }
        if rows.len() < RESIGN_PAGE_ROWS {
            break;
        }
        // the next page starts after the last row of this one: no row is read twice or left out. A key that does not advance
        // ends the loop (a page of rows whose key does not read cannot be paged past)
        match last {
            Some(next) if next > from => from = next,
            _ => break,
        }
    }
    if table {
        let unshaped = db
            .query(
                &format!("select count(*) as n from restore_requests r where not {shaped}"),
                vec![],
            )
            .await?;
        let n = unshaped
            .first()
            .map(|r| r.int("n"))
            .transpose()
            .map_err(|e| {
                HranaError::Protocol(format!(
                    "the count of restore requests of no id shape does not read: {e}"
                ))
            })?
            .unwrap_or(0);
        out.left += usize::try_from(n).unwrap_or(0);
    }
    // the latch rows (ARCH31-4R, ARCH29 9.11.4): every row a held generation signed as it stands is signed again, paged by its key
    // (request id, status) over the join with its request (the digest is the request's): a latch signed by a generation the nodes
    // retire reads as no latch to a leader, and for a group rebuilt from an older snapshot that is the re-run the latch prevents.
    // A row that does not read, whose request is gone or whose signature no held generation made is counted in `left`.
    {
        let sql = format!(
            "select {}, {} from restore_outcomes o join restore_requests r on r.id = o.request_id \
             where o.status in ({}) and (o.request_id, o.status) > (?, ?) order by o.request_id, o.status limit {RESIGN_PAGE_ROWS}",
            crate::restore_latch::outcome_columns_sql("o", "o_"),
            crate::restore_status::leader_columns_sql("r"),
            crate::restore_latch::LATCH_STATUSES
        );
        let (mut last_id, mut last_status) = (String::new(), String::new());
        loop {
            let rows = match db
                .query(&sql, args![last_id.as_str(), last_status.as_str()])
                .await
            {
                Ok(rows) => rows,
                // no table, no latch ever written: nothing to sign
                Err(e) if e.kind() == Some(StmtKind::NoSuchTable) => break,
                Err(e) => return Err(e),
            };
            let mut advanced = false;
            for r in rows.iter() {
                // the key of the row, before anything is read of it: a page whose last key does not read cannot be paged past
                let key = (
                    crate::restore_status::text_of(
                        &r,
                        "o_request_id",
                        1,
                        crate::restore_status::ID_MAX,
                    ),
                    crate::restore_status::text_of(
                        &r,
                        "o_status",
                        1,
                        crate::restore_status::STATUS_MAX,
                    ),
                );
                if let (Some(id), Some(status)) = key {
                    (last_id, last_status) = (id, status);
                    advanced = true;
                }
                let (Some(o), Some(request)) = (
                    crate::restore_latch::Outcome::of_row(&r, "o_"),
                    crate::restore_status::Request::of_row(&r),
                ) else {
                    out.left += 1;
                    continue;
                };
                let msg = crate::restore_latch::outcome_msg(
                    &o,
                    &crate::restore_latch::request_digest(&request),
                );
                if !resign_ok(held, &msg, o.sig.as_deref(), false) {
                    out.left += 1;
                    continue;
                }
                let sig = master.sign_row(&msg);
                let update = "update restore_outcomes set sig = ? where request_id = ? and status = ? and sig is ?";
                stmts.push(Stmt::new(
                    update,
                    args![sig, o.request_id, o.status.as_str(), o.sig],
                ));
                out.outcomes += 1;
            }
            if rows.len() < RESIGN_PAGE_ROWS || !advanced {
                break;
            }
        }
    }
    // shares (S14): a grant a node takes only signed; made by the token server on its first share
    match db.query("select * from share_grants", vec![]).await {
        Ok(rows) => {
            for r in rows.iter() {
                let g = crate::control::rows::row_share_grant(r);
                let v = r.i64("version");
                let msg = share_grant_msg(&g, v);
                if !take(&msg, r.opt_str("sig")) {
                    out.left += 1;
                    continue;
                }
                let sig = master.sign_row(&msg);
                let update = "update share_grants set sig = ? where id = ? and version = ?";
                stmts.push(Stmt::new(update, args![sig, g.id, v]));
                out.shares += 1;
            }
        }
        // no table, no share ever made: nothing to sign
        Err(e) if e.kind() == Some(StmtKind::NoSuchTable) => {}
        Err(e) => return Err(e),
    }
    // restore announcements (V3): the token server answers only signed ones
    match db
        .query("select * from restore_announcements", vec![])
        .await
    {
        Ok(rows) => {
            for r in rows.iter() {
                let (a, old) = crate::announce::Announcement::of_row(&r);
                let msg = a.msg();
                if !take(&msg, old) {
                    out.left += 1;
                    continue;
                }
                let sig = master.sign_row(&msg);
                let update =
                    "update restore_announcements set sig = ? where bucket = ? and epoch = ?";
                stmts.push(Stmt::new(update, args![sig, a.bucket, a.epoch]));
                out.announcements += 1;
            }
        }
        // no table, no restore ever announced: nothing to sign
        Err(e) if e.kind() == Some(StmtKind::NoSuchTable) => {}
        Err(e) => return Err(e),
    }
    for chunk in stmts.chunks(100) {
        db.execute_many(chunk).await?;
    }
    Ok(out)
}

// ---- the token server's own rows (REVIEW-2026-10.md F25) ----------------------------------------
//
// The token server trusts `drive_tokens` (which token opens which drive), `drives.recovery_pubkey`
// and `recovery_keys` (which keys may lock a drive down, D51). Nodes never read them, so they carry
// an HMAC under a key derived from the token master instead of a signature: `mac = "g<N>:<hex>"`.
// Only the masters' holders (the token server, `azctl`) compute it; a row a Turso writer added or
// changed does not verify, and the token server refuses it.

/// A `drive_tokens` row as its MAC covers it (`revoked_reason` and `used_hashes` order aside, every
/// field that decides who gets credentials).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FamilyRow {
    pub family: String,
    pub drive: String,
    pub member: String,
    pub current_hash: String,
    pub generation: i64,
    pub used_hashes: String,
    pub created_at: i64,
    pub last_used_at: Option<i64>,
    pub revoked_at: Option<i64>,
    /// Whether the current token was presented since the rotation that made it. Until it is,
    /// the token rotated from last may ask for a refresh again: its answer was lost.
    pub current_used: bool,
}

/// What a `drive_tokens` row's MAC covers.
pub fn family_msg(f: &FamilyRow) -> Vec<u8> {
    let msg = Msg::new("drive_tokens")
        .text(&f.family)
        .text(&f.drive)
        .text(&f.member)
        .text(&f.current_hash)
        .int(f.generation)
        .text(&f.used_hashes)
        .int(f.created_at)
        .opt_int(f.last_used_at)
        .opt_int(f.revoked_at);
    // An unused current token is part of the MAC, so a writer cannot open the lost-answer grace;
    // a used one adds nothing, so the rows from before the flag keep their MACs.
    if f.current_used {
        msg.bytes()
    } else {
        msg.text("current_unused").bytes()
    }
}

/// A `drive_tokens` row whose MAC a held master verified: what a rotation or a first use may
/// change, and only while the row is still what was seen.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VerifiedFamily(FamilyRow);

impl VerifiedFamily {
    /// `row` when `mac` is its MAC under one of `masters`.
    #[must_use]
    pub fn check(masters: &[MasterKey], row: FamilyRow, mac: Option<&str>) -> Option<Self> {
        mac_ok(masters, &family_msg(&row), mac).then_some(VerifiedFamily(row))
    }

    /// The row as it was verified.
    #[must_use]
    pub fn row(&self) -> &FamilyRow {
        &self.0
    }
}

/// What a drive's `recovery_mac` covers: the drive and its recovery key (none: none registered).
pub fn recovery_msg(drive: &str, recovery_pubkey: Option<&str>) -> Vec<u8> {
    Msg::new("drives.recovery_pubkey")
        .text(drive)
        .opt_text(recovery_pubkey)
        .bytes()
}

/// What a `recovery_keys` row's MAC covers (D51, several keys per drive): the key's id, its drive,
/// the key and its label - a writer can neither move a key to another drive nor relabel one.
pub fn recovery_key_msg(id: &str, drive: &str, pubkey: &str, label: &str) -> Vec<u8> {
    Msg::new("recovery_keys")
        .text(id)
        .text(drive)
        .text(pubkey)
        .text(label)
        .bytes()
}

/// What a drive's `ban_mac` covers (CONTRACT ban v1): the drive, the reason it shows, the end of
/// its grace. A writer can neither ban a drive (its bucket would be marked deleted at the end) nor
/// change a ban's text or end.
pub fn ban_msg(drive: &str, reason: &str, until: i64) -> Vec<u8> {
    Msg::new("drives.ban")
        .text(drive)
        .text(reason)
        .int(until)
        .bytes()
}

/// What a `drive_claims` row's MAC covers (a paid drive's pick-ups, each its own token family):
/// the drive and the hash of its claim ticket. A writer cannot plant a ticket for a drive.
pub fn claim_msg(drive: &str, ticket_hash: &str) -> Vec<u8> {
    Msg::new("drive_claims")
        .text(drive)
        .text(ticket_hash)
        .bytes()
}

/// The key a master MACs the token server's rows with (never the master itself).
fn mac_key(master: &MasterKey) -> [u8; 32] {
    blake3::derive_key("azlin token row mac v1", master.key.expose())
}

/// The key a drive token's tag is made with: the master's own, apart from the rows' MAC key.
fn token_tag_key(master: &MasterKey) -> [u8; 32] {
    blake3::derive_key("azlin drive token tag v1", master.key.expose())
}

/// The tag a drive token carries after its nonce (`dt_<family>.<generation>.<nonce><tag>`): the
/// first 16 bytes of HMAC-SHA256 under `master` over the family, the generation and the nonce.
/// With it a token is known as one this server made even when its family's row does not know it
/// yet: the control database restored from an export older than the token.
#[must_use]
pub fn token_tag(master: &MasterKey, family: &str, generation: i64, nonce: &[u8]) -> [u8; 16] {
    let msg = Msg::new("drive_token")
        .text(family)
        .int(generation)
        .text(&crate::hex(nonce))
        .bytes();
    let mac = crate::hmac_sha256(&token_tag_key(master), &msg);
    let mut tag = [0u8; 16];
    tag.copy_from_slice(&mac[..16]);
    tag
}

/// Whether `tag` is [`token_tag`] under one of `masters`.
#[must_use]
pub fn token_tag_ok(
    masters: &[MasterKey],
    family: &str,
    generation: i64,
    nonce: &[u8],
    tag: &[u8],
) -> bool {
    masters
        .iter()
        .any(|m| crate::ct_eq(&token_tag(m, family, generation, nonce), tag))
}

/// The MAC of a token-server row under `master`'s generation: `g<N>:<hex HMAC-SHA256>`.
pub fn row_mac(master: &MasterKey, msg: &[u8]) -> String {
    let mac = crate::hmac_sha256(&mac_key(master), msg);
    format!("g{}:{}", master.gen, hex::encode(mac))
}

/// Whether `mac` is the MAC of `msg` under the master of its generation among `masters`.
pub fn mac_ok(masters: &[MasterKey], msg: &[u8], mac: Option<&str>) -> bool {
    let Some((gen, given)) = mac.and_then(|m| m.strip_prefix('g')?.split_once(':')) else {
        return false;
    };
    let (Ok(gen), Some(given)) = (gen.parse::<u32>(), crate::hex_decode(given)) else {
        return false;
    };
    let Some(master) = masters.iter().find(|m| m.gen == gen) else {
        return false;
    };
    crate::ct_eq(&crate::hmac_sha256(&mac_key(master), msg), &given)
}

/// The `drive_tokens` row `r` as its MAC covers it.
pub fn row_family(r: &Row<'_>) -> FamilyRow {
    FamilyRow {
        family: r.str("family"),
        drive: r.str("drive"),
        member: r.str("member"),
        current_hash: r.str("current_hash"),
        generation: r.i64("generation"),
        used_hashes: r.str("used_hashes"),
        created_at: r.i64("created_at"),
        last_used_at: r.opt_i64("last_used_at"),
        revoked_at: r.opt_i64("revoked_at"),
        // a row from before the flag counts as used: no grace for it
        current_used: r.opt_i64("current_used").is_none_or(|v| v != 0),
    }
}

/// The insert of a new token family, MAC'd by `master`.
pub fn family_insert(master: &MasterKey, f: &FamilyRow) -> Stmt {
    let mac = row_mac(master, &family_msg(f));
    Stmt::new(
        "insert into drive_tokens(family, drive, member, current_hash, generation, used_hashes, created_at, last_used_at, revoked_at, mac, current_used) values(?,?,?,?,?,?,?,?,?,?,?)",
        args![
            f.family.as_str(),
            f.drive.as_str(),
            f.member.as_str(),
            f.current_hash.as_str(),
            f.generation,
            f.used_hashes.as_str(),
            f.created_at,
            f.last_used_at,
            f.revoked_at,
            mac,
            i64::from(f.current_used)
        ],
    )
}

/// A family's token rotated: `new` (the same family, member and drive) replaces `seen`, MAC'd by
/// `master`. A compare-and-swap: it applies to nothing when the family rotated, was revoked or
/// handed to another member since it was seen (zero rows: the caller answers "try again"), so two
/// refreshes of one token never both get a token.
pub fn family_rotate(master: &MasterKey, seen: &VerifiedFamily, new: &FamilyRow) -> Stmt {
    let mac = row_mac(master, &family_msg(new));
    let seen = seen.row();
    Stmt::new(
        "update drive_tokens set current_hash = ?, generation = ?, used_hashes = ?, last_used_at = ?, mac = ?, current_used = ? where family = ? and drive = ? and member = ? and current_hash = ? and generation = ? and revoked_at is null",
        args![
            new.current_hash.as_str(),
            new.generation,
            new.used_hashes.as_str(),
            new.last_used_at,
            mac,
            i64::from(new.current_used),
            seen.family.as_str(),
            seen.drive.as_str(),
            seen.member.as_str(),
            seen.current_hash.as_str(),
            seen.generation
        ],
    )
}

/// The first use of the family's current token, MAC'd by `master`: from then on the token
/// rotated from last is a reuse. Applies only to the row as it was seen.
pub fn family_mark_used(master: &MasterKey, seen: &VerifiedFamily) -> Stmt {
    let used = FamilyRow {
        current_used: true,
        ..seen.row().clone()
    };
    let mac = row_mac(master, &family_msg(&used));
    Stmt::new(
        "update drive_tokens set current_used = 1, mac = ? where family = ? and current_hash = ? and generation = ? and current_used = 0 and revoked_at is null",
        args![
            mac,
            used.family.as_str(),
            used.current_hash.as_str(),
            used.generation
        ],
    )
}

/// A family handed to `member` (a recovery lockdown's pending device becoming the owner), MAC'd by
/// `master`. Applies to nothing when the family rotated or was revoked meanwhile.
pub fn family_hand_over(master: &MasterKey, f: &FamilyRow, member: &str) -> Stmt {
    let to = FamilyRow {
        member: member.to_string(),
        ..f.clone()
    };
    let mac = row_mac(master, &family_msg(&to));
    Stmt::new(
        "update drive_tokens set member = ?, mac = ? where family = ? and member = ? and current_hash = ? and revoked_at is null",
        args![
            member,
            mac,
            f.family.as_str(),
            f.member.as_str(),
            f.current_hash.as_str()
        ],
    )
}

/// Revokes the families `filter` selects that are not revoked yet (`filter_args` its arguments).
/// [`mac_revoked_families`] after it MACs them as revoked.
pub fn family_revoke(filter: &str, filter_args: Vec<Value>, revoked_at: i64, reason: &str) -> Stmt {
    let sql = format!(
        "update drive_tokens set revoked_at = ?, revoked_reason = ? where revoked_at is null and ({filter})"
    );
    let mut all = args![revoked_at, reason];
    all.extend(filter_args);
    Stmt::new(sql, all)
}

/// MACs the families `filter` selects that were revoked at `revoked_at`, as revoked: then a
/// writer who clears `revoked_at` breaks the MAC. A revoked row grants nothing whatever else it
/// says, so every such row gets one (a row a writer planted too).
pub async fn mac_revoked_families<H: HttpPost>(
    db: &Client<H>,
    master: &MasterKey,
    filter: &str,
    filter_args: Vec<Value>,
    revoked_at: i64,
) -> Result<usize, HranaError> {
    let sql = format!("select * from drive_tokens where revoked_at = ? and ({filter})");
    let mut all = args![revoked_at];
    all.extend(filter_args);
    let mut stmts = Vec::new();
    for r in db.query(&sql, all).await?.iter() {
        let f = row_family(&r);
        let mac = row_mac(master, &family_msg(&f));
        let update = "update drive_tokens set mac = ? where family = ? and revoked_at = ?";
        stmts.push(Stmt::new(update, args![mac, f.family, revoked_at]));
    }
    for chunk in stmts.chunks(100) {
        db.execute_many(chunk).await?;
    }
    Ok(stmts.len())
}

/// What [`remac_token_rows`] did.
#[derive(Debug, Clone, Default, Serialize, PartialEq, Eq)]
pub struct Remaced {
    /// Unrevoked token families whose MAC verified, MAC'd again by the newest master.
    pub families: usize,
    /// Recovery keys whose MAC verified, MAC'd again.
    pub recovery_keys: usize,
    /// Drive bans whose MAC verified, MAC'd again (CONTRACT ban v1).
    pub bans: usize,
    /// Claim tickets of paid drives whose MAC verified, MAC'd again.
    pub claims: usize,
    /// Rows without a MAC that got their first one (`adopt`: the rows from before the MACs).
    pub adopted: usize,
    /// Drive rows (WO-1) whose MAC verified, MAC'd again by the newest master.
    pub drives: usize,
    /// Drive rows left as they were: a MAC no held master verifies, or none and nothing adopted.
    /// They are in `left` too; while there is one the rollout does not require drive MACs
    /// ([`DRIVE_MAC_REQUIRED_KEY`]).
    pub drives_left: usize,
    /// The `drives` table has the entitlement's columns and every row of it carries a MAC a held
    /// master verifies (after this run's adoptions): the rollout may now require MACs
    /// ([`DRIVE_MAC_REQUIRED_KEY`]).
    pub drives_ready: bool,
    /// Rows left as they were: a MAC no held master verifies, or none and nothing adopted. The
    /// token server refuses them.
    pub left: usize,
}

/// MACs the token server's rows again with `master` (a rotation, an anchor, a rollout): every
/// unrevoked family and every recovery key whose MAC one of `held` verifies; a row without a MAC
/// only when `adopt` (the rows from before the MACs). Compare-and-swap on the MAC read, so a
/// concurrent rotation keeps its own.
pub async fn remac_token_rows<H: HttpPost>(
    db: &Client<H>,
    held: &[MasterKey],
    master: &MasterKey,
    adopt: bool,
) -> Result<Remaced, HranaError> {
    let mut out = Remaced::default();
    let mut stmts = Vec::new();
    let sql = "select * from drive_tokens where revoked_at is null";
    for r in db.query(sql, vec![]).await?.iter() {
        let (f, old) = (row_family(&r), r.opt_str("mac"));
        let msg = family_msg(&f);
        let mac = row_mac(master, &msg);
        if mac_ok(held, &msg, old.as_deref()) {
            let sql = "update drive_tokens set mac = ? where family = ? and mac = ?";
            stmts.push(Stmt::new(sql, args![mac, f.family, old]));
            out.families += 1;
        } else if old.is_none() && adopt {
            let sql = "update drive_tokens set mac = ? where family = ? and mac is null and current_hash = ? and generation = ?";
            let row = args![mac, f.family, f.current_hash, f.generation];
            stmts.push(Stmt::new(sql, row));
            out.adopted += 1;
        } else {
            out.left += 1;
        }
    }
    let sql =
        "select id, recovery_pubkey, recovery_mac from drives where recovery_pubkey is not null";
    for r in db.query(sql, vec![]).await?.iter() {
        let (id, key) = (r.str("id"), r.str("recovery_pubkey"));
        let old = r.opt_str("recovery_mac");
        let msg = recovery_msg(&id, Some(key.as_str()));
        let mac = row_mac(master, &msg);
        if mac_ok(held, &msg, old.as_deref()) {
            let sql = "update drives set recovery_mac = ? where id = ? and recovery_mac = ?";
            stmts.push(Stmt::new(sql, args![mac, id, old]));
            out.recovery_keys += 1;
        } else if old.is_none() && adopt {
            let sql = "update drives set recovery_mac = ? where id = ? and recovery_mac is null and recovery_pubkey = ?";
            stmts.push(Stmt::new(sql, args![mac, id, key]));
            out.adopted += 1;
        } else {
            out.left += 1;
        }
    }
    // the drives' bans (CONTRACT ban v1): born with a MAC; a database before the columns has none
    let sql = "select id, ban_reason, ban_until, ban_mac from drives where ban_until is not null";
    let bans = match db.query(sql, vec![]).await {
        Ok(rows) => rows,
        // no ban column, no ban ever written: nothing to MAC
        Err(e) if e.kind() == Some(StmtKind::NoSuchColumn) => Default::default(),
        Err(e) => return Err(e),
    };
    for r in bans.iter() {
        let (id, reason, until) = (r.str("id"), r.str("ban_reason"), r.i64("ban_until"));
        let msg = ban_msg(&id, &reason, until);
        let old = r.opt_str("ban_mac");
        if mac_ok(held, &msg, old.as_deref()) {
            let sql = "update drives set ban_mac = ? where id = ? and ban_mac = ?";
            stmts.push(Stmt::new(sql, args![row_mac(master, &msg), id, old]));
            out.bans += 1;
        } else {
            out.left += 1;
        }
    }
    // the paid drives' claim tickets (CASHBAN17): born with a MAC; a database before the table
    // has none
    let sql = "select drive, ticket_hash, mac from drive_claims";
    let tickets = match db.query(sql, vec![]).await {
        Ok(rows) => rows,
        // no table, no ticket ever made: nothing to MAC
        Err(e) if e.kind() == Some(StmtKind::NoSuchTable) => Default::default(),
        Err(e) => return Err(e),
    };
    for r in tickets.iter() {
        let (drive, hash) = (r.str("drive"), r.str("ticket_hash"));
        let msg = claim_msg(&drive, &hash);
        let old = r.opt_str("mac");
        if mac_ok(held, &msg, old.as_deref()) {
            let sql = "update drive_claims set mac = ? where drive = ? and mac = ?";
            stmts.push(Stmt::new(sql, args![row_mac(master, &msg), drive, old]));
            out.claims += 1;
        } else {
            out.left += 1;
        }
    }
    // the drives' further recovery keys (D51): born with a MAC, so none is adopted; a database
    // before the table has none
    let sql = "select id, drive, pubkey, label, mac from recovery_keys";
    let keys = match db.query(sql, vec![]).await {
        Ok(rows) => rows,
        // no table, no further key ever added: nothing to MAC
        Err(e) if e.kind() == Some(StmtKind::NoSuchTable) => Default::default(),
        Err(e) => return Err(e),
    };
    for r in keys.iter() {
        let (id, drive) = (r.str("id"), r.str("drive"));
        let msg = recovery_key_msg(&id, &drive, &r.str("pubkey"), &r.str("label"));
        let old = r.opt_str("mac");
        if mac_ok(held, &msg, old.as_deref()) {
            let sql = "update recovery_keys set mac = ? where id = ? and mac = ?";
            stmts.push(Stmt::new(sql, args![row_mac(master, &msg), id, old]));
            out.recovery_keys += 1;
        } else {
            out.left += 1;
        }
    }
    // the drives' entitlement (WO-1): MAC'd again with the rows above, or adopted once; a database
    // before the columns has none to MAC
    let mut drives_have_columns = true;
    match db.query("select * from drives", vec![]).await {
        Ok(rows) => {
            for r in rows.iter() {
                let Ok(row) = DriveRow::of(&r) else {
                    out.left += 1;
                    out.drives_left += 1;
                    continue;
                };
                match row.trust(held) {
                    DriveTrust::Signed => {
                        let msg = drive_msg(&row.fields, row.version);
                        let sql =
                            "update drives set mac = ? where id = ? and version = ? and mac = ?";
                        stmts.push(Stmt::new(
                            sql,
                            args![
                                row_mac(master, &msg),
                                row.fields.id.as_str(),
                                row.version,
                                row.mac.as_deref()
                            ],
                        ));
                        out.drives += 1;
                    }
                    DriveTrust::Unsigned if adopt => {
                        let f = &row.fields;
                        let mac = row_mac(master, &drive_msg(f, 1));
                        let sql = "update drives set version = 1, mac = ? where id = ? and version = 0 and mac is null and tier = ? and quota_bytes = ? and status = ? and period_until is ?";
                        stmts.push(Stmt::new(
                            sql,
                            args![
                                mac,
                                f.id.as_str(),
                                f.tier.as_str(),
                                f.quota_bytes,
                                f.status.as_str(),
                                f.period_until.map(|t| t.get())
                            ],
                        ));
                        out.adopted += 1;
                    }
                    DriveTrust::Unsigned | DriveTrust::Forged => {
                        out.left += 1;
                        out.drives_left += 1;
                    }
                }
            }
        }
        // no entitlement column, no row to require a MAC of (and none to require yet)
        Err(e) if e.kind() == Some(StmtKind::NoSuchColumn) => drives_have_columns = false,
        Err(e) => return Err(e),
    }
    for chunk in stmts.chunks(100) {
        db.execute_many(chunk).await?;
    }
    out.drives_ready = drives_have_columns && out.drives_left == 0;
    Ok(out)
}

// ---- the drives' entitlement (WO-1, REVIEW-CONTROL RC5) -----------------------------------------
//
// The token server decides from a drive's tier, quota, status and paid-until day: whether the unpaid
// hold goes on its bucket, what a refresh answers with, how a lockdown's end leaves the hold, how much
// of the capacity is sold. Those were unsigned columns, and whoever could write the control database
// set a far `period_until` (or `status = 'active'`) and a lapsed drive was never held: free storage.
// The row carries a MAC now (`mac`, under a key derived from the token master like the families')
// over its identity and those four fields and its `version`; a writer changes it through
// [`DriveRow::step`] (compare-and-set on the version), a reader checks it ([`DriveRow::trust`]).
// Rows from before the columns have no MAC: they are accepted until the re-signing run MACs them
// ([`remac_token_rows`]) and sets [`DRIVE_MAC_REQUIRED_KEY`].

/// node_config's key naming that every drive row must carry a MAC (`1`): set by the re-signing run
/// once it MAC'd the rows from before. Absent: the rows from before still count. A row of it that no
/// held master signed is read as set (a writer's, the strictest reading).
pub const DRIVE_MAC_REQUIRED_KEY: &str = "drive_mac_required";

/// The fields of a `drives` row its MAC covers: who it is (the id and the bucket it names) and what
/// the token server decides with.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DriveFields {
    pub id: String,
    pub bucket: String,
    pub tier: String,
    pub quota_bytes: crate::units::ByteSize,
    /// `pool | active | read_only | archived | restore_pending | closed | cancelled | retired`.
    pub status: String,
    /// Paid until (a day start, D37, which the token server stamps); none while there is none.
    pub period_until: Option<crate::units::UnixSecs<crate::units::WorkerClock>>,
}

/// What a drive row's MAC covers: its table, [`DriveFields`] and the version it is at. A writer can
/// neither move a lapsed drive's period out nor make it active, nor change its tier or quota, nor
/// point it at another bucket.
pub fn drive_msg(d: &DriveFields, version: i64) -> Vec<u8> {
    Msg::new("drives.entitlement")
        .text(&d.id)
        .text(&d.bucket)
        .text(&d.tier)
        .int(i64::try_from(d.quota_bytes.get()).unwrap_or(i64::MAX))
        .text(&d.status)
        .opt_int(d.period_until.map(|t| t.get()))
        .int(version)
        .bytes()
}

/// What a drive row's MAC says of it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DriveTrust {
    /// A held master MAC'd exactly these fields at this version.
    Signed,
    /// No MAC and never one: a row from before the columns (version 0). Counts only while the rollout
    /// has not required MACs.
    Unsigned,
    /// A MAC no held master makes of these fields, or no MAC at a version that had one: the row was
    /// written by someone who could not MAC it (or by a build that did not).
    Forged,
}

impl DriveTrust {
    /// Whether a row of this trust may be read as it says: signed, or unsigned while MACs are not
    /// required.
    #[must_use]
    pub fn allows(self, required: bool) -> bool {
        match self {
            DriveTrust::Signed => true,
            DriveTrust::Unsigned => !required,
            DriveTrust::Forged => false,
        }
    }
}

/// A `drives` row as read for a compare-and-set: what its MAC covers, its version and the MAC.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DriveRow {
    pub fields: DriveFields,
    pub version: i64,
    pub mac: Option<String>,
}

impl DriveRow {
    /// The row `r` of `select * from drives`; a column that does not read is an error, never a
    /// default - except the ones a row may lack: `period_until` (none yet) and, in a database before
    /// the columns of WO-1, `version` and `mac` (version 0, no MAC: [`DriveTrust::Unsigned`]).
    pub fn of(r: &Row<'_>) -> Result<DriveRow, crate::hrana::ColumnError> {
        let present = |name: &str| r.column(name).is_ok();
        let quota = r.int("quota_bytes")?;
        Ok(DriveRow {
            fields: DriveFields {
                id: r.text("id")?,
                bucket: r.text("bucket")?,
                tier: r.text("tier")?,
                quota_bytes: crate::units::ByteSize::from_i64(quota).ok_or_else(|| {
                    crate::hrana::ColumnError::Type {
                        col: "quota_bytes".into(),
                        want: "a size",
                        found: "a negative number",
                    }
                })?,
                status: r.text("status")?,
                period_until: if present("period_until") {
                    r.opt_int("period_until")?.map(crate::units::UnixSecs::new)
                } else {
                    None
                },
            },
            version: if present("version") {
                r.opt_int("version")?.unwrap_or(0)
            } else {
                0
            },
            mac: if present("mac") {
                r.opt_text("mac")?
            } else {
                None
            },
        })
    }

    /// What the MAC says of the row under `masters` (the generations that count).
    #[must_use]
    pub fn trust(&self, masters: &[MasterKey]) -> DriveTrust {
        match self.mac.as_deref() {
            None if self.version == 0 => DriveTrust::Unsigned,
            None => DriveTrust::Forged,
            Some(_) => {
                let msg = drive_msg(&self.fields, self.version);
                if mac_ok(masters, &msg, self.mac.as_deref()) {
                    DriveTrust::Signed
                } else {
                    DriveTrust::Forged
                }
            }
        }
    }

    /// The row changed by `change`, MAC'd at the next version, as the update that applies only while
    /// the row is still at the version read (push it with [`Tx::cas`]), and the fields it writes. The
    /// id and the bucket are the row's own whatever `change` does.
    pub fn step(
        &self,
        master: &MasterKey,
        change: impl FnOnce(&mut DriveFields),
    ) -> (DriveFields, Stmt) {
        let mut after = self.fields.clone();
        change(&mut after);
        after.id.clone_from(&self.fields.id);
        after.bucket.clone_from(&self.fields.bucket);
        let next = self.version + 1;
        let mac = row_mac(master, &drive_msg(&after, next));
        let stmt = Stmt::new(
            "update drives set tier = ?, quota_bytes = ?, status = ?, period_until = ?, version = ?, mac = ? where id = ? and version = ?",
            args![
                after.tier.as_str(),
                after.quota_bytes,
                after.status.as_str(),
                after.period_until.map(|t| t.get()),
                next,
                mac,
                self.fields.id.as_str(),
                self.version
            ],
        );
        (after, stmt)
    }

    /// The check that the row is still at the version read, for a transaction that depends on the
    /// row without changing it.
    #[must_use]
    pub fn unchanged(&self) -> Check {
        Check::Exists(
            "select 1 from drives where id = ? and version = ?".into(),
            args![self.fields.id.as_str(), self.version],
        )
    }
}

/// A new drive row, MAC'd at version 1.
pub fn drive_insert(
    master: &MasterKey,
    d: &DriveFields,
    block_id: i64,
    created_at: crate::units::UnixSecs<crate::units::WorkerClock>,
) -> Stmt {
    let mac = row_mac(master, &drive_msg(d, 1));
    Stmt::new(
        "insert into drives(id, bucket, block_id, tier, quota_bytes, status, period_until, created_at, version, mac) values(?,?,?,?,?,?,?,?,1,?)",
        args![
            d.id.as_str(),
            d.bucket.as_str(),
            block_id,
            d.tier.as_str(),
            d.quota_bytes,
            d.status.as_str(),
            d.period_until.map(|t| t.get()),
            created_at.get(),
            mac
        ],
    )
}

/// Whom a reader or writer of a `drives` row believes, and how strictly (WO-1): the generations whose MACs count, and the
/// requirement the caller holds OUTSIDE the control database - the token server's Worker var `DRIVE_MAC_REQUIRED` or the
/// `drive_mac_required` of its `token.json` (`azlin_token::Config::drive_mac_required`). The knob's row
/// ([`DRIVE_MAC_REQUIRED_KEY`]) can raise the requirement and never lowers what `required` says: a requirement that lives
/// in the database it guards is no requirement, because whoever can write that database deletes the row and a lapsed
/// drive is believed again with no MAC at all (X-DELTA-SCHEMA-MONEY2-1). Off until S9 (D-ARCH29-1): a caller that sets
/// none reads the knob's row alone, as before.
#[derive(Debug, Clone, Copy)]
pub struct DriveMacs<'a> {
    /// The generations that count: for the rows' MACs and for the knob's signature.
    pub held: &'a [MasterKey],
    /// MACs are required of every drive row, whatever the knob's row says or does not say.
    pub required: bool,
}

impl<'a> DriveMacs<'a> {
    /// `held` and the requirement the caller holds itself.
    #[must_use]
    pub fn new(held: &'a [MasterKey], required: bool) -> Self {
        Self { held, required }
    }

    /// `held` and no requirement of the caller's own: the knob's row decides alone. AzCtl reads so - the operator's tool
    /// holds nothing outside the database; the token server's flag is the one that does, and the signing run that sets
    /// the knob says to set it.
    #[must_use]
    pub fn knob_only(held: &'a [MasterKey]) -> Self {
        Self::new(held, false)
    }
}

/// Whether MACs are required: the caller's own requirement ([`DriveMacs::required`]) first - no row lowers it - else the
/// knob [`DRIVE_MAC_REQUIRED_KEY`] as its row (`value`, `version`, `sig`; none when there is no row) says: never set is
/// not required; set and signed by a held master is as it says; a row nobody signed is read as required.
#[must_use]
pub fn drive_mac_required_from(
    macs: DriveMacs<'_>,
    row: Option<(String, i64, Option<String>)>,
) -> bool {
    if macs.required {
        return true;
    }
    let Some((value, version, sig)) = row else {
        return false;
    };
    let msg = config_msg(DRIVE_MAC_REQUIRED_KEY, &value, version);
    if signed_by_any(macs.held, &msg, sig.as_deref()) {
        value == "1"
    } else {
        true
    }
}

/// [`drive_mac_required_from`] for the database's own row; the row is not read at all when the caller's own requirement is
/// set: nothing it holds lowers it.
pub async fn drive_mac_required<H: HttpPost>(
    db: &Client<H>,
    macs: DriveMacs<'_>,
) -> Result<bool, HranaError> {
    if macs.required {
        return Ok(true);
    }
    let rows = db
        .query(
            "select value, version, sig from node_config where key = ?",
            args![DRIVE_MAC_REQUIRED_KEY],
        )
        .await?;
    Ok(drive_mac_required_from(
        macs,
        rows.first()
            .map(|r| (r.str("value"), r.i64("version"), r.opt_str("sig"))),
    ))
}

/// A drive row as read, and whether MACs are required (read in the same statement).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DriveRead {
    pub row: DriveRow,
    pub required: bool,
}

impl DriveRead {
    /// Whether the row may be read as it says ([`DriveTrust::allows`]).
    #[must_use]
    pub fn trusted(&self, masters: &[MasterKey]) -> bool {
        self.row.trust(masters).allows(self.required)
    }
}

/// What [`read_drive`] found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DriveReading {
    /// No such drive.
    Absent,
    /// The row, and whether MACs are required.
    Read(DriveRead),
    /// The row is there and a column of it does not read: a size below zero, a period or a version that is no number - what
    /// someone who can write the table leaves who could not MAC the row either (its columns carry no CHECK). It is neither
    /// "no such drive" nor a read that did not run: nothing of the row may be believed, so every caller takes the arm of a
    /// row whose MAC does not verify ([`DriveTrust::Forged`]): a lapsed drive's bucket takes the unpaid hold, the row is
    /// left as it is and never written (X-DELTA-MONEY11-1).
    Unreadable(crate::hrana::ColumnError),
}

/// The drive `id` with the rollout's knob, in one read. A retired drive (the pool's retirement) is read like any other:
/// whether it is gone is the verified status's to say, never the unsigned `deleted_at`'s (X-DELTA-SCHEMA-MONEY2-2). `macs`
/// says which generations count for the knob's signature and whether the caller requires MACs whatever the knob says
/// (X-DELTA-SCHEMA-MONEY2-1). A row that does not read is its own answer ([`DriveReading::Unreadable`]), not an error of the
/// database: the error is for a read that did not run.
pub async fn read_drive<H: HttpPost>(
    db: &Client<H>,
    macs: DriveMacs<'_>,
    id: &str,
) -> Result<DriveReading, HranaError> {
    let sql = "select d.*, (select value from node_config where key = ?1) as req_value, (select version from node_config where key = ?1) as req_version, (select sig from node_config where key = ?1) as req_sig from drives d where d.id = ?2";
    let rows = db.query(sql, args![DRIVE_MAC_REQUIRED_KEY, id]).await?;
    let Some(r) = rows.first() else {
        return Ok(DriveReading::Absent);
    };
    let row = match DriveRow::of(&r) {
        Ok(row) => row,
        Err(unreadable) => return Ok(DriveReading::Unreadable(unreadable)),
    };
    let knob = r
        .opt_str("req_value")
        .map(|v| (v, r.i64("req_version"), r.opt_str("req_sig")));
    Ok(DriveReading::Read(DriveRead {
        row,
        required: drive_mac_required_from(macs, knob),
    }))
}

/// What [`update_drive_in`] did.
#[derive(Debug)]
pub enum DriveWrite {
    /// Written: the fields as MAC'd, the version they are at, and the rows of the transaction's own
    /// statements in order (the drive's update among them, after `before`'s).
    Written {
        after: DriveFields,
        version: i64,
        /// The MAC the row carries now.
        mac: String,
        rows: Vec<crate::hrana::Rows>,
    },
    /// The change declined the row as it stands (its guard did not hold): nothing written.
    NotApplicable,
    /// No such drive (or it is deleted): nothing written.
    NoDrive,
    /// A check of `before` or `after` did not hold: nothing written. The check's reason.
    Refused(String),
    /// The row's MAC is not one the caller may act on (forged, or missing where MACs are required), or the row does not read
    /// at all ([`DriveReading::Unreadable`]: [`DriveTrust::Forged`]): nothing written. Say so, and do not MAC what a writer
    /// left.
    Unverified(DriveTrust),
}

/// Changes a drive row and MACs it at the next version, in one transaction with `before` (its
/// statements and checks ahead of the drive's) and `after` (behind it: a statement there reads the
/// drive's `changes()`): compare-and-set on the version, so a concurrent writer's change is neither
/// lost nor left with a MAC over other values. `change` is given the row as read and returns whether
/// to write (false: its guard did not hold, [`DriveWrite::NotApplicable`]); a row changed meanwhile is
/// read and judged again, up to [`CAS_TRIES`] times; a check that does not hold is
/// [`DriveWrite::Refused`]. A row whose MAC does not verify is never written ([`DriveWrite::Unverified`]).
pub async fn update_drive_in<H: HttpPost>(
    db: &Client<H>,
    master: &MasterKey,
    macs: DriveMacs<'_>,
    id: &str,
    before: &Tx,
    after: &Tx,
    change: impl Fn(&mut DriveFields) -> bool,
) -> Result<DriveWrite, HranaError> {
    let mine = format!("drive {id}: changed by another writer");
    for _ in 0..CAS_TRIES {
        let read = match read_drive(db, macs, id).await? {
            DriveReading::Absent => return Ok(DriveWrite::NoDrive),
            DriveReading::Read(read) => read,
            // a row no reader can parse is a row nobody vouches for: never written - a MAC over what a writer left would
            // make it genuine - and the arm of one whose MAC does not verify (X-DELTA-MONEY11-1)
            DriveReading::Unreadable(_) => return Ok(DriveWrite::Unverified(DriveTrust::Forged)),
        };
        let trust = read.row.trust(macs.held);
        if !trust.allows(read.required) {
            return Ok(DriveWrite::Unverified(trust));
        }
        // a retired drive is gone: its MAC'd status says so, the unsigned `deleted_at` is no witness
        if read.row.fields.status == "retired" {
            return Ok(DriveWrite::NoDrive);
        }
        let mut wanted = true;
        let (fields, stmt) = read.row.step(master, |f| wanted = change(f));
        if !wanted {
            return Ok(DriveWrite::NotApplicable);
        }
        let mut tx = before.clone();
        tx.cas(stmt, mine.clone());
        tx.merge(after.clone());
        match db.commit(&tx).await {
            Ok(rows) => {
                let version = read.row.version + 1;
                return Ok(DriveWrite::Written {
                    mac: row_mac(master, &drive_msg(&fields, version)),
                    after: fields,
                    version,
                    rows,
                });
            }
            Err(TxError::Refused(why)) if why == mine => continue,
            Err(TxError::Refused(why)) => return Ok(DriveWrite::Refused(why)),
            Err(TxError::Failed(e)) => return Err(e),
        }
    }
    Err(conflict(&format!("drive {id}")))
}

/// [`update_drive_in`] with nothing around the drive's update.
pub async fn update_drive<H: HttpPost>(
    db: &Client<H>,
    master: &MasterKey,
    macs: DriveMacs<'_>,
    id: &str,
    change: impl Fn(&mut DriveFields) -> bool,
) -> Result<DriveWrite, HranaError> {
    update_drive_in(db, master, macs, id, &Tx::new(), &Tx::new(), change).await
}

/// [`update_drive_in`] with only a `before`.
pub async fn update_drive_with<H: HttpPost>(
    db: &Client<H>,
    master: &MasterKey,
    macs: DriveMacs<'_>,
    id: &str,
    with: &Tx,
    change: impl Fn(&mut DriveFields) -> bool,
) -> Result<DriveWrite, HranaError> {
    update_drive_in(db, master, macs, id, with, &Tx::new(), change).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::control::AccessKey;
    use crate::master::{evaluate, GenerationRow, MasterKey, Pin, DEFAULT_OVERLAP_SECS};

    const T0: i64 = 1_791_255_600;

    /// X-DELTA-NODE5-1: a `restore_requests` row verifies while its five signed columns and its
    /// signature are what the token server wrote, and only then. The report columns the leader
    /// writes (status, done_at, objects, error) are not covered, so editing them keeps the row
    /// signed - which is why the poll shows them only for a row that still verifies and why the
    /// leader decides what ran from its own replica. One derivation reads the five columns of a
    /// row for the leader, the rotation and the token server.
    #[test]
    fn x_delta_node5_1_a_restore_row_verifies_over_its_five_columns_and_nothing_else() {
        use crate::hrana::{Row, Stmt, Value};
        let master = MasterKey::new(0, [7; 32]);
        let other = MasterKey::new(1, [8; 32]);
        let cols: Vec<String> = [
            "id",
            "bucket",
            "prefix",
            "as_of",
            "requested_at",
            "status",
            "done_at",
            "objects",
            "error",
            "sig",
        ]
        .map(String::from)
        .to_vec();
        let queued: Stmt = restore_insert(&master, "r_1", "d-x", "docs/", 100, 200);
        // the rows as the select lists of the readers make them: the text columns are the hex of their bytes
        let t = crate::restore_matrix::selected_text;
        let sig = match queued.args.last() {
            Some(Value::Text(sig)) => t(sig),
            other => panic!("the signature: {other:?}"),
        };
        let row_of = |edit: &dyn Fn(&mut Vec<Value>)| {
            let mut values = vec![
                t("r_1"),
                t("d-x"),
                t("docs/"),
                Value::Integer(100),
                Value::Integer(200),
                t("queued"),
                Value::Null,
                Value::Null,
                Value::Null,
                sig.clone(),
            ];
            edit(&mut values);
            values
        };
        let verifies = |masters: &[MasterKey], values: &[Value]| {
            restore_signed(
                masters,
                &Row {
                    cols: &cols,
                    values,
                },
            )
        };
        // the one derivation of the message from a row is the signed message
        let whole = row_of(&|_| {});
        assert_eq!(
            restore_row_msg(&Row {
                cols: &cols,
                values: &whole
            }),
            Some(restore_msg("r_1", "d-x", "docs/", 100, 200)),
            "the five columns, as the server signed them"
        );
        let held = [master.clone()];
        assert!(
            verifies(&held, &row_of(&|_| {})),
            "the row as the server wrote it"
        );
        // a generation the server holds beside the one that signed: still signed
        assert!(verifies(&[other.clone(), master.clone()], &row_of(&|_| {})));
        // not signed under another generation only
        assert!(!verifies(&[other], &row_of(&|_| {})));
        // the report columns are a node's to write and no signature covers them
        for (col, value) in [
            (5, t("done")),
            (6, Value::Integer(250)),
            (7, Value::Integer(9)),
            (8, t("boom")),
        ] {
            assert!(
                verifies(&held, &row_of(&|v| v[col] = value.clone())),
                "an edit of column {col} keeps the row signed"
            );
        }
        // every signed column, and the signature, breaks it
        for (col, value) in [
            (0, t("r_2")),
            (1, t("d-y")),
            (2, t("other/")),
            (3, Value::Integer(101)),
            (4, Value::Integer(201)),
            (9, t("AAAA")),
            (9, Value::Null),
        ] {
            assert!(
                !verifies(&held, &row_of(&|v| v[col] = value.clone())),
                "an edit of column {col} to {value:?} must not verify"
            );
        }
        // a number stored as text in an integer column reads as no number: not the signed one
        assert!(!verifies(
            &held,
            &row_of(&|v| v[3] = Value::Text("one hundred".into()))
        ));
    }

    /// DURABLE27 round 2: a node's memory of signed rows in two copies (a state home it left and
    /// the newer one) merges without dropping either copy's revocations, revoked keys or link
    /// blocks; each row keeps its highest version; the newer copy's block key stays and the older
    /// one's is retired.
    #[test]
    fn a_merge_keeps_every_revocation_and_the_highest_version() {
        let rev = |drive: &str| Revocation {
            drive: drive.into(),
            member: None,
            not_before: T0,
            created_at: T0,
        };
        let mut newer = Sticky::default();
        newer.revocations.push(rev("d-new"));
        newer.revoked_keys.insert("AZK_NEW".into(), (T0, T0 + 10));
        newer.versions.insert("nodes:1".into(), 7);
        newer.versions.insert("buckets:b".into(), 2);
        newer.block_keys.insert(1, "key-2".into());
        let mut older = Sticky::default();
        older.revocations.push(rev("d-old"));
        older.revocations.push(rev("d-new"));
        older
            .revoked_keys
            .insert("AZK_OLD".into(), (T0 - 5, T0 + 20));
        older
            .revoked_keys
            .insert("AZK_NEW".into(), (T0 - 1, T0 + 30));
        older.versions.insert("nodes:1".into(), 5);
        older.versions.insert("buckets:b".into(), 9);
        older.block_keys.insert(1, "key-1".into());
        older.block_keys.insert(2, "key-9".into());
        newer.merge_older(&older);
        assert_eq!(newer.revocations.len(), 2, "{:?}", newer.revocations);
        assert!(
            newer.revoked_keys.contains_key("AZK_OLD"),
            "the older copy's revoked key was dropped"
        );
        assert_eq!(newer.revoked_keys["AZK_NEW"], (T0 - 1, T0 + 30));
        assert_eq!(newer.versions["nodes:1"], 7);
        assert_eq!(
            newer.versions["buckets:b"], 9,
            "a lower version would be a replay"
        );
        assert_eq!(newer.block_keys[&1], "key-2");
        assert_eq!(newer.retired_block_keys.get("key-1"), Some(&1));
        assert_eq!(newer.block_keys[&2], "key-9");
        // merging again changes nothing
        let once = newer.clone();
        newer.merge_older(&older);
        assert_eq!(newer, once);
    }
    const OV: i64 = DEFAULT_OVERLAP_SECS.to_i64();

    fn master(gen: u32, fill: u8) -> MasterKey {
        MasterKey::new(gen, [fill; 32])
    }

    /// Trust anchored at generation 0 of `m0`.
    fn trust(m0: &MasterKey) -> Trust {
        let anchor = Pin::parse_anchor(&m0.anchor()).unwrap();
        evaluate(&[anchor], &[], &[GenerationRow::root(m0, T0 - 3600)])
    }

    fn node(id: i64) -> Node {
        Node {
            id,
            block_id: 1,
            slot: id as u32 - 1,
            name: format!("n{id}"),
            sign_pubkey: format!("sign{id}"),
            box_pubkey: format!("box{id}"),
            cluster_addr: format!("10.0.0.{id}:7000"),
            public_url: format!("http://10.0.0.{id}:9000"),
            desired_release: None,
            created_at: T0 - 86_400,
            ipv4: None,
            ipv6: None,
            site: None,
            profile: None,
            datacenter: None,
        }
    }

    fn block() -> Block {
        Block {
            id: 1,
            name: "b1".into(),
            endpoint: "http://127.0.0.1:9000".into(),
            box_pubkey: "boxkey".into(),
            k: 2,
            m: 1,
            created_at: T0 - 86_400,
            backend: "local".into(),
        }
    }

    fn bucket(name: &str) -> Bucket {
        Bucket {
            name: name.into(),
            block_id: 1,
            quota_bytes: crate::units::ByteSize::new(100),
            read_only: false,
            canary: false,
            created_at: T0 - 86_400,
            deleted_at: None,
            retention_days: crate::units::Days::new(14),
            lockdown_until: None,
            ban_until: None,
            read_only_reason: crate::control::ReadOnlyWhy::Unpaid,
        }
    }

    #[test]
    fn a_ban_is_signed_into_its_bucket_row_and_an_unbanned_row_signs_as_before() {
        let b = bucket("d-x");
        // the message from before the field: nodes from before it verify an unbanned row as ever
        let before = Msg::new("buckets")
            .text(&b.name)
            .int(b.block_id)
            .int(b.quota_bytes.to_i64())
            .int(b.read_only as i64)
            .int(b.canary as i64)
            .int(b.retention_days.to_i64())
            .opt_int(b.lockdown_until)
            .int(b.created_at)
            .opt_int(b.deleted_at)
            .int(7)
            .bytes();
        assert_eq!(bucket_msg(&b, 7), before);
        let banned = |until: i64| Bucket {
            ban_until: Some(until),
            ..bucket("d-x")
        };
        // why it is read-only: unpaid (the only reason before) signs as before, another reason
        // is signed, so a Turso writer cannot turn a lockdown's freeze into "unpaid"
        let frozen = |why: crate::control::ReadOnlyWhy| Bucket {
            read_only: true,
            read_only_reason: why,
            ..bucket("d-x")
        };
        let unpaid = frozen(crate::control::ReadOnlyWhy::Unpaid);
        assert_eq!(
            bucket_msg(&unpaid, 7),
            bucket_msg(
                &Bucket {
                    read_only: true,
                    ..bucket("d-x")
                },
                7
            )
        );
        assert_ne!(
            bucket_msg(&frozen(crate::control::ReadOnlyWhy::LockdownPending), 7),
            bucket_msg(&unpaid, 7),
            "the reason is signed"
        );
        assert_ne!(
            bucket_msg(&banned(T0 + 3600), 7),
            before,
            "the ban is signed"
        );
        assert_ne!(
            bucket_msg(&banned(T0 + 3600), 7),
            bucket_msg(&banned(T0 + 7200), 7),
            "and its end"
        );
    }

    fn revocation(drive: &str, not_before: i64) -> Revocation {
        Revocation {
            drive: drive.into(),
            member: None,
            not_before,
            created_at: not_before,
        }
    }

    fn link_block(id: i64, key: &str) -> LinkBlock {
        LinkBlock {
            id,
            bucket: "d-x".into(),
            link_id: None,
            object_key: Some(key.into()),
            reason: "csam".into(),
            report_id: None,
            created_at: T0 - 60,
            lifted_at: None,
        }
    }

    fn sig(m: &MasterKey, msg: Vec<u8>, version: i64) -> RowSig {
        RowSig {
            sig: Some(m.sign_row(&msg)),
            version,
        }
    }

    fn all(_: &str) -> bool {
        false
    }

    fn policy(now: i64) -> Policy<'static> {
        Policy {
            now,
            overlap: OV,
            unsigned_bucket: &all,
        }
    }

    #[test]
    fn a_signed_row_verifies_only_unchanged_and_only_under_a_live_trusted_generation() {
        let (m0, evil) = (master(0, 1), master(0, 66));
        let t = trust(&m0);
        let n = node(1);
        let msg = node_msg(&n, 7);
        let good = m0.sign_row(&msg);
        assert_eq!(t.check_row(&msg, Some(&good), T0, OV), Ok(()));
        assert!(t.check_row(&msg, None, T0, OV).is_err(), "unsigned");
        let forged = evil.sign_row(&msg);
        let own_key = t.check_row(&msg, Some(&forged), T0, OV);
        assert!(own_key.is_err(), "a key of its own");
        let moved = Node {
            cluster_addr: "203.0.113.9:7000".into(),
            ..n.clone()
        };
        let changed = t.check_row(&node_msg(&moved, 7), Some(&good), T0, OV);
        assert!(changed.is_err(), "a field changed under the signature");
        let bumped = t.check_row(&node_msg(&n, 8), Some(&good), T0, OV);
        assert!(bumped.is_err(), "another version");
        // a bucket and a node with alike fields never sign the same bytes
        assert_ne!(bucket_msg(&bucket("n1"), 7), node_msg(&n, 7));
        assert_ne!(config_msg("a", "b", 0), config_msg("ab", "", 0));
        let legacy = evaluate(&[], &[], &[]);
        let any = legacy.check_row(&msg, None, T0, OV);
        assert_eq!(any, Ok(()), "legacy takes every row");
        // generation 0 retired after generation 1's activation and the overlap
        let m1 = master(1, 2);
        let rows = vec![
            GenerationRow::root(&m0, T0 - 3600),
            GenerationRow::vouched(&m0, &m1, T0),
        ];
        let anchor = Pin::parse_anchor(&m0.anchor()).unwrap();
        let rotated = evaluate(&[anchor], &[], &rows);
        let in_overlap = rotated.check_row(&msg, Some(&good), T0 + OV - 1, OV);
        assert_eq!(in_overlap, Ok(()));
        let retired = rotated.check_row(&msg, Some(&good), T0 + OV, OV);
        assert!(retired.is_err(), "generation 0 retired");
        let new = m1.sign_row(&msg);
        assert_eq!(rotated.check_row(&msg, Some(&new), T0 + OV, OV), Ok(()));
    }

    #[test]
    fn a_node_keeps_the_signed_rows_that_grant_and_refuses_the_rest() {
        let (m0, evil) = (master(0, 1), master(0, 66));
        let t = trust(&m0);
        let mut snap = ControlSnapshot {
            fetched_at: T0,
            block: Some(block()),
            nodes: vec![node(1), node(2), node(3)],
            buckets: vec![bucket("d-good"), bucket("d-bare"), bucket("d-evil")],
            ..Default::default()
        };
        snap.node_config.insert("rollout_halt".into(), "1".into());
        let (remote, evil_url) = ("remote_s3:1:endpoint", "https://evil");
        snap.node_config.insert(remote.into(), evil_url.into());
        let s = &mut snap.sigs;
        s.insert(block_key(1), sig(&m0, block_msg(&block()), 0));
        s.insert(node_key(1), sig(&m0, node_msg(&node(1), 5), 5));
        s.insert(node_key(3), sig(&evil, node_msg(&node(3), 5), 5));
        let good = sig(&m0, bucket_msg(&bucket("d-good"), 2), 2);
        s.insert(bucket_key("d-good"), good);
        let evil_bucket = sig(&evil, bucket_msg(&bucket("d-evil"), 2), 2);
        s.insert(bucket_key("d-evil"), evil_bucket);
        let halt = config_msg("rollout_halt", "1", 9);
        s.insert(config_key("rollout_halt"), sig(&m0, halt, 9));
        let v = verify_snapshot(snap, &t, &Sticky::default(), &policy(T0));
        assert_eq!(v.snap.block, Some(block()));
        let ids: Vec<i64> = v.snap.nodes.iter().map(|n| n.id).collect();
        assert_eq!(ids, vec![1], "node 2 is unsigned, node 3 forged");
        let names: Vec<&str> = v.snap.buckets.iter().map(|b| b.name.as_str()).collect();
        assert_eq!(names, vec!["d-good"]);
        let halted = v.snap.node_config.get("rollout_halt").map(String::as_str);
        assert_eq!(halted, Some("1"));
        let target = v.snap.node_config.contains_key("remote_s3:1:endpoint");
        assert!(!target, "an unsigned target");
        assert_eq!(v.refused.len(), 5, "{:?}", v.refused);
        // a forged block row: no block at all
        let mut snap = ControlSnapshot {
            block: Some(Block { k: 1, ..block() }),
            ..Default::default()
        };
        let signed_block = sig(&m0, block_msg(&block()), 0);
        snap.sigs.insert(block_key(1), signed_block);
        let v = verify_snapshot(snap, &t, &Sticky::default(), &policy(T0));
        assert_eq!(v.snap.block, None, "k changed under the signature");
    }

    #[test]
    fn a_cluster_s_other_block_counts_only_with_its_signed_row() {
        // REVIEW27 R03: the row names the public half the block's key must match
        let (m0, evil) = (master(0, 1), master(0, 66));
        let t = trust(&m0);
        let other = |id: i64, box_pubkey: &str| crate::control::ClusterBlock {
            block: Block {
                id,
                name: format!("b{id}"),
                box_pubkey: box_pubkey.into(),
                ..block()
            },
            key_sealed: Some("sealed".into()),
        };
        let mut snap = ControlSnapshot {
            block: Some(block()),
            cluster_blocks: vec![other(2, "two"), other(3, "three"), other(4, "swapped")],
            ..Default::default()
        };
        snap.sigs
            .insert(block_key(1), sig(&m0, block_msg(&block()), 0));
        let signed =
            |c: &crate::control::ClusterBlock, by: &MasterKey| sig(by, block_msg(&c.block), 0);
        snap.sigs
            .insert(block_key(2), signed(&other(2, "two"), &m0));
        snap.sigs
            .insert(block_key(3), signed(&other(3, "three"), &evil));
        snap.sigs
            .insert(block_key(4), signed(&other(4, "four"), &m0));
        let v = verify_snapshot(snap, &t, &Sticky::default(), &policy(T0));
        let ids: Vec<i64> = v.snap.cluster_blocks.iter().map(|c| c.block.id).collect();
        assert_eq!(
            ids,
            vec![2],
            "3 is forged, 4's key swapped under the signature"
        );
        assert!(v.snap.in_cluster(2) && !v.snap.in_cluster(3));
    }

    #[test]
    fn a_certificate_row_counts_only_signed_and_never_older_than_the_newest_taken() {
        // RCONTROL17 RC25, the reader: a writer puts back an older certificate whose key leaked
        let m0 = master(0, 1);
        let t = trust(&m0);
        let snap_with = |version: i64, signed: bool, domain_signed: bool| {
            let mut snap = ControlSnapshot {
                tls_cert: Some(crate::control::TlsCert {
                    block_id: 1,
                    cert_pem: format!("chain{version}"),
                    key_sealed: "sealed".into(),
                    not_after: T0 + 86_400,
                }),
                tls_domain_certs: vec![crate::control::TlsDomainCert {
                    block_id: 1,
                    domain: "failover.example".into(),
                    cert_pem: format!("chain{version}"),
                    key_sealed: "sealed".into(),
                    not_after: T0 + 86_400,
                }],
                ..Default::default()
            };
            let msg = tls_cert_msg(
                1,
                &format!("chain{version}"),
                "sealed",
                T0 + 86_400,
                version,
            );
            let s = RowSig {
                sig: signed.then(|| m0.sign_row(&msg)),
                version,
            };
            snap.sigs.insert(tls_cert_key(1), s);
            let dmsg = tls_domain_cert_msg(
                1,
                "failover.example",
                &format!("chain{version}"),
                "sealed",
                T0 + 86_400,
                version,
            );
            let d = RowSig {
                sig: domain_signed.then(|| m0.sign_row(&dmsg)),
                version,
            };
            snap.sigs
                .insert(tls_domain_cert_key(1, "failover.example"), d);
            snap
        };
        let v = verify_snapshot(
            snap_with(5, true, true),
            &t,
            &Sticky::default(),
            &policy(T0),
        );
        assert!(v.snap.tls_cert.is_some() && v.snap.tls_domain_certs.len() == 1);
        let unsigned = verify_snapshot(
            snap_with(5, false, false),
            &t,
            &Sticky::default(),
            &policy(T0),
        );
        assert!(unsigned.snap.tls_cert.is_none(), "unsigned");
        assert!(
            unsigned.snap.tls_domain_certs.is_empty(),
            "unsigned domain row"
        );
        // version 5 taken, then version 3 put back: refused
        let older = verify_snapshot(snap_with(3, true, true), &t, &v.sticky, &policy(T0));
        assert!(older.snap.tls_cert.is_none() && older.snap.tls_domain_certs.is_empty());
        // the domain is under the domain row's signature
        assert_ne!(
            tls_domain_cert_msg(1, "a.example", "c", "k", 1, 1),
            tls_domain_cert_msg(1, "b.example", "c", "k", 1, 1)
        );
    }

    #[test]
    fn a_node_s_datacenter_is_signed_when_set_and_an_old_row_signs_as_before() {
        let n = node(1);
        let placed = Node {
            datacenter: Some("DC-A-14".into()),
            ..n.clone()
        };
        assert_ne!(
            node_msg(&n, 3),
            node_msg(&placed, 3),
            "the datacenter is under the signature"
        );
        let other = Node {
            datacenter: Some("DC-A-15".into()),
            ..n.clone()
        };
        assert_ne!(node_msg(&placed, 3), node_msg(&other, 3));
        // a row without one signs the bytes it always did (nodes from before verify it)
        let before = Msg::new("nodes")
            .int(n.id)
            .int(n.block_id)
            .int(n.slot as i64)
            .text(&n.name)
            .text(&n.sign_pubkey)
            .text(&n.box_pubkey)
            .text(&n.cluster_addr)
            .text(&n.public_url)
            .opt_text(n.ipv4.as_deref())
            .opt_text(n.ipv6.as_deref())
            .opt_text(n.desired_release.as_deref())
            .opt_text(n.site.as_deref())
            .opt_text(n.profile.as_deref())
            .int(n.created_at)
            .int(3)
            .bytes();
        assert_eq!(node_msg(&n, 3), before);
    }

    #[test]
    fn a_bucket_moving_in_is_kept_only_with_a_signed_knob_naming_this_block() {
        let m0 = master(0, 1);
        let t = trust(&m0);
        // block 1 is the destination; the rows are block 3's buckets
        let row = |name: &str| Bucket {
            block_id: 3,
            ..bucket(name)
        };
        let mut snap = ControlSnapshot {
            fetched_at: T0,
            block: Some(block()),
            buckets: vec![row("d-in"), row("d-elsewhere"), row("d-unsigned")],
            moving_in: vec!["d-in".into(), "d-elsewhere".into(), "d-unsigned".into()],
            ..Default::default()
        };
        // the destination is the block the node verified: an unsigned block row is none at all
        snap.sigs
            .insert(block_key(1), sig(&m0, block_msg(&block()), 0));
        let knobs = [
            ("d-in", crate::control::bucket_move_value(3, T0, 1), true),
            (
                "d-elsewhere",
                crate::control::bucket_move_value(3, T0, 2),
                true,
            ),
            (
                "d-unsigned",
                crate::control::bucket_move_value(3, T0, 1),
                false,
            ),
        ];
        for (name, value, signed) in knobs {
            let key = format!("bucket_move:{name}");
            snap.node_config.insert(key.clone(), value.clone());
            if signed {
                let s = sig(&m0, config_msg(&key, &value, 1), 1);
                snap.sigs.insert(config_key(&key), s);
            }
            let b = sig(&m0, bucket_msg(&row(name), 1), 1);
            snap.sigs.insert(bucket_key(name), b);
        }
        let v = verify_snapshot(snap, &t, &Sticky::default(), &policy(T0));
        let names: Vec<&str> = v.snap.buckets.iter().map(|b| b.name.as_str()).collect();
        assert_eq!(
            names,
            vec!["d-in"],
            "a move to another block, or an unsigned knob: no row"
        );
        assert_eq!(v.snap.moving_in, vec!["d-in".to_string()]);
    }

    /// A share grants writes into another drive's bucket (S14): a node keeps a signed grant only,
    /// and a revoked one stays revoked when a writer puts back the row from before.
    #[test]
    fn a_share_grant_counts_signed_and_its_revocation_cannot_be_undone() {
        let m0 = master(0, 1);
        let t = trust(&m0);
        let grant = crate::control::ShareGrant {
            id: "s1".into(),
            bucket: "d-x".into(),
            prefix: "shared/".into(),
            owner_drive: "d_x".into(),
            grantee_drive: "d_y".into(),
            perms: "rw".into(),
            cap_bytes: crate::units::ByteSize::gib(1),
            created_at: T0 - 60,
            accepted_at: Some(T0 - 30),
            revoked_at: None,
        };
        let snap_of = |g: &crate::control::ShareGrant, version: i64, signed: bool| {
            let mut snap = ControlSnapshot {
                share_grants: vec![g.clone()],
                ..Default::default()
            };
            if signed {
                let msg = share_grant_msg(g, version);
                snap.sigs
                    .insert(share_grant_key(&g.id), sig(&m0, msg, version));
            }
            snap
        };
        let v = verify_snapshot(
            snap_of(&grant, 2, true),
            &t,
            &Sticky::default(),
            &policy(T0),
        );
        assert_eq!(v.snap.share_grants.len(), 1);
        assert!(v.snap.share_grant("s1").is_some_and(|g| g.writable()));
        let planted = verify_snapshot(
            snap_of(&grant, 2, false),
            &t,
            &Sticky::default(),
            &policy(T0),
        );
        assert!(planted.snap.share_grants.is_empty(), "unsigned: no share");
        let bigger = crate::control::ShareGrant {
            cap_bytes: crate::units::ByteSize::tib(1),
            ..grant.clone()
        };
        let mut changed = snap_of(&grant, 2, true);
        changed.share_grants = vec![bigger];
        let changed = verify_snapshot(changed, &t, &Sticky::default(), &policy(T0));
        assert!(
            changed.snap.share_grants.is_empty(),
            "a cap changed under the signature"
        );
        let revoked = crate::control::ShareGrant {
            revoked_at: Some(T0),
            ..grant.clone()
        };
        let r = verify_snapshot(snap_of(&revoked, 3, true), &t, &v.sticky, &policy(T0));
        assert!(r.snap.share_grant("s1").is_some_and(|g| !g.live()));
        let replay = verify_snapshot(snap_of(&grant, 2, true), &t, &r.sticky, &policy(T0));
        assert!(
            replay.snap.share_grants.is_empty(),
            "the row from before the revocation"
        );
        assert_eq!(
            crate::control::share_of_member(Some("share:s1")),
            Some("s1")
        );
        assert_eq!(crate::control::share_of_member(Some("share:")), None);
        assert_eq!(crate::control::share_of_member(Some("m_phone")), None);
    }

    #[test]
    fn an_older_signed_version_of_a_row_is_a_replay() {
        let m0 = master(0, 1);
        let t = trust(&m0);
        let snap_at = |version: i64, read_only: bool| {
            let b = Bucket {
                read_only,
                ..bucket("d-x")
            };
            let mut snap = ControlSnapshot {
                buckets: vec![b.clone()],
                ..Default::default()
            };
            let msg = bucket_msg(&b, version);
            snap.sigs.insert(bucket_key("d-x"), sig(&m0, msg, version));
            snap
        };
        let v = verify_snapshot(snap_at(3, true), &t, &Sticky::default(), &policy(T0));
        assert_eq!(v.snap.buckets.len(), 1);
        assert_eq!(v.sticky.versions.get(&bucket_key("d-x")), Some(&3));
        // the signed row from before the lockdown, put back
        let replay = verify_snapshot(snap_at(2, false), &t, &v.sticky, &policy(T0));
        assert!(replay.snap.buckets.is_empty(), "version 2 after version 3");
        assert_eq!(replay.refused.len(), 1);
        let next = verify_snapshot(snap_at(4, false), &t, &v.sticky, &policy(T0));
        assert_eq!(next.snap.buckets.len(), 1, "a newer version");
    }

    /// TESTREVIEW27 (K12): a `node_config` value (a remote backend's endpoint, a bucket move's
    /// knob) and a `nodes` row are versioned like a bucket row: the value signed at an older
    /// version, put back after a newer one was taken, is refused and listed.
    #[test]
    fn an_older_signed_node_config_or_node_row_is_a_replay() {
        let m0 = master(0, 1);
        let t = trust(&m0);
        let config_at = |version: i64, value: &str| {
            let mut snap = ControlSnapshot::default();
            snap.node_config
                .insert("remote_s3:9:endpoint".into(), value.into());
            let msg = config_msg("remote_s3:9:endpoint", value, version);
            snap.sigs
                .insert(config_key("remote_s3:9:endpoint"), sig(&m0, msg, version));
            snap
        };
        let v = verify_snapshot(
            config_at(2, "https://new"),
            &t,
            &Sticky::default(),
            &policy(T0),
        );
        assert_eq!(
            v.snap
                .node_config
                .get("remote_s3:9:endpoint")
                .map(String::as_str),
            Some("https://new")
        );
        let replay = verify_snapshot(config_at(1, "https://old"), &t, &v.sticky, &policy(T0));
        assert_eq!(
            replay
                .snap
                .node_config
                .get("remote_s3:9:endpoint")
                .map(String::as_str),
            Some("https://new"),
            "a node_config value signed at version 1 after version 2 is not served: the node keeps the newest it took"
        );
        assert_eq!(replay.refused.len(), 1, "{:?}", replay.refused);
        assert!(
            replay.refused[0].contains("node_config"),
            "{:?}",
            replay.refused
        );
        let node_at = |version: i64, addr: &str| {
            let n = Node {
                cluster_addr: addr.into(),
                ..node(2)
            };
            let mut snap = ControlSnapshot {
                nodes: vec![n.clone()],
                ..Default::default()
            };
            snap.sigs
                .insert(node_key(2), sig(&m0, node_msg(&n, version), version));
            snap
        };
        let v = verify_snapshot(
            node_at(5, "10.0.0.9:7000"),
            &t,
            &Sticky::default(),
            &policy(T0),
        );
        assert_eq!(v.snap.nodes.len(), 1);
        let replay = verify_snapshot(node_at(4, "10.0.0.2:7000"), &t, &v.sticky, &policy(T0));
        assert!(
            replay.snap.nodes.is_empty(),
            "a nodes row at version 4 after 5"
        );
        assert_eq!(replay.refused.len(), 1, "{:?}", replay.refused);
    }

    /// A snapshot holding only `node_config` row `key` = `value`, signed by `m` at `version`.
    fn config_snapshot(m: &MasterKey, key: &str, value: &str, version: i64) -> ControlSnapshot {
        let mut snap = ControlSnapshot::default();
        snap.node_config.insert(key.into(), value.into());
        let msg = config_msg(key, value, version);
        snap.sigs.insert(config_key(key), sig(m, msg, version));
        snap
    }

    fn served<'a>(v: &'a Verified, key: &str) -> Option<&'a str> {
        v.snap.node_config.get(key).map(String::as_str)
    }

    /// X-DELTA-DESYNC1-1 (`planning/architecture.md` 2.4: signed items never expire and only a newer signed one replaces them; 4.1
    /// `ctl` rows are signed with a version): the database goes back to a snapshot that holds an OLDER version of a knob, and the
    /// node keeps serving the newest value it took - not the older one (a replay), and not "not set" (a `rollout_halt` it had read
    /// is still a halt). A newer row replaces the held value; a row the database no longer holds is deleted (the key goes, its
    /// version stays: an older row put back is still a replay and serves nothing); a value no live generation signs any more is not
    /// served; the memory survives a round trip through its file, and a file from before the field reads.
    #[test]
    fn x_delta_desync1_1_a_refused_older_node_config_row_leaves_the_newest_value_taken_served() {
        let m0 = master(0, 1);
        let t = trust(&m0);
        let p = policy(T0);
        let halt = "rollout_halt";
        // the node takes version 20: halted
        let took = verify_snapshot(
            config_snapshot(&m0, halt, "1", 20),
            &t,
            &Sticky::default(),
            &p,
        );
        assert_eq!(served(&took, halt), Some("1"));
        // the database goes back to version 10: "0"
        let back = verify_snapshot(config_snapshot(&m0, halt, "0", 10), &t, &took.sticky, &p);
        assert_eq!(
            served(&back, halt),
            Some("1"),
            "the older value is refused and the key does not vanish: the halt stands"
        );
        assert_eq!(back.refused.len(), 1, "{:?}", back.refused);
        assert_eq!(took.sticky.versions[&config_key(halt)], 20);
        assert_eq!(
            back.sticky.versions[&config_key(halt)],
            20,
            "a replay lowers nothing"
        );
        // the memory survives its file, and a file from before the field reads as holding none
        let file = serde_json::to_vec(&back.sticky).unwrap();
        let again: Sticky = serde_json::from_slice(&file).unwrap();
        assert_eq!(again, back.sticky);
        let after_restart = verify_snapshot(config_snapshot(&m0, halt, "0", 10), &t, &again, &p);
        assert_eq!(served(&after_restart, halt), Some("1"), "after a restart");
        let from_before: Sticky =
            serde_json::from_str(r#"{"versions":{"node_config:rollout_halt":20}}"#).unwrap();
        assert!(from_before.config.is_empty());
        let none = verify_snapshot(config_snapshot(&m0, halt, "0", 10), &t, &from_before, &p);
        assert_eq!(
            served(&none, halt),
            None,
            "nothing was kept by a memory from before: refused as before"
        );
        // a newer row replaces the held value, and is what the next rollback keeps
        let newer = verify_snapshot(config_snapshot(&m0, halt, "2", 30), &t, &back.sticky, &p);
        assert_eq!(served(&newer, halt), Some("2"));
        let back_again =
            verify_snapshot(config_snapshot(&m0, halt, "1", 20), &t, &newer.sticky, &p);
        assert_eq!(served(&back_again, halt), Some("2"));
        // a value no live generation signs any more is not served (and is told): the database's older row is signed by the generation
        // the node trusts now, the value it held by one it does not
        let m9 = master(0, 9);
        let retired = verify_snapshot(
            config_snapshot(&m9, halt, "0", 10),
            &trust(&m9),
            &newer.sticky,
            &p,
        );
        assert_eq!(served(&retired, halt), None);
        assert!(
            retired
                .refused
                .iter()
                .any(|r| r.contains("does not verify")),
            "{:?}",
            retired.refused
        );
        // a row the database no longer holds was deleted: the key goes with it, its version stays, an older row is still refused
        let gone = verify_snapshot(ControlSnapshot::default(), &t, &newer.sticky, &p);
        assert_eq!(served(&gone, halt), None);
        assert!(gone.sticky.config.is_empty());
        assert_eq!(gone.sticky.versions[&config_key(halt)], 30);
        let put_back = verify_snapshot(config_snapshot(&m0, halt, "0", 10), &t, &gone.sticky, &p);
        assert_eq!(
            served(&put_back, halt),
            None,
            "an older row put back after a delete serves nothing"
        );
        assert_eq!(put_back.refused.len(), 1, "{:?}", put_back.refused);
    }

    /// X-DELTA-DESYNC1-1: two copies of a node's memory (a state home it left and the newer one) merge to the held value of the
    /// highest version; one a higher version replaced is not held; merging again changes nothing.
    #[test]
    fn x_delta_desync1_1_a_merge_keeps_the_held_config_value_of_the_highest_version() {
        let held = |value: &str, version: i64| HeldConfig {
            value: value.into(),
            version,
            sig: format!("sig-{version}"),
        };
        let row = |k: &str| config_key(k);
        let mut newer = Sticky::default();
        newer.versions.insert(row("a"), 7);
        newer.config.insert(row("a"), held("a7", 7));
        newer.versions.insert(row("b"), 3);
        newer.config.insert(row("b"), held("b3", 3));
        let mut older = Sticky::default();
        older.versions.insert(row("a"), 5);
        older.config.insert(row("a"), held("a5", 5));
        older.versions.insert(row("b"), 9);
        older.config.insert(row("b"), held("b9", 9));
        older.versions.insert(row("c"), 4);
        older.config.insert(row("c"), held("c4", 4));
        older.versions.insert(row("d"), 8);
        newer.merge_older(&older);
        assert_eq!(
            newer.config[&row("a")].value,
            "a7",
            "the higher version of this copy"
        );
        assert_eq!(
            newer.config[&row("b")].value,
            "b9",
            "the higher version of the older copy"
        );
        assert_eq!(
            newer.config[&row("c")].value,
            "c4",
            "a key only the older copy holds"
        );
        assert!(
            !newer.config.contains_key(&row("d")),
            "a version with no value kept is no held value"
        );
        let once = newer.clone();
        newer.merge_older(&older);
        assert_eq!(newer, once);
        // a held value a higher version replaced (and the database deleted) is dropped by the merge
        let mut gone = Sticky::default();
        gone.versions.insert(row("c"), 6);
        gone.merge_older(&older);
        assert!(
            !gone.config.contains_key(&row("c")),
            "version 6 was taken after 4: the value of 4 is not held"
        );
        assert_eq!(gone.versions[&row("c")], 6);
    }

    /// X-DELTA-NODE8-5: the key a boot row is opened with comes from `nodes` rows a verification JUDGED. A snapshot whose
    /// `nodes` row is signed by the trusted generation gives its node's key; the same row without a signature is not granted
    /// under a trusted generation, so it gives none; and a poll taken as it is (legacy trust: nothing is checked, a row is
    /// whatever the database holds) gives none either - its `sign_pubkey` is anybody's, and a boot row signed by it would
    /// silence a node's page. RED by the legacy refusal removed: the third key exists.
    #[test]
    fn x_delta_node8_5_a_node_sign_key_comes_from_judged_rows_and_from_no_poll_taken_as_it_is() {
        let m0 = master(0, 1);
        let t = trust(&m0);
        let n = node(1);
        let mut snap = ControlSnapshot {
            nodes: vec![n.clone()],
            ..Default::default()
        };
        snap.sigs.insert(node_key(1), sig(&m0, node_msg(&n, 1), 1));
        let judged = verify_snapshot(snap.clone(), &t, &Sticky::default(), &policy(T0));
        assert!(!judged.legacy(), "a trusted generation is known");
        let key = crate::nodesig::NodeSignKey::of(&judged, 1).expect("the signed row's key");
        assert_eq!(key.node_id(), 1);
        let mut unsigned = snap.clone();
        unsigned.sigs.clear();
        let refused = verify_snapshot(unsigned, &t, &Sticky::default(), &policy(T0));
        assert!(
            refused.snap().nodes.is_empty(),
            "an unsigned nodes row is not granted"
        );
        assert!(crate::nodesig::NodeSignKey::of(&refused, 1).is_none());
        let legacy = Trust {
            mode: crate::master::TrustMode::Legacy,
            trusted: Vec::new(),
            refused: Vec::new(),
        };
        let as_it_is = verify_snapshot(snap, &legacy, &Sticky::default(), &policy(T0));
        assert!(as_it_is.legacy());
        assert_eq!(
            as_it_is.snap().nodes.len(),
            1,
            "setup: legacy trust keeps the row as it is"
        );
        assert!(
            crate::nodesig::NodeSignKey::of(&as_it_is, 1).is_none(),
            "a key from rows nobody signed"
        );
    }

    /// TESTREVIEW27 (K12): a `blocks` row has no version, so the decision is pinned by its box
    /// key. After a rekey (a new box key, the old one held by a fenced node), the older signed
    /// row put back is refused: its key was replaced. The current row keeps counting, and a
    /// node that never saw the newer row takes the older one (it knows nothing newer).
    #[test]
    fn a_block_row_whose_box_key_a_rekey_replaced_is_a_replay() {
        let m0 = master(0, 1);
        let t = trust(&m0);
        let block_with = |key: &str| {
            let b = Block {
                box_pubkey: key.into(),
                ..block()
            };
            let mut snap = ControlSnapshot {
                block: Some(b.clone()),
                ..Default::default()
            };
            snap.sigs
                .insert(block_key(b.id), sig(&m0, block_msg(&b), 0));
            snap
        };
        let first = verify_snapshot(block_with("old-key"), &t, &Sticky::default(), &policy(T0));
        assert!(first.snap.block.is_some());
        let rekeyed = verify_snapshot(block_with("new-key"), &t, &first.sticky, &policy(T0));
        assert!(rekeyed.snap.block.is_some(), "the rekey's row");
        let replay = verify_snapshot(block_with("old-key"), &t, &rekeyed.sticky, &policy(T0));
        assert!(
            replay.snap.block.is_none(),
            "the older signed block row (a key a fenced node holds) put back"
        );
        assert_eq!(replay.refused.len(), 1, "{:?}", replay.refused);
        let again = verify_snapshot(block_with("new-key"), &t, &replay.sticky, &policy(T0));
        assert!(again.snap.block.is_some(), "the current row still counts");
        let fresh = verify_snapshot(block_with("old-key"), &t, &Sticky::default(), &policy(T0));
        assert!(fresh.snap.block.is_some(), "nothing newer known");
    }

    /// TESTREVIEW27 (report 5): the replay check was tried on `snap.block` only; the cluster's
    /// other blocks (`cluster_blocks`, R03) are its second caller. After block 2's rekey, its
    /// older signed row put back in `cluster_blocks` is refused and listed, beside a current
    /// `snap.block`; block 2's current row keeps counting.
    #[test]
    fn a_cluster_block_row_whose_box_key_a_rekey_replaced_is_a_replay() {
        let m0 = master(0, 1);
        let t = trust(&m0);
        let with_other = |key: &str| {
            let own = block();
            let other = Block {
                id: 2,
                name: "b2".into(),
                box_pubkey: key.into(),
                ..block()
            };
            let mut snap = ControlSnapshot {
                block: Some(own.clone()),
                cluster_blocks: vec![crate::control::ClusterBlock {
                    block: other.clone(),
                    key_sealed: None,
                }],
                ..Default::default()
            };
            snap.sigs
                .insert(block_key(own.id), sig(&m0, block_msg(&own), 0));
            snap.sigs
                .insert(block_key(other.id), sig(&m0, block_msg(&other), 0));
            snap
        };
        let ids = |v: &Verified| -> Vec<i64> {
            v.snap.cluster_blocks.iter().map(|c| c.block.id).collect()
        };
        let first = verify_snapshot(with_other("old-key"), &t, &Sticky::default(), &policy(T0));
        assert_eq!(ids(&first), vec![2]);
        let rekeyed = verify_snapshot(with_other("new-key"), &t, &first.sticky, &policy(T0));
        assert_eq!(ids(&rekeyed), vec![2], "the rekey's row");
        let replay = verify_snapshot(with_other("old-key"), &t, &rekeyed.sticky, &policy(T0));
        assert!(
            ids(&replay).is_empty(),
            "block 2's older signed row (a key a fenced node holds) put back in cluster_blocks"
        );
        assert!(
            replay.snap.block.is_some(),
            "the own block's row is current"
        );
        assert_eq!(replay.refused.len(), 1, "{:?}", replay.refused);
        assert!(
            replay.refused[0].contains("block 2"),
            "{:?}",
            replay.refused
        );
        let again = verify_snapshot(with_other("new-key"), &t, &replay.sticky, &policy(T0));
        assert_eq!(ids(&again), vec![2], "the current row still counts");
    }

    #[test]
    fn a_take_away_row_counts_signed_or_not_and_a_signed_one_outlives_its_row() {
        let m0 = master(0, 1);
        let t = trust(&m0);
        let signed = revocation("d-signed", T0 - 60);
        let bare = revocation("d-bare", T0 - 60);
        let mut snap = ControlSnapshot {
            revocations: vec![signed.clone(), bare.clone()],
            link_blocks: vec![link_block(7, "bad.bin"), link_block(8, "bare.bin")],
            ..Default::default()
        };
        let s = &mut snap.sigs;
        let rev = sig(&m0, revocation_msg(&signed), 0);
        s.insert(revocation_key(&signed), rev);
        let block7 = sig(&m0, link_block_msg(&link_block(7, "bad.bin")), 0);
        s.insert(link_block_key(7), block7);
        let v = verify_snapshot(snap, &t, &Sticky::default(), &policy(T0));
        assert_eq!(v.snap.revocations.len(), 2, "both cut off");
        assert_eq!(v.snap.link_blocks.len(), 2, "both blocked");
        assert_eq!(v.sticky.revocations, vec![signed.clone()], "remembered");
        let remembered: Vec<i64> = v.sticky.link_blocks.keys().copied().collect();
        assert_eq!(remembered, vec![7]);
        // a Turso writer deletes both revocations and lifts both blocks without a signature
        let lifted = |id: i64, key: &str| LinkBlock {
            lifted_at: Some(T0),
            ..link_block(id, key)
        };
        let gone = ControlSnapshot {
            link_blocks: vec![lifted(7, "bad.bin"), lifted(8, "bare.bin")],
            ..Default::default()
        };
        let later = verify_snapshot(gone, &t, &v.sticky, &policy(T0 + 60));
        assert_eq!(later.snap.revocations, vec![signed.clone()], "it stays");
        let blocked: Vec<i64> = later.snap.link_blocks.iter().map(|l| l.id).collect();
        assert_eq!(
            blocked,
            vec![7],
            "an unsigned lift lifts nothing it did not sign"
        );
        // moot after the longest credential
        let moot = T0 - 60 + REVOCATION_MEMORY_SECS.to_i64();
        let end = verify_snapshot(ControlSnapshot::default(), &t, &later.sticky, &policy(moot));
        assert!(
            end.snap.revocations.is_empty() && end.sticky.revocations.is_empty(),
            "moot"
        );
        // a signed lift does lift
        let mut lift = ControlSnapshot {
            link_blocks: vec![lifted(7, "bad.bin")],
            ..Default::default()
        };
        let msg = link_block_msg(&lifted(7, "bad.bin"));
        lift.sigs.insert(link_block_key(7), sig(&m0, msg, 0));
        let open = verify_snapshot(lift, &t, &later.sticky, &policy(T0 + 120));
        assert!(open.snap.link_blocks.is_empty() && open.sticky.link_blocks.is_empty());
    }

    #[test]
    fn a_long_lived_key_revoked_with_a_signature_stays_revoked_when_the_row_is_undone() {
        let m0 = master(0, 1);
        let t = trust(&m0);
        let key = |revoked_at: Option<i64>| AccessKey {
            id: "AZKX".into(),
            bucket: "d-x".into(),
            secret_sealed: "c2VhbGVk".into(),
            perms: "rw".into(),
            created_at: T0 - 86_400,
            expires_at: T0 + 86_400,
            revoked_at,
            sig: None,
        };
        let mut snap = ControlSnapshot {
            access_keys: vec![key(Some(T0 - 10))],
            ..Default::default()
        };
        let msg = key_revocation_msg("AZKX", T0 - 10);
        let signed = sig(&m0, msg, 0);
        snap.sigs.insert(key_revocation_key("AZKX"), signed);
        let v = verify_snapshot(snap, &t, &Sticky::default(), &policy(T0));
        let remembered = v.sticky.revoked_keys.get("AZKX").copied();
        assert_eq!(remembered, Some((T0 - 10, T0 + 86_400)));
        let undone = ControlSnapshot {
            access_keys: vec![key(None)],
            ..Default::default()
        };
        let later = verify_snapshot(undone, &t, &v.sticky, &policy(T0 + 60));
        let revoked = later.snap.access_keys[0].revoked_at;
        assert_eq!(revoked, Some(T0 - 10), "still revoked");
        let after = policy(T0 + 86_400);
        let expired = verify_snapshot(ControlSnapshot::default(), &t, &later.sticky, &after);
        assert!(
            expired.sticky.revoked_keys.is_empty(),
            "forgotten once the key expired"
        );
    }

    fn family() -> FamilyRow {
        FamilyRow {
            family: "f_abc".into(),
            drive: "d_x".into(),
            member: "owner".into(),
            current_hash: "a1b2".into(),
            generation: 3,
            used_hashes: "c3,d4".into(),
            created_at: T0 - 86_400,
            last_used_at: Some(T0),
            revoked_at: None,
            current_used: true,
        }
    }

    #[test]
    fn a_token_row_counts_only_with_the_mac_of_a_master_the_server_holds() {
        let (m0, m1) = (master(0, 1), master(1, 2));
        let held = vec![m1.clone(), m0.clone()];
        let f = family();
        let msg = family_msg(&f);
        let mac = row_mac(&m1, &msg);
        assert!(mac.starts_with("g1:"), "{mac}");
        assert!(mac_ok(&held, &msg, Some(&mac)));
        let old = row_mac(&m0, &msg);
        assert!(mac_ok(&held, &msg, Some(&old)), "an older one it holds");
        assert!(
            !mac_ok(std::slice::from_ref(&m1), &msg, Some(&old)),
            "one it dropped"
        );
        assert!(!mac_ok(&held, &msg, None), "a Turso writer's row");
        assert!(!mac_ok(&held, &msg, Some("g1:00")));
        let forged = row_mac(&master(1, 66), &msg);
        assert!(!mac_ok(&held, &msg, Some(&forged)), "a master of its own");
        // a writer that puts its own token's hash in, or undoes a revocation
        let theirs = FamilyRow {
            current_hash: "ffff".into(),
            ..f.clone()
        };
        assert!(!mac_ok(&held, &family_msg(&theirs), Some(&mac)));
        let revoked = FamilyRow {
            revoked_at: Some(T0),
            ..f.clone()
        };
        let revoked_mac = row_mac(&m1, &family_msg(&revoked));
        assert!(!mac_ok(&held, &msg, Some(&revoked_mac)), "un-revoked");
        // the recovery key of a drive
        let rec = recovery_msg("d_x", Some("pubkey"));
        let rec_mac = row_mac(&m1, &rec);
        assert!(mac_ok(&held, &rec, Some(&rec_mac)));
        let swapped = recovery_msg("d_x", Some("their key"));
        assert!(!mac_ok(&held, &swapped, Some(&rec_mac)));
    }

    fn text_arg(s: &Stmt, i: usize) -> String {
        match &s.args[i] {
            Value::Text(t) => t.clone(),
            other => panic!("argument {i}: {other:?}"),
        }
    }

    #[test]
    fn signing_again_takes_rows_a_held_generation_signed_and_unsigned_ones_only_when_adopting() {
        let (m0, m1) = (master(0, 1), master(1, 2));
        let msg = bucket_msg(&bucket("d-a"), 3);
        let ours = m0.sign_row(&msg);
        let theirs = master(0, 66).sign_row(&msg);
        let held = [m1.clone(), m0.clone()];
        let ok = |sig: Option<&str>, adopt: bool| resign_ok(&held, &msg, sig, adopt);
        assert!(ok(Some(&ours), false), "a generation it holds");
        assert!(!ok(Some(&theirs), true), "a forged signature");
        assert!(!ok(Some(""), false), "an empty one");
        assert!(!ok(None, false), "unsigned, after the first signing");
        assert!(ok(None, true), "unsigned, the first signing");
        let other = bucket_msg(&bucket("d-a"), 4);
        let again = resign_ok(&held, &other, Some(&ours), false);
        assert!(!again, "another version");
    }

    #[test]
    fn a_rotated_or_handed_over_family_carries_the_mac_of_what_it_says_now() {
        let m1 = master(1, 2);
        let held = vec![m1.clone()];
        let f = family();
        let new = FamilyRow {
            current_hash: "e5".into(),
            generation: 4,
            ..f.clone()
        };
        let seen = VerifiedFamily::check(&held, f.clone(), Some(&row_mac(&m1, &family_msg(&f))))
            .expect("its own MAC");
        let mac = text_arg(&family_rotate(&m1, &seen, &new), 4);
        assert!(mac_ok(&held, &family_msg(&new), Some(&mac)));
        assert!(!mac_ok(&held, &family_msg(&f), Some(&mac)));
        let pending = FamilyRow {
            member: "recovery-pending".into(),
            ..f.clone()
        };
        let mac = text_arg(&family_hand_over(&m1, &pending, "owner"), 1);
        let owners = family_msg(&f);
        assert!(mac_ok(&held, &owners, Some(&mac)), "the owner's now");
        assert!(!mac_ok(&held, &family_msg(&pending), Some(&mac)));
        let inserted = text_arg(&family_insert(&m1, &f), 9);
        assert!(mac_ok(&held, &family_msg(&f), Some(&inserted)));
    }

    #[test]
    fn a_family_whose_current_token_was_never_presented_is_maced_as_such() {
        let m1 = master(1, 2);
        let held = vec![m1.clone()];
        let used = family();
        // a row from before the flag reads the same as before: its MAC still verifies
        let before = Msg::new("drive_tokens")
            .text(&used.family)
            .text(&used.drive)
            .text(&used.member)
            .text(&used.current_hash)
            .int(used.generation)
            .text(&used.used_hashes)
            .int(used.created_at)
            .opt_int(used.last_used_at)
            .opt_int(used.revoked_at)
            .bytes();
        assert_eq!(family_msg(&used), before);
        // a writer cannot open the lost-answer grace of a family by clearing the flag
        let unused = FamilyRow {
            current_used: false,
            ..used.clone()
        };
        let mac = row_mac(&m1, &family_msg(&used));
        assert!(!mac_ok(&held, &family_msg(&unused), Some(&mac)));
        assert!(VerifiedFamily::check(&held, unused.clone(), Some(&mac)).is_none());
        let own = row_mac(&m1, &family_msg(&unused));
        assert!(VerifiedFamily::check(&held, unused, Some(&own)).is_some());
    }

    #[test]
    fn a_row_without_the_flag_counts_as_used() {
        let cols: Vec<String> = ["family", "drive", "member", "current_hash", "generation"]
            .iter()
            .map(|c| c.to_string())
            .collect();
        let values = vec![
            Value::Text("f_abc".into()),
            Value::Text("d_x".into()),
            Value::Text("owner".into()),
            Value::Text("a1b2".into()),
            Value::Integer(3),
        ];
        let row = Row {
            cols: &cols,
            values: &values,
        };
        assert!(row_family(&row).current_used, "the safe side: no grace");
        let mut cols = cols.clone();
        cols.push("current_used".into());
        let mut values = values.clone();
        values.push(Value::Integer(0));
        let row = Row {
            cols: &cols,
            values: &values,
        };
        assert!(!row_family(&row).current_used);
    }

    #[test]
    fn a_rotation_changes_only_the_row_it_saw_and_marks_the_new_token_unused() {
        let m1 = master(1, 2);
        let held = vec![m1.clone()];
        let f = family();
        let seen = VerifiedFamily::check(&held, f.clone(), Some(&row_mac(&m1, &family_msg(&f))))
            .expect("its own MAC");
        let new = FamilyRow {
            current_hash: "e5".into(),
            generation: 4,
            current_used: false,
            ..f.clone()
        };
        let update = family_rotate(&m1, &seen, &new);
        let sql = update.sql.to_ascii_lowercase();
        let filter = sql.split(" where ").nth(1).expect("a where clause");
        assert!(filter.contains("current_hash = ?"), "{sql}");
        assert!(filter.contains("generation = ?"), "{sql}");
        assert!(
            update.args.contains(&Value::Text(f.current_hash.clone())),
            "the hash it saw"
        );
        assert!(
            update.args.contains(&Value::Integer(f.generation)),
            "the generation it saw"
        );
        let set = sql.split(" where ").next().unwrap_or_default();
        assert!(set.contains("current_used = ?"), "{sql}");
        assert!(
            update.args.contains(&Value::Integer(0)),
            "the new token is not used yet"
        );
        // the first use of a fresh token: flagged, MAC'd again, only on the row it saw
        let fresh =
            VerifiedFamily::check(&held, new.clone(), Some(&row_mac(&m1, &family_msg(&new))))
                .expect("its own MAC");
        let mark = family_mark_used(&m1, &fresh);
        let sql = mark.sql.to_ascii_lowercase();
        assert!(sql.contains("current_used = 1"), "{sql}");
        assert!(
            sql.contains("current_hash = ?") && sql.contains("generation = ?"),
            "{sql}"
        );
        let used = FamilyRow {
            current_used: true,
            ..new
        };
        let mac = text_arg(&mark, 0);
        assert!(mac_ok(&held, &family_msg(&used), Some(&mac)));
    }

    #[test]
    fn unsigned_buckets_count_only_where_the_node_allows_them_and_legacy_takes_everything() {
        let m0 = master(0, 1);
        let t = trust(&m0);
        let snap = ControlSnapshot {
            buckets: vec![bucket("s3t-own"), bucket("d-bare")],
            ..Default::default()
        };
        let hooks = |name: &str| name.starts_with("s3t-");
        let p = Policy {
            now: T0,
            overlap: OV,
            unsigned_bucket: &hooks,
        };
        let v = verify_snapshot(snap.clone(), &t, &Sticky::default(), &p);
        let names: Vec<&str> = v.snap.buckets.iter().map(|b| b.name.as_str()).collect();
        assert_eq!(names, vec!["s3t-own"]);
        let legacy = evaluate(&[], &[], &[]);
        let v = verify_snapshot(snap, &legacy, &Sticky::default(), &policy(T0));
        assert_eq!(
            v.snap.buckets.len(),
            2,
            "a database from before generations"
        );
        assert!(v.refused.is_empty());
    }

    #[test]
    fn a_block_or_node_row_counts_only_with_a_signature_of_a_given_master_over_what_it_says_now() {
        let (m0, other) = (master(0, 1), master(0, 9));
        let held = vec![m0.clone()];
        let b = block();
        let signed = RowSig {
            sig: Some(m0.sign_row(&block_msg(&b))),
            version: 0,
        };
        assert!(block_signed(&held, &b, &signed));
        assert!(!block_signed(&held, &b, &RowSig::default()), "unsigned");
        let theirs = RowSig {
            sig: Some(other.sign_row(&block_msg(&b))),
            version: 0,
        };
        assert!(!block_signed(&held, &b, &theirs), "another master");
        let swapped = Block {
            box_pubkey: "a writer's key".into(),
            ..b.clone()
        };
        assert!(!block_signed(&held, &swapped, &signed), "its key changed");
        assert!(!block_signed(&[], &b, &signed), "no master counts");
        let n = node(2);
        let at3 = RowSig {
            sig: Some(m0.sign_row(&node_msg(&n, 3))),
            version: 3,
        };
        assert!(node_signed(&held, &n, &at3));
        let replayed = RowSig {
            version: 4,
            ..at3.clone()
        };
        assert!(!node_signed(&held, &n, &replayed), "another version");
        let moved = Node {
            box_pubkey: "a writer's key".into(),
            ..n.clone()
        };
        assert!(!node_signed(&held, &moved, &at3), "its box key changed");
        assert!(!signed_by_any(&held, b"x", Some("")), "an empty signature");
    }

    #[test]
    fn a_certificate_row_is_signed_over_its_chain_its_sealed_key_its_end_and_its_version() {
        let m0 = master(0, 1);
        let t = trust(&m0);
        let msg = |pem: &str, key: &str, end: i64, v: i64| tls_cert_msg(1, pem, key, end, v);
        let ours = msg("chain", "sealed", T0 + 86_400, 5);
        assert!(
            ours.starts_with(b"azlin-row-v1"),
            "a row message like the others"
        );
        let stmt = tls_cert_upsert(&m0, 1, "chain", "sealed", T0 + 86_400, 5);
        let sig = match stmt.args.last() {
            Some(crate::hrana::Value::Text(s)) => s.clone(),
            other => panic!("no signature: {other:?}"),
        };
        assert!(t.check_row(&ours, Some(&sig), T0, OV).is_ok());
        for other in [
            msg("another chain", "sealed", T0 + 86_400, 5),
            msg("chain", "another key", T0 + 86_400, 5),
            msg("chain", "sealed", T0 + 2 * 86_400, 5),
            msg("chain", "sealed", T0 + 86_400, 4),
            tls_cert_msg(2, "chain", "sealed", T0 + 86_400, 5),
        ] {
            assert!(t.check_row(&other, Some(&sig), T0, OV).is_err());
        }
        assert_eq!(tls_cert_key(3), "tls_certs:3");
    }

    // ---- the drives' entitlement (WO-1) -----------------------------------------------------

    fn drive(status: &str, until: Option<i64>) -> DriveFields {
        DriveFields {
            id: "d_abc".into(),
            bucket: "d-abc".into(),
            tier: "1TB".into(),
            quota_bytes: crate::units::ByteSize::new(1 << 40),
            status: status.into(),
            period_until: until.map(crate::units::UnixSecs::new),
        }
    }

    fn row(d: &DriveFields, version: i64, mac: Option<&MasterKey>) -> DriveRow {
        DriveRow {
            fields: d.clone(),
            version,
            mac: mac.map(|m| row_mac(m, &drive_msg(d, version))),
        }
    }

    /// WO-1: the MAC covers who the row is and every field the token server decides with, and the
    /// version: a writer who moves the period out, makes a lapsed drive active, changes the tier or the
    /// quota, points the row at another bucket or puts an older version back breaks it.
    #[test]
    fn wo_1_a_drive_mac_covers_every_field_and_the_version() {
        let m = MasterKey::new(1, [5; 32]);
        let held = [m.clone()];
        let d = drive("read_only", Some(T0));
        let signed = row(&d, 3, Some(&m));
        assert_eq!(signed.trust(&held), DriveTrust::Signed);
        type Tamper = fn(&mut DriveFields);
        let tamper: [(&str, Tamper); 7] = [
            ("id", |d| d.id = "d_other".into()),
            ("bucket", |d| d.bucket = "d-other".into()),
            ("tier", |d| d.tier = "10TB".into()),
            ("quota_bytes", |d| {
                d.quota_bytes = crate::units::ByteSize::new(1 << 41)
            }),
            ("status", |d| d.status = "active".into()),
            ("period_until (later)", |d| {
                d.period_until = Some(crate::units::UnixSecs::new(T0 + 400 * 86_400))
            }),
            ("period_until (none)", |d| d.period_until = None),
        ];
        for (field, change) in tamper {
            let mut forged = signed.clone();
            change(&mut forged.fields);
            assert_eq!(
                forged.trust(&held),
                DriveTrust::Forged,
                "{field} is not covered by the MAC"
            );
        }
        let mut older = signed.clone();
        older.version = 2;
        assert_eq!(
            older.trust(&held),
            DriveTrust::Forged,
            "an older version put back under a newer MAC"
        );
        // a MAC of a master the reader does not hold
        let stranger = MasterKey::new(2, [6; 32]);
        assert_eq!(row(&d, 3, Some(&stranger)).trust(&held), DriveTrust::Forged);
    }

    /// A row with no MAC is a row from before the columns only at version 0; one at a version that
    /// had a MAC lost it (cleared by a writer, or written by a build that did not MAC): forged.
    #[test]
    fn wo_1_a_missing_mac_is_unsigned_at_version_0_and_forged_after() {
        let m = MasterKey::new(1, [5; 32]);
        let d = drive("active", Some(T0));
        assert_eq!(
            row(&d, 0, None).trust(std::slice::from_ref(&m)),
            DriveTrust::Unsigned
        );
        assert_eq!(
            row(&d, 4, None).trust(std::slice::from_ref(&m)),
            DriveTrust::Forged
        );
        let empty = DriveRow {
            mac: Some(String::new()),
            ..row(&d, 4, None)
        };
        assert_eq!(empty.trust(&[m]), DriveTrust::Forged, "an empty MAC");
        // what a reader may act on
        assert!(DriveTrust::Signed.allows(true) && DriveTrust::Signed.allows(false));
        assert!(DriveTrust::Unsigned.allows(false) && !DriveTrust::Unsigned.allows(true));
        assert!(!DriveTrust::Forged.allows(false) && !DriveTrust::Forged.allows(true));
    }

    /// The update a drive row's change is: the next version, a MAC over the fields it writes at that
    /// version, applied only while the row is at the version read; the id and bucket are the row's
    /// own whatever the change says.
    #[test]
    fn wo_1_a_step_macs_the_next_version_and_applies_only_at_the_version_read() {
        let m = MasterKey::new(1, [5; 32]);
        let before = row(&drive("active", Some(T0)), 7, Some(&m));
        let (after, stmt) = before.step(&m, |f| {
            f.status = "read_only".into();
            f.id = "d_hijacked".into();
            f.bucket = "d-hijacked".into();
        });
        assert_eq!(after.status, "read_only");
        assert_eq!(
            (after.id.as_str(), after.bucket.as_str()),
            ("d_abc", "d-abc")
        );
        assert!(
            stmt.sql.contains("where id = ? and version = ?"),
            "{}",
            stmt.sql
        );
        let args: Vec<_> = stmt.args.iter().collect();
        let n = args.len();
        assert_eq!(
            args[n - 1],
            &crate::hrana::Value::Integer(7),
            "the version read"
        );
        assert_eq!(args[n - 2], &crate::hrana::Value::Text("d_abc".into()));
        assert_eq!(
            args[n - 4],
            &crate::hrana::Value::Integer(8),
            "written at the next version"
        );
        let crate::hrana::Value::Text(mac) = args[n - 3] else {
            panic!("no MAC: {args:?}")
        };
        assert!(mac_ok(
            std::slice::from_ref(&m),
            &drive_msg(&after, 8),
            Some(mac)
        ));
        assert!(
            !mac_ok(&[m], &drive_msg(&after, 7), Some(mac)),
            "not at the old version"
        );
    }

    /// A new row is MAC'd at version 1, with the columns the insert names.
    #[test]
    fn wo_1_a_new_drive_is_macd_at_version_1() {
        let m = MasterKey::new(1, [5; 32]);
        let d = drive("pool", Some(T0));
        let stmt = drive_insert(&m, &d, 4, crate::units::UnixSecs::new(T0));
        assert!(stmt.sql.starts_with("insert into drives("), "{}", stmt.sql);
        assert!(stmt.sql.contains("version, mac"), "{}", stmt.sql);
        let crate::hrana::Value::Text(mac) = stmt.args.last().unwrap() else {
            panic!("{:?}", stmt.args)
        };
        assert!(mac_ok(&[m], &drive_msg(&d, 1), Some(mac)));
    }

    /// The rollout's knob: never set is not required; signed by a held master it is what it says; a
    /// row nobody signed (or signed at another version) is read as required, the strictest reading.
    #[test]
    fn wo_1_the_knob_is_what_a_master_signed_and_strict_otherwise() {
        let m = MasterKey::new(1, [5; 32]);
        let held = [m.clone()];
        let sig = |value: &str, version: i64| {
            m.sign_row(&config_msg(DRIVE_MAC_REQUIRED_KEY, value, version))
        };
        let knob = DriveMacs::knob_only(&held);
        assert!(!drive_mac_required_from(knob, None), "never set");
        assert!(drive_mac_required_from(
            knob,
            Some(("1".into(), 2, Some(sig("1", 2))))
        ));
        assert!(
            !drive_mac_required_from(knob, Some(("0".into(), 3, Some(sig("0", 3))))),
            "signed off"
        );
        assert!(
            drive_mac_required_from(knob, Some(("0".into(), 3, None))),
            "an unsigned row is a writer's: required"
        );
        assert!(
            drive_mac_required_from(knob, Some(("0".into(), 4, Some(sig("0", 3))))),
            "signed at another version: required"
        );
        let stranger = MasterKey::new(2, [6; 32]);
        let foreign = stranger.sign_row(&config_msg(DRIVE_MAC_REQUIRED_KEY, "0", 1));
        assert!(drive_mac_required_from(
            knob,
            Some(("0".into(), 1, Some(foreign)))
        ));
    }

    /// X-DELTA-SCHEMA-MONEY2-1: a requirement a caller holds outside the database is no row's to lower - the knob's row
    /// gone, signed off, signed at another version, unsigned or signed by a stranger changes nothing - while a caller that
    /// holds none reads the row as it always did, and the knob can still raise the requirement of one that holds none.
    #[test]
    fn x_delta_schema_money2_1_no_row_lowers_the_requirement_the_caller_holds_outside() {
        let m = MasterKey::new(1, [5; 32]);
        let held = [m.clone()];
        let sig = |value: &str, version: i64| {
            m.sign_row(&config_msg(DRIVE_MAC_REQUIRED_KEY, value, version))
        };
        let stranger = MasterKey::new(2, [6; 32]);
        let foreign = stranger.sign_row(&config_msg(DRIVE_MAC_REQUIRED_KEY, "0", 1));
        // (the row, what a caller that holds no requirement of its own reads of it)
        let rows = [
            (None, false),
            (Some(("0".to_string(), 3, Some(sig("0", 3)))), false),
            (Some(("1".to_string(), 3, Some(sig("1", 3)))), true),
            (Some(("0".to_string(), 3, None)), true),
            (Some(("0".to_string(), 4, Some(sig("0", 3)))), true),
            (Some(("0".to_string(), 1, Some(foreign))), true),
        ];
        for (row, by_the_knob) in rows {
            assert_eq!(
                drive_mac_required_from(DriveMacs::new(&held, false), row.clone()),
                by_the_knob,
                "no requirement of its own: the knob's row decides: {row:?}"
            );
            assert!(
                drive_mac_required_from(DriveMacs::new(&held, true), row.clone()),
                "a requirement held outside the database: {row:?}"
            );
        }
        assert_eq!(
            drive_mac_required_from(DriveMacs::knob_only(&held), None),
            drive_mac_required_from(DriveMacs::new(&held, false), None)
        );
    }
}
