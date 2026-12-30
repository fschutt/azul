//! A whole round, with servers that answer, that are silent and that lie.

use azlin_regbase::{LeaderTime, SmallText};

use super::*;
use crate::roughtime::testing::{key, Answer, TIME};
use crate::sources::{assess_sources, ClockHealth, OperatorId, SourceRules, SourcesSay};
use crate::testing::{ms, steady};

fn list() -> ServerList {
    let entry = |number: u8| ServerEntry {
        source: SourceId::new(u16::from(number)),
        operator: OperatorId::new(u16::from(number)),
        key: key(number),
        address: SmallText::new("time.example.com:5319").unwrap(),
    };
    ServerList::new((1..=3).map(entry).collect()).unwrap()
}

fn round() -> Measurement {
    Measurement::new(&list(), 1, 3)
}

fn ask(round: &Measurement, random: u8) -> Question {
    match round.next([random; 32]) {
        Next::Ask(question) => *question,
        Next::Done => panic!("there is a question left"),
    }
}

/// The seed of the server that a question is for.
fn seed(question: &Question) -> u8 {
    u8::try_from(question.server().source.get()).unwrap()
}

/// Asks all questions. `time_of` is what each server says when it is asked for the n-th time overall, or none for silence.
fn run(time_of: impl Fn(u8, u64) -> Option<u64>) -> Measurement {
    let mut round = round();
    for turn in 0u8..6 {
        let question = ask(&round, turn);
        let sent = steady(u64::from(turn) * 1_000);
        match time_of(seed(&question), u64::from(turn)) {
            Some(time) => {
                let packet = Answer::to(seed(&question), &question.request)
                    .at(time)
                    .packet();
                assert_eq!(
                    round.answered(&question, &packet, sent, sent.later(ms(100))),
                    Answered::Taken
                );
            }
            None => round.unanswered(&question),
        }
    }
    assert_eq!(round.next([0; 32]), Next::Done);
    round
}

#[test]
fn all_servers_are_asked_twice_in_the_same_order() {
    let mut round = round();
    let mut order = Vec::new();
    while let Next::Ask(question) = round.next([1; 32]) {
        order.push(seed(&question));
        round.unanswered(&question);
    }
    assert_eq!(order.len(), 6);
    assert_eq!(order[..3], order[3..]);
}

#[test]
fn a_round_of_honest_servers_says_how_late_it_is() {
    let round = run(|_, turn| Some(TIME + turn));
    assert_eq!(round.contradiction(), None);
    let readings = round.readings();
    assert_eq!(readings.len(), 6);
    // The answer was on its way for a tenth of a second.
    assert_eq!(
        readings[0].time,
        WallTime::from_leader(LeaderTime::from_secs(TIME)).later(ms(50))
    );
    assert_eq!(readings[0].radius, ms(3_050));
    assert_eq!(readings[0].read_at, steady(100));

    let now = steady(5_100);
    let check = assess_sources(&readings, now, &SourceRules::PLAN);
    assert!(matches!(check.says(), SourcesSay::Time(_)));
    let right = WallTime::from_leader(LeaderTime::from_secs(TIME)).later(ms(5_050));
    assert!(matches!(
        check.health(right, now, &SourceRules::PLAN),
        ClockHealth::Trusted(_)
    ));
    assert!(matches!(
        check.health(right.later(ms(20_000)), now, &SourceRules::PLAN),
        ClockHealth::Untrusted(_)
    ));
}

#[test]
fn a_server_that_lies_is_named_and_moves_no_time() {
    let day = 86_400;
    let round = run(|server, turn| {
        Some(if server == 2 {
            TIME + turn - day
        } else {
            TIME + turn
        })
    });
    let found = round.contradiction().expect("one of two answers is wrong");
    assert!(found.earlier == SourceId::new(2) || found.later == SourceId::new(2));
    let check = assess_sources(&round.readings(), steady(5_100), &SourceRules::PLAN);
    let right = WallTime::from_leader(LeaderTime::from_secs(TIME)).later(ms(5_050));
    assert!(matches!(
        check.health(right, steady(5_100), &SourceRules::PLAN),
        ClockHealth::Trusted(_)
    ));
}

#[test]
fn a_server_that_is_silent_is_skipped_and_the_proof_goes_on() {
    let round = run(|server, turn| (server != 3).then_some(TIME + turn));
    assert_eq!(round.readings().len(), 4);
    let links: Vec<Link<'_>> = round.proof().collect();
    assert_eq!(links.len(), 4);
    for pair in links.windows(2) {
        let nonce = Nonce::after(pair[0].answer, pair[1].random);
        assert_eq!(
            pair[1].request,
            Request::new(
                nonce,
                crate::roughtime::ServerKey::new(*pair[1].key).unwrap()
            )
            .packet()
        );
    }
    let first = Request::new(
        Nonce::drawn(*links[0].random),
        crate::roughtime::ServerKey::new(*links[0].key).unwrap(),
    );
    assert_eq!(links[0].request, first.packet());
}

#[test]
fn a_false_packet_does_not_end_the_wait() {
    let mut round = round();
    let question = ask(&round, 1);
    let good = Answer::to(seed(&question), &question.request);
    let forged = Answer {
        signs: 99,
        ..good.clone()
    };
    let now = steady(10);
    assert_eq!(
        round.answered(&question, &forged.packet(), steady(0), now),
        Answered::Refused(ResponseFault::TimeNotSigned)
    );
    assert_eq!(
        round.answered(&question, b"noise", steady(0), now),
        Answered::Refused(verify(b"noise", &question.request).unwrap_err())
    );
    assert_eq!(
        round.answered(&question, &good.packet(), steady(0), now),
        Answered::Taken
    );
    // The same packet again.
    assert_eq!(
        round.answered(&question, &good.packet(), steady(0), now),
        Answered::OutOfTurn
    );
    assert_eq!(round.readings().len(), 1);
}

#[test]
fn an_answer_that_took_too_long_is_not_used() {
    let after = |delay: u64| {
        let mut round = round();
        let question = ask(&round, 1);
        let packet = Answer::to(seed(&question), &question.request).packet();
        (
            round.answered(&question, &packet, steady(0), steady(delay)),
            round.readings().len(),
            ask(&round, 2).turn,
        )
    };
    assert_eq!(after(5_000), (Answered::Taken, 1, 1));
    assert_eq!(after(5_001), (Answered::TooSlow, 0, 1));
}

#[test]
fn times_that_the_exactness_allows_are_no_contradiction() {
    let of = |time: u64| {
        let question = crate::roughtime::testing::question(1, 1);
        verify(&Answer::to(1, &question).at(time).packet(), &question).unwrap()
    };
    // Each is exact to three seconds. The later answer may name a time that is six seconds earlier, and not seven.
    assert_eq!(first_contradiction(&[of(TIME), of(TIME - 6)]), None);
    assert_eq!(first_contradiction(&[of(TIME), of(TIME - 7)]), Some((0, 1)));
    // A later time is always possible: somebody may have waited.
    assert_eq!(first_contradiction(&[of(TIME), of(TIME + 100_000)]), None);
    assert_eq!(first_contradiction(&[]), None);
}
