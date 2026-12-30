use tokio::io::duplex;

use super::*;

fn frame(kind: u8, bytes: &[u8]) -> Vec<u8> {
    let length = u32::try_from(bytes.len()).unwrap().to_be_bytes();
    [&[kind], &length[..], bytes].concat()
}

#[tokio::test]
async fn what_one_side_writes_the_other_one_reads() {
    let (mut to, from) = duplex(1000);
    let long = vec![7u8; 3 * SMALL];
    let sent = async {
        write(&mut to, Asks::Question, b"how much?").await.unwrap();
        write(&mut to, Asks::Piece, &long).await.unwrap();
        write(&mut to, Asks::End, b"").await.unwrap();
        drop(to);
    };
    let read = async {
        let mut from = Reader::new(from);
        assert_eq!(from.kind().await, Ok(Asks::Question));
        assert_eq!(from.whole(9).await.unwrap(), b"how much?");
        assert_eq!(from.kind().await, Ok(Asks::Piece));
        let mut came = Vec::new();
        while let Some(piece) = from.some(100).await.unwrap() {
            assert!(!piece.is_empty() && piece.len() <= 100);
            came.extend(piece);
        }
        assert_eq!(came, long);
        assert_eq!(from.kind().await, Ok(Asks::End));
        assert_eq!(from.some(100).await, Ok(None));
        assert_eq!(from.kind::<Asks>().await, Err(Lost::Gone));
    };
    tokio::join!(sent, read);
}

/// A verb that waits for a body one second at a time gives the call up each time. What came until then must not be lost.
#[tokio::test]
async fn a_call_that_was_given_up_loses_no_byte() {
    let bytes = [frame(2, b"abc"), frame(3, b"")].concat();
    let (mut to, from) = duplex(1000);
    let mut from = Reader::new(from);
    let mut said = Vec::new();
    for byte in bytes {
        to.write_all(&[byte]).await.unwrap();
        if from.left > 0 {
            said.extend(from.some(10).await.unwrap().unwrap());
            continue;
        }
        // it takes the byte that is there, waits for the next one, and is given up
        tokio::select! {
            biased;
            kind = from.kind::<Asks>() => said.push(kind.unwrap().byte()),
            () = tokio::task::yield_now() => {}
        }
    }
    assert_eq!(said, [2, b'a', b'b', b'c', 3]);
}

#[tokio::test]
async fn words_that_are_none_are_refused() {
    let read = |bytes: Vec<u8>| async move {
        let mut from = Reader::new(bytes.as_slice());
        let kind = from.kind::<Asks>().await;
        (kind, from.whole(3).await)
    };
    let (kind, _) = read(frame(0, b"")).await;
    assert!(matches!(kind, Err(Lost::Wrong(_))));
    let (kind, _) = read(frame(5, b"")).await;
    assert!(matches!(kind, Err(Lost::Wrong(_))));
    // no memory is taken for a length that somebody made up
    let (kind, _) = read([&[2][..], &u32::MAX.to_be_bytes()].concat()).await;
    assert!(matches!(kind, Err(Lost::Wrong(_))));
    let (kind, bytes) = read(frame(1, b"four")).await;
    assert_eq!(kind, Ok(Asks::Question));
    assert!(matches!(bytes, Err(Lost::Wrong(_))));
    // it ends in the middle
    let (kind, bytes) = read(frame(1, b"abc")[..7].to_vec()).await;
    assert_eq!((kind, bytes), (Ok(Asks::Question), Err(Lost::Gone)));
}

#[test]
fn what_the_door_does_next_is_read_back() {
    for next in [
        After::Same,
        After::Known,
        After::End(Status::Ok),
        After::End(Status::Overloaded),
        After::End(Status::Revoked),
    ] {
        assert_eq!(read_after(&after(next)), Ok(next));
    }
    let no_status = [2, 0xff, 0xff];
    for wrong in [&[][..], &[0], &[3, 0, 0], &[0, 1, 0], &no_status, &[0; 4]] {
        assert!(read_after(wrong).is_err(), "{wrong:?}");
    }
}

#[test]
fn why_a_body_ends_is_read_back() {
    let too_long = Bad::TooLong {
        bytes: 1 << 40,
        most: 300,
    };
    for why in [
        Broke::Gone(Gone::Left),
        Broke::Gone(Gone::TooSlow),
        Broke::Wrong(Bad::CutOff),
        Broke::Wrong(Bad::Body),
        Broke::Wrong(too_long),
    ] {
        let text = broke(why);
        assert!(text.len() <= BROKE_MOST);
        assert_eq!(read_broke(&text), Ok(why));
    }
    for wrong in [&[][..], &[5], &[3], &[0, 0], &[3; 16], &[3; 18]] {
        assert!(read_broke(wrong).is_err(), "{wrong:?}");
    }
}
