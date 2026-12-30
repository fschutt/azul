//! Who sent a cluster RPC. The link proves which server the client is ([`super::net`]), and the signed
//! rows name the node of the block with that id. Some requests name a node themselves: a raft
//! vote its candidate, an append or a snapshot its leader, a rebuilt piece or a cold move the slot
//! it is recorded in. That name must be the caller's own, so a node of the block can speak only
//! for itself. Any other name is refused and reported as a `cluster_identity` event.

use std::collections::BTreeMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use azlin_mesh::Id;
use azlin_proto::raft::{Origin, RaftRequest, Speaker};

/// What a connection proved about its client.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Peer {
    /// The server with this id: it proved that on the link, which was opened to a server of the list.
    Server(Id),
    /// A connection without proofs, as only tests open it. No request on it may name a node.
    Plain,
}

/// A request that names another node than the one that sent it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Mismatch {
    /// Which RPC it was (`raft vote`), for the event and the answer.
    pub rpc: &'static str,
    /// The node with the caller's id; none when no single node has it.
    pub caller: Option<u64>,
    /// The node the request names; none when it names a slot without a node.
    pub claimed: Option<u64>,
}

impl std::fmt::Display for Mismatch {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let rpc = self.rpc;
        match (self.caller, self.claimed) {
            (None, _) => write!(
                f,
                "refused {rpc}: the caller's id belongs to no single node of the block"
            ),
            (Some(c), None) => write!(f, "refused {rpc} from n{c}: it names no node of the block"),
            (Some(c), Some(n)) => write!(f, "refused {rpc} from n{c}: it speaks for n{n}"),
        }
    }
}

/// `Ok` when the node a request names (`claimed`) is the `caller` itself.
pub fn check(rpc: &'static str, caller: Option<u64>, claimed: Option<u64>) -> Result<(), Mismatch> {
    match (caller, claimed) {
        (Some(c), Some(n)) if c == n => Ok(()),
        _ => Err(Mismatch {
            rpc,
            caller,
            claimed,
        }),
    }
}

/// [`check`] for an RPC handler: a refusal is reported ([`Refusals::report`]) and becomes the 403
/// the caller gets.
pub fn admit(
    refusals: &Refusals,
    rpc: &'static str,
    caller: Option<u64>,
    claimed: Option<u64>,
) -> Result<(), (http::StatusCode, String)> {
    check(rpc, caller, claimed).map_err(|m| {
        refusals.report(&m);
        (http::StatusCode::FORBIDDEN, m.to_string())
    })
}

/// Whether a peer may have the leader log `req` (RF4, K12-1, R29): the authority table
/// ([`RaftRequest::origin`]) where a forwarded proposal comes in. `caller` is the node the
/// connection proved to be (none: an id that no single node has, or the plain connection of a test,
/// `proved` false); `is_member` says whether a node is in this metadata group;
/// `node_of_slot` names a slot's node. The leader's own ticks and the operator's orders are
/// never taken from a peer; a server's report of itself only from that server; anything else
/// only from a server of this group. Whether a session's commit or abort comes from the server
/// that opened it is checked at apply, where the session's row is.
pub fn authorize(
    refusals: &Refusals,
    caller: Option<u64>,
    proved: bool,
    req: &RaftRequest,
    is_member: impl Fn(u64) -> bool,
    node_of_slot: impl Fn(u32) -> Option<u64>,
) -> Result<(), (http::StatusCode, String)> {
    let kind = req.kind();
    match req.origin() {
        Origin::Leader | Origin::Operator => Err((
            http::StatusCode::FORBIDDEN,
            format!(
                "{kind} comes from the leader itself (its own ticks, or an operator's order it \
                 carries out), never from a peer"
            ),
        )),
        Origin::Reporter(Speaker::Slot(slot)) => admit(refusals, kind, caller, node_of_slot(slot)),
        Origin::Reporter(Speaker::Server(n)) => admit(refusals, kind, caller, Some(u64::from(n))),
        // the plain connections of the tests prove nobody: every caller there is the block's own
        Origin::Opener(_) | Origin::Member if !proved => Ok(()),
        Origin::Opener(_) | Origin::Member => match caller {
            Some(c) if is_member(c) => Ok(()),
            _ => {
                let m = Mismatch {
                    rpc: kind,
                    caller,
                    claimed: None,
                };
                refusals.report(&m);
                Err((
                    http::StatusCode::FORBIDDEN,
                    format!("refused {kind}: the caller is no server of this metadata group"),
                ))
            }
        },
    }
}

/// How often one caller's refusals of one RPC become an event.
const REPORT_EVERY: Duration = Duration::from_secs(60);
/// The most (rpc, caller) pairs remembered; past it the memory starts over.
const MAX_PAIRS: usize = 1024;

/// Turns refusals into `cluster_identity` events: the first of each (rpc, caller) pair in a
/// minute, with the count of the refusals since the last one. A broken or hostile peer that sends
/// a refused request in a loop cannot fill the event queue that goes to Turso.
#[derive(Debug, Default)]
pub struct Refusals {
    /// Per (rpc, caller): when the last event went out, and how many refusals came after it.
    /// At most [`MAX_PAIRS`] entries.
    seen: Mutex<BTreeMap<(&'static str, Option<u64>), (Instant, u64)>>,
}

impl Refusals {
    /// Counts `m` at `now`. `Some(n)` when it is to be reported, `n` being the refusals since the
    /// last report; `None` while the last report of the pair is younger than a minute.
    pub fn note(&self, m: &Mismatch, now: Instant) -> Option<u64> {
        let key = (m.rpc, m.caller);
        let mut seen = self.seen.lock().unwrap_or_else(|p| p.into_inner());
        if seen.len() >= MAX_PAIRS && !seen.contains_key(&key) {
            seen.clear();
        }
        match seen.get_mut(&key) {
            Some((last, count)) if now.saturating_duration_since(*last) < REPORT_EVERY => {
                *count = count.saturating_add(1);
                None
            }
            Some((last, count)) => {
                let since = *count;
                *last = now;
                *count = 0;
                Some(since)
            }
            None => {
                seen.insert(key, (now, 0));
                Some(0)
            }
        }
    }

    /// Logs `m` as a `cluster_identity` error event when [`Refusals::note`] says so.
    pub fn report(&self, m: &Mismatch) {
        let Some(since) = self.note(m, Instant::now()) else {
            return;
        };
        let more = match since {
            0 => String::new(),
            n => format!(" ({n} more since the last report)"),
        };
        crate::event!(
            log::Level::Error,
            "cluster_identity",
            "{m}{more}. A node may speak only for itself: either that node is compromised, or the \
             control snapshot here lags behind a node that took over a slot"
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use azlin_proto::raft::Locator;

    #[test]
    fn a_request_may_speak_only_for_the_node_that_sent_it() {
        assert!(check("raft vote", Some(2), Some(2)).is_ok());
        let other = check("raft vote", Some(2), Some(1)).unwrap_err();
        assert_eq!((other.caller, other.claimed), (Some(2), Some(1)));
        let said = other.to_string();
        assert!(
            said.contains("from n2") && said.contains("speaks for n1"),
            "{said}"
        );
        let nobody = check("raft append", None, Some(1));
        assert!(nobody.is_err(), "an id that no single node has");
        let empty = check("propose", Some(2), None);
        assert!(empty.is_err(), "a slot without a node");
        assert!(check("propose", None, None).is_err());
    }

    /// The block in these tests: members n1-n3, slot s held by node s + 10.
    fn ask(caller: Option<u64>, req: &RaftRequest) -> Result<(), (http::StatusCode, String)> {
        authorize(
            &Refusals::default(),
            caller,
            true,
            req,
            |n| (1..=3).contains(&n),
            |slot| Some(u64::from(slot) + 10),
        )
    }

    fn loc() -> Locator {
        Locator {
            disk: "azlin-data0".into(),
            volume: 1,
            offset: 0,
            len: 10,
            blake3: [0; 32],
        }
    }

    /// K12-1 (R29, RF4): `/rpc/propose` takes no entry the authority table gives the leader
    /// alone from any peer, a member of the group included: a forwarded `GcDone { before:
    /// i64::MAX }` emptied every server's delete queues at once, a forwarded `Restore` (an
    /// operator's order) tombstoned what a drive wrote since, a `Retention` with a window of
    /// `i64::MAX` purged every deleted version.
    #[test]
    fn k12_1_a_peer_s_leader_only_entry_is_refused_at_the_propose_rpc() {
        let leader_only = [
            RaftRequest::GcDone { before: i64::MAX },
            RaftRequest::Restore {
                bucket: "b".into(),
                prefix: String::new(),
                as_of: 0,
                at: 0,
            },
            RaftRequest::Retention {
                at: 0,
                uploads_before: 0,
                cold_before: 0,
                purge: vec![("b".into(), i64::MAX)],
            },
            RaftRequest::BucketPurge {
                bucket: "b".into(),
                at: 0,
            },
            RaftRequest::FoundGroup { id: "g".into() },
            RaftRequest::Noop,
        ];
        for req in &leader_only {
            let r = ask(Some(2), req);
            assert!(
                matches!(r, Err((http::StatusCode::FORBIDDEN, _))),
                "K12-1: a member's {} is applied as sent: {r:?}",
                req.kind()
            );
        }
        // a client's write any member forwards still goes through
        let write = RaftRequest::Delete {
            bucket: "b".into(),
            key: "k".into(),
            at: 0,
            if_match: None,
        };
        assert!(
            ask(Some(2), &write).is_ok(),
            "a member forwards a client's write"
        );
    }

    /// K12-1 (RF4): a server reports only for itself, and only a server of this metadata group
    /// forwards a write: a key of another block's server, or one no single node has, is refused.
    #[test]
    fn k12_1_a_report_speaks_only_for_its_sender_and_a_write_comes_only_from_the_group() {
        let rebuilt = RaftRequest::PieceRelocated {
            chunk_id: [1; 16],
            slot: 3,
            locator: Some(loc()),
        };
        assert!(ask(Some(13), &rebuilt).is_ok(), "slot 3's own node");
        assert!(ask(Some(2), &rebuilt).is_err(), "another slot's node");
        let moved = RaftRequest::ColdMoved {
            slot: 2,
            moves: vec![([1; 16], loc())],
        };
        assert!(ask(Some(12), &moved).is_ok());
        assert!(ask(Some(13), &moved).is_err());
        let missing = RaftRequest::PieceRelocated {
            chunk_id: [1; 16],
            slot: 3,
            locator: None,
        };
        assert!(
            ask(Some(2), &missing).is_ok(),
            "a reader marks another slot's piece missing"
        );
        let report = RaftRequest::DrainAdvice {
            reporter: 2,
            at: 0,
            disks: vec![4],
        };
        assert!(ask(Some(2), &report).is_ok());
        assert!(ask(Some(3), &report).is_err(), "n3 speaking for n2");
        let write = RaftRequest::Delete {
            bucket: "b".into(),
            key: "k".into(),
            at: 0,
            if_match: None,
        };
        assert!(ask(Some(9), &write).is_err(), "a server of another group");
        assert!(ask(None, &write).is_err(), "a key no single node has");
        // the simulation's plain connections prove nobody, and its callers are the block's own
        let plain = authorize(
            &Refusals::default(),
            None,
            false,
            &write,
            |_| false,
            |_| None,
        );
        assert!(plain.is_ok(), "{plain:?}");
    }

    /// Which variant `r` is, as a number: the match has no `_` arm, so a new variant does not
    /// compile until it is listed here, and [`every_variant`] must then name it (the test checks).
    fn variant_index(r: &RaftRequest) -> usize {
        match r {
            RaftRequest::Put { .. } => 0,
            RaftRequest::Delete { .. } => 1,
            RaftRequest::MultipartCreate { .. } => 2,
            RaftRequest::PartPut { .. } => 3,
            RaftRequest::MultipartComplete { .. } => 4,
            RaftRequest::MultipartAbort { .. } => 5,
            RaftRequest::PieceRelocated { .. } => 6,
            RaftRequest::BucketPurge { .. } => 7,
            RaftRequest::Restore { .. } => 8,
            RaftRequest::Retention { .. } => 9,
            RaftRequest::ColdMoved { .. } => 10,
            RaftRequest::Noop => 11,
            RaftRequest::SessionOpen { .. } => 12,
            RaftRequest::SessionAbort { .. } => 13,
            RaftRequest::Commit { .. } => 14,
            RaftRequest::PartCommit { .. } => 15,
            RaftRequest::Liveness { .. } => 16,
            RaftRequest::FoundGroup { .. } => 17,
            RaftRequest::Charged { .. } => 18,
            RaftRequest::GcDone { .. } => 19,
            RaftRequest::DrainAdvice { .. } => 20,
            RaftRequest::DeleteMoved { .. } => 21,
            RaftRequest::PutIfMoved { .. } => 22,
            RaftRequest::Proposed { .. } => 23,
            RaftRequest::PurgeBucketPage { .. } => 24,
            RaftRequest::RetentionPage { .. } => 25,
            RaftRequest::RestorePage { .. } => 26,
            RaftRequest::PutIfAbsent { .. } => 27,
            RaftRequest::PieceMissing { .. } => 28,
            RaftRequest::Batch { .. } => 29,
            RaftRequest::Registry { .. } => 30,
            RaftRequest::Asked { .. } => 31,
        }
    }

    /// One entry of every variant, with what the authority table must say of a peer's proposal
    /// of it: "leader" (never from a peer), "slot 3" (only slot 3's node, n13), "server 2" (only
    /// n2), "member" (any server of the group). Written out by hand, not read from the table.
    fn every_variant() -> Vec<(RaftRequest, &'static str)> {
        use azlin_proto::raft::{ObjectMeta, PartMeta, Proof, QuotaCheck, StoredBytes};
        let q = QuotaCheck::Enforce(StoredBytes(1));
        let b = || "b".to_string();
        let put = || RaftRequest::Put {
            bucket: b(),
            key: "k".into(),
            meta: ObjectMeta::default(),
            if_match: None,
            if_none_match_any: false,
            quota: q,
        };
        let part = || PartMeta {
            number: 1,
            size: azlin_proto::units::ByteSize::new(1),
            etag: "e".into(),
            chunks: Vec::new(),
            at: 0,
        };
        let proof = || Proof {
            session: [1; 16],
            ..Default::default()
        };
        vec![
            (put(), "member"),
            (
                RaftRequest::Delete {
                    bucket: b(),
                    key: "k".into(),
                    at: 0,
                    if_match: None,
                },
                "member",
            ),
            (
                RaftRequest::MultipartCreate {
                    bucket: b(),
                    key: "k".into(),
                    upload_id: "u".into(),
                    content_type: None,
                    user_meta: Vec::new(),
                    at: 0,
                },
                "member",
            ),
            (
                RaftRequest::PartPut {
                    bucket: b(),
                    upload_id: "u".into(),
                    part: part(),
                    quota: q,
                },
                "member",
            ),
            (
                RaftRequest::MultipartComplete {
                    bucket: b(),
                    key: "k".into(),
                    upload_id: "u".into(),
                    parts: Vec::new(),
                    at: 0,
                    if_match: None,
                    if_none_match_any: false,
                    quota: q,
                },
                "member",
            ),
            (
                RaftRequest::MultipartAbort {
                    bucket: b(),
                    upload_id: "u".into(),
                    at: 0,
                },
                "member",
            ),
            (
                RaftRequest::PieceRelocated {
                    chunk_id: [1; 16],
                    slot: 3,
                    locator: Some(loc()),
                },
                "slot 3",
            ),
            (RaftRequest::BucketPurge { bucket: b(), at: 0 }, "leader"),
            (
                RaftRequest::Restore {
                    bucket: b(),
                    prefix: String::new(),
                    as_of: 0,
                    at: 0,
                },
                "leader",
            ),
            (
                RaftRequest::Retention {
                    at: 0,
                    uploads_before: 0,
                    cold_before: 0,
                    purge: vec![(b(), i64::MAX)],
                },
                "leader",
            ),
            (
                RaftRequest::ColdMoved {
                    slot: 3,
                    moves: vec![([1; 16], loc())],
                },
                "slot 3",
            ),
            (RaftRequest::Noop, "leader"),
            (
                RaftRequest::SessionOpen {
                    bucket: b(),
                    session: [1; 16],
                    nonce: [1; 32],
                    reserved: 1,
                    chunk_limit: 1,
                    ttl_secs: 1,
                    at: 0,
                    quota: q,
                    replaces: None,
                },
                "member",
            ),
            (
                RaftRequest::SessionAbort {
                    session: [1; 16],
                    at: 0,
                },
                "member",
            ),
            (
                RaftRequest::Commit {
                    bucket: b(),
                    key: "k".into(),
                    meta: ObjectMeta::default(),
                    if_match: None,
                    if_none_match_any: false,
                    quota: q,
                    proof: proof(),
                },
                "member",
            ),
            (
                RaftRequest::PartCommit {
                    bucket: b(),
                    upload_id: "u".into(),
                    part: part(),
                    quota: q,
                    proof: proof(),
                },
                "member",
            ),
            (
                RaftRequest::Liveness {
                    reporter: 2,
                    at: 0,
                    entries: Vec::new(),
                },
                "server 2",
            ),
            (RaftRequest::FoundGroup { id: "g".into() }, "leader"),
            (
                RaftRequest::Charged {
                    share: "s".into(),
                    cap_bytes: 1,
                    inner: Box::new(put()),
                },
                "member",
            ),
            (RaftRequest::GcDone { before: i64::MAX }, "leader"),
            (
                RaftRequest::DrainAdvice {
                    reporter: 2,
                    at: 0,
                    disks: vec![4],
                },
                "server 2",
            ),
            (
                RaftRequest::DeleteMoved {
                    bucket: b(),
                    key: "k".into(),
                    at: 0,
                },
                "member",
            ),
            (
                RaftRequest::PutIfMoved {
                    inner: Box::new(put()),
                },
                "member",
            ),
            (
                RaftRequest::Proposed {
                    id: [1; 16],
                    from: 2,
                    at: 0,
                    inner: Box::new(RaftRequest::GcDone { before: i64::MAX }),
                },
                "leader",
            ),
            (
                RaftRequest::PurgeBucketPage {
                    bucket: b(),
                    at: 0,
                    limit: 1,
                },
                "leader",
            ),
            (
                RaftRequest::RetentionPage {
                    at: 0,
                    uploads_before: 0,
                    cold_before: 0,
                    purge: vec![(b(), i64::MAX)],
                    limit: 1,
                },
                "leader",
            ),
            (
                RaftRequest::RestorePage {
                    bucket: b(),
                    prefix: String::new(),
                    as_of: 0,
                    at: 0,
                    after: None,
                    limit: 1,
                },
                "leader",
            ),
            (
                RaftRequest::PutIfAbsent {
                    inner: Box::new(put()),
                },
                "member",
            ),
            // any reader marks a piece missing; the leader sets its k (a peer's k = 0 counts
            // for nothing)
            (
                RaftRequest::PieceMissing {
                    chunk_id: [1; 16],
                    slot: 0,
                    k: 0,
                },
                "member",
            ),
        ]
    }

    /// K12-1 (TESTREVIEW27): every Raft entry variant says who may propose it, and
    /// `/rpc/propose` holds a peer to it: a leader-only entry (a peer's GcDone { before:
    /// i64::MAX }, a peer's Restore, a Retention purging everything) is refused from every peer,
    /// a report is taken only from the server it names, a client's write only from a server of
    /// the group; a share's write (Charged) and a move's late write (PutIfMoved) are their
    /// inner write's. A kept quota exemption, a share's write into another bucket and an abort
    /// of another server's session are refused where their facts are: stamp_quota
    /// (`k12_1_a_peer_s_quota_exemption_is_not_kept`), share_write_fits
    /// (`k12_1_a_share_s_write_stays_in_its_bucket_and_prefix`) and apply
    /// (`k12_1_a_session_is_aborted_only_by_the_server_that_opened_it`).
    #[test]
    fn every_raft_entry_names_who_may_propose_it() {
        let all = every_variant();
        let mut seen: Vec<usize> = all.iter().map(|(r, _)| variant_index(r)).collect();
        seen.sort_unstable();
        seen.dedup();
        assert_eq!(
            seen,
            (0..=28).collect::<Vec<_>>(),
            "one example of every variant"
        );
        for (req, who) in &all {
            let kind = req.kind();
            match *who {
                "leader" => {
                    for caller in [Some(1), Some(2), Some(3), Some(13)] {
                        assert!(
                            ask(caller, req).is_err(),
                            "{kind} taken from a peer {caller:?}"
                        );
                    }
                }
                "slot 3" => {
                    assert!(ask(Some(13), req).is_ok(), "{kind} from slot 3's node");
                    assert!(ask(Some(2), req).is_err(), "{kind} from another node");
                }
                "server 2" => {
                    assert!(ask(Some(2), req).is_ok(), "{kind} from n2 itself");
                    assert!(ask(Some(3), req).is_err(), "{kind} from n3 about n2");
                }
                "member" => {
                    assert!(ask(Some(2), req).is_ok(), "{kind} from a member");
                    assert!(
                        ask(Some(9), req).is_err(),
                        "{kind} from another group's server"
                    );
                    assert!(
                        ask(None, req).is_err(),
                        "{kind} from a key of no single node"
                    );
                }
                other => panic!("{other}"),
            }
        }
    }

    #[test]
    fn a_flood_of_refused_requests_is_one_event_a_minute_per_caller_with_the_count() {
        let r = Refusals::default();
        let m = Mismatch {
            rpc: "raft vote",
            caller: Some(2),
            claimed: Some(1),
        };
        let t = Instant::now();
        assert_eq!(r.note(&m, t), Some(0), "the first one is reported");
        for i in 1..=100 {
            assert_eq!(r.note(&m, t + Duration::from_millis(i)), None, "{i}");
        }
        let other = Mismatch {
            caller: Some(3),
            ..m.clone()
        };
        assert_eq!(
            r.note(&other, t),
            Some(0),
            "another caller has its own minute"
        );
        let later = r.note(&m, t + Duration::from_secs(61));
        assert_eq!(later, Some(100), "a minute later, with the count since");
        assert_eq!(r.note(&m, t + Duration::from_secs(62)), None);
    }
}
