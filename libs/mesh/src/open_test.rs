use std::{
    future::poll_fn,
    pin::pin,
    sync::atomic::{AtomicBool, Ordering},
    task::Poll,
};

use super::*;
use crate::{
    files::{ask_sheet, sheet_in, Shelf, MOST_SHEET, PIECE as FILE_PIECE},
    help::{id, me, me_with, Folder},
};

fn soon() -> Instant {
    Instant::now() + Duration::from_secs(20)
}

fn run<T>(test: impl Future<Output = T>) -> T {
    tokio::runtime::Builder::new_current_thread().enable_time().build().unwrap().block_on(test)
}

/// Runs two futures side by side to their ends (`tokio::join` needs one more feature of tokio).
async fn both<A: Future, B: Future>(a: A, b: B) -> (A::Output, B::Output) {
    let (mut a, mut b) = (pin!(a), pin!(b));
    let (mut one, mut two) = (None, None);
    poll_fn(|cx| {
        if one.is_none() {
            if let Poll::Ready(done) = a.as_mut().poll(cx) {
                one = Some(done);
            }
        }
        if two.is_none() {
            if let Poll::Ready(done) = b.as_mut().poll(cx) {
                two = Some(done);
            }
        }
        match (one.take(), two.take()) {
            (Some(one), Some(two)) => Poll::Ready((one, two)),
            (still, other) => {
                (one, two) = (still, other);
                Poll::Pending
            }
        }
    })
    .await
}

#[test]
fn two_servers_talk_over_any_stream() {
    run(async {
        let (a, b) = (me(), me());
        let (one, two) = tokio::io::duplex(4096);
        let (one, two) = both(call(&a, one, "main", b.id(), soon()), answer(&b, two, soon())).await;
        let (mut one, mut two) = (one.unwrap(), two.unwrap());
        assert_eq!((one.peer(), two.peer(), two.network()), (b.id(), a.id(), "main"));
        let long = vec![5u8; 200_000];
        let asks = one.ask(b"question", 1 << 20, Duration::from_secs(20));
        let answers = async {
            assert_eq!(two.question(soon()).await.unwrap(), b"question");
            two.reply(b"ok", &long, b"end", soon()).await.unwrap();
        };
        let (answer, ()) = both(asks, answers).await;
        assert_eq!(answer.unwrap(), Reply { first: b"ok".to_vec(), body: long.clone(), end: b"end".to_vec() });
        // What comes after belongs to the program.
        let (mut one, mut two) = (one.into_stream(), two.into_stream());
        one.write_all(b"GET /").await.unwrap();
        one.flush().await.unwrap();
        let mut read = [0u8; 5];
        two.read_exact(&mut read).await.unwrap();
        assert_eq!(&read, b"GET /");
    });
}

/// A connection with a TLS of its own: the proofs hold for its exporter alone.
#[test]
fn a_proof_on_a_stream_holds_for_the_connection_below_it() {
    run(async {
        let (a, b) = (me(), me());
        for is_same in [true, false] {
            let (one, two) = tokio::io::duplex(4096);
            let (here, there) = ([1u8; EXPORTER_BYTES], [if is_same { 1 } else { 2 }; EXPORTER_BYTES]);
            // Each ends by itself: the one that refuses closes its end.
            let answers = async { answer_on(&b, two, &there, soon()).await };
            let (one, two) = both(call_on(&a, one, &here, "main", b.id(), soon()), answers).await;
            assert_eq!((one.is_ok(), two.is_ok()), (is_same, is_same));
            let Ok(one) = one else {
                assert_eq!(two.unwrap_err().kind(), io::ErrorKind::PermissionDenied);
                continue;
            };
            let (more, other) = tokio::io::duplex(4096);
            let (mut more, mut other) = (one.on(more), two.unwrap().on(other));
            let (sent, asked) = both(more.send(Kind::Ask, b"on another stream", soon()), other.question(soon())).await;
            sent.unwrap();
            assert_eq!(asked.unwrap(), b"on another stream");
        }
    });
}

#[test]
fn a_stranger_and_one_that_was_taken_out_get_nothing() {
    static IN: AtomicBool = AtomicBool::new(false);
    run(async {
        let (a, b) = (me(), me_with(Arc::new(|_, _| IN.load(Ordering::SeqCst))));
        for is_in in [false, true] {
            IN.store(is_in, Ordering::SeqCst);
            let (one, two) = tokio::io::duplex(4096);
            let answers = async { answer(&b, two, soon()).await };
            let (one, two) = both(call(&a, one, "main", b.id(), soon()), answers).await;
            if !is_in {
                assert_eq!(two.unwrap_err().kind(), io::ErrorKind::PermissionDenied);
                assert!(one.is_err());
                continue;
            }
            let (mut one, mut two) = (one.unwrap(), two.unwrap());
            one.send(Kind::Ask, b"x", soon()).await.unwrap();
            IN.store(false, Ordering::SeqCst);
            assert_eq!(two.question(soon()).await.unwrap_err().kind(), io::ErrorKind::PermissionDenied);
            assert!(!b.is_member("main", a.id()) && !a.is_member("main", a.id()) && a.is_member("main", &id(9)));
        }
    });
}

/// A program drops the call that reads, or its time is over: the link is not used again.
#[test]
fn a_link_that_was_left_in_the_middle_is_broken() {
    run(async {
        let (a, b) = (me(), me());
        let (one, two) = tokio::io::duplex(4096);
        let (one, two) = both(call(&a, one, "main", b.id(), soon()), answer(&b, two, soon())).await;
        let (mut one, _two) = (one.unwrap(), two.unwrap());
        assert!(!one.is_due());
        assert!(tokio::time::timeout(Duration::from_millis(20), one.receive(soon())).await.is_err());
        assert!(one.is_due());
        assert_eq!(one.send(Kind::Ask, b"x", soon()).await.unwrap_err().kind(), io::ErrorKind::NotConnected);
    });
}

#[test]
fn a_file_comes_in_pieces() {
    let folder = Folder::new("open");
    let (from, to) = (folder.path().join("from"), folder.path().join("to"));
    let content: Vec<u8> = (0..3 * FILE_PIECE + 9).map(|at| (at % 249) as u8).collect();
    std::fs::write(&from, &content).unwrap();
    let shelf = Shelf::default();
    let id = shelf.put("main", &from).unwrap();
    run(async {
        let (a, b) = (me(), me());
        let (one, two) = tokio::io::duplex(1 << 16);
        let (one, two) = both(call(&a, one, "main", b.id(), soon()), answer(&b, two, soon())).await;
        let (mut one, mut two) = (one.unwrap(), two.unwrap());
        let gives = async {
            while let Ok(question) = two.question(soon()).await {
                let (first, body) = shelf.answer("main", &question).unwrap();
                two.reply(first.as_bytes(), &body, b"", soon()).await.unwrap();
            }
        };
        let takes = async {
            let sheet = sheet_in(&id, &one.ask(&ask_sheet(&id), MOST_SHEET, Duration::from_secs(20)).await.unwrap()).unwrap();
            let getting = Arc::new(Getting::new(sheet, &to, a.id()).unwrap());
            fetch(&mut one, &getting, Instant::now() + Duration::from_secs(120)).await.unwrap();
            getting.finish().unwrap();
            drop(one);
        };
        both(gives, takes).await;
    });
    assert!(std::fs::read(&to).unwrap() == content);
}
