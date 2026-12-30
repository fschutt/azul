//! Lists that come in parts: no part repeats or leaves out a row, and none leads to the same question again.

use azlin_regbase::{SpaceId, UserGroupId};
use azlin_seams::{Epoch, KeyId};
use azlin_wire::{
    bad::Bad,
    body::Body,
    ids::{Fingerprint, HeadNumber},
    question::Ask,
    values::{Envelope, List, Setting},
    verbs::*,
};

use crate::samples::{list, space};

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

/// "Stored" for the wrong wrap would leave somebody without a key, and nobody would look again.
#[test]
fn each_wrap_that_was_added_has_one_outcome() {
    let asked = NewWraps {
        keys: list(wraps()[..2].to_vec()),
    };
    let answer = |outcomes: Vec<WrapAdded>| WrapsAdded {
        outcomes: List::new(outcomes).unwrap(),
    };
    let both = answer(vec![WrapAdded::Stored, WrapAdded::KeyDue]);
    let pairs = both.pairs(&asked).unwrap();
    assert_eq!(pairs[1], (&asked.keys.as_slice()[1], &WrapAdded::KeyDue));
    assert_eq!(
        answer(vec![WrapAdded::Stored]).pairs(&asked),
        Err(Bad::NotAllowed { field: "outcomes" })
    );
}

/// The device and the node compare a part of the list of spaces by one hash. The two hashes here were computed by another program.
#[test]
fn both_sides_compute_one_fingerprint() {
    let other = SpaceId::from_bytes([9; 16]);
    let one = (space(), HeadNumber::new(6));
    let two = (other, None);
    let hex = |print: Fingerprint| print.to_string();
    assert_eq!(hex(SpaceRange::fingerprint_of([])), "00".repeat(32));
    assert_eq!(
        hex(SpaceRange::fingerprint_of([one])),
        "64654a4988892725cec898d2005d7f914b964c7a32aff91ee1d0138afec73c41"
    );
    let both = "3a5a6f2412bdc541177a59a1b95da796a6af91c4706d4f6e15b1ccc6ecd4f5e7";
    assert_eq!(hex(SpaceRange::fingerprint_of([one, two])), both);
    assert_eq!(hex(SpaceRange::fingerprint_of([two, one])), both);
    assert_ne!(
        SpaceRange::fingerprint_of([(space(), HeadNumber::new(7)), two]),
        SpaceRange::fingerprint_of([one, two]),
        "a new head is another list"
    );
}
