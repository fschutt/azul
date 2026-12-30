use std::{
    net::TcpListener,
    sync::atomic::{AtomicU32, AtomicUsize},
    thread,
};

use super::*;
use crate::{
    fault::Odd,
    help::{id, me, me_with, member_if, place},
    link::answer,
};

/// A server on this machine that says every question back, until the test is over.
struct There {
    server: Server,
    asked: Arc<AtomicUsize>,
    /// What to do at a question: 0 answer, 1 end the link without a word, 2 wait longer than anybody, 3 end it and take no other.
    mood: Arc<AtomicU32>,
    member: Arc<AtomicBool>,
}

impl There {
    fn new() -> There {
        let member = Arc::new(AtomicBool::new(true));
        let is_in = Arc::clone(&member);
        let (listener, me) = (TcpListener::bind("127.0.0.1:0").unwrap(), me_with(move |_, _| member_if(is_in.load(Ordering::SeqCst))));
        let server = Server { name: "there".to_string(), id: *me.id(), addresses: vec![listener.local_addr().unwrap()], note: String::new() };
        let there = There { server, asked: Arc::default(), mood: Arc::default(), member };
        let (asked, mood, member) = (Arc::clone(&there.asked), Arc::clone(&there.mood), Arc::clone(&there.member));
        thread::spawn(move || {
            for stream in listener.incoming() {
                let (me, asked, mood, member) = (Arc::clone(&me), Arc::clone(&asked), Arc::clone(&mood), Arc::clone(&member));
                thread::spawn(move || {
                    let Ok(mut link) = answer(&me, place(), stream.unwrap(), Vec::new()) else { return };
                    drop(link.serve(ANSWERER_WAITS, &mut |link, question| {
                        asked.fetch_add(1, Ordering::SeqCst);
                        match mood.load(Ordering::SeqCst) {
                            0 => link.reply(b"ok", &question, b"load 1", Instant::now() + HANDSHAKE_TIME),
                            1 => Err(Fault::Closed),
                            3 => {
                                member.store(false, Ordering::SeqCst);
                                Err(Fault::Closed)
                            }
                            _ => {
                                thread::sleep(Duration::from_secs(5));
                                Err(Fault::Late)
                            }
                        }
                    }));
                });
            }
        });
        there
    }

    fn peer(&self) -> Arc<Peer> {
        Arc::new(Peer::new("main", &self.server))
    }

    fn asked(&self) -> usize {
        self.asked.load(Ordering::SeqCst)
    }
}

fn question(words: &[u8]) -> Question<'_> {
    Question { words, most: 1 << 20, wait: Duration::from_secs(20), may_repeat: false }
}

#[test]
fn questions_go_over_the_link_that_waits() {
    let (there, me) = (There::new(), me());
    let peer = there.peer();
    let long = vec![7u8; 300_000];
    for words in [b"one".as_slice(), b"two", b""] {
        assert_eq!(peer.ask(&me, &question(words)).unwrap(), Reply { first: b"ok".to_vec(), body: words.to_vec(), end: b"load 1".to_vec() });
    }
    assert_eq!(peer.link_counts(), (1, 1, 1));
    assert!(matches!(peer.ask(&me, &Question { most: 10, ..question(b"more than ten bytes") }), Err(Failed::NoAnswer(Fault::Odd(Odd::LongAnswer)))));
    assert_eq!(peer.link_counts(), (0, 0, 1), "a link with half an answer in it is not used again");
    assert_eq!(peer.ask_health(&me, &question(b"health")).unwrap().body, b"health");
    assert_eq!(peer.link_counts(), (1, 0, 2), "the link for health is no link for other questions");
    // A record holds a whole question.
    assert!(matches!(peer.ask(&me, &question(&long)), Err(Failed::LongQuestion)));
}

#[test]
fn many_questions_at_once_open_few_links_at_a_time_and_all_get_their_own_answer() {
    let (there, me) = (There::new(), me());
    let peer = there.peer();
    thread::scope(|threads| {
        for number in 0..24u8 {
            let (peer, me) = (&peer, &me);
            threads.spawn(move || {
                for turn in 0..5u8 {
                    assert_eq!(peer.ask(me, &question(&[number, turn])).unwrap().body, [number, turn]);
                }
            });
        }
    });
    assert_eq!(there.asked(), 120);
    let (open, idle, opened) = peer.link_counts();
    assert!(open == idle && opened <= 24, "{open} {idle} {opened}");
}

#[test]
fn a_question_that_may_have_been_heard_is_put_again_only_when_that_does_no_harm() {
    let (there, me) = (There::new(), me());
    let peer = there.peer();
    peer.ask(&me, &question(b"first")).unwrap();
    there.mood.store(1, Ordering::SeqCst);
    let failed = peer.ask(&me, &question(b"write")).unwrap_err();
    assert!(matches!(failed, Failed::NoAnswer(Fault::Closed)), "{failed}");
    assert_eq!(failed.sent(), Sent::Maybe);
    assert_eq!(there.asked(), 2);
    there.mood.store(0, Ordering::SeqCst);
    peer.ask(&me, &question(b"again")).unwrap();
    there.mood.store(1, Ordering::SeqCst);
    assert!(peer.ask(&me, &Question { may_repeat: true, ..question(b"read") }).is_err());
    assert_eq!(there.asked(), 5, "once on the link that had waited, once on a new one");
}

#[test]
fn a_question_that_went_out_once_is_never_called_unsent() {
    let me = me();
    let ask = |peer: &Arc<Peer>, health: bool| {
        let question = Question { may_repeat: true, ..question(b"x") };
        if health { peer.ask_health(&me, &question) } else { peer.ask(&me, &question) }
    };
    for health in [false, true] {
        let there = There::new();
        let peer = there.peer();
        ask(&peer, health).unwrap();
        there.mood.store(3, Ordering::SeqCst);
        // The link that had waited breaks under the question, and the server takes no new one.
        let failed = ask(&peer, health).unwrap_err();
        assert_eq!(there.asked(), 2);
        assert!(matches!(&failed, Failed::Cut { first: Fault::Closed, then } if matches!(**then, Failed::NoLink(Fault::TurnedAway))), "{failed:?}");
        assert!(matches!(Answer::<()>::from(failed), Answer::NoAnswer { sent: Sent::Maybe, reason: Reason { why: Net::LinkLost, .. } }));
        // Now it is not asked at all.
        let failed = ask(&peer, health).unwrap_err();
        assert!(matches!(failed, Failed::NoLink(Fault::TurnedAway)), "{failed:?}");
        assert!(matches!(Answer::<()>::from(failed), Answer::NoAnswer { sent: Sent::No, reason: Reason { why: Net::NoLink, .. } }));
        assert_eq!(there.asked(), 2);
    }
}

#[test]
fn a_server_that_is_not_there_was_not_asked_and_a_silent_one_ends_in_time() {
    let (there, me) = (There::new(), me());
    let closed = azul_testroom::closed_address();
    let nobody = Arc::new(Peer::new("main", &Server { addresses: vec![closed], ..there.server.clone() }));
    assert!(matches!(nobody.ask(&me, &question(b"x")), Err(Failed::Unreachable(_))));
    assert_eq!(nobody.link_counts().0, 0);
    let nowhere = Arc::new(Peer::new("main", &Server { addresses: Vec::new(), ..there.server.clone() }));
    assert!(matches!(nowhere.ask(&me, &question(b"x")), Err(Failed::NoAddress)));
    // The second address is tried after the first.
    let second = Arc::new(Peer::new("main", &Server { addresses: vec![closed, there.server.addresses[0]], ..there.server.clone() }));
    assert!(second.ask(&me, &question(b"x")).is_ok());
    // Another server than the list names is there.
    let other = Arc::new(Peer::new("main", &Server { id: id(9), ..there.server.clone() }));
    assert!(matches!(other.ask(&me, &question(b"x")), Err(Failed::NoLink(Fault::TurnedAway))), "the other one sees that the proof is not for it");
    there.mood.store(2, Ordering::SeqCst);
    let start = Instant::now();
    assert!(matches!(second.ask(&me, &Question { wait: Duration::from_millis(200), ..question(b"x") }), Err(Failed::NoAnswer(Fault::Late))));
    assert!(start.elapsed() < Duration::from_secs(3));
}

#[test]
fn a_server_that_was_taken_out_or_went_down_has_no_links_left() {
    let (there, me) = (There::new(), me());
    let peer = there.peer();
    peer.ask(&me, &question(b"x")).unwrap();
    peer.ask_health(&me, &question(b"x")).unwrap();
    assert!(matches!(peer.standing(), Standing::NotAsked));
    assert_eq!(peer.note(Ok(()), 0), Change::Up);
    assert_eq!(peer.link_counts().0, 2);
    assert_eq!([1, 2, 3].map(|at| peer.note(Err(Failed::NoAnswer(Fault::Late)), at)), [Change::Same, Change::Same, Change::Down]);
    assert!(matches!(peer.standing(), Standing::Down { since: 1, .. }));
    assert_eq!(peer.link_counts(), (0, 0, 2));
    // It is asked again, over new links.
    assert!(peer.ask_health(&me, &question(b"x")).is_ok());
    peer.dismiss();
    assert!(matches!(peer.standing(), Standing::Removed));
    assert_eq!(peer.link_counts().0, 0);
    assert!(matches!(peer.ask(&me, &question(b"x")), Err(Failed::Removed)));
    assert!(matches!(peer.ask_health(&me, &question(b"x")), Err(Failed::Removed)));
    assert_eq!(Arc::strong_count(&peer), 1, "no kept link holds it");

    // A program that lets go of a server without a word ends its links as well.
    let peer = there.peer();
    peer.ask_health(&me, &question(b"x")).unwrap();
    assert_eq!(Arc::strong_count(&peer), 1, "the link that is kept for its health does not hold it");

    // The other way round: the other server has a list without this one.
    let peer = there.peer();
    peer.ask(&me, &question(b"x")).unwrap();
    let before = there.asked();
    there.member.store(false, Ordering::SeqCst);
    assert!(peer.ask(&me, &Question { may_repeat: true, ..question(b"x") }).is_err());
    assert_eq!(there.asked(), before);
}
