//! What the metadata group signs: the bytes of each document, and what a device checks before it believes one.
//!
//! The bytes in these tests are written by hand after the format: a map with the fields 1, 2, 3 and so on. They are
//! not copied from what the code prints.

mod common;

use std::num::NonZeroU64;

use azlin_chain::{
    Document, DocumentRefusal, DocumentVerifier, GroupTime, LastEntry, LogRecordEnd, NoDocument,
    NoTime, NotFresh, Signed, SignedEnds, SignedTime, SpaceHead, SpaceLog, TeamHead, TimeAnswer,
    TimeQuestion, TimeQuestions, TimeRefusal, LOG_ENDS_MOST, LOG_ENDS_V1, SPACE_HEAD_V1,
    TEAM_HEAD_V1, TIME_PATH_MOST, TIME_QUESTIONS_MOST, TIME_V1,
};
use azlin_merkle::{LeafIndex, TreeSize};
use azlin_regbase::{LogName, MetaGroupId, Place, RecordNumber, RecordPlace};
use azlin_seams::sim::Rng;
use azlin_seams::{signing_input, AccountId, Domain, FakeScheme, SpaceId, Span, Stamp};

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
    let signed = Signed::<T>::read(bytes, signer_of(&group_key()), Vec::new());
    let under = [name.as_bytes(), &[0], bytes].concat();
    assert_eq!(signed.map(|signed| signed.signed_bytes()), Ok(under));
}

#[test]
fn the_head_of_a_team_log_has_these_bytes() {
    let bytes = joined(&[
        &[0xa6, 0x01],
        &id(0x11),
        &[0x02, 0x18, 57, 0x03],
        &hash(0x22),
        &[0x04, 0x02, 0x05],
        &hash(0x33),
        &[0x06],
        &NOON_BYTES,
    ]);
    one_form(&team_head(), &bytes, "azlin-team-head-v1");
}

#[test]
fn the_head_of_a_space_has_these_bytes() {
    let before = joined(&[
        &[0xa7, 0x01],
        &id(0x11),
        &[0x02],
        &id(0x44),
        &[0x03, 0x09, 0x04],
        &hash(0x22),
        &[0x05, 0x02, 0x06],
    ]);
    // A list: the number of the case, the entry as a map of number and hash, the restore.
    let with_an_entry = joined(&[
        &before,
        &[0x83, 0x02, 0xa2, 0x01, 0x18, 41, 0x02],
        &hash(0x55),
        &[0x03, 0x07],
        &NOON_BYTES,
    ]);
    one_form(
        &space_head(entry_41()),
        &with_an_entry,
        "azlin-space-head-v1",
    );
    let never = SpaceLog::Never {
        next: number(7),
        restores: epoch(3),
    };
    let without = joined(&[&before, &[0x83, 0x01, 0x07, 0x03, 0x07], &NOON_BYTES]);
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
    let text = says.text().expect("it fits");
    let names: [Domain; 4] = [TEAM_HEAD_V1, SPACE_HEAD_V1, TIME_V1, LOG_ENDS_V1];
    let counted: Vec<&str> = names
        .iter()
        .filter(|name| {
            let signature = FakeScheme::sign(&group_key(), &signing_input(name, &text));
            let signed = Signed::new(says.clone(), signer_of(&group_key()), signature);
            verify(&signed.expect("it fits"))
        })
        .map(Domain::as_str)
        .collect();
    assert_eq!(counted, [T::DOMAIN.as_str()]);
}

#[test]
fn no_document_counts_as_another_one() {
    let by = FakeDocuments;
    counts_under_its_own_name_only(&team_head(), |head| by.verify_team_head(head).is_ok());
    counts_under_its_own_name_only(&space_head(entry_41()), |head| {
        by.verify_space_head(head).is_ok()
    });
    counts_under_its_own_name_only(&time(), |time| by.verify_time(time).is_ok());
    counts_under_its_own_name_only(&ends(), |ends| by.verify_ends(ends).is_ok());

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
    let checked = team.check(account(0x11), &FakeDocuments);
    assert_eq!(checked.map(|head| *head.says()), Ok(team_head()));
    assert_eq!(
        team.check(account(0x12), &FakeDocuments),
        Err(DocumentRefusal::OtherList)
    );
    let space = group_signs(space_head(entry_41()));
    for (of, what) in [(0x12, 0x44), (0x11, 0x45)] {
        assert_eq!(
            space.check(account(of), space_id(what), &FakeDocuments),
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
            forged(&signed, head).check(account(0x11), &FakeDocuments),
            Err(DocumentRefusal::BadSignature(_))
        ));
    }
}

/// The time of the group that signs for the account of the tests, as a device gets it.
fn now(time: u64) -> GroupTime {
    let answer = &answers(MetaGroupId::FIRST, 1, time)[0];
    let got = answer.check(&question(1), MetaGroupId::FIRST, None, &FakeDocuments);
    got.expect("the answer to this question")
}

/// `Ok` with the time in the head, when it counts at `time`.
fn head_at_noon_counts_at(time: u64) -> Result<u64, NotFresh> {
    let head = group_signs(team_head());
    let checked = head
        .check(account(0x11), &FakeDocuments)
        .expect("signed by the group");
    let fresh = checked.fresh(&now(time))?;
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
        .check(account(0x11), space_id(0x44), &FakeDocuments)
        .expect("signed by the group");
    let asked = now(NOON - 100);
    assert_eq!(asked.group(), MetaGroupId::FIRST);
    let counts = |later: u64| checked.fresh(&asked.later(Span::secs(later))).is_ok();
    assert!(counts(0));
    assert!(counts(700));
    assert!(!counts(701));
    assert_eq!(asked.later(Span::secs(u64::MAX)).time(), at(u64::MAX));
}

#[test]
fn the_ends_of_another_space_are_not_taken() {
    let table = group_signs(ends());
    let checked = table.check(account(0x11), space_id(0x44), &FakeDocuments);
    let found = checked.map(|ends| ends.end(&LogName::from_bytes([0x88; 16])));
    assert_eq!(found, Ok(Some(end_of(0x88, 300).end)));
    assert_eq!(ends().end(&LogName::from_bytes([0x78; 16])), None);
    for (of, what) in [(0x12, 0x44), (0x11, 0x45)] {
        assert_eq!(
            table.check(account(of), space_id(what), &FakeDocuments),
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
    (0..u64::from(count))
        .map(|place| {
            tree.answer(LeafIndex(place), &signed)
                .expect("the question at this place")
        })
        .collect()
}

/// What a device takes that asked the first group with this question.
fn time_for(
    answer: &TimeAnswer,
    asked: u8,
    known: Option<GroupTime>,
) -> Result<Stamp, TimeRefusal> {
    let time = answer.check(&question(asked), MetaGroupId::FIRST, known, &FakeDocuments)?;
    Ok(time.time())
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
    let other = answer.check(&question(1), OTHER_GROUP, None, &FakeDocuments);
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

#[test]
fn a_group_whose_clock_goes_back_is_noticed() {
    let answer = &answers(MetaGroupId::FIRST, 2, NOON)[0];
    let with = |known: u64| time_for(answer, 1, Some(now(known)));
    assert_eq!(with(NOON - 1), Ok(at(NOON)));
    assert_eq!(with(NOON), Ok(at(NOON)));
    assert_eq!(
        with(NOON + 1),
        Err(TimeRefusal::Earlier {
            known: at(NOON + 1),
            says: at(NOON)
        })
    );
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
            Err(TimeRefusal::BadSignature(_))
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
    let mut place = team_head();
    place.place.hash = none;
    let mut list = space_head(entry_41());
    list.place.hash = none;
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
        place.text(),
        list.text(),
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
    assert_eq!(team(0x22), refused);
    let space = |fill| SpaceHead::read(&without_hash(&space_head(entry_41()), fill)).map(|_| ());
    assert_eq!(space(0x22), refused);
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
