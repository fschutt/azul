use azlin_proto::receipt::Receipt;
use futures::future::BoxFuture;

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

/// RED when a member that does not answer is passed over: it may be the leader that has just saved a file.
#[test]
fn how_far_the_newest_member_is_needs_an_answer_of_each() {
    assert_eq!(newest([Some(7), Some(9), Some(8)]), Some(9));
    assert_eq!(newest([Some(7), None, Some(8)]), None);
    assert_eq!(newest([]), Some(0), "a server that is alone");
}
