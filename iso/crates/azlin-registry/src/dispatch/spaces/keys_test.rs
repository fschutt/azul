//! Which keys a change has to bring, and who gets which key.

use std::collections::BTreeSet;
use std::convert::Infallible;

use azlin_seams::Hash32;
use azlin_space_log::UpTo;
use azlin_spaces::{HistoryMode, SpaceOp, SpaceRole};
use azlin_wire::values::Envelope;

use super::super::bed::*;
use super::super::{Outcome, With, Write};
use super::*;

fn refused(bed: &Bed, op: SpaceOp, keys: &[WrappedKey]) -> Refused {
    bed.is_refused(ALICE, op, keys)
}

/// The change needs a key for Bob, and everything about the one that comes is right but one thing.
#[test]
fn a_key_is_what_it_says_on_its_outside() {
    let bed = Bed::new(HistoryMode::Full);
    let op = || grant(person(BOB), SpaceRole::Viewer);
    let right = Outside {
        signer: device(ALICE),
        about: Ctx::space_epoch(&SPACE, epoch(1)),
        recipient: key_id(&person(BOB)),
    };
    let with = |envelope: Envelope| WrappedKey {
        envelope,
        ..key_for(ALICE, &person(BOB), 1)
    };
    let taken = bed.tries(ALICE, op(), &[with(sealed(true, &right))]);
    assert!(matches!(taken, Ok(Outcome::Taken(_))), "{taken:?}");
    let other = Refused::Key(KeyRefused::OtherOutside { epoch: epoch(1) });
    for (outside, what) in [
        (
            Outside {
                signer: device(BOB),
                ..right.clone()
            },
            "another device signed it",
        ),
        (
            Outside {
                about: Ctx::space_epoch(&OTHER_SPACE, epoch(1)),
                ..right.clone()
            },
            "it is of another space",
        ),
        (
            Outside {
                about: Ctx::space_epoch(&SPACE, epoch(2)),
                ..right.clone()
            },
            "it is another key",
        ),
        (
            Outside {
                about: Ctx::chain(&SPACE, epoch(1)),
                ..right.clone()
            },
            "it is a key for the next one",
        ),
        (
            Outside {
                recipient: key_id(&person(DAVE)),
                ..right.clone()
            },
            "only Dave can open it",
        ),
    ] {
        let said = refused(&bed, op(), &[with(sealed(true, &outside))]);
        assert_eq!(said, other, "{what}");
    }
    let unsigned = refused(&bed, op(), &[with(sealed(false, &right))]);
    assert_eq!(
        unsigned,
        KeyRefused::Envelope(BadEnvelope::Signature).into()
    );
    let bytes = Envelope::new(vec![1, 2, 3]).expect("three bytes");
    let nonsense = refused(&bed, op(), &[with(bytes)]);
    assert_eq!(nonsense, KeyRefused::Envelope(BadEnvelope::Form).into());
}

/// A new key goes to everybody who stays and to nobody else.
#[test]
fn a_new_key_comes_for_everybody_who_stays() {
    let mut bed = Bed::new(HistoryMode::Full);
    bed.lets_in(person(BOB), SpaceRole::Editor);
    bed.lets_in(team_of(SALES), SpaceRole::Viewer);
    bed.lets_in(person(CAROL), SpaceRole::Viewer);
    bed.does(ALICE, revoke(person(CAROL)), &[]);
    let op = || rekey(2, UpTo::Nothing, bed.team.place());
    let all = bed.keys_of(ALICE, 2);
    assert_eq!(all.len(), 4, "Alice, Bob, the group, and the old key");
    for left_out in 0..all.len() {
        let mut keys = all.clone();
        let key = keys.remove(left_out);
        let said = refused(&bed, op(), &keys);
        let expected = match key.kind {
            WrapKind::Older => KeyRefused::NoLink { of: epoch(1) },
            _ => {
                let everybody = [person(ALICE), person(BOB), team_of(SALES)];
                let mut whose = everybody
                    .into_iter()
                    .filter(|to| key_id(to) == key.recipient);
                KeyRefused::NoneFor {
                    to: whose.next().expect("one of them"),
                    epoch: epoch(2),
                }
            }
        };
        assert_eq!(said, Refused::Key(expected));
        // The same key twice does not make up for the missing one, and is one too many beside all.
        let mut twice = all.clone();
        twice.push(key.clone());
        let said = refused(&bed, op(), &twice);
        assert_eq!(said, KeyRefused::NotNeeded { epoch: key.epoch }.into());
    }
    let mut and_carol = all.clone();
    and_carol.push(key_for(ALICE, &person(CAROL), 2));
    let said = refused(&bed, op(), &and_carol);
    assert_eq!(said, KeyRefused::NotNeeded { epoch: epoch(2) }.into());
    assert!(bed.tries(ALICE, op(), &all).is_ok());
}

/// Bob left the team, and nobody has touched the list of the space since. The next key does not go to him.
#[test]
fn a_new_key_does_not_go_to_somebody_who_left_the_team() {
    let mut bed = Bed::new(HistoryMode::Full);
    bed.lets_in(person(BOB), SpaceRole::Editor);
    let with_bob = [key_for(ALICE, &person(BOB), 2)];
    bed.team.leaves(BOB, bed.now);
    let op = || rekey(2, UpTo::Nothing, bed.team.place());
    let without = bed.keys_of(ALICE, 2);
    let said = refused(&bed, op(), &[&without[..], &with_bob[..]].concat());
    assert_eq!(said, KeyRefused::NotNeeded { epoch: epoch(2) }.into());
    let taken = bed.tries(ALICE, op(), &without);
    assert!(matches!(taken, Ok(Outcome::Taken(_))), "{taken:?}");
}

/// The key of a group comes with the log of the team, where it is checked by other rules.
#[test]
fn a_key_of_another_kind_does_not_come_with_a_space() {
    let bed = Bed::new(HistoryMode::Full);
    let kinds = WrapKind::ALL
        .iter()
        .filter(|kind| **kind != WrapKind::SpaceKey);
    for kind in kinds {
        let key = WrappedKey {
            kind: *kind,
            ..key_for(ALICE, &person(BOB), 1)
        };
        let said = refused(&bed, grant(person(BOB), SpaceRole::Viewer), &[key]);
        assert_eq!(
            said,
            KeyRefused::NotNeeded { epoch: epoch(1) }.into(),
            "{kind:?}"
        );
    }
}

/// "He has no public key" and "I cannot read it" are two answers.
#[test]
fn a_public_key_that_cannot_be_read_is_not_missing() {
    let mut bed = Bed::new(HistoryMode::Full);
    let op = || grant(team_of(SALES), SpaceRole::Viewer);
    let keys = [key_for(ALICE, &team_of(SALES), 1)];
    bed.book.none = [team_of(SALES)].into();
    let said = refused(&bed, op(), &keys);
    assert_eq!(said, KeyRefused::NoPublicKey(team_of(SALES)).into());
    bed.book.unreadable = [team_of(SALES)].into();
    let said = refused(&bed, op(), &keys);
    assert_eq!(said, Refused::NotKnown(Missing::Recipient));
}

fn fetches(bed: &Bed, by: u8) -> Result<MayFetch, NoRight> {
    may_fetch(&asks(by), &bed.list, &bed.team.state, at(bed.now))
}

/// The numbers and kinds of all keys that somebody gets.
fn gets(bed: &Bed, by: u8) -> Vec<(u32, KeyFor)> {
    let may = fetches(bed, by).expect("he may read");
    let rows = bed.rows.values().filter(|row| may.gets(row));
    rows.map(|row| (row.key.epoch.get(), row.to)).collect()
}

/// Bob has a right of his own, Carol only by her group, and Dave none.
#[test]
fn everybody_gets_the_keys_that_are_wrapped_to_him() {
    let mut bed = Bed::new(HistoryMode::Full);
    bed.lets_in(team_of(SALES), SpaceRole::Viewer);
    bed.team.puts(BOB, SALES, false, bed.now);
    bed.lets_in(person(BOB), SpaceRole::Editor);
    bed.gets_a_key(UpTo::Nothing);
    let of = |to: Grantee| {
        let to = KeyFor::Somebody(to);
        vec![(1, to), (1, KeyFor::NextKey), (2, to)]
    };
    assert_eq!(gets(&bed, BOB), of(person(BOB)));
    assert_eq!(gets(&bed, CAROL), of(team_of(SALES)));
    assert!(matches!(fetches(&bed, DAVE), Err(NoRight)));
    // Carol is out of the group, and the list of the space does not say so. She gets nothing from now on.
    bed.team.puts(CAROL, SALES, false, bed.now);
    assert!(matches!(fetches(&bed, CAROL), Err(NoRight)));
}

/// An uploader sends files and opens none, so he gets no key.
#[test]
fn an_uploader_gets_no_key() {
    let mut bed = Bed::new(HistoryMode::Full);
    bed.does(ALICE, grant(person(BOB), SpaceRole::Uploader), &[]);
    assert!(matches!(fetches(&bed, BOB), Err(NoRight)));
}

/// In a space without a look back Bob gets the keys from the next one on, and none of the older ones by a link.
#[test]
fn whoever_came_later_gets_no_older_key() {
    let mut bed = Bed::new(HistoryMode::Full);
    bed.gets_a_key(UpTo::Nothing);
    let forward = SpaceOp::History {
        mode: HistoryMode::Forward,
    };
    bed.does(ALICE, forward, &[]);
    bed.lets_in(person(BOB), SpaceRole::Viewer);
    assert_eq!(gets(&bed, BOB), Vec::new(), "his first key is the next one");
    bed.gets_a_key(UpTo::Nothing);
    assert_eq!(gets(&bed, BOB), vec![(3, KeyFor::Somebody(person(BOB)))]);
    let alice = KeyFor::Somebody(person(ALICE));
    let all = vec![(1, alice), (1, KeyFor::NextKey), (2, alice), (3, alice)];
    assert_eq!(gets(&bed, ALICE), all);
}

/// Another account asks, a stranger's laptop asks, and the laptop of somebody who left asks.
#[test]
fn a_key_goes_only_to_somebody_who_is_in_the_team_now() {
    let mut bed = Bed::new(HistoryMode::Full);
    bed.lets_in(person(BOB), SpaceRole::Editor);
    let may = |bed: &Bed, by: &Asker| {
        let now = at(bed.now);
        let list = may_read_list(by, &bed.list, &bed.team.state, now);
        let keys = may_fetch(by, &bed.list, &bed.team.state, now);
        assert_eq!(list.is_ok(), keys.is_ok(), "{by:?}");
        keys.is_ok()
    };
    assert!(may(&bed, &asks(BOB)));
    let elsewhere = Asker {
        account: azlin_seams::AccountId::from_bytes([0xbb; 16]),
        ..asks(BOB)
    };
    assert!(!may(&bed, &elsewhere));
    let with_daves_laptop = Asker {
        with: With::Device(device(DAVE)),
        ..asks(BOB)
    };
    assert!(!may(&bed, &with_daves_laptop));
    bed.team.leaves(BOB, bed.now);
    assert!(!may(&bed, &asks(BOB)));
}

/// An owner of the account has to see who is in a space, so that he can take somebody out. He gets no key with that.
#[test]
fn an_owner_reads_the_list_and_gets_no_key() {
    let mut bed = Bed::new(HistoryMode::Full);
    bed.lets_in(person(BOB), SpaceRole::Manager);
    let writes = bed.does(ALICE, revoke(person(ALICE)), &[]);
    assert!(writes
        .iter()
        .any(|write| matches!(write, Write::DropKeys { .. })));
    let reads = |by| may_read_list(&asks(by), &bed.list, &bed.team.state, at(bed.now));
    assert_eq!((reads(ALICE), reads(BOB)), (Ok(()), Ok(())));
    assert_eq!((reads(CAROL), reads(DAVE)), (Err(NoRight), Err(NoRight)));
    assert!(matches!(fetches(&bed, ALICE), Err(NoRight)));
}

/// Bob asks for parts of every size. Each key comes once, in order, and a part that says "more" is never empty, however
/// many keys of others lie in between.
#[test]
fn a_part_that_says_more_has_a_key_and_none_is_lost() {
    let mut bed = Bed::new(HistoryMode::Full);
    bed.lets_in(person(BOB), SpaceRole::Editor);
    bed.lets_in(team_of(SALES), SpaceRole::Viewer);
    for _ in 0..5 {
        bed.gets_a_key(UpTo::Nothing);
    }
    let may = fetches(&bed, BOB).expect("he may read");
    let rows = || bed.rows.values().cloned().map(Ok::<KeyRow, Infallible>);
    for oldest in [1, 4, 6, 7] {
        let oldest = epoch(oldest);
        let his = bed.rows.values().filter(|row| may.gets(row));
        let his = his.filter(|row| row.key.epoch >= oldest);
        let all: Vec<WrappedKey> = his.map(|row| row.key.clone()).collect();
        for most in 1..=all.len() + 1 {
            let (mut from, mut came) = (Begin::Key(oldest), Vec::new());
            loop {
                let Ok(part) = part(rows(), &may, from, most);
                assert!(part.keys.len() <= most);
                came.extend(part.keys.clone());
                match (part.rest, part.keys.last()) {
                    (Rest::More, Some(last)) => {
                        let last = KeyPlace {
                            epoch: last.epoch,
                            kind: last.kind,
                            recipient: last.recipient,
                        };
                        from = Begin::After { last, oldest };
                    }
                    (Rest::More, None) => panic!("more, and no key: parts of {most}"),
                    (Rest::End, _) => break,
                }
            }
            assert_eq!(came, all, "from {oldest}, parts of {most}");
        }
    }
}

/// One row cannot be read. Without a word about it Bob would believe that he has all his keys.
#[test]
fn a_row_that_cannot_be_read_gives_no_part() {
    let bed = Bed::new(HistoryMode::Full);
    let may = fetches(&bed, ALICE).expect("she may read");
    let row = || bed.rows.values().next().cloned().expect("her key");
    let rows = vec![Ok(row()), Err("the disk")];
    let said = part(rows, &may, Begin::Key(Epoch::FIRST), 10);
    assert_eq!(said, Err("the disk"));
}

/// One public key for two rights: the space keeps two rows, and a device gets one key.
#[test]
fn a_key_for_two_rights_comes_once() {
    let bed = Bed::new(HistoryMode::Full);
    let row = bed.rows.values().next().cloned().expect("her key");
    let twin = KeyRow {
        to: KeyFor::Somebody(Grantee::Capability(Hash32::from_bytes([1; 32]))),
        ..row.clone()
    };
    let may = MayFetch {
        whose: BTreeSet::from([
            person(ALICE),
            Grantee::Capability(Hash32::from_bytes([1; 32])),
        ]),
        older: Vec::new(),
    };
    let rows = [row.clone(), twin].map(Ok::<KeyRow, Infallible>);
    let Ok(part) = part(rows, &may, Begin::Key(Epoch::FIRST), 1);
    assert_eq!((part.keys, part.rest), (vec![row.key], Rest::End));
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
