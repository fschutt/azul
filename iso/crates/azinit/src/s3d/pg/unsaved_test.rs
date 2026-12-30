use azlin_proto::receipt::Receipt;
use azlin_proto::rpc::Ping;
use futures::future::BoxFuture;
use openraft::CommittedLeaderId;

use super::*;

/// Metadata without a single chunk.
struct Empty;

impl Catalog for Empty {
    fn chunk(&self, _chunk: &[u8; 16]) -> BoxFuture<'_, Read<(u32, [u8; 32])>> {
        Box::pin(std::future::ready(Read::Absent))
    }

    fn receipts(&self, _chunk: &[u8; 16]) -> BoxFuture<'_, Read<Vec<Receipt>>> {
        Box::pin(std::future::ready(Read::Absent))
    }
}

/// A disk is gone, and a million chunks need a new shard. RED when the metadata is asked about every one of them, or
/// when the ones that nobody asked about are left out of the count.
#[tokio::test]
async fn beyond_the_bound_a_chunk_counts_without_a_question() {
    let unsaved = Unsaved::new(Freshness::UpToDate);
    for n in 0..MOST_ASKED {
        let counts = unsaved.counts(Some(&Empty), &[0; 16]).await;
        assert_eq!(counts, Counts::Unsaved, "question {n}");
    }
    for _ in 0..2 {
        let counts = unsaved.counts(Some(&Empty), &[0; 16]).await;
        assert_eq!(counts, Counts::Yes);
    }
}

/// What a member says of itself.
fn said(term: u64, applied: u64) -> Ping {
    Ping {
        term,
        applied,
        core: true,
        ..Ping::default()
    }
}

/// RED when a member that says nothing of its log is passed over or taken for one that is far behind: it may be the
/// leader that has just saved a file. So may one that is in another term.
#[test]
fn how_far_the_newest_member_is_needs_an_answer_of_each() {
    let of = |ping: Ping| PeerRaft::of(&ping);
    assert_eq!(newest(3, [of(said(3, 7)), of(said(3, 9))]), Some(9));
    assert_eq!(newest(3, []), Some(0), "a server that is alone");
    assert_eq!(newest(3, [of(said(3, 7)), None]), None, "no answer");
    let stopped = Ping {
        core: false,
        ..said(3, 0)
    };
    assert_eq!(newest(3, [of(said(3, 7)), of(stopped)]), None, "no core");
    assert_eq!(
        newest(3, [of(said(3, 7)), of(said(4, 7))]),
        None,
        "a newer term"
    );
    assert_eq!(
        newest(3, [of(said(3, 7)), of(said(2, 7))]),
        None,
        "an older term"
    );
}

/// The old leader saved a file with entry 100 and went down, and the others have applied 99. RED when a server that has
/// applied as much as every other one is up to date before the new leader's first entry, which comes after 100.
#[test]
fn an_entry_of_the_term_before_does_not_show_that_all_of_it_is_there() {
    let at = |term, index| Some(LogId::new(CommittedLeaderId::new(term, 1), index));
    assert!(!has_all(at(3, 99), 4, 99));
    assert!(has_all(at(4, 101), 4, 99));
    assert!(!has_all(at(4, 101), 4, 102), "a member is further");
    assert!(!has_all(None, 4, 0), "nothing applied yet");
}
