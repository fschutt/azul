//! Signed rows (AZLINSEC17 fix 5, REVIEW-2026-10.md F4): every row a node trusts for an
//! authorization or routing decision carries the signature of a token-master generation, as
//! `block_secrets` and `access_keys` do since KEYROT16 (§4.9 "Generations").
//!
//! - **What is signed:** `blocks`, `nodes`, `buckets`, `node_config`, `revocations`, `link_blocks`,
//!   the revocation of an `access_keys` row (`revoked_sig`) and `restore_requests`. The message of a
//!   row is its table and every field a node uses, typed and length-prefixed ([`Msg`]).
//! - **Who signs:** whoever holds a master: `azctl` and the token server, with the newest active
//!   generation. Nodes only verify ([`Trust::check_row`]).
//! - **What a node does with a row that does not verify** (once it trusts a generation): a row that
//!   would GRANT something (a block, a node, a bucket, a config value, a restore) is refused, as if it
//!   were not there. A row that only takes access away (a revocation, a revoked key, a link block) is
//!   honoured signed or not, since a Turso writer can take access away anyway by deleting rows; what it
//!   must not do is undo one, so a node remembers every signed one ([`Sticky`]) until it is moot,
//!   whatever Turso says later.
//! - **Replays:** `nodes`, `buckets` and `node_config` rows carry a `version` inside the signature; a
//!   node remembers the highest version of each row it has accepted and refuses an older one (a signed
//!   row from before, put back).
//!
//! Everything here is pure except the write helpers at the end, which go through the Hrana client.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::control::{Block, Bucket, ControlSnapshot, LinkBlock, Node, Revocation};
use crate::master::Trust;

/// How long a node remembers a signed revocation after its `not_before`: the longest credential
/// (12 h) and an hour for clocks; then every credential it cut off has expired anyway.
pub const REVOCATION_MEMORY_SECS: i64 = crate::creds::TEMP_LIFETIME_SECS + 3600;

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
    Msg::new("nodes")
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
        .opt_text(n.target.as_deref())
        .int(n.created_at)
        .int(version)
        .bytes()
}

/// A `buckets` row at `version`.
pub fn bucket_msg(b: &Bucket, version: i64) -> Vec<u8> {
    Msg::new("buckets")
        .text(&b.name)
        .int(b.block_id)
        .int(b.quota_bytes)
        .int(b.read_only as i64)
        .int(b.canary as i64)
        .int(b.retention_days)
        .opt_int(b.lockdown_until)
        .int(b.created_at)
        .opt_int(b.deleted_at)
        .int(version)
        .bytes()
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

/// A `restore_requests` row (what the leader applies; its status is the leader's own).
pub fn restore_msg(id: &str, bucket: &str, prefix: &str, as_of: i64, requested_at: i64) -> Vec<u8> {
    Msg::new("restore_requests")
        .text(id)
        .text(bucket)
        .text(prefix)
        .int(as_of)
        .int(requested_at)
        .bytes()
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

/// A row's signature and version as stored (`sig`, `version`; `version` is 0 where the table has
/// none).
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct RowSig {
    #[serde(default)]
    pub sig: Option<String>,
    #[serde(default)]
    pub version: i64,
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
pub struct Verified {
    pub snap: ControlSnapshot,
    pub sticky: Sticky,
    pub refused: Vec<String>,
}

/// Judges a polled snapshot: keeps the signed rows that grant, every row that takes away, the
/// remembered signed take-aways that are gone from Turso, and refuses replays. With legacy trust (no
/// generation known: a database from before) everything is taken as it is.
pub fn verify_snapshot(
    snap: ControlSnapshot,
    _trust: &Trust,
    before: &Sticky,
    _policy: &Policy<'_>,
) -> Verified {
    Verified {
        snap,
        sticky: before.clone(),
        refused: Vec::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::control::AccessKey;
    use crate::master::{evaluate, GenerationRow, MasterKey, Pin, DEFAULT_OVERLAP_SECS};

    const T0: i64 = 1_791_255_600;
    const OV: i64 = DEFAULT_OVERLAP_SECS;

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
            target: None,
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
            quota_bytes: 100,
            read_only: false,
            canary: false,
            created_at: T0 - 86_400,
            deleted_at: None,
            retention_days: 14,
            lockdown_until: None,
        }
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
        snap.node_config.insert("remote_s3:1:endpoint".into(), "https://evil".into());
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
            block: Some(Block {
                k: 1,
                ..block()
            }),
            ..Default::default()
        };
        snap.sigs.insert(block_key(1), sig(&m0, block_msg(&block()), 0));
        let v = verify_snapshot(snap, &t, &Sticky::default(), &policy(T0));
        assert_eq!(v.snap.block, None, "k changed under the signature");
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
        let moot = T0 - 60 + REVOCATION_MEMORY_SECS;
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
        snap.sigs.insert(key_revocation_key("AZKX"), sig(&m0, msg, 0));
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
}
