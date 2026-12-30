use std::{
    future::poll_fn,
    pin::pin,
    sync::atomic::{AtomicBool, Ordering},
    task::Poll,
};

use super::*;
use crate::{
    files::{ask_sheet, sheet_in, Finished, May, Shelf, MOST_SHEET, PIECE as FILE_PIECE},
    help::{id, keys, me, me_with, member_if, place, server, Folder, KIND, NOW},
    me::Member,
    proof::NoProof,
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
        let (one, two) = both(call(&a, one, "main", b.id(), soon()), answer(&b, place(), two)).await;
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
            let answers = async { answer_on(&b, place(), two, &there).await };
            let (one, two) = both(call_on(&a, one, &here, "main", b.id(), soon()), answers).await;
            assert_eq!((one.is_ok(), two.is_ok()), (is_same, is_same));
            if !is_same {
                assert!(matches!(two, Err(Fault::NoProof(NoProof::NotSigned))));
                assert!(matches!(one, Err(Fault::TurnedAway)));
                continue;
            }
            let (one, two) = (one.unwrap(), two.unwrap());
            let (more, other) = tokio::io::duplex(4096);
            let (mut more, mut other) = (one.on(more), two.on(other));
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
        let (a, b) = (me(), me_with(|_, _| member_if(IN.load(Ordering::SeqCst))));
        for is_in in [false, true] {
            IN.store(is_in, Ordering::SeqCst);
            let (one, two) = tokio::io::duplex(4096);
            let answers = async { answer(&b, place(), two).await };
            let (one, two) = both(call(&a, one, "main", b.id(), soon()), answers).await;
            if !is_in {
                assert!(matches!(two, Err(Fault::NotMember)));
                assert!(matches!(one, Err(Fault::TurnedAway)));
                continue;
            }
            let (mut one, mut two) = (one.unwrap(), two.unwrap());
            one.send(Kind::Ask, b"x", soon()).await.unwrap();
            IN.store(false, Ordering::SeqCst);
            assert!(matches!(two.question(soon()).await, Err(Fault::NotMember)));
            assert_eq!([b.member("main", a.id()), a.member("main", a.id()), a.member("main", &id(9))], [Member::No, Member::No, Member::Yes]);
        }
    });
}

/// A program speaks HTTP on the stream and never asks again who is a member.
#[test]
fn a_stream_of_a_server_that_was_taken_out_ends_by_itself() {
    static IN: AtomicBool = AtomicBool::new(true);
    run(async {
        let (a, b) = (me(), me_with(|_, _| member_if(IN.load(Ordering::SeqCst))));
        let link = async || {
            IN.store(true, Ordering::SeqCst);
            let (one, two) = tokio::io::duplex(4096);
            let (one, two) = both(call(&a, one, "main", b.id(), soon()), answer(&b, place(), two)).await;
            (one.unwrap().into_stream(), two.unwrap().into_stream())
        };
        let is_out = |error: io::Error| matches!(Fault::from(error), Fault::NotMember);
        let mut read = [0u8; 5];

        let (mut one, mut two) = link().await;
        one.write_all(b"GET /").await.unwrap();
        one.flush().await.unwrap();
        IN.store(false, Ordering::SeqCst);
        assert!(is_out(two.read_exact(&mut read).await.unwrap_err()));
        assert_eq!(read, [0; 5], "what it had sent before does not reach the program");
        assert!(is_out(two.write_all(b"200").await.unwrap_err()));

        // Nothing happens on it: the program waits in a read.
        let (_one, mut two) = link().await;
        let out = async {
            tokio::time::sleep(Duration::from_millis(20)).await;
            IN.store(false, Ordering::SeqCst);
        };
        let (ended, ()) = both(tokio::time::timeout(Duration::from_secs(10), two.read_exact(&mut read)), out).await;
        assert!(is_out(ended.unwrap().unwrap_err()));

        let (_one, mut two) = link().await;
        assert!(!two.is_due());
        two.who.since = two.who.since.checked_sub(LONGEST).unwrap();
        assert!(two.is_due() && matches!(Fault::from(two.write_all(b"200").await.unwrap_err()), Fault::TooOld));
    });
}

/// The start of a program: one server has a newer list, one never answers.
#[test]
fn a_program_that_starts_asks_all_others_and_waits_for_none_without_end() {
    let folder = Folder::new("begin");
    let (public, secret) = keys();
    let [old, new] = ["old", "new"].map(|name| Arc::new(Kept::new(&folder.path().join(name), KIND, "main", public.clone())));
    drop(new.found(&secret, NOW, &mut azul_crypto::rng::OsRng, |_| Ok::<(), std::convert::Infallible>(())).unwrap());
    let change = |change: &dyn Fn(&mut crate::list::List)| {
        let changed = new.change(&secret, NOW, &mut azul_crypto::rng::OsRng, |list| {
            change(list);
            Ok::<(), std::convert::Infallible>(())
        });
        changed.unwrap().known.text()
    };
    let first = change(&|list| (1..=4).for_each(|number| list.put(server(&format!("s{number}"), id(number)))));
    drop(old.offer(&first).unwrap());
    change(&|list| drop(list.take_out("s4")));
    let start = Instant::now();
    let begun = run({
        let (old, new) = (Arc::clone(&old), Arc::clone(&new));
        async move {
            let ask = move |server: &Server, words: Vec<u8>| {
                let (new, server) = (Arc::clone(&new), server.id);
                async move {
                    if server != id(2) {
                        return std::future::pending().await;
                    }
                    let (first, body) = new.answer(&id(1), &words).unwrap();
                    Ok(Reply { first: first.as_bytes().to_vec(), body, end: Vec::new() })
                }
            };
            begin(&old, &id(1), ask).await
        }
    });
    assert_eq!((begun.asked, begun.answered), (3, 1));
    assert!(start.elapsed() < BEGIN_TIME + Duration::from_secs(5));
    assert_eq!((old.held().member(&id(4)), old.held().member(&id(3))), (Member::No, Member::Yes));
}

/// A program drops the call that reads, or its time is over: the link is not used again.
#[test]
fn a_link_that_was_left_in_the_middle_is_broken() {
    run(async {
        let (a, b) = (me(), me());
        let (one, two) = tokio::io::duplex(4096);
        let (one, two) = both(call(&a, one, "main", b.id(), soon()), answer(&b, place(), two)).await;
        let (mut one, _two) = (one.unwrap(), two.unwrap());
        assert!(!one.is_due());
        assert!(tokio::time::timeout(Duration::from_millis(20), one.receive(soon())).await.is_err());
        assert!(one.is_due());
        assert!(matches!(one.send(Kind::Ask, b"x", soon()).await, Err(Fault::Broken)));
    });
}

#[test]
fn a_file_comes_in_pieces() {
    let folder = Folder::new("open");
    let (from, to) = (folder.path().join("from"), folder.path().join("to"));
    let content: Vec<u8> = (0..3 * FILE_PIECE + 9).map(|at| (at % 249) as u8).collect();
    std::fs::write(&from, &content).unwrap();
    let shelf = Shelf::new(Box::new(|_, _, _| May::Have));
    let id = shelf.put("main", &from).unwrap();
    run(async {
        let (a, b) = (me(), me());
        let (one, two) = tokio::io::duplex(1 << 16);
        let (one, two) = both(call(&a, one, "main", b.id(), soon()), answer(&b, place(), two)).await;
        let (mut one, mut two) = (one.unwrap(), two.unwrap());
        let gives = async {
            while let Ok(question) = two.question(soon()).await {
                let (first, body) = shelf.answer("main", a.id(), &question).unwrap();
                two.reply(first.as_bytes(), &body, b"", soon()).await.unwrap();
            }
        };
        let takes = async {
            let sheet = sheet_in(&id, &one.ask(&ask_sheet(&id), MOST_SHEET, Duration::from_secs(20)).await.unwrap()).unwrap();
            let getting = Arc::new(Getting::new(sheet, &to, a.id()).unwrap());
            fetch(&mut one, &getting, Instant::now() + Duration::from_secs(120)).await.unwrap();
            assert!(matches!(getting.finish().unwrap(), Finished::Safe));
            drop(one);
        };
        both(gives, takes).await;
    });
    assert!(std::fs::read(&to).unwrap() == content);
}
