//! From the first bytes of a stream to a question and back.

use azlin_content::{PackId, PackName};
use azlin_contract::native::{
    RequestPrefix, ResponsePrefix, Status, Verb, FREED_VERBS, REQUEST_PREFIX_BYTES,
    RESPONSE_PREFIX_BYTES, SPACES_PER_WATCH,
};
use azlin_known::{Read, Why};
use azlin_links::PublicLinkId;
use azlin_seams::RestoreEpoch;
use azlin_wire::{
    bad::{Bad, NotWritten},
    body::BodyLength,
    claimed::Claimed,
    head::{Header, Worth},
    ids::{Again, DropId, Named, NoName, ObjectName, RepositoryName, RequestId},
    limits::{OBJECT_MOST, RESTORE_MOST, TIME_MOST},
    open::End,
    question::{room, Answered, Question},
    refuse::{Refusal, WhyBad, WhyWait},
    values::{Amount, Count, List, ReadBytes, ReadLength, Rows, Setting, Told},
    verbs::*,
};

use crate::{
    memory::taken_by,
    samples::{chain, pack, papers, questions, refusals, repository, space, time},
};

/// What a node does with a stream.
fn read(stream: &[u8]) -> Result<Question, Bad> {
    let prefix = RequestPrefix::parse(stream).unwrap();
    let end = REQUEST_PREFIX_BYTES + room(&prefix)?;
    Question::decode(
        prefix.verb,
        stream.get(REQUEST_PREFIX_BYTES..end).ok_or(Bad::CutOff)?,
    )
}

#[test]
fn a_node_reads_the_question_that_a_client_wrote() {
    for question in questions() {
        let stream = question.start().unwrap();
        assert_eq!(read(&stream), Ok(question));
    }
}

/// The first bit said once that a question may be repeated, and the second one allows data before the end of the handshake. Nobody needs the first: every
/// verb may be sent again. Whoever sends data so early sends it to a server that has not proven yet who it is.
#[test]
fn a_question_with_any_flag_is_refused() {
    for verb in Verb::ALL {
        for bit in 0..16 {
            let prefix = RequestPrefix {
                verb: *verb,
                flags: 1 << bit,
                header_len: 1,
            };
            assert_eq!(room(&prefix), Err(Bad::Flags), "{verb:?}, bit {bit}");
        }
    }
    for question in questions() {
        let stream = question.start().unwrap();
        assert_eq!(stream[2..4], [0, 0], "{:?}", question.verb());
    }
}

/// A program of last year that still sends such a number is refused. It is never understood as something else.
#[test]
fn a_number_that_a_verb_had_once_is_no_question() {
    for number in FREED_VERBS {
        let mut stream = questions()[0].start().unwrap();
        stream[..2].copy_from_slice(&number.to_be_bytes());
        assert!(RequestPrefix::parse(&stream).is_err(), "{number:#06x}");
    }
}

#[test]
fn a_header_that_is_too_long_for_its_verb_is_refused_at_the_prefix() {
    for question in questions() {
        let verb = question.verb();
        let mut prefix = RequestPrefix::parse(&question.start().unwrap()).unwrap();
        prefix.header_len = 16 * 1024;
        let (taken, answer) = taken_by(|| room(&prefix));
        assert!(
            matches!(answer, Err(Bad::TooLong { bytes: 16_384, .. })),
            "{verb:?}: {answer:?}"
        );
        assert_eq!(taken, 0);
    }
}

fn read_answer<A: azlin_wire::question::Answer>(
    stream: &[u8],
) -> Result<Claimed<Answered<A>>, Bad> {
    let prefix = ResponsePrefix::parse(stream).unwrap();
    let end = RESPONSE_PREFIX_BYTES + Answered::<A>::room(&prefix)?;
    Answered::decode(prefix.status, &stream[RESPONSE_PREFIX_BYTES..end])
}

#[test]
fn a_client_reads_the_answer_and_the_refusal_that_a_node_wrote() {
    let done = Answered::Done(PackCancelAnswer {
        outcome: Cancelled::Now,
    });
    assert_eq!(read_answer(&done.start().unwrap()), Ok(Claimed::of(done)));
    for refusal in refusals() {
        let refused: Answered<PackCancelAnswer> = refusal.into();
        assert_eq!(
            read_answer(&refused.start().unwrap()),
            Ok(Claimed::of(refused))
        );
    }
    assert_eq!(Refusal::decode(Status::Ok, &[0xa0]), Err(Bad::NoRefusal));
}

/// Whoever reads "done" and whoever reads a refusal still has only the word of a server.
#[test]
fn what_a_server_told_stays_told() {
    let answer = |answered: Answered<PackCancelAnswer>| -> Claimed<Answered<PackCancelAnswer>> {
        read_answer(&answered.start().unwrap()).unwrap()
    };
    let outcome = Cancelled::Now;
    let done = answer(Answered::Done(PackCancelAnswer { outcome }));
    assert_eq!((done.status(), done.body()), (Status::Ok, BodyLength::None));
    assert_eq!(done.done(), Ok(Claimed::of(PackCancelAnswer { outcome })));
    for refusal in refusals() {
        let refused = answer(refusal.clone().into());
        assert_eq!(
            (refused.status(), refused.body()),
            (refusal.status(), refusal.body())
        );
        assert_eq!(refused.done(), Err(Claimed::of(refusal)));
    }
}

/// Two answers that a client must not take for each other: after `Node` a write may have happened, after `TooFew` it did not.
#[test]
fn too_few_servers_is_another_answer_than_a_write_that_may_have_happened() {
    use azlin_wire::refuse::RetryAfter;
    // the header of a `retry_after` with a wait of 1,500 milliseconds
    let read = |why: u8| -> Result<WhyWait, Bad> {
        let header = [0xa2, 0x01, 0x19, 0x05, 0xdc, 0x02, why];
        let refusal = Refusal::decode(Status::RetryAfter, &header)?.to_check();
        assert_eq!(refusal.encode().unwrap(), header);
        match refusal {
            Refusal::RetryAfter(RetryAfter { why, .. }) => Ok(why),
            other => panic!("another refusal: {other:?}"),
        }
    };
    assert_eq!(read(3), Ok(WhyWait::Node));
    assert_eq!(read(4), Ok(WhyWait::TooFew));
    assert_eq!(read(5), Ok(WhyWait::NoRoomWhileAway));
    assert_eq!(read(6), Ok(WhyWait::Time));
    assert_eq!(read(7), Ok(WhyWait::SetBack));
    assert!(matches!(read(8), Err(Bad::UnknownWord { .. })));
}

#[test]
fn bytes_that_are_no_question_get_the_refusal_that_says_why() {
    let why = |bad: Bad| match Refusal::from(bad) {
        Refusal::BadRequest(header) => Some(header.why),
        _ => None,
    };
    assert_eq!(why(Bad::UnknownKey { key: 9 }), Some(WhyBad::UnknownKey));
    assert_eq!(
        why(Bad::OverLimit { field: "length" }),
        Some(WhyBad::OverLimit)
    );
}

#[test]
fn a_pack_has_the_id_that_belongs_to_its_hash() {
    let question = questions()
        .into_iter()
        .find(|question| question.verb() == Verb::PackPut)
        .unwrap();
    let Question::PackPut(mut put) = question else {
        panic!("another question")
    };
    put.hash = PackName::from_bytes([9; 32]);
    let wrong = Bad::NotAllowed { field: "pack" };
    assert_eq!(
        Question::from(put.clone()).start(),
        Err(NotWritten::Bad(wrong)),
        "a client does not send it"
    );
    assert_eq!(
        Question::decode(Verb::PackPut, &put.encode().unwrap()),
        Err(wrong),
        "a node does not take it"
    );
}

/// `pack_commit` refuses the name of a drop. A pack of this class would be sent and written, and nobody could ever give it a name.
#[test]
fn a_pack_has_a_class_that_it_can_be_committed_under() {
    let Question::PackPut(mut put) = sample(Verb::PackPut) else {
        panic!("another question")
    };
    for class in [ObjectClass::Pack, ObjectClass::Repository] {
        put.class = class;
        assert!(Question::from(put.clone()).start().is_ok(), "{class:?}");
    }
    put.class = ObjectClass::Drop;
    let wrong = Bad::NotAllowed { field: "class" };
    assert_eq!(
        Question::from(put.clone()).start(),
        Err(NotWritten::Bad(wrong)),
        "a client does not send it"
    );
    assert_eq!(
        Question::decode(Verb::PackPut, &put.encode().unwrap()),
        Err(wrong),
        "a node does not take it"
    );
}

/// The next question names the last row of an answer. After an answer without a row that says "more", a client would ask the same question for ever.
#[test]
fn an_answer_that_goes_on_has_a_row() {
    let answers = |rows: u64, rest: Rest| {
        let rows = Rows::new(rows).unwrap();
        let links = LinkListAnswer { rows, rest };
        let entries = SpaceChainGetAnswer {
            rows,
            rest,
            ..chain::part()
        };
        let team = TeamLogGetAnswer {
            head: papers::team_head(),
            rows,
            rest,
        };
        [
            Answered::<LinkListAnswer>::decode(Status::Ok, &links.encode().unwrap()).map(|_| ()),
            Answered::<SpaceChainGetAnswer>::decode(Status::Ok, &entries.encode().unwrap())
                .map(|_| ()),
            Answered::<TeamLogGetAnswer>::decode(Status::Ok, &team.encode().unwrap()).map(|_| ()),
        ]
    };
    assert_eq!(answers(0, Rest::End), [Ok(()); 3]);
    assert_eq!(answers(1, Rest::More), [Ok(()); 3]);
    let wrong: Result<(), Bad> = Err(Bad::NotAllowed { field: "rest" });
    assert_eq!(answers(0, Rest::More), [wrong; 3]);
}

/// The type of a time comes out of another crate and does not know the limit of the field. A node whose clock is wrong learns it by itself, and not
/// from each client that refuses its answer.
#[test]
fn a_time_after_the_year_9999_is_not_written() {
    let answer = |seconds| PackCommitAnswer {
        again: Again::Now,
        time: time(seconds),
        pieces: Pieces::Home {
            may_lose: MayLose::OneServer,
        },
    };
    assert!(answer(TIME_MOST).encode().is_ok());
    assert_eq!(
        answer(TIME_MOST + 1).encode(),
        Err(NotWritten::Bad(Bad::OverLimit { field: "time" }))
    );
}

#[test]
fn a_part_of_an_object_is_not_longer_than_the_object() {
    let answer = |length| ObjectGetAnswer {
        whole: ReadLength::new(100).unwrap(),
        hash: pack().0,
        length: ReadBytes::new(length).unwrap(),
    };
    let read =
        |length| Answered::<ObjectGetAnswer>::decode(Status::Ok, &answer(length).encode().unwrap());
    assert!(read(100).is_ok());
    assert_eq!(read(101), Err(Bad::NotAllowed { field: "length" }));
    assert_eq!(read(0).unwrap().body(), BodyLength::None);
}

#[test]
fn a_node_cannot_send_more_than_was_asked_for() {
    let pack = Wanted::Pack { id: pack().1 };
    let restore = Wanted::Restore {
        number: RestoreEpoch::new(2),
    };
    let asked = |object: &Wanted, from, much| ObjectGet {
        space: space(),
        object: object.clone(),
        from: ReadBytes::new(from).unwrap(),
        much,
    };
    let answer = |whole, length| ObjectGetAnswer {
        whole: ReadLength::new(whole).unwrap(),
        hash: self::pack().0,
        length: ReadBytes::new(length).unwrap(),
    };
    let ten = HowMuch::Bytes {
        count: ReadLength::new(10).unwrap(),
    };
    let wrong = Err(Bad::NotAllowed { field: "length" });

    let start = asked(&pack, 0, ten);
    assert_eq!(answer(100, 10).answers(&start), Ok(()));
    assert_eq!(
        answer(100, 11).answers(&start),
        wrong,
        "more than asked for"
    );
    assert_eq!(answer(100, 9).answers(&start), wrong, "a part of the part");
    let end = asked(&pack, 95, ten);
    assert_eq!(
        answer(100, 5).answers(&end),
        Ok(()),
        "the object ends before"
    );
    let all = asked(&pack, 95, HowMuch::ToTheEnd);
    assert_eq!(answer(100, 5).answers(&all), Ok(()));
    assert_eq!(answer(100, 0).answers(&asked(&pack, 101, ten)), Ok(()));

    // What a restore says about one space is short, and a longer answer is none.
    let (longest, restore) = (u64::from(RESTORE_MOST), asked(&restore, 0, ten));
    assert_eq!(answer(longest, 10).answers(&restore), Ok(()));
    assert_eq!(
        answer(longest + 1, 10).answers(&restore),
        Err(Bad::TooLong {
            bytes: longest + 1,
            most: longest
        })
    );
    assert_eq!(answer(u64::from(OBJECT_MOST), 10).answers(&start), Ok(()));
}

/// A file request lets a stranger put files into a space. Such a file comes in with `request_upload` only: the node counts it there.
#[test]
fn nobody_commits_a_pack_under_the_name_of_a_file_that_came_in() {
    let question = questions()
        .into_iter()
        .find(|question| question.verb() == Verb::PackCommit)
        .unwrap();
    let Question::PackCommit(mut commit) = question else {
        panic!("another question")
    };
    commit.name = ObjectName::Drop {
        request: RequestId::from_bytes([1; 16]),
        drop: DropId::from_bytes([2; 16]),
    };
    assert_eq!(
        Question::decode(Verb::PackCommit, &commit.encode().unwrap()),
        Err(Bad::NotAllowed { field: "name" })
    );
}

#[test]
fn a_list_goes_on_after_an_object_of_its_own_class() {
    let list = |name| ObjectList {
        space: space(),
        class: ObjectClass::Pack,
        which: WhichObjects::There,
        after: After::Name { name },
        most: Count::new(1).unwrap(),
    };
    let read =
        |question: ObjectList| Question::decode(Verb::ObjectList, &question.encode().unwrap());
    assert!(read(list(ObjectName::Pack {
        id: PackId::from_bytes([1; 16])
    }))
    .is_ok());
    assert_eq!(
        read(list(repository("log/1"))),
        Err(Bad::NotAllowed { field: "after" })
    );
}

/// Whoever asks for one link and goes on behind it would get an empty answer, and that says "there is no such link".
#[test]
fn a_question_for_one_link_has_no_second_part() {
    let link = PublicLinkId::from_bytes([0, 0, 0, 0, 0, 0, 1, 0]).unwrap();
    let read = |of, after| {
        let list = LinkList {
            of,
            after,
            most: Count::new(1).unwrap(),
        };
        Question::decode(Verb::LinkList, &list.encode().unwrap()).map(|_| ())
    };
    let behind = AfterLink::Link { link };
    assert_eq!(read(LinksOf::One { link }, AfterLink::Start), Ok(()));
    let wrong = Err(Bad::NotAllowed { field: "after" });
    assert_eq!(read(LinksOf::One { link }, behind), wrong);
    for of in [LinksOf::Everything, LinksOf::Space { space: space() }] {
        assert_eq!(read(of, behind), Ok(()));
    }
}

/// The sample with this verb.
fn sample(verb: Verb) -> Question {
    questions()
        .into_iter()
        .find(|question| question.verb() == verb)
        .unwrap()
}

/// The groups of a `watch`, the people of a link: the same ones in another order would be another question with the same meaning, and one that
/// stands twice would count twice.
#[test]
fn a_set_is_written_in_order_and_each_member_once() {
    let Question::Watch(watch) = sample(Verb::Watch) else {
        panic!("another question")
    };
    let [first] = watch.cursor.as_slice() else {
        panic!("the sample has one group")
    };
    let second = Position {
        group: azlin_regbase::MetaGroupId::new(first.group.get() + 1),
        ..first.clone()
    };
    let read = |cursor: Vec<Position>| {
        let watch = Watch {
            cursor: List::new(cursor).unwrap(),
            first: Amount::of(3000),
        };
        Question::decode(Verb::Watch, &watch.encode().unwrap()).map(|_| ())
    };
    let wrong = Err(Bad::NotAllowed { field: "cursor" });
    assert_eq!(read(vec![first.clone(), second.clone()]), Ok(()));
    assert_eq!(read(vec![second, first.clone()]), wrong);
    assert_eq!(read(vec![first.clone(), first.clone()]), wrong);

    let Question::LinkCreate(link) = sample(Verb::LinkCreate) else {
        panic!("another question")
    };
    let read = |people: &[u8]| {
        let people = people
            .iter()
            .map(|one| azlin_regbase::MemberId::from_bytes([*one; 16]))
            .collect();
        let mut link = link.clone();
        link.options.audience = Audience::People {
            people: List::new(people).unwrap(),
        };
        Question::decode(Verb::LinkCreate, &link.encode().unwrap()).map(|_| ())
    };
    let wrong = Err(Bad::NotAllowed { field: "people" });
    assert_eq!(read(&[1, 2]), Ok(()));
    assert_eq!(read(&[2, 1]), wrong);
    assert_eq!(read(&[1, 1]), wrong);
}

/// The device says at the beginning how many spaces it will name. The node counts them, so it takes no number that it would never reach.
#[test]
fn a_watch_names_no_more_spaces_than_a_node_takes() {
    let Question::Watch(mut watch) = sample(Verb::Watch) else {
        panic!("another question")
    };
    let mut read = |first| {
        watch.first = Amount::of(first);
        Question::decode(Verb::Watch, &watch.encode().unwrap()).map(|_| ())
    };
    assert_eq!(read(SPACES_PER_WATCH), Ok(()));
    assert_eq!(
        read(SPACES_PER_WATCH + 1),
        Err(Bad::OverLimit { field: "first" })
    );
}

/// A later piece of a file names its first piece. One that names itself would wait for ever for something that is not there.
#[test]
fn a_piece_of_a_file_is_not_its_own_first_one() {
    let Question::RequestUpload(mut piece) = sample(Verb::RequestUpload) else {
        panic!("another question")
    };
    let mut read = |first| {
        piece.first = first;
        Question::decode(Verb::RequestUpload, &piece.encode().unwrap()).map(|_| ())
    };
    let other = DropId::from_bytes([0xee; 16]);
    assert_eq!(read(Setting::Unset), Ok(()));
    assert_eq!(read(Setting::Is(other)), Ok(()));
    let Question::RequestUpload(asked) = sample(Verb::RequestUpload) else {
        panic!("another question")
    };
    assert_eq!(
        read(Setting::Is(asked.drop)),
        Err(Bad::NotAllowed { field: "first" })
    );
}

#[test]
fn a_shard_is_not_longer_than_its_stripe() {
    let Question::ShardPut(mut put) = sample(Verb::ShardPut) else {
        panic!("another question")
    };
    let read = |put: &ShardPut| Question::decode(Verb::ShardPut, &put.encode().unwrap());
    put.shard.length = put.shard.stripe_length;
    assert!(read(&put).is_ok());
    put.shard.stripe_length = azlin_wire::values::StripeLength::new(1).unwrap();
    assert_eq!(read(&put), Err(Bad::NotAllowed { field: "length" }));
}

#[test]
fn an_answer_with_another_count_of_links_gives_no_pairs() {
    let Question::LinkRevoke(asked) = sample(Verb::LinkRevoke) else {
        panic!("another question")
    };
    let answer = |outcomes| LinkRevokeAnswer {
        outcomes: List::new(outcomes).unwrap(),
    };
    assert_eq!(
        answer(vec![LinkEnded::Now]).pairs(&asked),
        Ok(vec![(asked.links.as_slice()[0], LinkEnded::Now)])
    );
    assert_eq!(
        answer(vec![LinkEnded::Now, LinkEnded::Now]).pairs(&asked),
        Err(Bad::NotAllowed { field: "outcomes" })
    );
}

#[test]
fn an_answer_to_delete_with_another_count_gives_no_pairs() {
    let named = |name| Named {
        name: repository(name),
        hash: pack().0,
    };
    let asked = [named("log/1"), named("log/2")];
    let answer = |outcomes: Vec<Deleted>| Deletions {
        outcomes: List::new(outcomes).unwrap(),
    };
    let both = answer(vec![Deleted::Gone, Deleted::NotThere]);
    assert_eq!(
        both.pairs(&asked).unwrap()[1],
        (&asked[1], &Deleted::NotThere)
    );
    assert_eq!(
        answer(vec![Deleted::Gone]).pairs(&asked),
        Err(Bad::NotAllowed { field: "outcomes" })
    );
}

#[test]
fn the_name_of_a_stranger_cannot_leave_its_place() {
    for good in ["a", "log/00000000000000a7-3f9c", "a/b/c/d", "v2.1_x"] {
        assert_eq!(RepositoryName::parse(good).unwrap().as_str(), good);
    }
    let long = "a".repeat(161);
    for (bad, why) in [
        ("", NoName::Length),
        (long.as_str(), NoName::Length),
        ("a/b/c/d/e", NoName::Parts),
        ("..", NoName::Begin),
        ("log/../../etc", NoName::Begin),
        ("/etc", NoName::Begin),
        ("log/", NoName::Begin),
        ("log//1", NoName::Begin),
        (".hidden", NoName::Begin),
        ("-rf", NoName::Begin),
        ("Log", NoName::Begin),
        ("lOG", NoName::Sign),
        ("a\\b", NoName::Sign),
        ("a\0", NoName::Sign),
        ("a b", NoName::Sign),
        ("a\u{e4}", NoName::Sign),
    ] {
        assert_eq!(RepositoryName::parse(bad), Err(why), "{bad:?}");
    }
    // The same rule for bytes that come over the wire: the choice `[2, ".."]`.
    let value = azlin_cbor::Value::Array(vec![
        azlin_cbor::Value::Uint(2),
        azlin_cbor::Value::Text("..".to_string()),
    ]);
    assert_eq!(
        ObjectName::from_value(&value, "object"),
        Err(Bad::NotAllowed { field: "name" })
    );
}

#[test]
fn not_there_and_not_known_stay_two_answers() {
    let told = [
        Told::from(Read::Known(Count::new(3).unwrap())),
        Told::from(Read::NotThere),
        Told::from(Read::NotKnown(Why::NoAnswer)),
        Told::SignedByAnother,
    ];
    for (at, one) in told.iter().enumerate() {
        assert_eq!(Told::from_value(&one.to_value(), "last").as_ref(), Ok(one));
        for other in &told[at + 1..] {
            assert_ne!(one.to_value(), other.to_value());
        }
    }
}

#[test]
fn a_body_has_the_length_that_its_header_promised() {
    let too_long = |bytes, most| Err(Bad::TooLong { bytes, most });
    for (body, length, answer) in [
        (BodyLength::None, 0, Ok(())),
        (BodyLength::None, 1, Err(Bad::Body)),
        (BodyLength::Exactly(5), 4, Err(Bad::CutOff)),
        (BodyLength::Exactly(5), 5, Ok(())),
        (BodyLength::Exactly(5), 6, too_long(6, 5)),
        (BodyLength::UpTo(5), 0, Err(Bad::Body)),
        (BodyLength::UpTo(5), 1, Ok(())),
        (BodyLength::UpTo(5), 6, too_long(6, 5)),
    ] {
        assert_eq!(body.fits(length), answer, "{body:?}, {length} bytes");
    }
}

#[test]
fn a_stream_ends_with_the_number_of_a_status() {
    for status in Status::ALL {
        let end = End::of(*status);
        assert_eq!(End::from_number(u64::from(end.number())), Some(end));
        assert_eq!(end == End::Ordinary, *status == Status::Ok);
    }
    for number in [16, 0x1_0000, u64::MAX] {
        assert_eq!(End::from_number(number), None, "{number}");
    }
}
