//! Who gets which key of a space, and which parts the answers have.

use azlin_regbase::RequestId;
use azlin_seams::{Hash48, RestoreEpoch, Stamp};
use azlin_space_log::UpTo;
use azlin_spaces::{FileRequest, HistoryMode, SpaceOp};
use azlin_wire::verbs::WhyUnsound;

use super::super::bed::*;
use super::super::lists::NoMemory;
use super::super::sealed::Unsound;
use super::super::Refused;
use super::*;
use crate::entries::EntryRow;
use crate::restore::bed::{entry, writes_up_to};
use crate::store::Change;
use crate::testkit::FaultyRead;

const EVERYTHING: Begin = Begin {
    oldest: Epoch::FIRST,
    after: None,
};

/// All keys that somebody gets, in one part.
fn gets(bed: &Bed, n: u8) -> Vec<WrappedKey> {
    let may = bed.may_fetch(n).expect("he may read");
    let part = part(&bed.reg, &bed.list(), &may, EVERYTHING, 1_000);
    let part = part.expect("a registry that answers");
    assert_eq!(part.rest, Rest::End);
    part.keys
}

fn names(keys: &[WrappedKey]) -> Vec<(u32, WrapKind)> {
    keys.iter().map(|key| (key.epoch.get(), key.kind)).collect()
}

/// Dave has a right of his own, Bob one by his group, and Mallory none.
#[test]
fn everybody_gets_the_keys_that_are_wrapped_to_him() {
    let mut bed = Bed::new(HistoryMode::Full);
    bed.lets_in(team_of(SALES), GrantRole::Viewer);
    bed.lets_in(person(DAVE), GrantRole::Editor);
    bed.gets_a_key(UpTo::Nothing);
    for (n, to) in [(DAVE, person(DAVE)), (BOB, team_of(SALES))] {
        let keys = gets(&bed, n);
        let his = [
            (1, WrapKind::SpaceKey),
            (1, WrapKind::Older),
            (2, WrapKind::SpaceKey),
        ];
        assert_eq!(names(&keys), his, "{to:?}");
        let recipient = bed.key_of(&to);
        for key in keys.iter().filter(|key| key.kind == WrapKind::SpaceKey) {
            assert_eq!(Some(key.recipient), recipient, "{to:?}");
        }
    }
    let mallory = 77;
    assert!(matches!(bed.may_fetch(mallory), Err(NoRight)));
    // Bob is out of the group, and the list of the space does not say so. He gets nothing from now on.
    bed.puts(BOB, SALES, false);
    assert!(matches!(bed.may_fetch(BOB), Err(NoRight)));
    assert_eq!(gets(&bed, CAROL).len(), 3);
}

/// Bob works for the project until the evening. At six he gets no key, and nobody had to write an entry for it.
#[test]
fn a_right_ends_when_its_day_has_come() {
    let mut bed = Bed::new(HistoryMode::Full);
    bed.lets_in(team_of(SALES), GrantRole::Viewer);
    let evening = bed.now + 3_600;
    bed.ends_in_group(BOB, SALES, evening);
    bed.now = evening - 1;
    assert!(bed.may_fetch(BOB).is_ok());
    bed.now = evening;
    assert!(matches!(bed.may_fetch(BOB), Err(NoRight)));
    assert!(bed.may_fetch(CAROL).is_ok());
}

/// Dave may send files to a request and read none. He gets its address and no key of the space.
#[test]
fn an_uploader_gets_the_address_and_no_key() {
    let mut bed = Bed::new(HistoryMode::Full);
    let inbox = FileRequest {
        request: INBOX,
        key: seal_public(DAVE),
        writer: None,
        expires: Some(Stamp::from_secs(bed.now + 3_600)),
        most_files: FileRequest::START_FILES,
        most_bytes: FileRequest::START_SIZE,
    };
    let role = GrantRole::Uploader {
        request: inbox.request,
    };
    bed.does(ALICE, SpaceOp::RequestSet(inbox), Vec::new());
    let his = bed.key_of(&person(DAVE)).expect("his key");
    let address = wrapped(WrapKind::RequestAddress, his, 1);
    bed.does(ALICE, grant(person(DAVE), role), vec![address.clone()]);
    assert_eq!(gets(&bed, DAVE), [address.clone()]);
    // A new key of the space does not go to him, and his address stays good.
    bed.gets_a_key(UpTo::Nothing);
    assert_eq!(gets(&bed, DAVE), [address]);
    let team = bed.team();
    let keys = team.keys_now(at(bed.now)).expect("the whole log");
    let nobody = missing(&bed.reg, &bed.list(), &keys, None, 10);
    assert_eq!(nobody, Ok((Vec::new(), Rest::End)));
}

/// Dave sends to another request from now on, and nobody has brought him its address. The one that lies there is the one of the old request, and
/// nobody may take it for the new one: Dave would seal his files to the wrong key.
#[test]
fn the_address_of_an_old_request_is_not_the_new_one() {
    let mut bed = Bed::new(HistoryMode::Full);
    let inbox = |request, key| FileRequest {
        request,
        key,
        writer: None,
        expires: None,
        most_files: FileRequest::START_FILES,
        most_bytes: FileRequest::START_SIZE,
    };
    let photos = RequestId::from_bytes([0x72; 16]);
    for request in [
        inbox(INBOX, seal_public(DAVE)),
        inbox(photos, seal_public(9)),
    ] {
        bed.does(ALICE, SpaceOp::RequestSet(request), Vec::new());
    }
    let his = bed.key_of(&person(DAVE)).expect("his key");
    let old = wrapped(WrapKind::RequestAddress, his, 1);
    let sends_to = |request| grant(person(DAVE), GrantRole::Uploader { request });
    bed.does(ALICE, sends_to(INBOX), vec![old.clone()]);
    let has_it = |bed: &Bed, request| {
        let there = has(
            &bed.reg,
            &bed.list(),
            person(DAVE),
            Inside::Address(request),
            his,
        );
        there.expect("a registry that answers")
    };
    assert!(has_it(&bed, INBOX));
    assert!(!has_it(&bed, photos));
    // The address of the old request does not come in as the one of the new one either.
    let refused = bed.is_refused(ALICE, sends_to(photos), vec![old]);
    let wrong = Unsound {
        epoch: epoch(1),
        why: WhyUnsound::Context,
    };
    assert_eq!(refused, Refused::Key(wrong.into()));
}

/// In a space without a look back Bob gets the keys from the next one on, and none of the older ones by a link.
#[test]
fn whoever_came_later_gets_no_older_key() {
    let mut bed = Bed::new(HistoryMode::Full);
    bed.gets_a_key(UpTo::Nothing);
    let forward = SpaceOp::History {
        mode: HistoryMode::Forward,
    };
    bed.does(ALICE, forward, Vec::new());
    bed.lets_in(person(BOB), GrantRole::Viewer);
    assert_eq!(names(&gets(&bed, BOB)), [], "his first key is the next one");
    bed.gets_a_key(UpTo::Nothing);
    assert_eq!(names(&gets(&bed, BOB)), [(3, WrapKind::SpaceKey)]);
    let hers = [
        (1, WrapKind::SpaceKey),
        (1, WrapKind::Older),
        (2, WrapKind::SpaceKey),
        (3, WrapKind::SpaceKey),
    ];
    assert_eq!(names(&gets(&bed, ALICE)), hers);
}

/// A program of another company asks with Bob's number, and a team log of another account does not help it.
#[test]
fn a_member_of_another_account_is_a_stranger() {
    let mut bed = Bed::new(HistoryMode::Full);
    bed.lets_in(person(BOB), GrantRole::Editor);
    let elsewhere = Reader {
        account: AccountId::from_bytes([0xbb; 16]),
        member: member(BOB),
    };
    let may = may_fetch(&elsewhere, &bed.list(), &bed.team(), at(bed.now));
    assert!(matches!(may, Err(NoRight)));
    bed.leaves(BOB);
    assert!(matches!(bed.may_fetch(BOB), Err(NoRight)));
}

/// Bob asks for parts of every size, from every key on. Each key comes once and in order. A part that says "more" is never empty, however many
/// keys of others lie in between.
#[test]
fn a_part_that_says_more_has_a_key_and_none_is_lost() {
    let mut bed = Bed::new(HistoryMode::Full);
    bed.lets_in(person(BOB), GrantRole::Editor);
    bed.lets_in(team_of(SALES), GrantRole::Viewer);
    bed.lets_in(person(DAVE), GrantRole::Viewer);
    for _ in 0..4 {
        bed.gets_a_key(UpTo::Nothing);
    }
    let (list, may) = (bed.list(), bed.may_fetch(BOB).expect("he may read"));
    let whole = gets(&bed, BOB);
    assert_eq!(
        whole.len(),
        5 + 5 + 4,
        "his own, those of his group, the links"
    );
    assert!(whole.is_sorted_by(|one, next| one.place() < next.place()));
    for oldest in [1, 3, 5, 6].map(epoch) {
        let all = whole.iter().filter(|key| key.epoch >= oldest);
        let all: Vec<&WrappedKey> = all.collect();
        for most in 1..=all.len() + 1 {
            let mut from = Begin {
                oldest,
                after: None,
            };
            let mut came = Vec::new();
            loop {
                let part = part(&bed.reg, &list, &may, from, most);
                let part = part.expect("a registry that answers");
                assert!(part.keys.len() <= most);
                from.after = part.keys.last().map(WrappedKey::place);
                came.extend(part.keys);
                match (part.rest, from.after) {
                    (Rest::End, _) => break,
                    (Rest::More, Some(_)) => {}
                    (Rest::More, None) => panic!("more, and no key: parts of {most}"),
                }
            }
            assert_eq!(
                came.iter().collect::<Vec<_>>(),
                all,
                "from {oldest}, parts of {most}"
            );
        }
    }
}

/// One row cannot be read. Without a word about it Bob would believe that he has all his keys.
#[test]
fn a_row_that_cannot_be_read_gives_no_part() {
    let mut bed = Bed::new(HistoryMode::Full);
    bed.lets_in(person(BOB), GrantRole::Editor);
    bed.gets_a_key(UpTo::Nothing);
    let (list, may) = (bed.list(), bed.may_fetch(BOB).expect("he may read"));
    let all = gets(&bed, BOB);
    let mut nth = 1;
    loop {
        let rows = FaultyRead::new(&bed.reg, nth);
        let said = part(&rows, &list, &may, EVERYTHING, 10);
        if rows.calls() < nth {
            assert_eq!(said.map(|part| part.keys), Ok(all));
            break;
        }
        assert_eq!(said, Err(StoreError::Unavailable), "read {nth}");
        nth += 1;
    }
    assert!(nth > 1, "a part is read from the rows");
}

/// Two people come to a space in which everybody has to wait for the next key, and one of them gets it. The other one is named until he has it
/// too, in parts of one.
#[test]
fn whoever_lacks_the_newest_key_is_named() {
    let mut bed = Bed::new(HistoryMode::Full);
    for n in [BOB, CAROL, DAVE] {
        bed.makes_a_manager(n);
    }
    let team = bed.team();
    let keys = team.keys_now(at(bed.now)).expect("the whole log");
    let all = missing(&bed.reg, &bed.list(), &keys, None, 10);
    let (all, rest) = all.expect("a registry that answers");
    assert_eq!((all.len(), rest), (3, Rest::End));
    let mut came = Vec::new();
    loop {
        let part = missing(&bed.reg, &bed.list(), &keys, came.last(), 1);
        let (part, rest) = part.expect("a registry that answers");
        assert_eq!(part.len(), 1);
        came.extend(part);
        if rest == Rest::End {
            break;
        }
    }
    assert_eq!(came, all);
    // Whoever has left is asked for by nobody.
    bed.leaves(CAROL);
    let hers = team
        .keys_now(at(bed.now))
        .expect("the whole log")
        .of(azlin_teamlog::SealsTo::Member(member(CAROL)));
    let NewestKey::Good { id: hers } = hers else {
        panic!("she had a key");
    };
    let team = bed.team();
    let keys = team.keys_now(at(bed.now)).expect("the whole log");
    let now = missing(&bed.reg, &bed.list(), &keys, None, 10);
    let without_her = all.into_iter().filter(|wrap| wrap.recipient != hers);
    assert_eq!(now, Ok((without_her.collect(), Rest::End)));
}

/// Every length of a list, every place to begin, and parts of a few sizes: together the parts are the list.
#[test]
fn the_parts_of_a_list_are_the_list() {
    for newest in [0, 1, 255, 256, 257, 600] {
        for start in [0, 1, 255, 256, 600] {
            for most in [0, 1, 100, 256, 10_000] {
                let (mut from, mut came) = (start, Vec::new());
                loop {
                    match entries(ChainSeq::new(newest), ChainSeq::new(from), most) {
                        Entries::None => break,
                        Entries::Some { first, last, rest } => {
                            assert!(first <= last, "a part has an entry");
                            let part = first.get()..=last.get();
                            assert!(part.clone().count() as u64 <= most.clamp(1, LIST_PART));
                            came.extend(part);
                            match rest {
                                Rest::More => from = last.get() + 1,
                                Rest::End => break,
                            }
                        }
                    }
                }
                let all: Vec<u64> = (start..=newest).collect();
                assert_eq!(came, all, "{newest} entries from {start}, parts of {most}");
            }
        }
    }
}

/// Each entry is as long as an entry can be, with the signatures of 16 administrators. A part ends when it has some megabytes and says that more
/// follows, and all parts together are the list.
#[test]
fn a_part_of_a_list_ends_before_it_gets_too_long() {
    let mut bed = Bed::new(HistoryMode::Full);
    let long = azlin_wire::values::Signatures::new(vec![7; 7_168]).expect("the longest one");
    let along = azlin_wire::ids::Cosigner {
        by: azlin_regbase::CosignedBy::Device {
            device: device(ALICE),
        },
        signatures: long,
    };
    let mut entry = bed.entry(ALICE, rekey(2, UpTo::Nothing));
    entry.cosigners = azlin_wire::values::List::new(vec![along; 16]).expect("16 of them");
    let bytes = entry.encode().expect("a message with small fields");
    let first = bed.list().chain_head().expect("the first entry").seq.get() + 1;
    // Twice as many as fit into one part.
    let count = 2 * u64::try_from(LIST_BYTES / bytes.len()).expect("a small number") + 2;
    let rows = (first..first + count).map(|seq| {
        Change::AddEntry(EntryRow {
            account: account(),
            key: EntryKey {
                log: LogOf::Space(SPACE),
                seq: ChainSeq::new(seq),
            },
            time: at(bed.now),
            hash: Hash48::ZERO,
            entry: bytes.clone(),
        })
    });
    let rows: Vec<Change> = rows.collect();
    bed.reg.seed(&rows);
    let newest = ChainSeq::new(first + count - 1);
    let (mut from, mut came, mut parts) = (ChainSeq::MIN, Vec::new(), 0);
    loop {
        let part = list_part(&bed.reg, &account(), &SPACE, newest, from, 10_000);
        let ListPart { rows, rest } = part.expect("a registry that answers");
        let long = rows
            .iter()
            .map(|row| row.entry.encode().expect("an entry").len());
        assert!(long.sum::<usize>() <= LIST_BYTES + bytes.len());
        came.extend(rows.iter().map(|row| row.seq));
        parts += 1;
        let last = rows.last().expect("a part with an entry").seq;
        match rest {
            Rest::More => from = last.next().expect("a short list"),
            Rest::End => break,
        }
    }
    let all: Vec<ChainSeq> = (ChainSeq::MIN.get()..=newest.get())
        .map(ChainSeq::new)
        .collect();
    assert_eq!(came, all);
    assert!(
        parts > 1,
        "it fits into one part, and the test looks at nothing"
    );
}

fn head_of(bed: &Bed, space: &SpaceId, now: u64) -> Option<SpaceHead> {
    let checks = checks(bed.teams, &NoMemory);
    let head = space_head_of(&bed.reg, &checks, &account(), space, at(now));
    head.expect("a registry that answers")
}

/// The group signs where the list ends and where the files end. A new laptop believes "there are no files" only because of this.
#[test]
fn the_head_of_a_space_names_the_end_of_its_list_and_of_its_files() {
    let mut bed = Bed::new(HistoryMode::Full);
    bed.lets_in(person(BOB), GrantRole::Editor);
    let head = head_of(&bed, &SPACE, bed.now).expect("a space");
    let end = bed.list().chain_head().expect("its entries");
    assert_eq!((head.account, head.space), (account(), SPACE));
    assert_eq!((head.place.seq, head.place.hash), (end.seq, end.hash));
    let empty = SpaceLog::Never {
        next: HeadNumber::FIRST.non_zero(),
        restores: RestoreEpoch::ZERO,
    };
    assert_eq!(head.log, empty);
    writes_up_to(&mut bed.reg, SPACE, 3, 1);
    let head = head_of(&bed, &SPACE, bed.now).expect("a space");
    let last = entry(3, 1);
    let there = SpaceLog::At {
        entry: LastEntry {
            number: NonZeroU64::new(3).expect("a number from 1 on"),
            hash: last.hash(),
        },
        restores: RestoreEpoch::ZERO,
    };
    assert_eq!(head.log, there);
    assert_eq!(head_of(&bed, &OTHER_SPACE, bed.now), None);
}

/// The clock of this server is an hour behind the one of the leader, who wrote the time into the newest entry. A head from before its own newest entry
/// would look like that of a server that hides something.
#[test]
fn a_head_is_never_older_than_what_it_names() {
    let mut bed = Bed::new(HistoryMode::Full);
    bed.now += 3_600;
    let written = bed.now;
    bed.lets_in(person(BOB), GrantRole::Editor);
    let head = head_of(&bed, &SPACE, written - 3_600).expect("a space");
    assert_eq!(head.signed, at(written));
    let later = head_of(&bed, &SPACE, written + 60).expect("a space");
    assert_eq!(later.signed, at(written + 60));
}

/// "This space has no files" is signed, and a new laptop deletes what it has elsewhere because of it. So it is never said because a row could not be read.
#[test]
fn a_row_that_cannot_be_read_gives_no_head() {
    let mut bed = Bed::new(HistoryMode::Full);
    writes_up_to(&mut bed.reg, SPACE, 2, 1);
    let whole = head_of(&bed, &SPACE, bed.now);
    let checks = checks(bed.teams, &NoMemory);
    let mut nth = 1;
    loop {
        let rows = FaultyRead::new(&bed.reg, nth);
        let said = space_head_of(&rows, &checks, &account(), &SPACE, at(bed.now));
        if rows.calls() < nth {
            assert_eq!(said, Ok(whole));
            break;
        }
        assert_eq!(said, Err(StoreError::Unavailable), "read {nth}");
        nth += 1;
    }
}
