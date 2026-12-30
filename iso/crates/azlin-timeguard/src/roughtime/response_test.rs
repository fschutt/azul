//! An answer, and every way in which it is not one.

use super::*;
use crate::roughtime::message::pack;
use crate::roughtime::packet::frame;
use crate::roughtime::testing::{question, Answer, TIME};

const SERVER: u8 = 1;

/// The answer after `change`, checked against the question it was made for.
fn after(change: impl FnOnce(&mut Answer)) -> Result<Verified, ResponseFault> {
    let request = question(SERVER, 9);
    let mut answer = Answer::to(SERVER, &request);
    change(&mut answer);
    verify(&answer.packet(), &request)
}

#[test]
fn a_good_answer_gives_the_time() {
    let verified = after(|_| {}).unwrap();
    assert_eq!(verified.midpoint(), LeaderTime::from_secs(TIME));
    assert_eq!(verified.radius(), Secs::new(3));
}

#[test]
fn each_link_from_the_key_to_the_time_is_checked() {
    // Another server signed the key of these days.
    assert_eq!(
        after(|answer| answer.long = 2),
        Err(ResponseFault::KeyNotSigned)
    );
    // Another key than the named one signed the time.
    assert_eq!(
        after(|answer| answer.signs = 7),
        Err(ResponseFault::TimeNotSigned)
    );
    // Both are of another server: everything fits together, but it is not the server that was asked.
    assert_eq!(
        after(|answer| (answer.long, answer.named, answer.signs) = (2, 7, 7)),
        Err(ResponseFault::KeyNotSigned)
    );
    // The long-term key signs the time itself.
    assert_eq!(
        after(|answer| answer.signs = SERVER),
        Err(ResponseFault::TimeNotSigned)
    );
}

#[test]
fn an_answer_belongs_to_one_question() {
    let (mine, other) = (question(SERVER, 9), question(SERVER, 10));
    let answer = Answer::to(SERVER, &other);
    assert_eq!(
        verify(&answer.packet(), &mine),
        Err(ResponseFault::AnotherQuestion)
    );
    // Somebody writes our random number over it. The signed tree still holds the other question.
    let answer = Answer {
        nonce: mine.nonce().0,
        ..answer
    };
    assert_eq!(
        verify(&answer.packet(), &mine),
        Err(ResponseFault::NotInTheTree)
    );
}

#[test]
fn one_signature_can_answer_many_questions() {
    let questions: Vec<_> = (0..8).map(|nonce| question(SERVER, nonce)).collect();
    let all: Vec<_> = questions.iter().collect();
    for count in [1, 2, 4, 8] {
        for which in 0..count {
            let answer = Answer::to_one_of(SERVER, &all[..count], which);
            assert!(
                verify(&answer.packet(), all[which]).is_ok(),
                "{which} of {count}"
            );
        }
    }
}

#[test]
fn the_way_through_the_tree_is_checked() {
    let questions: Vec<_> = (0..4).map(|nonce| question(SERVER, nonce)).collect();
    let all: Vec<_> = questions.iter().collect();
    let good = Answer::to_one_of(SERVER, &all, 2);
    let check = |answer: Answer| verify(&answer.packet(), all[2]);
    assert!(check(good.clone()).is_ok());

    assert_eq!(
        check(Answer {
            index: 3,
            ..good.clone()
        }),
        Err(ResponseFault::NotInTheTree)
    );
    // A bit of the place that no step of the way uses.
    assert_eq!(
        check(Answer {
            index: 2 + 4,
            ..good.clone()
        }),
        Err(ResponseFault::NotInTheTree)
    );
    assert_eq!(
        check(Answer {
            root: [0; 32],
            ..good.clone()
        }),
        Err(ResponseFault::NotInTheTree)
    );
    let mut shorter = good.clone();
    shorter.path.pop();
    assert_eq!(check(shorter), Err(ResponseFault::NotInTheTree));
    let mut turned = good.clone();
    turned.path.reverse();
    assert_eq!(check(turned), Err(ResponseFault::NotInTheTree));

    // 33 steps are more than the RFC allows. The answer would also be longer than the question, which is found first.
    let long = Answer {
        path: vec![[0; 32]; 33],
        ..good
    };
    assert_eq!(check(long), Err(ResponseFault::LongerThanTheQuestion));
}

#[test]
fn the_key_counts_for_some_days_only() {
    assert!(after(|answer| answer.from = TIME).is_ok());
    assert!(after(|answer| answer.until = TIME).is_ok());
    assert_eq!(
        after(|answer| answer.from = TIME + 1),
        Err(ResponseFault::KeyOutOfDate)
    );
    assert_eq!(
        after(|answer| answer.until = TIME - 1),
        Err(ResponseFault::KeyOutOfDate)
    );
}

#[test]
fn the_time_makes_sense() {
    assert_eq!(
        after(|answer| answer.radius = 0),
        Err(ResponseFault::NoRadius)
    );
    let at =
        |time: u64| after(|answer| (answer.time, answer.from, answer.until) = (time, 0, u64::MAX));
    assert_eq!(at(0), Err(ResponseFault::ImpossibleTime));
    assert_eq!(at(1_767_225_599), Err(ResponseFault::ImpossibleTime));
    assert!(at(1_767_225_600).is_ok());
    assert!(at(4_102_444_799).is_ok());
    assert_eq!(at(4_102_444_800), Err(ResponseFault::ImpossibleTime));
    assert_eq!(at(u64::MAX), Err(ResponseFault::ImpossibleTime));
}

#[test]
fn the_version_is_the_one_that_was_asked_for() {
    assert_eq!(
        after(|answer| answer.version = 2),
        Err(ResponseFault::Version(2))
    );
    assert_eq!(
        after(|answer| answer.version = 0x8000_000c),
        Err(ResponseFault::Version(0x8000_000c))
    );
    // The server does not list the version that it answers in.
    assert_eq!(
        after(|answer| answer.versions = vec![2, 3]),
        Err(ResponseFault::Version(1))
    );
    assert_eq!(
        after(|answer| answer.versions = Vec::new()),
        Err(ResponseFault::Version(1))
    );
    assert!(after(|answer| answer.versions = vec![1, 2, 0x8000_0001]).is_ok());
    assert!(after(|answer| answer.versions = (1..=32).collect()).is_ok());
    let wrong = Err(ResponseFault::WrongLength(Tag::VERS));
    assert_eq!(after(|answer| answer.versions = (1..=33).collect()), wrong);
    assert_eq!(after(|answer| answer.versions = vec![2, 1]), wrong);
    assert_eq!(after(|answer| answer.versions = vec![1, 1]), wrong);
}

#[test]
fn a_question_is_no_answer() {
    assert_eq!(
        after(|answer| answer.kind = 0),
        Err(ResponseFault::NotAnAnswer)
    );
    let request = question(SERVER, 9);
    // Somebody sends our own packet back.
    assert_eq!(
        verify(request.packet(), &request),
        Err(ResponseFault::NotAnAnswer)
    );
}

#[test]
fn a_cut_answer_is_refused_at_every_length() {
    let request = question(SERVER, 9);
    let packet = Answer::to(SERVER, &request).packet();
    for length in 0..packet.len() {
        assert!(verify(&packet[..length], &request).is_err(), "{length}");
        // The same with a frame that says how short it is.
        let message = &packet[12..length.max(12)];
        assert!(verify(&frame(message), &request).is_err(), "{length}");
    }
}

#[test]
fn each_value_has_to_be_there_and_has_its_length() {
    let request = question(SERVER, 9);
    let packet = Answer::to(SERVER, &request).packet();
    let message = Message::parse(&packet[12..]).unwrap();
    let tags = [
        Tag::SIG,
        Tag::NONC,
        Tag::TYPE,
        Tag::PATH,
        Tag::SREP,
        Tag::CERT,
        Tag::INDX,
    ];
    let values: Vec<(Tag, &[u8])> = tags
        .iter()
        .map(|tag| (*tag, message.get(*tag).unwrap()))
        .collect();
    assert_eq!(frame(&pack(&values)), packet);

    for tag in tags {
        let without: Vec<_> = values
            .iter()
            .copied()
            .filter(|(other, _)| *other != tag)
            .collect();
        assert_eq!(
            verify(&frame(&pack(&without)), &request),
            Err(ResponseFault::Missing(tag))
        );
    }
    for tag in [Tag::SIG, Tag::NONC, Tag::TYPE, Tag::INDX, Tag::PATH] {
        let longer = [message.get(tag).unwrap(), &[0; 4]].concat();
        let changed: Vec<_> = values
            .iter()
            .map(|(other, value)| {
                (
                    *other,
                    if *other == tag {
                        longer.as_slice()
                    } else {
                        *value
                    },
                )
            })
            .collect();
        assert_eq!(
            verify(&frame(&pack(&changed)), &request),
            Err(ResponseFault::WrongLength(tag))
        );
    }
}

#[test]
fn a_value_that_is_not_known_is_ignored() {
    // Section 7: servers add such values to see whether clients can take it.
    let request = question(SERVER, 9);
    let packet = Answer::to(SERVER, &request).packet();
    let message = Message::parse(&packet[12..]).unwrap();
    let mut values: Vec<(Tag, &[u8])> = [
        Tag::SIG,
        Tag::NONC,
        Tag::TYPE,
        Tag::PATH,
        Tag::SREP,
        Tag::CERT,
        Tag::INDX,
    ]
    .iter()
    .map(|tag| (*tag, message.get(*tag).unwrap()))
    .collect();
    values.push((Tag::ZZZZ, &[1, 2, 3, 4]));
    assert!(verify(&frame(&pack(&values)), &request).is_ok());
}
