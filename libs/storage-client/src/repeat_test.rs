//! What follows each status and each fault, compared with the table of the protocol.

use azlin_contract::native::StatusClass;
use azlin_regbase::{ClientVersion, LeaderTime};
use azlin_wire::{
    ids::{MapEpoch, MapHash, MapMark},
    refuse::{
        self, BadRequest, ClientTooOld, Conflict, Forbidden, HowEnded, Lagging, Leader, Locked,
        MapStale, Missing, NotFound, NotReady, NotSealed, Overloaded, ProofSent, QuotaExceeded,
        QuotaLine, RetryAfter, Revoked, UnsupportedVerb, WhatRevoked, WhyBad, WhyForbidden,
        WhyNotSealed, WhyWait,
    },
    values::{Amount, List, Wait},
    verbs::Held,
};
use azul_crypto::RngError;

use super::*;

/// Gives the same byte for ever.
struct Always(u8);

impl Rng for Always {
    fn fill(&mut self, out: &mut [u8]) -> Result<(), RngError> {
        out.fill(self.0);
        Ok(())
    }
}

struct Broken;

impl Rng for Broken {
    fn fill(&mut self, _: &mut [u8]) -> Result<(), RngError> {
        Err(RngError)
    }
}

fn attempts() -> Attempts {
    Attempts::new(&Limits::STANDARD)
}

/// A refusal with each status, as a node sends it.
fn refusal(status: Status) -> Option<Refusal> {
    let wait = Wait::new(700).unwrap();
    let held = Held::LegalHold;
    let amount = Amount::of(1);
    Some(match status {
        Status::Ok => return None,
        Status::Conflict => Conflict {
            with: refuse::Lost::NoObject,
        }
        .into(),
        Status::MapStale => MapStale {
            map: MapMark::new(MapEpoch::FIRST, MapHash::from_bytes([1; 48])).unwrap(),
        }
        .into(),
        Status::Overloaded => Overloaded {
            others: List::new(vec![]).unwrap(),
        }
        .into(),
        Status::Lagging => Lagging {
            leader: Leader::Electing,
        }
        .into(),
        Status::RetryAfter => RetryAfter {
            wait,
            why: WhyWait::Uploads,
        }
        .into(),
        Status::NotReady => NotReady { wait }.into(),
        Status::NotFound => NotFound {
            what: Missing::Space,
        }
        .into(),
        Status::Forbidden => Forbidden {
            why: WhyForbidden::Role,
        }
        .into(),
        Status::UnsupportedVerb => UnsupportedVerb {}.into(),
        Status::BadRequest => BadRequest { why: WhyBad::Body }.into(),
        Status::NotSealed => NotSealed {
            why: WhyNotSealed::NotRandom,
        }
        .into(),
        Status::Revoked => Revoked {
            what: WhatRevoked::Device,
            proof: ProofSent::NotHere,
        }
        .into(),
        Status::QuotaExceeded => QuotaExceeded {
            line: QuotaLine::Storage,
            used: amount,
            limit: amount,
        }
        .into(),
        Status::Locked => Locked { held }.into(),
        Status::ClientTooOld => ClientTooOld {
            smallest: ClientVersion::new(1, 2, 3),
        }
        .into(),
    })
}

#[test]
fn a_status_of_each_class_is_answered_as_the_table_says() {
    for status in Status::ALL
        .iter()
        .copied()
        .filter(|status| *status != Status::Ok)
    {
        let refusal = refusal(status).unwrap();
        assert_eq!(refusal.status(), status);
        let next = attempts().refused(
            Verb::ObjectGet,
            Claimed::of(refusal.clone()),
            &mut Always(0),
        );
        match status.class().unwrap() {
            // The caller reads the head and merges; the client never repeats a `conflict` as it was.
            StatusClass::Retry if status == Status::Conflict => {
                assert_eq!(next, Next::Over(NotDone::Refused(Claimed::of(refusal))));
            }
            StatusClass::Retry => {
                assert!(
                    matches!(
                        next,
                        Next::Again {
                            at: At::AfterNewMap,
                            ..
                        }
                    ),
                    "{status:?}: {next:?}"
                );
            }
            StatusClass::Elsewhere => {
                assert!(
                    matches!(
                        next,
                        Next::Again {
                            at: At::Other | At::Leader,
                            ..
                        }
                    ),
                    "{status:?}: {next:?}"
                );
            }
            StatusClass::After => {
                assert!(
                    matches!(next, Next::Again { at: At::Same, .. }),
                    "{status:?}: {next:?}"
                );
            }
            StatusClass::Fatal => {
                assert_eq!(next, Next::Over(NotDone::Refused(Claimed::of(refusal))))
            }
        }
    }
}

/// The same statuses as the answer to `hello`: a node that is full sends the device to another one, a
/// device that was taken out of the account stops at once.
#[test]
fn a_node_that_does_not_let_us_in_is_answered_by_the_same_table() {
    let full = NoLink::Refused(Claimed::of(refusal(Status::Overloaded).unwrap()));
    let next = attempts().no_link(full, &mut Always(0));
    assert!(
        matches!(next, Next::Again { at: At::Other, .. }),
        "{next:?}"
    );

    let revoked = NoLink::Refused(Claimed::of(refusal(Status::Revoked).unwrap()));
    let next = attempts().no_link(revoked.clone(), &mut Always(0));
    assert_eq!(next, Next::Over(NotDone::NoNode(revoked)));

    let closed = NoLink::TurnedAway(Status::Forbidden);
    let next = attempts().no_link(closed.clone(), &mut Always(0));
    assert_eq!(next, Next::Over(NotDone::NoNode(closed)));
}

#[test]
fn the_wait_that_a_node_names_is_kept_and_a_long_one_goes_to_the_caller() {
    let asking = |seconds: u64| {
        Refusal::from(NotReady {
            wait: Wait::new(seconds * 1000).unwrap(),
        })
    };
    let next = attempts().refused(Verb::ObjectGet, Claimed::of(asking(20)), &mut Always(255));
    assert_eq!(
        next,
        Next::Again {
            at: At::Same,
            wait: Duration::from_secs(20)
        }
    );

    let next = attempts().refused(Verb::ObjectGet, Claimed::of(asking(3600)), &mut Always(255));
    let hour = Duration::from_secs(3600);
    assert_eq!(
        next,
        Next::Over(NotDone::Later {
            why: Claimed::of(asking(3600)),
            after: hour
        })
    );
}

/// A server whose group chooses a new leader may have written the head before it says "wait". A
/// client that took this for "nothing was done" would send the same change a second time.
#[test]
fn a_server_that_cannot_say_whether_it_was_done_is_like_a_lost_answer() {
    let wait = Wait::new(700).unwrap();
    let node_waits = Refusal::from(RetryAfter {
        wait,
        why: WhyWait::Node,
    });
    let next = attempts().refused(
        Verb::HeadSet,
        Claimed::of(node_waits.clone()),
        &mut Always(0),
    );
    assert_eq!(next, Next::Look(Lost::NotSaid));

    let mut attempts = attempts();
    loop {
        match attempts.refused(
            Verb::PackCommit,
            Claimed::of(node_waits.clone()),
            &mut Always(0),
        ) {
            Next::Again { at, .. } => assert_eq!(at, At::Same),
            next => {
                assert_eq!(next, Next::Over(NotDone::Unknown(Lost::NotSaid)));
                break;
            }
        }
    }
}

fn asks_to_wait(why: WhyWait) -> Refusal {
    let wait = Wait::new(700).unwrap();
    RetryAfter { wait, why }.into()
}

/// The verbs of this client that change nothing. A person who opens a folder while the servers choose a
/// new leader has done nothing that could have happened twice.
const READS: [Verb; 7] = [
    Verb::Ping,
    Verb::MapGet,
    Verb::RestoreGet,
    Verb::ObjectGet,
    Verb::ObjectList,
    Verb::HeadGet,
    Verb::SpaceList,
];

#[test]
fn a_read_never_says_that_something_may_have_been_done() {
    let after = Duration::from_millis(700);
    for verb in READS {
        for lost in [Lost::Late, Lost::Ended, Lost::Cut, Lost::Odd, Lost::TooLong] {
            let end = end_of(|attempts| attempts.no_answer(verb, lost, &mut Always(0)));
            assert_eq!(end, NotDone::NoAnswer(lost), "{verb:?}");
            assert_eq!(end.to_string(), lost.to_string());
        }
        for why in [WhyWait::Node, WhyWait::TooFew] {
            let why = asks_to_wait(why);
            let next = attempts().refused(verb, Claimed::of(why.clone()), &mut Always(0));
            let is_elsewhere = matches!(next, Next::Again { at: At::Other, .. });
            assert!(is_elsewhere, "{verb:?}: {next:?}");
            let end =
                end_of(|attempts| attempts.refused(verb, Claimed::of(why.clone()), &mut Always(0)));
            let why = Claimed::of(why);
            assert_eq!(end, NotDone::Later { why, after }, "{verb:?}");
        }
    }
}

/// What the caller hears when each attempt ends in the same way.
fn end_of(mut attempt: impl FnMut(&mut Attempts) -> Next) -> NotDone {
    let mut attempts = attempts();
    loop {
        match attempt(&mut attempts) {
            Next::Again { .. } => {}
            Next::Over(why) => return why,
            Next::Look(lost) => panic!("a look for what was not done: {lost:?}"),
        }
    }
}

/// With too few servers nothing was done, so a write is asked again without a look, and at another
/// server: this one may be the one that is cut off from the others.
#[test]
fn too_few_servers_is_no_lost_answer() {
    let too_few = asks_to_wait(WhyWait::TooFew);
    for verb in [Verb::HeadSet, Verb::PackCommit, Verb::HeadGet] {
        let next = attempts().refused(verb, Claimed::of(too_few.clone()), &mut Always(0));
        assert!(
            matches!(next, Next::Again { at: At::Other, .. }),
            "{verb:?}: {next:?}"
        );
        let end =
            end_of(|attempts| attempts.refused(verb, Claimed::of(too_few.clone()), &mut Always(0)));
        assert!(matches!(end, NotDone::Later { .. }), "{verb:?}: {end:?}");
        assert_eq!(
            end.to_string(),
            "too few storage servers are there now; it goes on when one is back"
        );
    }
}

/// A new device counts in 48 hours, and the servers do not know how late it is. No other server knows more, so the person who waits for the
/// answer hears it at the first refusal, and it is not said that the order was refused for good.
#[test]
fn servers_that_do_not_know_the_time_are_not_asked_again_at_once() {
    let no_time = Claimed::of(asks_to_wait(WhyWait::Time));
    let next = attempts().refused(Verb::TeamLogAppend, no_time.clone(), &mut Always(0));
    let Next::Over(end) = next else {
        panic!("{next:?}");
    };
    let after = Duration::from_millis(700);
    assert_eq!(
        end,
        NotDone::Later {
            why: no_time.clone(),
            after
        }
    );
    assert!(!end.is_final());
    assert_eq!(
        end.to_string(),
        "the servers do not know the time right now; try again later"
    );

    // An attempt before it got lost, and that one may have been done.
    let mut attempts = attempts();
    attempts.no_answer(Verb::TeamLogAppend, Lost::Cut, &mut Always(0));
    let next = attempts.refused(Verb::TeamLogAppend, no_time, &mut Always(0));
    assert!(
        matches!(next, Next::Over(NotDone::Unknown(Lost::Cut))),
        "{next:?}"
    );
}

/// The operator sets a folder back, and that takes seconds. A new head waits for it, at the same server, and a person reads why.
#[test]
fn a_head_waits_while_the_files_are_set_back() {
    let set_back = Claimed::of(asks_to_wait(WhyWait::SetBack));
    let next = attempts().refused(Verb::HeadSet, set_back.clone(), &mut Always(0));
    assert!(matches!(next, Next::Again { at: At::Same, .. }), "{next:?}");
    let end = end_of(|attempts| attempts.refused(Verb::HeadSet, set_back.clone(), &mut Always(0)));
    assert_eq!(
        end.to_string(),
        "the files of this folder are being set back right now; it goes on by itself"
    );
}

/// A server that is cut off from the others says so to the `hello` already. The next server is asked, as
/// after a question. When it is only busy, the same one is asked again.
#[test]
fn a_hello_at_a_server_that_is_cut_off_goes_to_another_one() {
    let too_few = NoLink::Refused(Claimed::of(asks_to_wait(WhyWait::TooFew)));
    let next = attempts().no_link(too_few.clone(), &mut Always(0));
    assert!(
        matches!(next, Next::Again { at: At::Other, .. }),
        "{next:?}"
    );

    // When all of them say so, a person reads the same as after a question.
    let end = end_of(|attempts| attempts.no_link(too_few.clone(), &mut Always(0)));
    assert_eq!(
        end.to_string(),
        "too few storage servers are there now; it goes on when one is back"
    );

    let busy = NoLink::Refused(Claimed::of(asks_to_wait(WhyWait::Questions)));
    let next = attempts().no_link(busy, &mut Always(0));
    assert!(matches!(next, Next::Again { at: At::Same, .. }), "{next:?}");
}

/// The first attempt of a write got lost, and to every one after it the servers say that too few of
/// them are there. That is true of those attempts and says nothing about the first.
#[test]
fn a_write_that_got_lost_before_stays_not_known() {
    let too_few = asks_to_wait(WhyWait::TooFew);
    for verb in [Verb::HeadSet, Verb::PackCommit] {
        let mut is_first = true;
        let end = end_of(|attempts| {
            if std::mem::take(&mut is_first) {
                attempts.no_answer(verb, Lost::Cut, &mut Always(0));
            }
            attempts.refused(verb, Claimed::of(too_few.clone()), &mut Always(0))
        });
        assert_eq!(end, NotDone::Unknown(Lost::Cut), "{verb:?}");
    }
}

/// Somebody was taken out of a space. That is no refusal of one question, it is the end of all of
/// them, and the app shows it as such.
#[test]
fn a_right_that_has_ended_has_an_answer_of_its_own() {
    let ended = Refusal::from(Forbidden {
        why: WhyForbidden::Ended {
            how: HowEnded::OnDay {
                time: LeaderTime::from_secs(1_830_000_000),
            },
        },
    });
    for verb in [Verb::HeadSet, Verb::PackPut, Verb::ObjectGet] {
        let next = attempts().refused(verb, Claimed::of(ended.clone()), &mut Always(0));
        assert_eq!(next, Next::Over(NotDone::NoRightAnyMore), "{verb:?}");
    }
}

#[test]
fn no_question_is_asked_more_than_five_times() {
    let mut attempts = attempts();
    let mut asked = 1;
    while let Next::Again { .. } = attempts.no_answer(Verb::ObjectGet, Lost::Late, &mut Always(7)) {
        asked += 1;
        assert!(asked <= 5, "a sixth time");
    }
    assert_eq!(asked, 5);
}

/// Another device can have moved the head on after this one, and the repeat would hear only that. An order to a server could be carried out
/// twice. Every other write says `Already` to the second one.
#[test]
fn only_a_head_and_an_order_to_a_server_are_looked_for_before_they_are_sent_again() {
    let losts = [
        Lost::Late,
        Lost::Ended,
        Lost::Cut,
        Lost::Odd,
        Lost::TooLong,
        Lost::NotSaid,
    ];
    for lost in losts {
        for verb in [Verb::HeadSet, Verb::NodeOrder] {
            let next = attempts().no_answer(verb, lost, &mut Always(0));
            assert_eq!(next, Next::Look(lost), "{verb:?}");
        }
        for verb in [Verb::LogAppend, Verb::TeamLogAppend, Verb::PackCommit] {
            let next = attempts().no_answer(verb, lost, &mut Always(0));
            assert!(matches!(next, Next::Again { .. }), "{verb:?}: {next:?}");
            // And at the end nobody says that it was not done.
            let end = end_of(|attempts| attempts.no_answer(verb, lost, &mut Always(0)));
            assert_eq!(end, NotDone::Unknown(lost), "{verb:?}");
        }
    }
    // A question that never left this device was not done, so it may be asked again.
    let next = attempts().no_link(NoLink::Silent, &mut Always(0));
    assert!(
        matches!(
            next,
            Next::Again {
                at: At::NextAddress,
                ..
            }
        ),
        "{next:?}"
    );
}

/// A `head_set` got no answer, a look showed the old head, and it is sent again. That goes on for five
/// attempts in all, and then nobody knows.
#[test]
fn a_write_that_was_looked_for_is_sent_five_times_at_most() {
    let mut attempts = attempts();
    let mut sent = 0;
    loop {
        sent += 1;
        assert!(sent <= 5, "a sixth time");
        let next = attempts.no_answer(Verb::HeadSet, Lost::Cut, &mut Always(0));
        assert_eq!(next, Next::Look(Lost::Cut));
        match attempts.not_there(Lost::Cut, &mut Always(0)) {
            Next::Again { at, .. } => assert_eq!(at, At::Leader),
            next => {
                assert_eq!(next, Next::Over(NotDone::Unknown(Lost::Cut)));
                break;
            }
        }
    }
    assert_eq!(sent, 5);
}

/// The first attempt got lost, and after it no node could be reached, or the newer map that the next
/// attempt needs did not come. "No node" would tell the caller that nothing was done.
#[test]
fn a_lost_attempt_is_not_forgotten_by_the_ones_after_it() {
    let (never_lost, mut attempts) = (attempts(), attempts());
    let next = attempts.no_answer(Verb::ObjectDelete, Lost::Cut, &mut Always(0));
    assert!(matches!(next, Next::Again { .. }), "{next:?}");
    loop {
        match attempts.no_link(NoLink::Silent, &mut Always(0)) {
            Next::Again { .. } => {}
            next => {
                assert_eq!(next, Next::Over(NotDone::Unknown(Lost::Cut)));
                break;
            }
        }
    }
    assert_eq!(
        attempts.over(NotDone::NoMapYet),
        NotDone::Unknown(Lost::Cut)
    );
    assert_eq!(never_lost.over(NotDone::NoMapYet), NotDone::NoMapYet);
}

#[test]
fn the_waits_grow_and_differ_between_devices() {
    let waits = |rng: &mut dyn Rng| {
        let mut attempts = attempts();
        let mut waits = Vec::new();
        while let Next::Again { wait, .. } = attempts.no_answer(Verb::ObjectGet, Lost::Late, rng) {
            waits.push(wait);
        }
        waits
    };
    let (short, long) = (waits(&mut Always(0)), waits(&mut Always(255)));
    assert_eq!(short.first(), Some(&(SHORTEST / 2)));
    assert_eq!(long.first(), Some(&SHORTEST));
    assert!(short.windows(2).all(|pair| pair[0] < pair[1]), "{short:?}");
    assert!(
        short.iter().zip(&long).all(|(short, long)| short < long),
        "{short:?} {long:?}"
    );
    assert_eq!(
        waits(&mut Broken),
        long,
        "no randomness is no reason to come back at once"
    );
}
