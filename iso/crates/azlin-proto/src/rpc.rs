//! Internal RPC between the nodes of a block (§4.1 `cluster`): HTTP/2 on a link of `libs/mesh`, on which both nodes have proved who they are.
//!
//! Paths (bodies are postcard unless noted):
//! - `PUT  /rpc/piece`        headers `x-chunk`, `x-slot`, `x-blake3`; raw body -> `Locator`
//! - `POST /rpc/piece/get`    `Locator` -> raw piece bytes (verified against the locator's BLAKE3)
//! - `POST /rpc/propose`      `RaftRequest`, then its request id -> `ProposeReply` (the leader applies it)
//! - `POST /rpc/meta/get`     `MetaGet` -> `Option<ObjectMeta>` (linearizable, at the leader)
//! - `POST /rpc/meta/list`    `MetaList` -> `ListPage`
//! - `POST /rpc/meta/upload`  `UploadGet` -> `Option<UploadMeta>`
//! - `POST /raft/append`, `/raft/vote`, `/raft/snapshot`: openraft messages
//! - `GET  /rpc/ping`         -> `Ping`

use serde::{Deserialize, Serialize};

use crate::raft::{ListPage, ObjectMeta, PartMeta, RaftRequest, RaftResponse};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MetaGet {
    pub bucket: String,
    pub key: String,
    /// Include tombstoned versions (restore, repair).
    pub include_deleted: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MetaList {
    pub bucket: String,
    pub prefix: String,
    pub delimiter: Option<String>,
    pub start_after: Option<String>,
    pub max_keys: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UploadGet {
    pub bucket: String,
    pub upload_id: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UploadMeta {
    pub key: String,
    pub content_type: Option<String>,
    pub user_meta: Vec<(String, String)>,
    pub created_at: i64,
    pub parts: Vec<PartMeta>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum ProposeReply {
    Applied(RaftResponse),
    /// Not the leader: retry there (`None` while an election is running).
    NotLeader {
        leader: Option<u64>,
    },
    /// Refused for now (the delete throttle, D42): the client sees 503 SlowDown. Nothing of it
    /// applies.
    Unavailable(String),
    Error(String),
    /// Logged, or maybe, with no answer in time (ARCH27 K6): it may still apply, so the node that
    /// forwarded it never proposes it again as if it had not been. The client sees 503 too.
    /// Last, so a node from before decodes every other answer; this one it fails to decode, which
    /// it handles as before.
    MaybeApplied(String),
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Propose {
    pub request: RaftRequest,
}

impl Propose {
    /// What a proposer sends (RF4): the request, then the request id it drew, the bytes of
    /// `(request, id)`. A leader of a release before the ids reads the request alone (postcard
    /// leaves what follows a value unread); a leader that knows them reads both.
    pub fn encode_with_id(request: &RaftRequest, id: [u8; 16]) -> Vec<u8> {
        encode(&(request, id))
    }

    /// A proposal and its request id: none from a proposer of a release before the ids, which
    /// sends the request alone.
    pub fn decode_with_id(b: &[u8]) -> Result<(RaftRequest, Option<[u8; 16]>), String> {
        let (request, rest): (RaftRequest, &[u8]) =
            postcard::take_from_bytes(b).map_err(|e| format!("decode: {e}"))?;
        if rest.is_empty() {
            return Ok((request, None));
        }
        let id: [u8; 16] = decode(rest)?;
        Ok((request, Some(id)))
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MetaReply {
    pub meta: Option<ObjectMeta>,
    pub deleted_at: Option<i64>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct Ping {
    pub node_id: u64,
    pub release: String,
    pub leader: Option<u64>,
    pub term: u64,
    pub applied: u64,
    pub ready: bool,
    pub draining: bool,
    /// The Raft protocol the node speaks (`raft::PROTOCOL`), after `draining`: a release from
    /// before it stops reading there and never sees it, and one that sent none reads as
    /// `raft::PROTOCOL_BASE` ([`Ping::decode`]).
    pub protocol: u32,
    /// Whether a Raft core runs on the node, last. A node whose core did not start stays up and
    /// answers pings (it serves shards), but its `leader`, `term` and `applied` above are the
    /// empty ones of a core that is not there, not those of a node that never had a log: a
    /// newcomer that read them as "pristine" formed a second group beside the real one
    /// (REVIEW28-delta X-DELTA-NODE-DATA-10). A release from before it never sees the field, and
    /// one that sent none reads as `true` ([`Ping::decode`]): those releases ended the process
    /// when their core did not start, so an answer from one is an answer of a core. `Default` is
    /// `false`, the side that says nothing.
    pub core: bool,
}

/// [`Ping`] as releases before the protocol field send it.
#[derive(Deserialize)]
struct PingBase {
    node_id: u64,
    release: String,
    leader: Option<u64>,
    term: u64,
    applied: u64,
    ready: bool,
    draining: bool,
}

impl Ping {
    /// A ping's answer from any release: one without the protocol speaks
    /// `raft::PROTOCOL_BASE`, one without the `core` field has a core (the releases before it
    /// ended the process when their core did not start).
    pub fn decode(b: &[u8]) -> Result<Ping, String> {
        let (base, rest): (PingBase, &[u8]) =
            postcard::take_from_bytes(b).map_err(|e| format!("decode: {e}"))?;
        let (protocol, core) = if rest.is_empty() {
            (crate::raft::PROTOCOL_BASE, true)
        } else {
            let (protocol, rest): (u32, &[u8]) =
                postcard::take_from_bytes(rest).map_err(|e| format!("decode: {e}"))?;
            let core = if rest.is_empty() {
                true
            } else {
                postcard::from_bytes(rest).map_err(|e| format!("decode: {e}"))?
            };
            (protocol, core)
        };
        Ok(Ping {
            node_id: base.node_id,
            release: base.release,
            leader: base.leader,
            term: base.term,
            applied: base.applied,
            ready: base.ready,
            draining: base.draining,
            protocol,
            core,
        })
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ListReply {
    pub page: ListPage,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RpcError {
    pub message: String,
}

/// postcard of `v`. The RPC types derive `Serialize`, which into a `Vec` fails only without
/// memory; changing the signature would move every caller in azinit, so the one invariant stays.
#[allow(clippy::expect_used)]
pub fn encode<T: Serialize>(v: &T) -> Vec<u8> {
    postcard::to_allocvec(v).expect("postcard encodes")
}

pub fn decode<'a, T: Deserialize<'a>>(b: &'a [u8]) -> Result<T, String> {
    postcard::from_bytes(b).map_err(|e| format!("decode: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The ping as releases before the protocol field encode it.
    #[derive(Serialize, Deserialize, Debug, PartialEq)]
    struct OldPing {
        node_id: u64,
        release: String,
        leader: Option<u64>,
        term: u64,
        applied: u64,
        ready: bool,
        draining: bool,
    }

    /// M48: a ping carries the Raft protocol its node speaks, and nodes of either release read
    /// each other's pings: an old node's says nothing and reads as the base protocol, a new
    /// node's carries the field last, which an old node never reads.
    #[test]
    fn pings_of_old_and_new_releases_read_both_ways() {
        let old = OldPing {
            node_id: 3,
            release: "1.4.0".into(),
            leader: Some(1),
            term: 7,
            applied: 99,
            ready: true,
            draining: false,
        };
        let p = Ping::decode(&encode(&old)).unwrap();
        assert_eq!((p.node_id, p.term, p.applied), (3, 7, 99));
        assert_eq!(p.protocol, crate::raft::PROTOCOL_BASE);
        let new = Ping {
            node_id: 2,
            release: "1.5.0".into(),
            leader: None,
            term: 8,
            applied: 120,
            ready: false,
            draining: true,
            protocol: 7,
            core: true,
        };
        let back = Ping::decode(&encode(&new)).unwrap();
        assert_eq!(back.protocol, 7);
        assert_eq!((back.node_id, back.draining), (2, true));
        let seen_by_old: OldPing = decode(&encode(&new)).unwrap();
        assert_eq!(seen_by_old.applied, 120);
        assert!(Ping::decode(&[1, 2]).is_err(), "a cut-off ping");
    }

    /// The ping as the releases between the protocol field and the core field encode it.
    #[derive(Serialize, Deserialize, Debug, PartialEq)]
    struct PingBeforeCore {
        node_id: u64,
        release: String,
        leader: Option<u64>,
        term: u64,
        applied: u64,
        ready: bool,
        draining: bool,
        protocol: u32,
    }

    /// REVIEW28-delta X-DELTA-NODE-DATA-10: a ping says whether a Raft core runs, after the
    /// protocol. Releases from before it send nothing there and read as having a core (they ended
    /// the process when theirs did not start); a release that does not know the field reads past
    /// it; a node without a core says so, and `Default` says so too.
    #[test]
    fn review28_delta_node_data_10_a_ping_says_whether_a_core_runs_and_older_releases_read_past_it()
    {
        let mid = PingBeforeCore {
            node_id: 3,
            release: "1.5.0".into(),
            leader: Some(1),
            term: 7,
            applied: 99,
            ready: true,
            draining: false,
            protocol: 6,
        };
        let from_mid = Ping::decode(&encode(&mid)).unwrap();
        assert_eq!((from_mid.protocol, from_mid.core), (6, true));
        let coreless = Ping {
            node_id: 2,
            release: "1.6.0".into(),
            leader: None,
            term: 0,
            applied: 0,
            ready: false,
            draining: false,
            protocol: 7,
            core: false,
        };
        let back = Ping::decode(&encode(&coreless)).unwrap();
        assert!(!back.core, "a node without a core says so");
        assert_eq!((back.protocol, back.node_id), (7, 2));
        let seen_by_mid: PingBeforeCore = decode(&encode(&coreless)).unwrap();
        assert_eq!((seen_by_mid.protocol, seen_by_mid.term), (7, 0));
        let seen_by_base: OldPing = decode(&encode(&coreless)).unwrap();
        assert_eq!(seen_by_base.node_id, 2);
        // a core byte that is no bool is an answer that does not read
        let mut torn = encode(&coreless);
        *torn.last_mut().unwrap() = 9;
        assert!(Ping::decode(&torn).is_err());
        assert!(!Ping::default().core, "the default says nothing of a core");
    }

    /// RF4 (K2-3): a proposal carries its request id after the request. A leader of the release
    /// before reads the request alone; a leader that knows the ids reads both, and reads an
    /// older proposer's request as one without an id.
    #[test]
    fn rf4_a_proposal_s_request_id_follows_it_and_older_leaders_read_past_it() {
        let req = RaftRequest::Delete {
            bucket: "b".into(),
            key: "k".into(),
            at: 5,
            if_match: None,
        };
        let id = [9u8; 16];
        let bytes = Propose::encode_with_id(&req, id);
        let old: Propose = decode(&bytes).unwrap();
        assert_eq!(old.request, req, "an older leader reads the request");
        assert_eq!(
            Propose::decode_with_id(&bytes).unwrap(),
            (req.clone(), Some(id))
        );
        let from_old = encode(&Propose {
            request: req.clone(),
        });
        assert_eq!(Propose::decode_with_id(&from_old).unwrap(), (req, None));
        assert!(
            Propose::decode_with_id(&bytes[..bytes.len() - 3]).is_err(),
            "a cut-off id"
        );
    }
}
