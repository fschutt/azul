//! Lists that come in parts: no part repeats or leaves out a row, and none leads to the same question again.

use azlin_content::PackId;
use azlin_regbase::{AccountId, MemberId, SpaceId, UserGroupId};
use azlin_seams::{Epoch, KeyId, RestoreEpoch};
use azlin_wire::{
    bad::Bad,
    body::Body,
    ids::{DropId, Fingerprint, HeadNumber, ObjectClass, ObjectName, RequestId},
    question::{Answer, Ask},
    values::{Count, Envelope, HeadBytes, HeadCount, InboxCount, List, ObjectLength, Setting},
    verbs::*,
};

use crate::samples::{list, pack, repository, space, time, LOG, NOW};

fn epoch(number: u32) -> Epoch {
    Epoch::new(number).unwrap()
}

fn wrap(number: u32, kind: WrapKind, recipient: u8, of: KeyOf) -> WrappedKey {
    WrappedKey {
        kind,
        epoch: epoch(number),
        recipient: KeyId::from_bytes([recipient; 32]),
        of,
        envelope: Envelope::new(vec![recipient]).unwrap(),
    }
}

/// Key 7 of a space is wrapped to Bob, to two of his groups and to the key before it, and key 8 to the same ones.
fn wraps() -> Vec<WrappedKey> {
    let of = KeyOf::Space { space: space() };
    let mut wraps = Vec::new();
    for number in [7, 8] {
        for recipient in [0xb0, 0xb1, 0xb2] {
            wraps.push(wrap(number, WrapKind::SpaceKey, recipient, of));
        }
        wraps.push(wrap(number, WrapKind::Older, 0xc0, of));
    }
    wraps
}

fn asked(of: KeysOf, after: Setting<WrapPlace>) -> SpaceKeyGet {
    SpaceKeyGet {
        of,
        from: epoch(7),
        after,
    }
}

/// What a node answers when a part has at most `most` wraps.
fn part(all: &[WrappedKey], asked: &SpaceKeyGet, most: usize) -> (SpaceKeyGetAnswer, WrappedKeys) {
    let mut rows: Vec<WrappedKey> = all
        .iter()
        .filter(|wrap| match asked.after {
            Setting::Unset => wrap.epoch >= asked.from,
            Setting::Is(after) => wrap.place() > after,
        })
        .cloned()
        .collect();
    let rest = if rows.len() > most {
        Rest::More
    } else {
        Rest::End
    };
    rows.truncate(most);
    (SpaceKeyGetAnswer { rest }, WrappedKeys { keys: list(rows) })
}

/// With the number of the key alone, a part that ends after the first of four wraps would leave three out, or bring the same part again.
#[test]
fn a_page_that_ends_between_two_wraps_of_one_number_loses_none() {
    let all = wraps();
    for most in 1..=all.len() + 1 {
        let (mut got, mut after) = (Vec::new(), Setting::Unset);
        for question in 0.. {
            assert!(question <= all.len(), "{most} in a part: it stands still");
            let ask = asked(KeysOf::Space { space: space() }, after);
            let (answer, body) = part(&all, &ask, most);
            let next = answer.next(&ask, &body).unwrap();
            got.extend(body.keys.into_vec());
            match next {
                Some(place) => after = Setting::Is(place),
                None => break,
            }
        }
        assert_eq!(got, all, "{most} in a part");
    }
}

#[test]
fn a_part_that_would_lead_to_the_same_question_is_refused() {
    let all = wraps();
    let of = KeysOf::Space { space: space() };
    let body = |rows: &[WrappedKey]| WrappedKeys {
        keys: list(rows.to_vec()),
    };
    let more = SpaceKeyGetAnswer { rest: Rest::More };
    let wrong = Err(Bad::NotAllowed { field: "keys" });

    let first = asked(of, Setting::Unset);
    assert_eq!(
        more.next(&first, &body(&[])),
        Err(Bad::NotAllowed { field: "rest" }),
        "more is to come after nothing"
    );
    let later = asked(of, Setting::Is(all[3].place()));
    assert_eq!(more.next(&later, &body(&all[3..5])), wrong, "a wrap again");
    assert_eq!(
        more.next(&later, &body(&all[4..5])),
        Ok(Some(all[4].place()))
    );
    let newer = SpaceKeyGet {
        from: epoch(8),
        ..first.clone()
    };
    assert_eq!(more.next(&newer, &body(&all[3..5])), wrong, "an older key");

    let swapped = [all[1].clone(), all[0].clone()];
    let twice = [all[0].clone(), all[0].clone()];
    for rows in [&swapped, &twice] {
        assert_eq!(body(rows).check(), Err(Bad::NotAllowed { field: "keys" }));
        assert_eq!(more.next(&first, &body(rows)), wrong);
    }
}

/// The same for the list of those who have no wrap. It is about one key, so a place with another number is no place in it.
#[test]
fn the_list_of_those_without_a_wrap_goes_on_after_the_last_one() {
    let missing = |recipient| MissingWrap {
        kind: WrapKind::GroupKey,
        recipient: KeyId::from_bytes([recipient; 32]),
    };
    let of = KeysOf::Missing {
        of: KeyOf::Group {
            group: UserGroupId::from_bytes([0x14; 16]),
        },
    };
    let body = |rows: &[u8]| MissingWraps {
        wraps: list(rows.iter().copied().map(missing).collect()),
    };
    let place = |number, recipient| WrapPlace {
        epoch: epoch(number),
        kind: WrapKind::GroupKey,
        recipient: KeyId::from_bytes([recipient; 32]),
    };
    let more = SpaceKeyGetAnswer { rest: Rest::More };
    let end = SpaceKeyGetAnswer { rest: Rest::End };
    let first = asked(of, Setting::Unset);
    let next = more.next_missing(&first, &body(&[1, 2])).unwrap();
    assert_eq!(next, Some(place(7, 2)));

    let second = asked(of, Setting::Is(place(7, 2)));
    assert_eq!(Ask::check(&second), Ok(()));
    assert_eq!(end.next_missing(&second, &body(&[3])), Ok(None));
    let wrong = Err(Bad::NotAllowed { field: "wraps" });
    assert_eq!(end.next_missing(&second, &body(&[2, 3])), wrong);
    assert_eq!(end.next_missing(&first, &body(&[2, 1])), wrong);
    assert_eq!(
        more.next_missing(&first, &body(&[])),
        Err(Bad::NotAllowed { field: "rest" })
    );
    assert_eq!(
        Ask::check(&asked(of, Setting::Is(place(8, 2)))),
        Err(Bad::NotAllowed { field: "after" })
    );
}

/// A space that is left out between two parts would look like one that somebody was taken out of.
#[test]
fn the_list_of_spaces_goes_on_after_the_last_one() {
    let space = |number| SpaceId::from_bytes([number; 16]);
    let own = |number| OwnSpace {
        space: space(number),
        account: AccountId::from_bytes([0x17; 16]),
        state: SpaceIs::InUse,
    };
    let body = |numbers: &[u8]| OwnSpaces {
        spaces: list(numbers.iter().copied().map(own).collect()),
    };
    let more = |number| SpaceListAnswer {
        rest: SpacesRest::More {
            after: space(number),
        },
    };
    let end = SpaceListAnswer {
        rest: SpacesRest::End,
    };
    let first = SpaceList {
        which: WhichSpaces::Mine,
        after: Setting::Unset,
    };
    assert_eq!(more(2).next(&first, &body(&[1, 2])), Ok(Some(space(2))));
    let next = more(9).next(&first, &body(&[1, 2]));
    assert_eq!(next, Ok(Some(space(9))), "the server has looked further");
    let next = more(9).next(&first, &body(&[]));
    assert_eq!(next, Ok(Some(space(9))), "none so far is not the end");
    assert_eq!(end.next(&first, &body(&[])), Ok(None), "he has no space");

    let second = SpaceList {
        which: WhichSpaces::Mine,
        after: Setting::Is(space(2)),
    };
    assert_eq!(end.next(&second, &body(&[3])), Ok(None));
    let wrong = Err(Bad::NotAllowed { field: "spaces" });
    assert_eq!(end.next(&second, &body(&[2, 3])), wrong, "a space again");
    assert_eq!(end.next(&first, &body(&[2, 1])), wrong);
    assert_eq!(end.next(&first, &body(&[1, 1])), wrong);
    let stands_still = Err(Bad::NotAllowed { field: "rest" });
    assert_eq!(more(2).next(&second, &body(&[])), stands_still);
    assert_eq!(more(1).next(&second, &body(&[])), stands_still);
    let next = more(3).next(&second, &body(&[3, 4]));
    assert_eq!(next, stands_still, "space 4 would come a second time");
    let other = SpaceList {
        which: WhichSpaces::WithoutManager {
            without: Setting::Unset,
        },
        after: Setting::Unset,
    };
    assert_eq!(
        end.next(&other, &body(&[1])),
        Err(Bad::NotAllowed { field: "which" })
    );
}

/// A space that is left out of this list keeps nobody who can invite somebody, and the admin takes its last manager out of the company.
#[test]
fn the_list_of_the_spaces_without_a_manager_goes_on_after_the_last_one() {
    let space = |number| SpaceId::from_bytes([number; 16]);
    let one = |number| UnmanagedSpace {
        space: space(number),
        state: SpaceIs::InUse,
        others: Others::SomebodyIsIn,
    };
    let body = |numbers: &[u8]| UnmanagedSpaces {
        spaces: list(numbers.iter().copied().map(one).collect()),
    };
    let asked = |after| SpaceList {
        which: WhichSpaces::WithoutManager {
            without: Setting::Is(MemberId::from_bytes([0x12; 16])),
        },
        after,
    };
    let more = |number| SpaceListAnswer {
        rest: SpacesRest::More {
            after: space(number),
        },
    };
    let end = SpaceListAnswer {
        rest: SpacesRest::End,
    };
    let first = asked(Setting::Unset);
    let next = more(2).next_unmanaged(&first, &body(&[1, 2]));
    assert_eq!(next, Ok(Some(space(2))));
    let next = more(9).next_unmanaged(&first, &body(&[]));
    assert_eq!(next, Ok(Some(space(9))), "none so far is not the end");
    assert_eq!(end.next_unmanaged(&first, &body(&[])), Ok(None));

    let second = asked(Setting::Is(space(2)));
    assert_eq!(end.next_unmanaged(&second, &body(&[3])), Ok(None));
    let wrong = Err(Bad::NotAllowed { field: "spaces" });
    assert_eq!(end.next_unmanaged(&second, &body(&[2, 3])), wrong);
    assert_eq!(end.next_unmanaged(&first, &body(&[2, 1])), wrong);
    assert_eq!(end.next_unmanaged(&first, &body(&[1, 1])), wrong);
    assert_eq!(
        more(2).next_unmanaged(&second, &body(&[])),
        Err(Bad::NotAllowed { field: "rest" })
    );
    let mine = SpaceList {
        which: WhichSpaces::Mine,
        after: Setting::Unset,
    };
    assert_eq!(
        end.next_unmanaged(&mine, &body(&[1])),
        Err(Bad::NotAllowed { field: "which" })
    );
}

/// The note for a new device and the proof of a file request come whole. A question that wants a later part of them is not understood, and
/// neither is one that names a number of a key.
#[test]
fn what_is_no_list_has_no_later_part() {
    let request = KeysOf::Request {
        space: SpaceId::from_bytes([0x15; 16]),
        request: RequestId::from_bytes([0x16; 16]),
    };
    let after = Setting::Is(WrapPlace {
        epoch: Epoch::FIRST,
        kind: WrapKind::GroupKey,
        recipient: KeyId::from_bytes([1; 32]),
    });
    for of in [KeysOf::Note, request] {
        let first = SpaceKeyGet {
            from: Epoch::FIRST,
            ..asked(of, Setting::Unset)
        };
        assert_eq!(Ask::check(&first), Ok(()));
        let later = SpaceKeyGet {
            after,
            ..first.clone()
        };
        assert_eq!(
            Ask::check(&later),
            Err(Bad::NotAllowed { field: "after" }),
            "{of:?}"
        );
        assert_eq!(
            Ask::check(&asked(of, Setting::Unset)),
            Err(Bad::NotAllowed { field: "from" }),
            "{of:?}"
        );
    }
}

/// "Stored" for the wrong wrap would leave somebody without a key, and nobody would look again.
#[test]
fn each_wrap_that_was_added_has_one_outcome() {
    let asked = NewWraps {
        keys: list(wraps()[..2].to_vec()),
        damaged: list(vec![wraps()[2].at()]),
    };
    let answer = |outcomes: Vec<WrapAdded>| WrapsAdded {
        outcomes: List::new(outcomes).unwrap(),
        damaged: list(vec![CalledDamaged::Noted]),
    };
    let both = answer(vec![WrapAdded::Stored, WrapAdded::KeyDue]);
    let pairs = both.pairs(&asked).unwrap();
    assert_eq!(pairs[1], (&asked.keys.as_slice()[1], &WrapAdded::KeyDue));
    assert_eq!(
        answer(vec![WrapAdded::Stored]).pairs(&asked),
        Err(Bad::NotAllowed { field: "outcomes" })
    );
    let bad_one = &asked.damaged.as_slice()[0];
    assert_eq!(
        both.damaged_pairs(&asked),
        Ok(vec![(bad_one, &CalledDamaged::Noted)])
    );
    let says_nothing = WrapsAdded {
        damaged: list(vec![]),
        ..both.clone()
    };
    assert_eq!(
        says_nothing.damaged_pairs(&asked),
        Err(Bad::NotAllowed { field: "outcomes" })
    );
}

fn listed(name: ObjectName) -> Listed {
    Listed {
        name,
        length: ObjectLength::new(300).unwrap(),
        hash: pack().0,
        time: time(NOW),
        hidden_until: Setting::Unset,
        needed: Needed::Free,
    }
}

fn pack_named(id: u8) -> ObjectName {
    ObjectName::Pack {
        id: PackId::from_bytes([id; 16]),
    }
}

fn objects(ids: &[u8]) -> Objects {
    Objects {
        objects: list(ids.iter().map(|id| listed(pack_named(*id))).collect()),
    }
}

fn packs_after(after: After) -> ObjectList {
    ObjectList {
        space: space(),
        class: ObjectClass::Pack,
        which: WhichObjects::There,
        after,
        most: Count::new(1000).unwrap(),
    }
}

/// Each list that comes in parts goes on after the last row of the part before, and stops after the last part.
#[test]
fn the_next_question_names_the_last_row() {
    let more = ObjectListAnswer { rest: Rest::More };
    let end = ObjectListAnswer { rest: Rest::End };
    let first = packs_after(After::Start);
    let last = After::Name {
        name: pack_named(3),
    };
    assert_eq!(more.next(&first, &objects(&[1, 3])), Ok(Some(last.clone())));
    let second = packs_after(last);
    assert_eq!(end.next(&second, &objects(&[4])), Ok(None));
    assert_eq!(end.next(&second, &objects(&[])), Ok(None));

    let wrong = Err(Bad::NotAllowed { field: "objects" });
    assert_eq!(end.next(&second, &objects(&[3, 4])), wrong, "a row again");
    assert_eq!(end.next(&first, &objects(&[3, 1])), wrong, "not in order");
    assert_eq!(end.next(&first, &objects(&[1, 1])), wrong, "a row twice");
    assert_eq!(
        more.next(&second, &objects(&[])),
        Err(Bad::NotAllowed { field: "rest" }),
        "more is to come after nothing"
    );
    let another_class = Objects {
        objects: list(vec![listed(repository(LOG))]),
    };
    assert_eq!(
        end.next(&first, &another_class),
        Err(Bad::NotAllowed { field: "name" })
    );
}

/// The packs with the records of a log are a class of their own in the question, and their names are those of packs.
#[test]
fn the_packs_of_a_log_are_listed_under_the_names_of_packs() {
    let records = ObjectList {
        class: ObjectClass::Records,
        ..packs_after(After::Name {
            name: pack_named(1),
        })
    };
    assert_eq!(Ask::check(&records), Ok(()));
    let end = ObjectListAnswer { rest: Rest::End };
    assert_eq!(end.next(&records, &objects(&[2])), Ok(None));
}

fn number(number: u64) -> HeadNumber {
    HeadNumber::new(number).unwrap()
}

fn heads(numbers: &[u64]) -> Heads {
    let head = |one: &u64| PastHead {
        number: number(*one),
        time: time(NOW),
        writer: Writer::Operator,
        restores: RestoreEpoch::ZERO,
        locked: Setting::Unset,
        restored: Setting::Unset,
        value: HeadBytes::new(vec![0xd0]).unwrap(),
    };
    Heads {
        heads: list(numbers.iter().map(head).collect()),
    }
}

#[test]
fn the_older_heads_go_on_behind_the_last_one() {
    let from = |from| HeadList {
        space: space(),
        from: number(from),
        most: HeadCount::new(50).unwrap(),
    };
    let kept = KeptHeads::From {
        oldest: number(4),
        newest: number(9),
    };
    let more = HeadListAnswer {
        kept,
        rest: Rest::More,
    };
    let end = HeadListAnswer {
        kept,
        rest: Rest::End,
    };
    // Number 5 was deleted. The next question begins with 7.
    let next = more.next(&from(2), &heads(&[4, 6]));
    assert_eq!(next, Ok(Some(number(7))));
    assert_eq!(end.next(&from(7), &heads(&[7, 9])), Ok(None));

    let wrong = Err(Bad::NotAllowed { field: "heads" });
    assert_eq!(end.next(&from(7), &heads(&[6, 9])), wrong, "a head again");
    assert_eq!(end.next(&from(4), &heads(&[9, 7])), wrong, "not in order");
    assert_eq!(end.next(&from(2), &heads(&[3])), wrong, "it was deleted");
    assert_eq!(
        end.next(&from(2), &heads(&[10])),
        wrong,
        "there is none yet"
    );
    assert_eq!(
        more.next(&from(7), &heads(&[])),
        Err(Bad::NotAllowed { field: "rest" })
    );
}

/// "Nobody has written one yet, and there are more" and "from 9 to 4" are no answers.
#[test]
fn an_answer_about_older_heads_does_not_contradict_itself() {
    let answer = |kept, rest| Answer::check(&HeadListAnswer { kept, rest });
    let from = |oldest, newest| KeptHeads::From {
        oldest: number(oldest),
        newest: number(newest),
    };
    assert_eq!(answer(KeptHeads::Never, Rest::End), Ok(()));
    assert_eq!(answer(from(4, 4), Rest::More), Ok(()));
    assert_eq!(
        answer(KeptHeads::Never, Rest::More),
        Err(Bad::NotAllowed { field: "rest" })
    );
    assert_eq!(
        answer(from(9, 4), Rest::End),
        Err(Bad::NotAllowed { field: "kept" })
    );
}

/// The file with this id for this request.
fn came_in(request: u8, drop: u8) -> InboxFile {
    InboxFile {
        request: RequestId::from_bytes([request; 16]),
        drop: DropId::from_bytes([drop; 16]),
        space: space(),
        length: ObjectLength::new(300).unwrap(),
        hash: pack().0,
        time: time(NOW),
        sender: Setting::Unset,
        first: Setting::Unset,
    }
}

fn inbox(files: &[(u8, u8)]) -> Inbox {
    let file = |(request, drop): &(u8, u8)| came_in(*request, *drop);
    Inbox {
        files: list(files.iter().map(file).collect()),
    }
}

/// The ids of the files are random, so the place in the list is the request and the id together.
#[test]
fn the_files_that_came_in_go_on_after_the_last_one() {
    let asked = |of, after| InboxList {
        of,
        after,
        most: InboxCount::new(256).unwrap(),
    };
    let after = |request, drop| AfterDrop::Drop {
        request: RequestId::from_bytes([request; 16]),
        drop: DropId::from_bytes([drop; 16]),
    };
    let of = |request| InboxOf::Request {
        request: RequestId::from_bytes([request; 16]),
    };
    let more = InboxListAnswer { rest: Rest::More };
    let end = InboxListAnswer { rest: Rest::End };

    let first = asked(InboxOf::Everything, AfterDrop::Start);
    let next = more.next(&first, &inbox(&[(1, 9), (2, 3)]));
    assert_eq!(next, Ok(Some(after(2, 3))));
    let second = asked(InboxOf::Everything, after(2, 3));
    assert_eq!(end.next(&second, &inbox(&[(2, 4), (3, 1)])), Ok(None));

    let wrong = Err(Bad::NotAllowed { field: "files" });
    assert_eq!(end.next(&second, &inbox(&[(1, 9)])), wrong, "a file again");
    assert_eq!(end.next(&first, &inbox(&[(2, 3), (1, 9)])), wrong);
    let one = asked(of(1), AfterDrop::Start);
    assert_eq!(end.next(&one, &inbox(&[(2, 3)])), wrong, "another request");
    let another_space = InboxOf::Space {
        space: SpaceId::from_bytes([9; 16]),
    };
    let ask = asked(another_space, AfterDrop::Start);
    assert_eq!(end.next(&ask, &inbox(&[(1, 9)])), wrong, "another space");

    assert_eq!(Ask::check(&asked(of(1), after(1, 9))), Ok(()));
    assert_eq!(
        Ask::check(&asked(of(1), after(2, 3))),
        Err(Bad::NotAllowed { field: "after" }),
        "a list about one request does not go on in another"
    );
}

/// The device and the node compare a part of the list of spaces by one hash. The hashes here were computed by another program.
#[test]
fn both_sides_compute_one_fingerprint() {
    let other = SpaceId::from_bytes([9; 16]);
    let one = (space(), HeadNumber::new(6));
    let two = (other, None);
    let here = [0x5e; 64];
    let hex = |print: Fingerprint| print.to_string();
    assert_eq!(hex(SpaceRange::fingerprint_of(&here, [])), "00".repeat(32));
    assert_eq!(
        hex(SpaceRange::fingerprint_of(&here, [one])),
        "ae331db3846d2f839753418ebe655028a6441553b42df0d191dccc36cd23efe5"
    );
    let both = "479a54a5d9e73e1fae28f41e601bdaa38d18ff0242eb630c388b4618d0355b67";
    assert_eq!(hex(SpaceRange::fingerprint_of(&here, [one, two])), both);
    assert_eq!(hex(SpaceRange::fingerprint_of(&here, [two, one])), both);
    assert_ne!(
        SpaceRange::fingerprint_of(&here, [(space(), HeadNumber::new(7)), two]),
        SpaceRange::fingerprint_of(&here, [one, two]),
        "a new head is another list"
    );
}

/// What somebody computed on another connection fits nowhere else, so nobody can choose the numbers of his spaces to hide a change in another one.
#[test]
fn the_same_list_has_another_fingerprint_on_each_connection() {
    let spaces = [
        (space(), HeadNumber::new(6)),
        (SpaceId::from_bytes([9; 16]), None),
    ];
    let on = |connection| SpaceRange::fingerprint_of(&connection, spaces).to_string();
    assert_eq!(
        on([0x5e; 64]),
        "479a54a5d9e73e1fae28f41e601bdaa38d18ff0242eb630c388b4618d0355b67"
    );
    assert_eq!(
        on([0x5f; 64]),
        "f2e6c2cc0eeb1832aad9fc705088822a9181a21e8e85713ec07d5fb0cd2a4330"
    );
}
