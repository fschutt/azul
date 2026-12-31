//! What the metadata group signs: the bytes of each document, and what a device checks before it believes one.
//!
//! The bytes in these tests are written by hand after the format: a map with the fields 1, 2, 3 and so on. They are
//! not copied from what the code prints.

mod common;

use std::num::NonZeroU64;

use azlin_chain::{
    AskAgain, AskedTime, Document, DocumentRefusal, DocumentVerifier, GroupTime, GroupsOfMap,
    LastEntry, LogRecordEnd, NoDocument, NoTime, NotByTheGroup, NotFresh, Running, Signed,
    SignedEnds, SignedTime, SpaceHead, SpaceLog, TeamHead, TimeAnswer, TimeQuestion, TimeQuestions,
    TimeRefusal, LOG_ENDS_MOST, LOG_ENDS_V1, SPACE_HEAD_V1, TEAM_HEAD_V1, TIME_PATH_MOST,
    TIME_QUESTIONS_MOST, TIME_V1,
};
use azlin_merkle::{LeafIndex, TreeSize};
use azlin_regbase::{LogName, MetaGroupId, Place, RecordNumber, RecordPlace};
use azlin_seams::sim::Rng;
use azlin_seams::{AccountId, Domain, SpaceId, Span, Stamp, VerifyError};

use common::*;

/// 1,800,000,000 seconds, a number of four bytes: `1a 6b 49 d2 00`.
const NOON: u64 = 1_800_000_000;
const NOON_BYTES: [u8; 5] = [0x1a, 0x6b, 0x49, 0xd2, 0x00];

fn account(fill: u8) -> AccountId {
    AccountId::from_bytes([fill; 16])
}

fn space_id(fill: u8) -> SpaceId {
    SpaceId::from_bytes([fill; 16])
}

fn number(number: u64) -> NonZeroU64 {
    NonZeroU64::new(number).expect("not 0")
}

fn team_head() -> TeamHead {
    TeamHead {
        account: account(0x11),
        place: Place {
            seq: seq(57),
            hash: hash_of_fill(0x22),
            restores: epoch(2),
        },
        state: hash_of_fill(0x33),
        times: hash_of_fill(0x3a),
        signed: at(NOON),
    }
}

fn space_head(log: SpaceLog) -> SpaceHead {
    SpaceHead {
        account: account(0x11),
        space: space_id(0x44),
        place: Place {
            seq: seq(9),
            hash: hash_of_fill(0x22),
            restores: epoch(2),
        },
        times: hash_of_fill(0x3a),
        log,
        signed: at(NOON),
    }
}

fn entry_41() -> SpaceLog {
    SpaceLog::At {
        entry: LastEntry {
            number: number(41),
            hash: hash_of_fill(0x55),
        },
        restores: epoch(3),
    }
}

fn time() -> SignedTime {
    SignedTime {
        group: MetaGroupId::new(3),
        time: at(NOON),
        rows: TreeSize(5),
        root: hash_of_fill(0x66),
    }
}

fn end_of(log: u8, records: u64) -> LogRecordEnd {
    LogRecordEnd {
        log: LogName::from_bytes([log; 16]),
        end: RecordPlace {
            number: RecordNumber::new(records).expect("not 0"),
            running: hash_of_fill(0x99),
        },
    }
}

fn ends() -> SignedEnds {
    SignedEnds {
        account: account(0x11),
        space: space_id(0x44),
        at: at(NOON),
        ends: vec![end_of(0x77, 5), end_of(0x88, 300)],
    }
}

/// 16 bytes, as the codec writes them: `50` and the bytes.
fn id(fill: u8) -> Vec<u8> {
    [vec![0x50], vec![fill; 16]].concat()
}

/// 48 bytes, as the codec writes them: `58 30` and the bytes.
fn hash(fill: u8) -> Vec<u8> {
    [vec![0x58, 0x30], vec![fill; 48]].concat()
}

fn joined(parts: &[&[u8]]) -> Vec<u8> {
    parts.concat()
}

#[track_caller]
fn one_form<T: Document + PartialEq + std::fmt::Debug>(document: &T, bytes: &[u8], name: &str) {
    assert_eq!(document.text().expect("it fits"), bytes);
    assert_eq!(T::read(bytes).as_ref(), Ok(document));
    let signed = Signed::<T>::read(bytes, key_of(MetaGroupId::FIRST).public().id(), Vec::new());
    let under = [name.as_bytes(), &[0], bytes].concat();
    assert_eq!(signed.map(|signed| signed.signed_bytes()), Ok(under));
}

#[test]
fn the_head_of_a_team_log_has_these_bytes() {
    let bytes = joined(&[
        &[0xa7, 0x01],
        &id(0x11),
        &[0x02, 0x18, 57, 0x03],
        &hash(0x22),
        &[0x04, 0x02, 0x05],
        &hash(0x33),
        &[0x06],
        &hash(0x3a),
        &[0x07],
        &NOON_BYTES,
    ]);
    one_form(&team_head(), &bytes, "azlin-team-head-v1");
}

#[test]
fn the_head_of_a_space_has_these_bytes() {
    let before = joined(&[
        &[0xa8, 0x01],
        &id(0x11),
        &[0x02],
        &id(0x44),
        &[0x03, 0x09, 0x04],
        &hash(0x22),
        &[0x05, 0x02, 0x06],
        &hash(0x3a),
        &[0x07],
    ]);
    // A list: the number of the case, the entry as a map of number and hash, the restore.
    let with_an_entry = joined(&[
        &before,
        &[0x83, 0x02, 0xa2, 0x01, 0x18, 41, 0x02],
        &hash(0x55),
        &[0x03, 0x08],
        &NOON_BYTES,
    ]);
    one_form(
        &space_head(entry_41()),
        &with_an_entry,
        "azlin-space-head-v1",
    );
    // Without an entry only the restore stands beside the number of the case: the first entry always gets the number 1.
    let never = SpaceLog::Never { restores: epoch(3) };
    let without = joined(&[&before, &[0x82, 0x01, 0x03, 0x08], &NOON_BYTES]);
    one_form(&space_head(never), &without, "azlin-space-head-v1");
}

#[test]
fn the_signed_time_has_these_bytes() {
    let bytes = joined(&[
        &[0xa4, 0x01, 0x03, 0x02],
        &NOON_BYTES,
        &[0x03, 0x05, 0x04],
        &hash(0x66),
    ]);
    one_form(&time(), &bytes, "azlin-time-v1");
}

#[test]
fn the_ends_of_the_logs_have_these_bytes() {
    let bytes = joined(&[
        &[0xa4, 0x01],
        &id(0x11),
        &[0x02],
        &id(0x44),
        &[0x03],
        &NOON_BYTES,
        &[0x04, 0x82],
        &[0xa2, 0x01],
        &id(0x77),
        &[0x02, 0xa2, 0x01, 0x05, 0x02],
        &hash(0x99),
        &[0xa2, 0x01],
        &id(0x88),
        &[0x02, 0xa2, 0x01, 0x19, 0x01, 0x2c, 0x02],
        &hash(0x99),
    ]);
    one_form(&ends(), &bytes, "azlin-log-ends-v1");
}

/// Signs `says` under each of the four names. Only its own may count.
fn counts_under_its_own_name_only<T: Document + Clone>(
    says: &T,
    verify: impl Fn(&Signed<T>) -> bool,
) {
    let names: [Domain; 4] = [TEAM_HEAD_V1, SPACE_HEAD_V1, TIME_V1, LOG_ENDS_V1];
    let counted: Vec<&str> = names
        .iter()
        .filter(|name| verify(&signs(key_of(MetaGroupId::FIRST), name, says.clone())))
        .map(Domain::as_str)
        .collect();
    assert_eq!(counted, [T::DOMAIN.as_str()]);
}

#[test]
fn no_document_counts_as_another_one() {
    let (anna, plans) = (account(0x11), space_id(0x44));
    counts_under_its_own_name_only(&team_head(), |head| head.check(anna, documents()).is_ok());
    counts_under_its_own_name_only(&space_head(entry_41()), |head| {
        head.check(anna, plans, documents()).is_ok()
    });
    counts_under_its_own_name_only(&ends(), |ends| ends.check(anna, plans, documents()).is_ok());
    let asked = TimeQuestions::new(&[question(1)]).expect("one question");
    counts_under_its_own_name_only(&asked.time(MetaGroupId::FIRST, at(NOON)), |time| {
        let answer = asked.answer(LeafIndex(0), time).expect("the question");
        time_for(&answer, 1, None).is_ok()
    });

    let texts = [
        team_head().text(),
        space_head(entry_41()).text(),
        time().text(),
        ends().text(),
    ]
    .map(|text| text.expect("it fits"));
    for (at, text) in texts.iter().enumerate() {
        let read = [
            TeamHead::read(text).is_ok(),
            SpaceHead::read(text).is_ok(),
            SignedTime::read(text).is_ok(),
            SignedEnds::read(text).is_ok(),
        ];
        let own: Vec<bool> = (0..4).map(|kind| kind == at).collect();
        assert_eq!(read[..], own[..], "the text {at} read as each of the four");
    }
}

#[test]
fn a_head_of_another_account_or_space_is_the_answer_to_another_question() {
    let team = group_signs(team_head());
    let checked = team.check(account(0x11), documents());
    assert_eq!(checked.map(|head| *head.says()), Ok(team_head()));
    assert_eq!(
        team.check(account(0x12), documents()),
        Err(DocumentRefusal::OtherList)
    );
    let space = group_signs(space_head(entry_41()));
    for (of, what) in [(0x12, 0x44), (0x11, 0x45)] {
        assert_eq!(
            space.check(account(of), space_id(what), documents()),
            Err(DocumentRefusal::OtherList)
        );
    }
}

#[test]
fn a_field_that_was_changed_after_the_signing_is_noticed() {
    let signed = group_signs(team_head());
    let changed: [fn(&mut TeamHead); 5] = [
        |head| head.place.seq = seq(58),
        |head| head.place.hash = hash_of_fill(0x23),
        |head| head.place.restores = epoch(3),
        |head| head.state = hash_of_fill(0x34),
        |head| head.signed = at(NOON + 1),
    ];
    for change in changed {
        let mut head = team_head();
        change(&mut head);
        assert!(matches!(
            forged(&signed, head).check(account(0x11), documents()),
            Err(DocumentRefusal::NotSigned(NotByTheGroup::BadSignature(
                VerifyError::BadSignature
            )))
        ));
    }
}

/// The device asks for the time 100 seconds after it was started.
const ASKED: u64 = 100;

/// Its clock that only runs forward shows so many seconds.
fn running(secs: u64) -> Running {
    Running::since_the_start(Span::secs(secs))
}

/// The time of the group that signs for the account of the tests, as a device gets it.
fn now(time: u64) -> GroupTime {
    asked_at(ASKED, time)
}

/// The same for a question that was drawn at `asked` by the clock of the device.
fn asked_at(asked: u64, time: u64) -> GroupTime {
    let answer = &answers(MetaGroupId::FIRST, 1, time)[0];
    let asked = AskedTime::new(question(1), running(asked));
    let got = answer.check(&asked, MetaGroupId::FIRST, None, documents());
    got.expect("the answer to this question")
}

/// `Ok` with the time in the head, when it counts at `time`.
fn head_at_noon_counts_at(time: u64) -> Result<u64, NotFresh> {
    let head = group_signs(team_head());
    let checked = head
        .check(account(0x11), documents())
        .expect("signed by the group");
    let fresh = checked.fresh(&now(time), running(ASKED))?;
    Ok(fresh.signed.as_secs())
}

#[test]
fn a_head_counts_for_ten_minutes() {
    assert_eq!(head_at_noon_counts_at(NOON), Ok(NOON));
    assert_eq!(head_at_noon_counts_at(NOON + 600), Ok(NOON));
    let by = Span::secs(601);
    assert_eq!(
        head_at_noon_counts_at(NOON + 601),
        Err(NotFresh::TooOld { by })
    );
}

/// The clock of a server was four years ahead for an hour. The head that was signed then would be new until its date.
#[test]
fn a_head_from_a_clock_that_was_wrong_counts_for_nothing() {
    // The device's time can be a little behind: it is from the last answer.
    assert_eq!(head_at_noon_counts_at(NOON - 600), Ok(NOON));
    let by = Span::secs(601);
    assert_eq!(
        head_at_noon_counts_at(NOON - 601),
        Err(NotFresh::Ahead { by })
    );
    let by = Span::days(4 * 365);
    assert_eq!(
        head_at_noon_counts_at(NOON - by.as_secs()),
        Err(NotFresh::Ahead { by })
    );
}

/// The clock of the device that only runs forward counts on from the answer.
#[test]
fn the_time_of_the_group_goes_on_without_another_question() {
    let table = group_signs(ends());
    let checked = table
        .check(account(0x11), space_id(0x44), documents())
        .expect("signed by the group");
    let asked = now(NOON - 100);
    assert_eq!(asked.group(), MetaGroupId::FIRST);
    let counts = |later: u64| checked.fresh(&asked, running(ASKED + later)).is_ok();
    assert!(counts(0));
    assert!(counts(700));
    assert!(!counts(701));
}

/// A server takes the question at eight, has the time signed, and hands the answer over at eleven, together with a head
/// of five to eight. The device counts from its question, so the head is three hours old.
#[test]
fn an_answer_that_was_held_up_makes_no_old_head_new() {
    let head = group_signs(TeamHead {
        signed: at(NOON - 300),
        ..team_head()
    });
    let checked = head
        .check(account(0x11), documents())
        .expect("signed by the group");
    let three_hours = 3 * 3_600;
    let by = Span::secs(three_hours + 300);
    assert_eq!(
        checked.fresh(&now(NOON), running(ASKED + three_hours)),
        Err(NotFresh::TooOld { by })
    );
}

#[test]
fn one_answer_lasts_for_twelve_hours() {
    let half_a_day = 12 * 3_600;
    let time = now(NOON);
    assert_eq!(
        time.at(running(ASKED + half_a_day)),
        Ok(at(NOON + half_a_day))
    );
    let after = running(ASKED + half_a_day + 1);
    assert_eq!(time.at(after), Err(AskAgain::TooLongAgo));
    // The head of a minute ago is refused with it, and not taken for an old one.
    let head = group_signs(TeamHead {
        signed: at(NOON + half_a_day),
        ..team_head()
    });
    let checked = head
        .check(account(0x11), documents())
        .expect("signed by the group");
    let refusal = NotFresh::AskAgain(AskAgain::TooLongAgo);
    assert_eq!(checked.fresh(&time, after), Err(refusal));
}

/// The computer was started anew, and somebody kept the time in a file.
#[test]
fn a_clock_that_went_back_says_nothing() {
    let time = now(NOON);
    assert_eq!(time.at(running(ASKED)), Ok(at(NOON)));
    assert_eq!(time.at(running(ASKED - 1)), Err(AskAgain::ClockWentBack));
}

// ---- which keys count ----

/// The group had one key until noon and has another one since. The old one was found on a server that somebody bought.
#[test]
fn a_key_signs_only_in_its_time() {
    let (old, new) = (document_key(3), document_key(4));
    let keys = vec![
        signs_between(&old, 0, NOON),
        signs_between(&new, NOON, NOON + 1_000),
    ];
    let groups = Groups(vec![(MetaGroupId::FIRST, keys)]);
    let signed_at = |key, time| {
        let says = TeamHead {
            signed: at(time),
            ..team_head()
        };
        let head = signs(key, &TEAM_HEAD_V1, says);
        head.check(account(0x11), documents_of(&groups)).map(|_| ())
    };
    let outside = Err(DocumentRefusal::NotSigned(NotByTheGroup::BadSignature(
        VerifyError::BadKey,
    )));
    assert_eq!(signed_at(&old, NOON - 1), Ok(()));
    assert_eq!(signed_at(&old, NOON), outside);
    assert_eq!(signed_at(&new, NOON - 1), outside);
    assert_eq!(signed_at(&new, NOON), Ok(()));
    assert_eq!(signed_at(&new, NOON + 999), Ok(()));
    assert_eq!(signed_at(&new, NOON + 1_000), outside);
}

/// Somebody broke into the second group. It signs for nobody but its own accounts.
#[test]
fn a_group_signs_only_for_its_own_accounts() {
    let (anna, plans) = (account(0x11), space_id(0x44));
    let refused = DocumentRefusal::NotSigned(NotByTheGroup::KeyNotKnown);
    let head = other_group_signs(team_head());
    assert_eq!(head.check(anna, documents()), Err(refused));
    let head = other_group_signs(space_head(entry_41()));
    assert_eq!(head.check(anna, plans, documents()), Err(refused));
    let table = other_group_signs(ends());
    assert_eq!(table.check(anna, plans, documents()), Err(refused));

    // A time that names the first group, with the key of the second one.
    let asked = TimeQuestions::new(&[question(1)]).expect("one question");
    let time = other_group_signs(asked.time(MetaGroupId::FIRST, at(NOON)));
    let answer = asked.answer(LeafIndex(0), &time).expect("the question");
    assert_eq!(
        time_for(&answer, 1, None),
        Err(TimeRefusal::NotSigned(NotByTheGroup::KeyNotKnown))
    );
}

/// The group has a new key since yesterday, and the map of this device is older. That is no lie of the server.
#[test]
fn a_key_that_is_not_known_here_is_no_bad_signature() {
    struct Nobody;
    impl GroupsOfMap for Nobody {
        fn group_of(&self, _account: &AccountId) -> Option<MetaGroupId> {
            None
        }
        fn keys_of(&self, _group: MetaGroupId) -> &[azlin_chain::CredentialKey] {
            &[]
        }
    }
    let head = group_signs(team_head());
    let without_keys = Groups(vec![(MetaGroupId::FIRST, Vec::new())]);
    let old_map = documents_of(&without_keys);
    let empty_map = DocumentVerifier {
        groups: &Nobody,
        ..documents()
    };
    for by in [old_map, empty_map] {
        assert_eq!(
            head.check(account(0x11), by),
            Err(DocumentRefusal::NotSigned(NotByTheGroup::KeyNotKnown))
        );
        assert_eq!(
            by.some_key_of(
                &account(0x11),
                at(NOON),
                &head.signed_bytes(),
                head.signatures()
            ),
            Err(NotByTheGroup::KeyNotKnown)
        );
    }
}

#[test]
fn the_ends_of_another_space_are_not_taken() {
    let table = group_signs(ends());
    let checked = table.check(account(0x11), space_id(0x44), documents());
    let found = checked.map(|ends| ends.end(&LogName::from_bytes([0x88; 16])));
    assert_eq!(found, Ok(Some(end_of(0x88, 300).end)));
    assert_eq!(ends().end(&LogName::from_bytes([0x78; 16])), None);
    for (of, what) in [(0x12, 0x44), (0x11, 0x45)] {
        assert_eq!(
            table.check(account(of), space_id(what), documents()),
            Err(DocumentRefusal::OtherList)
        );
    }
}

#[test]
fn a_log_has_one_end_in_the_table() {
    let with = |rows: Vec<LogRecordEnd>| SignedEnds {
        ends: rows,
        ..ends()
    };
    let twice = with(vec![end_of(0x77, 5), end_of(0x77, 6)]);
    assert_eq!(twice.text(), Err(NoDocument::NotInOrder));
    let turned = with(vec![end_of(0x88, 5), end_of(0x77, 6)]);
    assert_eq!(turned.text(), Err(NoDocument::NotInOrder));

    // The same two tables as bytes, made by a program that does not check.
    let good = with(vec![end_of(0x77, 5), end_of(0x78, 6)]);
    let mut bytes = good.text().expect("in order");
    let second = bytes
        .windows(16)
        .position(|part| part == [0x78; 16])
        .expect("the name of the second log");
    for name in [0x77, 0x76] {
        bytes[second..second + 16].fill(name);
        assert_eq!(SignedEnds::read(&bytes), Err(NoDocument::NotInOrder));
    }
}

#[test]
fn a_space_with_as_many_logs_as_it_may_have_gets_its_table() {
    let rows = |count: usize| SignedEnds {
        ends: (0..count)
            .map(|log| {
                let mut row = end_of(0, u64::MAX);
                let mut name = [0; 16];
                name[8..].copy_from_slice(&(log as u64).to_be_bytes());
                row.log = LogName::from_bytes(name);
                row
            })
            .collect(),
        ..ends()
    };
    let most = rows(LOG_ENDS_MOST);
    let bytes = most.text().expect("20,000 logs fit");
    assert!(bytes.len() < 4 * 1024 * 1024);
    assert_eq!(SignedEnds::read(&bytes), Ok(most));
    assert_eq!(rows(LOG_ENDS_MOST + 1).text(), Err(NoDocument::TooLong));
}

// ---- the time ----

fn question(fill: u8) -> TimeQuestion {
    TimeQuestion::from_bytes([fill; 32])
}

/// The answers of a group to the questions 1, 2, 3 and so on, all with one signature.
fn answers(group: MetaGroupId, count: u8, time: u64) -> Vec<TimeAnswer> {
    let asked: Vec<TimeQuestion> = (1..=count).map(question).collect();
    let tree = TimeQuestions::new(&asked).expect("some questions");
    let says = tree.time(group, at(time));
    let signed = if group == OTHER_GROUP {
        other_group_signs(says)
    } else {
        group_signs(says)
    };
    tree.answers(&signed).expect("the time of this tree")
}

/// The device draws this question now.
fn asks(fill: u8) -> AskedTime {
    AskedTime::new(question(fill), running(ASKED))
}

/// What a device takes that asked the first group with this question.
fn time_for(
    answer: &TimeAnswer,
    asked: u8,
    known: Option<GroupTime>,
) -> Result<Stamp, TimeRefusal> {
    let time = answer.check(&asks(asked), MetaGroupId::FIRST, known, documents())?;
    Ok(time.at(running(ASKED)).expect("it has just asked"))
}

#[test]
fn one_signature_answers_everybody_who_asked() {
    for count in [1, 2, 3, 5, 8, 33] {
        let answers = answers(MetaGroupId::FIRST, count, NOON);
        for (mine, answer) in (1..=count).zip(&answers) {
            for asked in 1..=count {
                let got = time_for(answer, asked, None);
                let expected = if asked == mine {
                    Ok(at(NOON))
                } else {
                    Err(TimeRefusal::OtherQuestion)
                };
                assert_eq!(
                    got, expected,
                    "{count} questions, answer {mine}, asked {asked}"
                );
            }
        }
    }
}

#[test]
fn an_answer_from_before_the_question_says_nothing() {
    // The server kept the answer of yesterday. The device has drawn another number since.
    let yesterday = answers(MetaGroupId::FIRST, 3, NOON - 86_400);
    assert_eq!(
        time_for(&yesterday[0], 9, None),
        Err(TimeRefusal::OtherQuestion)
    );
}

/// The clock of the second group was set to the year 2100. It moves the time of its own accounts and nobody else's.
#[test]
fn the_time_of_another_group_is_not_taken() {
    let answer = &answers(OTHER_GROUP, 1, NOON + 2_300_000_000)[0];
    let other = answer.check(&asks(1), OTHER_GROUP, None, documents());
    let other = other.expect("the answer to somebody who asked this group");
    assert_eq!(
        time_for(answer, 1, None),
        Err(TimeRefusal::OtherGroup {
            asked: MetaGroupId::FIRST,
            says: OTHER_GROUP,
        })
    );
    // A device that asks both keeps two times, and the later one of the two is no reason to refuse the other.
    let own = &answers(MetaGroupId::FIRST, 1, NOON)[0];
    assert_eq!(time_for(own, 1, Some(other)), Ok(at(NOON)));
}

/// Two servers of the group never show the same second. Up to ten minutes between them are taken, and the later time goes
/// on. An earlier version of this test wanted that one second is too much: then a device would refuse every second answer.
#[test]
fn a_group_whose_clock_goes_back_is_noticed() {
    let answer = &answers(MetaGroupId::FIRST, 2, NOON)[0];
    let with = |known: u64| time_for(answer, 1, Some(now(known)));
    assert_eq!(with(NOON - 1), Ok(at(NOON)));
    assert_eq!(with(NOON), Ok(at(NOON)));
    assert_eq!(with(NOON + 600), Ok(at(NOON + 600)));
    let refusal = TimeRefusal::Earlier {
        known: at(NOON + 601),
        says: at(NOON),
    };
    assert_eq!(with(NOON + 601), Err(refusal));

    // The known time counts on until this question: it was signed 50 seconds before.
    let before = asked_at(ASKED - 50, NOON + 551);
    assert_eq!(time_for(answer, 1, Some(before)), Err(refusal));
    // It is of the day before yesterday, and counts on no more. It was so late at least, and that still holds.
    let days = 2 * 86_400;
    let asked = AskedTime::new(question(1), running(ASKED + days));
    let old = |time| Some(asked_at(ASKED, time));
    let check = |known| answer.check(&asked, MetaGroupId::FIRST, known, documents());
    assert_eq!(check(old(NOON + 601)), Err(refusal));
    let time = check(old(NOON - days)).expect("two days later");
    assert_eq!(time.at(running(ASKED + days)), Ok(at(NOON)));
}

#[test]
fn a_changed_answer_is_noticed() {
    let good = answers(MetaGroupId::FIRST, 5, NOON)[2].clone();
    let refused = |change: fn(&mut TimeAnswer)| {
        let mut answer = good.clone();
        change(&mut answer);
        time_for(&answer, 3, None)
    };
    let texts: [fn(&mut SignedTime); 2] = [
        |says| says.time = at(NOON + 1),
        |says| says.rows = TreeSize(6),
    ];
    for change in texts {
        let mut says = *good.time.told();
        change(&mut says);
        let answer = TimeAnswer {
            time: forged(&good.time, says),
            ..good.clone()
        };
        assert!(matches!(
            time_for(&answer, 3, None),
            Err(TimeRefusal::NotSigned(NotByTheGroup::BadSignature(
                VerifyError::BadSignature
            )))
        ));
    }
    let changes: [fn(&mut TimeAnswer); 7] = [
        |answer| answer.place = LeafIndex(3),
        |answer| answer.place = LeafIndex(5),
        |answer| answer.path.reverse(),
        |answer| answer.path[0] = hash_of_fill(1),
        |answer| {
            answer.path.pop();
        },
        |answer| answer.path.push(hash_of_fill(1)),
        |answer| answer.path.clear(),
    ];
    for change in changes {
        assert_eq!(refused(change), Err(TimeRefusal::OtherQuestion));
    }
    assert_eq!(
        refused(|answer| answer.path = vec![hash_of_fill(1); TIME_PATH_MOST + 1]),
        Err(TimeRefusal::PathTooLong)
    );
}

#[test]
fn nobody_gets_a_time_for_no_question_or_from_another_tree() {
    assert!(matches!(TimeQuestions::new(&[]), Err(NoTime::NoQuestion)));
    let one = TimeQuestions::new(&[question(1)]).expect("one question");
    let other = TimeQuestions::new(&[question(2)]).expect("one question");
    let signed = group_signs(other.time(MetaGroupId::FIRST, at(NOON)));
    assert_eq!(
        one.answer(LeafIndex(0), &signed),
        Err(NoTime::OtherQuestions)
    );
    assert_eq!(one.answers(&signed), Err(NoTime::OtherQuestions));
}

// ---- bytes that somebody made up ----

/// Whatever is read has one form: written again it gives the same bytes. So nobody can send two texts for one
/// document, of which only one was signed.
fn one_form_or_none<T: Document>(good: &[u8], rng: &mut Rng) {
    for _ in 0..50_000 {
        let mut bytes = good.to_vec();
        for _ in 0..rng.range(1, 4).expect("a range") {
            let at = rng.below(bytes.len() as u64).expect("not empty") as usize;
            match rng.below(3) {
                Some(0) => bytes[at] = rng.next_u64() as u8,
                Some(1) => bytes.insert(at, rng.next_u64() as u8),
                _ => {
                    bytes.remove(at);
                }
            }
        }
        if let Ok(read) = T::read(&bytes) {
            assert_eq!(read.text(), Ok(bytes));
        }
    }
}

#[test]
fn whatever_can_be_read_has_one_form() {
    let mut rng = Rng::new(2026);
    one_form_or_none::<TeamHead>(&team_head().text().expect("it fits"), &mut rng);
    one_form_or_none::<SpaceHead>(&space_head(entry_41()).text().expect("it fits"), &mut rng);
    one_form_or_none::<SignedTime>(&time().text().expect("it fits"), &mut rng);
    one_form_or_none::<SignedEnds>(&ends().text().expect("it fits"), &mut rng);
}

/// The text of a good document, in which the hash of these bytes became zeros: from a program that does not check.
fn without_hash<T: Document>(good: &T, fill: u8) -> Vec<u8> {
    let mut text = good.text().expect("it fits");
    let hash = text.windows(48).position(|part| part == [fill; 48]);
    let from = hash.expect("the hash is in it");
    text[from..from + 48].fill(0);
    text
}

/// Zeros mean "none" in other places. Nobody can sign them here, and nobody reads them.
#[test]
fn nobody_signs_a_hash_of_zeros() {
    let none = hash_of_fill(0);
    let mut state = team_head();
    state.state = none;
    let mut times = team_head();
    times.times = none;
    let mut place = team_head();
    place.place.hash = none;
    let mut list = space_head(entry_41());
    list.place.hash = none;
    let mut list_times = space_head(entry_41());
    list_times.times = none;
    let files = space_head(SpaceLog::At {
        entry: LastEntry {
            number: number(41),
            hash: none,
        },
        restores: epoch(3),
    });
    let time_without = SignedTime {
        root: none,
        ..time()
    };
    let mut log = ends();
    log.ends[1].end.running = none;
    let written = [
        state.text(),
        times.text(),
        place.text(),
        list.text(),
        list_times.text(),
        files.text(),
        time_without.text(),
        log.text(),
    ];
    for text in written {
        assert_eq!(text, Err(NoDocument::NotAllowed));
    }

    let refused = Err(NoDocument::NotAllowed);
    let team = |fill| TeamHead::read(&without_hash(&team_head(), fill)).map(|_| ());
    assert_eq!(team(0x33), refused);
    assert_eq!(team(0x3a), refused);
    assert_eq!(team(0x22), refused);
    let space = |fill| SpaceHead::read(&without_hash(&space_head(entry_41()), fill)).map(|_| ());
    assert_eq!(space(0x22), refused);
    assert_eq!(space(0x3a), refused);
    assert_eq!(space(0x55), refused);
    let read = SignedTime::read(&without_hash(&time(), 0x66)).map(|_| ());
    assert_eq!(read, refused);
    let read = SignedEnds::read(&without_hash(&ends(), 0x99)).map(|_| ());
    assert_eq!(read, refused);
}

#[test]
fn nobody_signs_a_time_for_no_question_or_for_too_many() {
    let with = |rows| SignedTime {
        rows: TreeSize(rows),
        ..time()
    };
    assert_eq!(with(0).text(), Err(NoDocument::NotAllowed));
    assert!(with(TIME_QUESTIONS_MOST).text().is_ok());
    let more = with(TIME_QUESTIONS_MOST + 1).text();
    assert_eq!(more, Err(NoDocument::TooLong));
    // The same with the bytes of `the_signed_time_has_these_bytes`: field 3 is a 5 there, and here a 0.
    let bytes = joined(&[
        &[0xa4, 0x01, 0x03, 0x02],
        &NOON_BYTES,
        &[0x03, 0x00, 0x04],
        &hash(0x66),
    ]);
    assert_eq!(SignedTime::read(&bytes), Err(NoDocument::NotAllowed));
}
