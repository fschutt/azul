//! What a node signs with its identity key (RF19 step 3, REVIEW28 X-AR2-A8, B2-6): one type for the
//! rows of the control database that are the node's own word and that a reader must be able to tell
//! from a row any other node's token wrote.
//!
//! Turso grants are per table and per verb, never per row, so any node token can write any row of a
//! node-writable table. A row that a reader decides with must carry the writing node's signature
//! over the table's message, and the reader must check it against that node's key
//! (`nodes.sign_pubkey`, itself a master-signed row) and against the node the row names. Four tables
//! did it, each with its own copy of the pattern (`node_inventory` and `burnin_records` in
//! [`crate::inventory`], `disk_states` in [`crate::disklife`], `tls_requests` in
//! [`crate::acme::node`]), and a fifth table was a fifth copy. [`NodeReport`] is what a table says (its name, the node, the
//! bytes the signature covers) and [`NodeSigned`] the one place a node signs it and a reader opens
//! it: the report comes out of [`NodeSigned::verify`] only when the signature verifies under the key
//! the reader names AND the report names the node whose key it is. The four older tables keep their
//! messages byte for byte and implement the trait over their own payloads; `bucket_frozen` is the first
//! row born this way ([`FrozenRecord`]).

use crate::hrana::Stmt;
use crate::keys::{ed, HasStoreKeys};
use crate::rowsig::Msg;
use crate::units::{NodeClock, UnixSecs};

/// What a node says in one row of one table.
pub trait NodeReport {
    /// The table the row lives in. Every message starts with it (`Msg::new(TABLE)`), so a signature
    /// over a row of one table is no signature over a row of another.
    const TABLE: &'static str;

    /// The node the report names.
    fn node_id(&self) -> u64;

    /// The bytes the signature covers: the table's tag and every field a reader acts on, typed and in
    /// a fixed order ([`Msg`]).
    fn message(&self) -> Vec<u8>;
}

impl<R: NodeReport + ?Sized> NodeReport for &R {
    const TABLE: &'static str = R::TABLE;

    fn node_id(&self) -> u64 {
        (**self).node_id()
    }

    fn message(&self) -> Vec<u8> {
        (**self).message()
    }
}

/// Why a node-signed row is refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refused {
    /// The signature does not verify under the key the reader holds for the node (or there is no
    /// signature).
    BadSignature,
    /// The signature verifies, but the row names another node than the one whose key it is: node 2
    /// signing a row about node 3 (or node 3 saying it is node 2) is no word of node 3's.
    NamesAnotherNode,
}

impl std::fmt::Display for Refused {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Refused::BadSignature => "the signature does not verify under the node's key",
            Refused::NamesAnotherNode => "the row names another node than the key that signed it",
        })
    }
}

impl std::error::Error for Refused {}

/// A report with its node's signature (base64, Ed25519 over [`NodeReport::message`]). The report is
/// private: the only way out is [`NodeSigned::verify`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NodeSigned<T> {
    report: T,
    sig: String,
}

impl<T: NodeReport> NodeSigned<T> {
    /// `report`, signed with the node's identity key (the one behind `nodes.sign_pubkey`).
    pub fn sign(report: T, by: &impl HasStoreKeys) -> NodeSigned<T> {
        let sig = ed::sign_b64(&by.store_keys().identity(), &report.message());
        NodeSigned { report, sig }
    }

    /// A report and the signature a row carried: nothing is believed until [`NodeSigned::verify`].
    pub fn new(report: T, sig: impl Into<String>) -> NodeSigned<T> {
        NodeSigned {
            report,
            sig: sig.into(),
        }
    }

    /// The signature, base64.
    pub fn sig(&self) -> &str {
        &self.sig
    }

    /// The report as the row says it, for a message that names it (a log line, the node it claims).
    /// It is not authenticated: decide with [`NodeSigned::verify`]'s answer only.
    pub fn claimed(&self) -> &T {
        &self.report
    }

    /// The report, when `sign_pubkey` is the key of node `node_id` and the signature verifies under it
    /// and the report names that node.
    pub fn verify(self, node_id: u64, sign_pubkey: &str) -> Result<T, Refused> {
        ed::verify_b64(sign_pubkey, &self.report.message(), &self.sig)
            .map_err(|_| Refused::BadSignature)?;
        if self.report.node_id() != node_id {
            return Err(Refused::NamesAnotherNode);
        }
        Ok(self.report)
    }
}

/// The message of the common layout of a node-signed row: the table's tag, the node, the row's key,
/// the node's time of it and its body. `disk_states` is exactly this (`key` = the disk's tag, `body` =
/// the JSON); [`FrozenRecord`] is.
pub fn keyed_message(
    table: &str,
    node_id: u64,
    key: &str,
    at: UnixSecs<NodeClock>,
    body: &str,
) -> Vec<u8> {
    Msg::new(table)
        .int(i64::try_from(node_id).unwrap_or(-1))
        .text(key)
        .int(at.get())
        .text(body)
        .bytes()
}

/// A `bucket_frozen` row (REVIEW28 B2-6): the bytes of a read-only bucket at its freeze (decimal,
/// sealed to the bucket's block key), recorded by the node that leads the metadata group. An owner's
/// index commits on a frozen drive may go a fixed allowance past them, so a row any node token could
/// write was a quota line any node token could set. The leader signs what it records
/// ([`frozen_insert`], called by azinit's `frozen_stmts`) and the node's poll reads the signature
/// ([`crate::control::FrozenBytes`]). The node counts a row only when [`judge_frozen`] takes it
/// (signed by a node of its cluster, for that bucket, with these bytes at that time): `Control::install`
/// judges every poll, with the signer's key from the master-verified `nodes` rows of the node's own
/// block ([`NodeSignKey::of`]) or, for a leader standing in another block of the cluster, from the
/// signed cluster map's server list (`placed::map_pins`), and the leader deletes and rewrites a row
/// that was refused (X-AR2-A9, `status::refused_records`). Not covered: the record is not bound to the
/// freeze it belongs to (it carries no bucket row version, and `at` is never compared), so a genuine
/// old row put back while the bucket is writable still verifies (X-DELTA-SCHEMA-MONEY2-28, open).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FrozenRecord {
    /// The node that recorded it.
    pub node_id: u64,
    pub bucket: String,
    /// The sealed bytes, as stored.
    pub sealed: String,
    /// When it recorded them, on its clock.
    pub at: UnixSecs<NodeClock>,
}

impl NodeReport for FrozenRecord {
    const TABLE: &'static str = "bucket_frozen";

    fn node_id(&self) -> u64 {
        self.node_id
    }

    fn message(&self) -> Vec<u8> {
        keyed_message(
            Self::TABLE,
            self.node_id,
            &self.bucket,
            self.at,
            &self.sealed,
        )
    }
}

/// A `node_boot` row as a node would say it (REVIEW28 X-AR2-A2): the fields the watcher's boot rules act
/// on. The row is not signed in the schema yet (`node_boot` has no `sig` column; the signed form is a
/// schema move, `azlin-proto/src/authority.rs` names its register row), so no watcher run holds a
/// [`VerifiedBoot`] today and no boot row explains a silence: this fixes the type the decision takes, and
/// the one place such a row is opened ([`VerifiedBoot::verify`]), before the column exists.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BootReport {
    /// The node that wrote the row.
    pub node_id: u64,
    /// What the row says: the boot, its phase, its update mark and its times.
    pub boot: crate::alerts::BootFacts,
}

impl NodeReport for BootReport {
    const TABLE: &'static str = "node_boot";

    fn node_id(&self) -> u64 {
        self.node_id
    }

    fn message(&self) -> Vec<u8> {
        let b = &self.boot;
        Msg::new(Self::TABLE)
            .int(i64::try_from(self.node_id).unwrap_or(-1))
            .text(&b.boot_id)
            .int(b.started_at)
            .int(b.updated_at)
            .text(&b.phase)
            .text(&b.release)
            .opt_text(b.upgrade.as_deref())
            .int(i64::from(b.clock_ok))
            .int(b.dropped)
            .bytes()
    }
}

/// The signing key of ONE node (`nodes.sign_pubkey`) as the master-verified `nodes` rows name it (X-DELTA-NODE6-6): made
/// by [`NodeSignKey::of`] from the rows a verification of a snapshot kept ([`crate::rowsig::Verified`]), never from a
/// string. It carries the node it is the key of, so opening a row with it has no second argument to get wrong
/// ([`VerifiedBoot::verify`]): a row that names another node than the key's is refused.
#[derive(Debug, PartialEq, Eq)]
pub struct NodeSignKey {
    node_id: u64,
    key: String,
}

impl NodeSignKey {
    /// The key of node `node_id` in the `nodes` rows `verified` kept; none when it holds no row of that node or
    /// the row names no key, and none when the poll was taken as it is (legacy trust: no generation known, no row of it
    /// was checked against a signature, so its `sign_pubkey` is whatever the database holds, X-DELTA-NODE8-5).
    pub fn of(verified: &crate::rowsig::Verified, node_id: u64) -> Option<NodeSignKey> {
        if verified.legacy() {
            return None;
        }
        let row = verified
            .snap()
            .nodes
            .iter()
            .find(|n| u64::try_from(n.id) == Ok(node_id))?;
        (!row.sign_pubkey.trim().is_empty()).then(|| NodeSignKey {
            node_id,
            key: row.sign_pubkey.clone(),
        })
    }

    /// The node this is the key of.
    pub fn node_id(&self) -> u64 {
        self.node_id
    }

    /// The key, base64, for a check that takes the key as text ([`judge_frozen`]'s lookup): it is the master-verified row's, as
    /// [`NodeSignKey::of`] made it.
    pub fn key(&self) -> &str {
        &self.key
    }

    /// A key for a test: the production constructor needs a verified snapshot.
    #[cfg(test)]
    pub(crate) fn for_test(node_id: u64, key: impl Into<String>) -> NodeSignKey {
        NodeSignKey {
            node_id,
            key: key.into(),
        }
    }
}

/// A boot row its node signed and the watcher verified under that node's key: what it says is the node's
/// own word, and nobody else's token could have written it. The only way to make one is
/// [`VerifiedBoot::verify`]; the rule that lets a boot explain a node's silence takes this and nothing
/// weaker (`alerts::explains_silence`), so a row any node token could write cannot silence another
/// node's `node-down` or its own (X-AR2-A2).
///
/// It is bound to its node where it is made AND where it is used: [`VerifiedBoot::node_id`] names the node whose key
/// opened it, and `alerts::evaluate_all` counts it only for that node's facts (X-DELTA-NODE6-6). It has no `Clone`: a copy
/// of a node's facts carries no proof (`alerts::BootProofs`). What it does not do, and the signed message does not
/// either: it carries no freshness (a genuine old row of the node, written again by a node token, verifies). Binding the
/// message to the boot id the heartbeat reports, or to a counter, is X-AR2-A2b's, with the `node_boot.sig` column.
///
/// The forms that must not compile, each with its error:
///
/// ```compile_fail,E0451
/// use azlin_proto::nodesig::{BootReport, VerifiedBoot};
/// # fn forge(report: BootReport) {
/// let _ = VerifiedBoot { report };
/// # }
/// ```
///
/// ```compile_fail,E0599
/// use azlin_proto::nodesig::VerifiedBoot;
/// # fn copy(proof: VerifiedBoot) {
/// let _ = proof.clone();
/// # }
/// ```
///
/// ```compile_fail,E0277
/// use azlin_proto::alerts::BootFacts;
/// use azlin_proto::nodesig::VerifiedBoot;
/// # fn promote(unsigned: BootFacts) {
/// let _: VerifiedBoot = unsigned.into();
/// # }
/// ```
///
/// The one door, which compiles:
///
/// ```
/// use azlin_proto::nodesig::{BootReport, NodeSignKey, NodeSigned, VerifiedBoot};
/// # fn open(signed: NodeSigned<BootReport>, key: NodeSignKey) {
/// let _proof = VerifiedBoot::verify(signed, &key);
/// # }
/// ```
#[derive(Debug, PartialEq, Eq)]
pub struct VerifiedBoot {
    report: BootReport,
}

impl VerifiedBoot {
    /// `signed`, when `key` is the key of the node the row names and the signature verifies under it.
    pub fn verify(
        signed: NodeSigned<BootReport>,
        key: &NodeSignKey,
    ) -> Result<VerifiedBoot, Refused> {
        signed
            .verify(key.node_id, &key.key)
            .map(|report| VerifiedBoot { report })
    }

    /// The node whose key opened the row.
    pub fn node_id(&self) -> u64 {
        self.report.node_id
    }

    /// What the node signed about its boot.
    pub fn boot(&self) -> &crate::alerts::BootFacts {
        &self.report.boot
    }
}

/// The statement the leader records a freeze with: `bucket`'s stored bytes sealed to its block's
/// key, as node `node_id` says it at `at` on its clock, with its signature over the
/// [`FrozenRecord`]. Written once (`insert or ignore`): a row already there is judged by
/// [`judge_frozen`], and the leader deletes one that does not verify and records again.
#[must_use]
pub fn frozen_insert(
    by: &impl HasStoreKeys,
    node_id: u64,
    bucket: &str,
    sealed: &str,
    at: UnixSecs<NodeClock>,
) -> Stmt {
    let record = FrozenRecord {
        node_id,
        bucket: bucket.to_string(),
        sealed: sealed.to_string(),
        at,
    };
    let sig = NodeSigned::sign(record, by).sig().to_string();
    Stmt::new(
        "insert or ignore into bucket_frozen(bucket, sealed, at, node_id, sig) values(?1, ?2, ?3, ?4, ?5)",
        crate::args![
            bucket,
            sealed,
            at.get(),
            i64::try_from(node_id).unwrap_or(-1),
            sig
        ],
    )
}

/// Why a `bucket_frozen` row is not taken ([`judge_frozen`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FrozenRefused {
    /// The row has no signer, time or signature: a row from before the columns, or a writer's.
    Unsigned,
    /// The row names a node whose key the reader does not know (it is none of the cluster's signed
    /// `nodes` rows).
    UnknownSigner,
    /// The signature does not verify under the named node's key, or the row names another node.
    Signature(Refused),
}

impl std::fmt::Display for FrozenRefused {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            FrozenRefused::Unsigned => f.write_str("the record carries no signature"),
            FrozenRefused::UnknownSigner => {
                f.write_str("the record is signed by a node the cluster does not list")
            }
            FrozenRefused::Signature(why) => write!(f, "{why}"),
        }
    }
}

/// The verdict on the `bucket_frozen` rows a node read.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FrozenJudged {
    /// The rows a node of the cluster signed, as signed: the only ones whose bytes count.
    pub verified: Vec<crate::control::FrozenBytes>,
    /// The bucket of each row that does not verify, and why: the leader deletes the row and
    /// records the freeze again (X-AR2-A9), and nobody counts its bytes meanwhile.
    pub refused: Vec<(String, FrozenRefused)>,
}

/// Judges the `bucket_frozen` rows `rows`: each is taken only when it names the node that signed it
/// (`node_id`), the time (`at`) and a signature, `signer_key` knows that node's `sign_pubkey` (the
/// reader looks it up in the cluster's master-signed `nodes` rows), and the signature verifies over
/// the bucket, the sealed bytes, the time and the node ([`FrozenRecord`]). So a row any node token
/// could write - a forged cutoff, another node's row claimed as the leader's, a row moved to another
/// bucket, bytes swapped under a good signature - is refused.
pub fn judge_frozen(
    rows: &[crate::control::FrozenBytes],
    signer_key: impl Fn(u64) -> Option<String>,
) -> FrozenJudged {
    let mut out = FrozenJudged::default();
    for row in rows {
        let (Some(node), Some(at), Some(sig)) = (
            row.node_id.and_then(|n| u64::try_from(n).ok()),
            row.at,
            row.sig.as_deref(),
        ) else {
            out.refused
                .push((row.bucket.clone(), FrozenRefused::Unsigned));
            continue;
        };
        let Some(key) = signer_key(node) else {
            out.refused
                .push((row.bucket.clone(), FrozenRefused::UnknownSigner));
            continue;
        };
        let record = FrozenRecord {
            node_id: node,
            bucket: row.bucket.clone(),
            sealed: row.sealed.clone(),
            at,
        };
        match NodeSigned::new(record, sig).verify(node, &key) {
            Ok(_) => out.verified.push(row.clone()),
            Err(why) => out
                .refused
                .push((row.bucket.clone(), FrozenRefused::Signature(why))),
        }
    }
    out
}

#[cfg(test)]
#[path = "tests/nodesig_tests.rs"]
mod tests;
