//! How an answer goes to the client, and how it stops.

use std::sync::Arc;

use azlin_wire::values::Told as Known;
use azlin_wire::verbs::{NodeSays, PingAnswer};

use super::super::names::Bucket;
use super::super::store::Way;
use super::super::test_bed::*;
use super::*;

/// Sends an object that says it has `length` bytes, out of these pieces.
async fn send(length: u64, pieces: Vec<Result<Bytes, NodeError>>) -> (Got, Result<Status, Gone>) {
    let bed = Bed::new();
    let share = Share::Of(Bucket::of(&ALICE));
    let size = ByteSize::new(length);
    let turn = bed.desk.turn(&share, Way::Out, size).await.unwrap();
    let mut pieces = pieces.into_iter();
    let first = pieces.next().unwrap().unwrap();
    let (more, rest) = mpsc::channel(8);
    for piece in pieces {
        more.try_send(piece).unwrap();
    }
    drop(more);
    let object = Object {
        share,
        first,
        rest,
        length,
        seat: (),
        turn,
    };
    let answer = PingAnswer {
        load: bed.desk.load(),
        says: NodeSays::Alive,
        time: Known::NotThere,
    };
    let mut got = Got::default();
    let said = tell(
        &Free::new(Arc::clone(&bed.desk)),
        Reply::object(answer, object),
        &mut got,
    )
    .await;
    assert_eq!(bed.desk.around().turns, 8, "a place was not given back");
    (got, said)
}

fn piece(length: usize) -> Result<Bytes, NodeError> {
    Ok(Bytes::from(vec![7; length]))
}

/// RED when an answer that breaks off ends like one that is whole: the device takes the half for the object.
#[tokio::test]
async fn an_object_that_breaks_off_does_not_look_whole() {
    let (got, said) = send(
        300,
        vec![piece(100), Err(NodeError::PieceCorrupt), piece(200)],
    )
    .await;
    assert_eq!(
        (said, got.whole, got.body.len()),
        (Err(Gone::Left), false, 100)
    );
    // nobody says why it ended
    let (got, said) = send(300, vec![piece(100), piece(100)]).await;
    assert_eq!(
        (said, got.whole, got.body.len()),
        (Err(Gone::Left), false, 200)
    );
    // more than its row says is no object either
    let (got, said) = send(300, vec![piece(200), piece(200)]).await;
    assert_eq!(
        (said, got.whole, got.body.len()),
        (Err(Gone::Left), false, 200)
    );
}

#[tokio::test]
async fn a_long_object_goes_out_in_pieces() {
    let (long, short) = (3 * PIECE + 5, 10);
    let length = (long + short) as u64;
    let (got, said) = send(length, vec![piece(long), piece(short)]).await;
    assert_eq!((said, got.whole), (Ok(Status::Ok), true));
    assert_eq!((got.body.len() as u64, got.longest), (length, PIECE));
}

/// RED when a body without an end fills the memory of the node.
#[tokio::test]
async fn a_small_body_has_a_limit() {
    let most = PIECE as u64 + 10;
    let long = vec![1; 10 * PIECE];
    let fits = &long[..PIECE + 10];
    let mut body = Given::of(fits, None);
    assert_eq!(whole(&mut body, most).await.unwrap(), fits);
    let mut body = Given::of(&long, None);
    let bytes = 2 * PIECE as u64;
    let too_long = Broke::Wrong(Bad::TooLong { bytes, most });
    // it stopped at the piece that was too much
    assert_eq!(whole(&mut body, most).await, Err(too_long));
}
