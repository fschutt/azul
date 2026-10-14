//! Who sent a cluster RPC. The mutual TLS handshake proves which key the client holds, and the
//! pins name the node of the block with that key. Some requests name a node themselves: a raft
//! vote its candidate, an append or a snapshot its leader, a rebuilt piece or a cold move the slot
//! it is recorded in. That name must be the caller's own, so a node of the block can speak only
//! for itself. Any other name is refused and reported as a `cluster_identity` event.

use std::collections::BTreeMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use azlin_proto::raft::RaftRequest;

/// What a connection proved about its client.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Peer {
    /// The Ed25519 key of the client's certificate; the pins checked it during the handshake.
    Key([u8; 32]),
    /// A connection without TLS. It proves nothing, so no request on it may name a node.
    Plain,
}

/// A request that names another node than the one that sent it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Mismatch {
    /// Which RPC it was (`raft vote`), for the event and the answer.
    pub rpc: &'static str,
    /// The node the pins name for the caller's key; none when no single node has that key.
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
                "refused {rpc}: the caller's key belongs to no single node of the block"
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

/// The slot whose own node alone may propose `req`. A rebuilt piece's new locator and cold moves
/// are recorded by the node that holds the piece. Other entries name no sender: any node of the
/// block forwards client writes to the leader, and any reader that finds a piece missing marks it
/// (the leader keeps k locators per chunk, whoever asks).
pub fn slot_claim(req: &RaftRequest) -> Option<u32> {
    match req {
        RaftRequest::PieceRelocated {
            slot,
            locator: Some(_),
            ..
        }
        | RaftRequest::ColdMoved { slot, .. } => Some(*slot),
        _ => None,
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
        assert!(nobody.is_err(), "a key the pins name for no single node");
        let empty = check("propose", Some(2), None);
        assert!(empty.is_err(), "a slot without a node");
        assert!(check("propose", None, None).is_err());
    }

    #[test]
    fn only_a_slot_s_own_node_records_a_rebuilt_piece_or_cold_moves_and_anyone_may_mark_a_piece_missing(
    ) {
        let loc = Locator {
            disk: "azlin-data0".into(),
            volume: 1,
            offset: 0,
            len: 10,
            blake3: [0; 32],
        };
        let rebuilt = RaftRequest::PieceRelocated {
            chunk_id: [1; 16],
            slot: 3,
            locator: Some(loc.clone()),
        };
        assert_eq!(slot_claim(&rebuilt), Some(3));
        let moved = RaftRequest::ColdMoved {
            slot: 2,
            moves: vec![([1; 16], loc)],
        };
        assert_eq!(slot_claim(&moved), Some(2));
        let missing = RaftRequest::PieceRelocated {
            chunk_id: [1; 16],
            slot: 3,
            locator: None,
        };
        assert_eq!(
            slot_claim(&missing),
            None,
            "a reader marks another slot's piece missing"
        );
        let write = RaftRequest::Delete {
            bucket: "b".into(),
            key: "k".into(),
            at: 0,
            if_match: None,
        };
        assert_eq!(slot_claim(&write), None, "client writes come from any node");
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
