//! Which sealed keys are taken without an entry, and from whom.

use azlin_seams::KeyId;
use azlin_space_log::UpTo;
use azlin_spaces::{FileRequest, GrantRole, HistoryMode, SpaceOp};
use azlin_teamlog::{NextMemberKeys, Op, Which, Wipe};
use azlin_wire::verbs::{Rest, WhyUnsound, WrapAt};

use super::super::bed::*;
use super::super::fetch::{missing, Bringer};
use super::super::{NoMemory, SpacesCmd};
use super::*;
use crate::apply::Applied;
use crate::digest::registry_digest;
use crate::dispatch::Answer;
use crate::error::ApplyError;
use crate::testkit::FaultyRead;

/// Somebody's laptop is out of the account.
fn is_stolen(bed: &mut Bed, n: u8) {
    let out = Op::DeviceRemove {
        which: Which::One { device: device(n) },
        wipe: Wipe::Keep,
    };
    bed.team_adds(ALICE, &[], out);
}

/// The names in one answer to "who has no key?", without those whose key somebody calls damaged.
fn who_has_none(bed: &Bed) -> Vec<(WrapKind, KeyId)> {
    named(bed, None)
}

/// The names that this device of `by` hears: it may bring a key to each of them.
fn told_to(bed: &Bed, by: u8, with: u8) -> Vec<(WrapKind, KeyId)> {
    let reader = Reader {
        account: account(),
        member: member(by),
    };
    let (team, now) = (bed.team(), at(bed.now));
    let may = may_fetch(&reader, &bed.list(), &team, now).expect("somebody who reads there");
    let asks = Bringer {
        team: &team,
        device: device(with),
        may: &may,
        now,
    };
    named(bed, Some(&asks))
}

fn named(bed: &Bed, asks: Option<&Bringer<'_>>) -> Vec<(WrapKind, KeyId)> {
    let team = bed.team();
    let keys = team.keys_now(at(bed.now)).expect("the whole log");
    let (wraps, rest) =
        missing(&bed.reg, &bed.list(), &keys, asks, None, 100).expect("a registry that answers");
    assert_eq!(rest, Rest::End);
    wraps
        .iter()
        .map(|wrap| (wrap.kind, wrap.recipient))
        .collect()
}

/// Carol's laptop is stolen. The space gets a new key, and nobody can seal it to her, because the thief has the only key that she has. An hour later
/// her phone makes her new one, and Bob's laptop leaves her the key of the space. He may only read there.
#[test]
fn anna_gets_the_key_after_her_own_new_one() {
    const PHONE: u8 = 0x93;
    let mut bed = Bed::new(HistoryMode::Full);
    bed.lets_in(person(BOB), GrantRole::Viewer);
    bed.lets_in(person(CAROL), GrantRole::Editor);
    let phone = Op::DeviceAdd {
        member: member(CAROL),
        device: device(PHONE),
        keys: keys(PHONE),
        note: None,
    };
    bed.team_adds(CAROL, &[], phone);
    let old = bed.key_of(&person(CAROL)).expect("her first key");
    is_stolen(&mut bed, CAROL);
    assert_eq!(bed.key_of(&person(CAROL)), None, "nobody seals to it now");
    bed.gets_a_key(UpTo::Nothing);
    assert_eq!(bed.numbers_for(&person(CAROL)), [1]);

    let for_the_thief = sealed_by(BOB, wrapped(WrapKind::SpaceKey, old, 2));
    assert_eq!(bed.brings(BOB, vec![for_the_thief]), [WrapAdded::KeyDue]);

    let new = Op::MemberRekey {
        member: member(CAROL),
        keys: NextMemberKeys {
            epoch: epoch(2),
            keys: keys(0x94),
        },
    };
    bed.team_adds(PHONE, &[], new);
    let hers = bed.key_of(&person(CAROL)).expect("her new key");
    assert_eq!(who_has_none(&bed), [(WrapKind::SpaceKey, hers)]);
    let key = sealed_by(BOB, bed.key_for(&person(CAROL), 2));
    assert_eq!(bed.brings(BOB, vec![key]), [WrapAdded::Stored]);
    assert_eq!(bed.numbers_for(&person(CAROL)), [1, 2]);
    assert!(who_has_none(&bed).is_empty());
}

/// Carol may read the space, and somebody has her laptop. He seals rubbish to Bob, whose good key lies there. It stays.
#[test]
fn a_wrap_that_lies_there_is_never_replaced() {
    let mut bed = Bed::new(HistoryMode::Full);
    bed.lets_in(person(BOB), GrantRole::Editor);
    bed.lets_in(person(CAROL), GrantRole::Viewer);
    let before = registry_digest(&bed.reg);
    let rubbish = sealed_by(CAROL, bed.key_for(&person(BOB), 1));
    assert_eq!(bed.brings(CAROL, vec![rubbish]), [WrapAdded::AlreadyThere]);
    assert_eq!(registry_digest(&bed.reg), before);
}

/// Bob should have the key and has none. It is taken from somebody who has it, for Bob, and with the right envelope. Everything else stays outside.
#[test]
fn nobody_without_a_right_gets_a_wrap() {
    let mut bed = Bed::new(HistoryMode::Full);
    bed.gets_a_key(UpTo::Nothing);
    bed.makes_a_manager(BOB);
    let right = bed.key_for(&person(BOB), 2);
    let of = |space| WrappedKey {
        of: KeyOf::Space { space },
        ..right.clone()
    };
    let before = registry_digest(&bed.reg);
    let cases = [
        (
            ALICE,
            bed.key_for(&person(DAVE), 2),
            WrapAdded::NoClaim,
            "Dave is in the team and not in the space",
        ),
        (
            DAVE,
            sealed_by(DAVE, right.clone()),
            WrapAdded::NoClaim,
            "Dave cannot have this key",
        ),
        (
            ALICE,
            sealed_by(DAVE, right.clone()),
            WrapAdded::Unsound {
                why: WhyUnsound::Signer,
            },
            "Dave's laptop made it, and Alice's says that it was itself",
        ),
        (
            ALICE,
            WrappedKey {
                envelope: bed.key_for(&person(BOB), 1).envelope,
                ..right.clone()
            },
            WrapAdded::Unsound {
                why: WhyUnsound::Context,
            },
            "key 1 is inside",
        ),
        (
            ALICE,
            bed.key_for(&person(BOB), 1),
            WrapAdded::NotNewest,
            "an old key is not sealed to him: he gets it through the new one",
        ),
        (
            ALICE,
            bed.key_for(&person(BOB), 3),
            WrapAdded::NotNewest,
            "no entry names key 3",
        ),
        (
            ALICE,
            of(OTHER_SPACE),
            WrapAdded::NoClaim,
            "there is no such space",
        ),
    ];
    for (by, key, says, what) in cases {
        assert_eq!(bed.brings(by, vec![key]), [says], "{what}");
    }
    assert_eq!(registry_digest(&bed.reg), before);
    assert_eq!(bed.brings(ALICE, vec![right]), [WrapAdded::Stored]);
}

/// Whoever may only send files does not have the key of the space, and a laptop that is out has nothing to bring any more.
#[test]
fn whoever_has_no_key_brings_none() {
    let mut bed = Bed::new(HistoryMode::Full);
    let inbox = FileRequest {
        request: INBOX,
        key: seal_public(DAVE),
        writer: None,
        expires: None,
        most_files: FileRequest::START_FILES,
        most_bytes: FileRequest::START_SIZE,
    };
    bed.does(ALICE, SpaceOp::RequestSet(inbox), Vec::new());
    let sends = GrantRole::Uploader { request: INBOX };
    bed.does(ALICE, grant(person(DAVE), sends), Vec::new());
    bed.lets_in(person(CAROL), GrantRole::Editor);
    bed.makes_a_manager(BOB);
    let by = |bed: &Bed, n| sealed_by(n, bed.key_for(&person(BOB), 1));
    let key = by(&bed, DAVE);
    assert_eq!(bed.brings(DAVE, vec![key]), [WrapAdded::NoClaim]);
    is_stolen(&mut bed, CAROL);
    let key = by(&bed, CAROL);
    assert_eq!(bed.brings(CAROL, vec![key]), [WrapAdded::NoClaim]);
    assert_eq!(bed.numbers_for(&person(BOB)), Vec::<u32>::new());
}

/// Whoever the list "who has no key?" names can be given it: a manager who came without a key, and a group whose key was due when the space got its
/// new one.
#[test]
fn whoever_is_named_can_be_given_the_key() {
    let mut bed = Bed::new(HistoryMode::Full);
    bed.lets_in(team_of(SALES), GrantRole::Viewer);
    bed.puts(CAROL, SALES, false);
    bed.gets_a_key(UpTo::Nothing);
    bed.gives_a_group_its_key(SALES, 2);
    bed.makes_a_manager(DAVE);
    let named = who_has_none(&bed);
    assert_eq!(named.len(), 2, "{named:?}");
    let keys = named.iter().map(|(kind, to)| wrapped(*kind, *to, 2));
    let said = bed.brings(ALICE, keys.collect());
    assert_eq!(said, [WrapAdded::Stored, WrapAdded::Stored]);
    assert!(who_has_none(&bed).is_empty());
}

/// The space has key 3. Key 1 lies there sealed to key 2 by a phone that was stolen, so perhaps nobody can open that. Alice's laptop has key 1 and seals
/// it to key 3. The receiver of such an envelope is a public key that comes out of key 3, and the group cannot tell whether it is the right one. So a
/// broken laptop could send a thousand of them, each to another receiver, and one stays.
#[test]
fn an_older_key_lies_there_once_for_each_newest_one() {
    let mut bed = Bed::new(HistoryMode::Full);
    bed.lets_in(person(BOB), GrantRole::Editor);
    bed.gets_a_key(UpTo::Nothing);
    bed.gets_a_key(UpTo::Nothing);
    let to = |n: u8, number| wrapped(WrapKind::Older, KeyId::from_bytes([n; 32]), number);
    let said = bed.brings(
        ALICE,
        vec![to(1, 2), to(2, 1), to(3, 1), to(4, 3), to(5, 9)],
    );
    let expected = [
        // it came with key 3
        WrapAdded::AlreadyThere,
        WrapAdded::Stored,
        WrapAdded::AlreadyThere,
        WrapAdded::NotNewest,
        WrapAdded::NotNewest,
    ];
    assert_eq!(said, expected);
    assert_eq!(bed.brings(ALICE, vec![to(6, 1)]), [WrapAdded::AlreadyThere]);
    // Bob has the keys and changes none. Whoever makes a new key of the space brings the older ones.
    bed.gets_a_key(UpTo::Nothing);
    let bobs = sealed_by(BOB, to(7, 1));
    assert_eq!(bed.brings(BOB, vec![bobs]), [WrapAdded::NoClaim]);
    assert_eq!(bed.brings(ALICE, vec![to(8, 1)]), [WrapAdded::Stored]);
}

/// One server's disk fails at some row. "He has no claim" would be another answer than that of the other servers.
#[test]
fn a_row_that_cannot_be_read_is_no_answer() {
    let mut bed = Bed::new(HistoryMode::Full);
    bed.gets_a_key(UpTo::Nothing);
    bed.makes_a_manager(BOB);
    let older = wrapped(WrapKind::Older, KeyId::from_bytes([9; 32]), 1);
    let new = NewKeys {
        account: account(),
        member: member(ALICE),
        device: device(ALICE),
        keys: NewWraps {
            keys: List::new(vec![bed.key_for(&person(BOB), 2), older]).expect("two keys"),
            damaged: List::new(vec![bed.key_for(&person(ALICE), 2).at()]).expect("one place"),
        },
    };
    let cmd = SpacesCmd::KeysAdd(new);
    let mut nth = 1;
    loop {
        let rows = FaultyRead::new(&bed.reg, nth);
        let said = bed.applies(&rows, &NoMemory, &cmd);
        if rows.calls() < nth {
            let Ok(Applied { reply, .. }) = said else {
                panic!("nothing failed: {said:?}");
            };
            let both = List::new(vec![WrapAdded::Stored, WrapAdded::AlreadyThere]);
            let outcomes = both.expect("two answers");
            let damaged = List::new(vec![CalledDamaged::Noted]).expect("one answer");
            let keys = SpacesReply::Keys(WrapsAdded { outcomes, damaged });
            assert_eq!(reply, Answer::Spaces(keys));
            break;
        }
        let failed = ApplyError::Store(StoreError::Unavailable);
        assert_eq!(said.err(), Some(failed), "read {nth}");
        nth += 1;
    }
}

/// The space has no look back, and Bob comes after key 1. Files from before he came are sealed to that key. He is not named as somebody who misses it, and
/// nobody can bring it to him: a colleague who means well would open the old files to him. The next key is his.
#[test]
fn whoever_came_after_the_newest_key_gets_the_next_one() {
    let mut bed = Bed::new(HistoryMode::Forward);
    bed.lets_in(person(BOB), GrantRole::Editor);
    assert!(who_has_none(&bed).is_empty());
    let first = bed.key_for(&person(BOB), 1);
    assert_eq!(bed.brings(ALICE, vec![first]), [WrapAdded::NoClaim]);
    bed.gets_a_key(UpTo::Nothing);
    assert_eq!(bed.numbers_for(&person(BOB)), [2]);
    let second = bed.key_for(&person(BOB), 2);
    assert_eq!(bed.brings(ALICE, vec![second]), [WrapAdded::AlreadyThere]);
}

// ---- a wrap that does not open ----

/// Alice's laptop has sealed rubbish to Bob as the key of the space, and a wrap that lies there is never replaced. Bob's laptop says that it does not
/// open. It is still given out, Carol hears that Bob misses the key, and the wrap of her laptop takes the place.
#[test]
fn a_damaged_envelope_makes_room_for_a_good_one() {
    let mut bed = Bed::new(HistoryMode::Full);
    bed.lets_in(person(BOB), GrantRole::Editor);
    bed.lets_in(person(CAROL), GrantRole::Viewer);
    let bobs = bed.key_for(&person(BOB), 1);
    let lies = |bed: &Bed| {
        let row = wrap_at(&bed.reg, &bed.list(), person(BOB), bobs.place());
        row.expect("a registry that answers").expect("a wrap").key
    };
    let first = lies(&bed);
    assert!(who_has_none(&bed).is_empty());

    assert_eq!(bed.calls_damaged(BOB, bobs.at()), CalledDamaged::Noted);
    assert_eq!(lies(&bed), first, "it is still given out");
    let bob = [(WrapKind::SpaceKey, bobs.recipient)];
    assert_eq!(told_to(&bed, CAROL, CAROL), bob);
    let once_more = registry_digest(&bed.reg);
    assert_eq!(bed.calls_damaged(BOB, bobs.at()), CalledDamaged::Noted);
    assert_eq!(registry_digest(&bed.reg), once_more, "it stands there once");

    let good = sealed_by(CAROL, bobs.clone());
    assert_eq!(bed.brings(CAROL, vec![good.clone()]), [WrapAdded::Stored]);
    assert_eq!(lies(&bed), good);
    assert!(told_to(&bed, CAROL, CAROL).is_empty());
    assert_eq!(bed.brings(ALICE, vec![bobs]), [WrapAdded::AlreadyThere]);
}

/// Whether Bob has a key is said to nobody who asks in this way, and no row changes.
#[test]
fn nobody_calls_the_envelope_of_somebody_else_damaged() {
    let mut bed = Bed::new(HistoryMode::Full);
    bed.lets_in(person(BOB), GrantRole::Editor);
    bed.lets_in(person(CAROL), GrantRole::Viewer);
    bed.lets_in(team_of(SALES), GrantRole::Viewer);
    let bobs = bed.key_for(&person(BOB), 1).at();
    let of_the_group = bed.key_for(&team_of(SALES), 1).at();
    let not_there = WrapAt {
        place: WrapPlace {
            epoch: epoch(9),
            ..bobs.place
        },
        ..bobs
    };
    let elsewhere = WrapAt {
        of: KeyOf::Space { space: OTHER_SPACE },
        ..bobs
    };
    let before = registry_digest(&bed.reg);
    for (by, at, says, what) in [
        (CAROL, bobs, CalledDamaged::NotYours, "it is Bob's"),
        (
            CAROL,
            not_there,
            CalledDamaged::NotYours,
            "Bob has no key 9",
        ),
        (
            DAVE,
            bobs,
            CalledDamaged::NotYours,
            "Dave is not in the space",
        ),
        (
            ALICE,
            of_the_group,
            CalledDamaged::NotYours,
            "Alice manages, and is not in the group",
        ),
        (
            BOB,
            elsewhere,
            CalledDamaged::NotYours,
            "there is no such space",
        ),
        (
            BOB,
            not_there,
            CalledDamaged::NotThere,
            "his own, and it is not there",
        ),
    ] {
        assert_eq!(bed.calls_damaged(by, at), says, "{what}");
    }
    assert_eq!(registry_digest(&bed.reg), before);
}

/// A thief has Carol's laptop. It says that the key of the space does not open, and then brings rubbish. Carol's phone still gets the good one, and it
/// and Alice seal it again in turn: for a day nobody replaces what they have sealed themselves.
#[test]
fn a_thief_with_one_device_loses_no_key_for_anna() {
    const PHONE: u8 = 0x93;
    let mut bed = Bed::new(HistoryMode::Full);
    bed.lets_in(person(CAROL), GrantRole::Editor);
    let phone = Op::DeviceAdd {
        member: member(CAROL),
        device: device(PHONE),
        keys: keys(PHONE),
        note: None,
    };
    bed.team_adds(CAROL, &[], phone);
    let hers = bed.key_for(&person(CAROL), 1);
    let gets = |bed: &Bed| {
        let row = wrap_at(&bed.reg, &bed.list(), person(CAROL), hers.place());
        row.expect("a registry that answers").expect("a wrap").key
    };
    let good = gets(&bed);
    for (by, with) in [(CAROL, PHONE), (ALICE, ALICE), (CAROL, PHONE)] {
        assert_eq!(bed.calls_damaged(CAROL, hers.at()), CalledDamaged::Noted);
        let rubbish = sealed_by(CAROL, hers.clone());
        assert_eq!(bed.brings(CAROL, vec![rubbish]), [WrapAdded::AlreadyThere]);
        let again = sealed_by(with, good.clone());
        let said = bed.says_of_keys(by, with, vec![again.clone()], Vec::new());
        assert_eq!(said.outcomes.as_slice(), [WrapAdded::Stored]);
        assert_eq!(gets(&bed), again);
    }
    // The laptop could keep everybody busy, so the fourth word of a day is not taken.
    assert_eq!(bed.calls_damaged(CAROL, hers.at()), CalledDamaged::TooOften);
    assert!(who_has_none(&bed).is_empty());
    bed.now += A_DAY;
    assert_eq!(bed.calls_damaged(CAROL, hers.at()), CalledDamaged::Noted);
}

/// Mallory's laptop seals rubbish to Bob as the key of the space, and Bob's laptop says that it does not open. Mallory's laptop and phone could be the
/// first ones each time, and after the third time Bob would wait until tomorrow. So for two days neither of them hears that Bob misses the key, and
/// what they bring stays outside. Carol hears it and brings a good one. When she has none, Mallory may bring a better one on the third day.
#[test]
fn who_sealed_the_damaged_one_brings_no_other_for_a_day() {
    const PHONE: u8 = 0x93;
    let mallory = DAVE;
    let begins = || {
        let mut bed = Bed::new(HistoryMode::Full);
        for to in [mallory, CAROL] {
            bed.lets_in(person(to), GrantRole::Editor);
        }
        let phone = Op::DeviceAdd {
            member: member(mallory),
            device: device(PHONE),
            keys: keys(PHONE),
            note: None,
        };
        bed.team_adds(mallory, &[], phone);
        // A manager can come without a key, and Mallory's laptop is the first one that seals it to Bob.
        bed.makes_a_manager(BOB);
        let rubbish = sealed_by(mallory, bed.key_for(&person(BOB), 1));
        let stored = bed.brings(mallory, vec![rubbish.clone()]);
        assert_eq!(stored, [WrapAdded::Stored]);
        // Before noon, so that the third day does not come early.
        bed.now = (bed.now / A_DAY + 1) * A_DAY;
        assert_eq!(bed.calls_damaged(BOB, rubbish.at()), CalledDamaged::Noted);
        (bed, rubbish)
    };
    let (mut bed, rubbish) = begins();
    let bob = [(WrapKind::SpaceKey, rubbish.recipient)];
    let day = bed.now / A_DAY;
    let last_second = (day + 2) * A_DAY - 1;
    for now in [bed.now, day * A_DAY + A_DAY - 1, last_second] {
        for with in [mallory, PHONE] {
            bed.now = now;
            assert!(told_to(&bed, mallory, with).is_empty(), "{with} at {now}");
            let again = sealed_by(with, rubbish.clone());
            let said = bed.says_of_keys(mallory, with, vec![again], Vec::new());
            assert_eq!(said.outcomes.as_slice(), [WrapAdded::AlreadyThere]);
        }
        bed.now = now;
        assert_eq!(told_to(&bed, CAROL, CAROL), bob, "at {now}");
    }
    let good = sealed_by(CAROL, rubbish.clone());
    assert_eq!(bed.brings(CAROL, vec![good]), [WrapAdded::Stored]);

    let (mut bed, rubbish) = begins();
    bed.now = last_second + 1;
    assert_eq!(told_to(&bed, mallory, mallory), bob);
    let better = sealed_by(PHONE, rubbish);
    let said = bed.says_of_keys(mallory, PHONE, vec![better], Vec::new());
    assert_eq!(said.outcomes.as_slice(), [WrapAdded::Stored]);
}

/// Carol's phone has sealed the key of the space to Carol's own key, and her laptop says that it does not open. Nobody else is awake. The key opens only
/// for her, so her tablet may bring a new one, and only the phone waits.
#[test]
fn another_device_of_the_reader_brings_a_good_one_on_the_same_day() {
    const PHONE: u8 = 0x93;
    const TABLET: u8 = 0x94;
    let mut bed = Bed::new(HistoryMode::Full);
    for n in [PHONE, TABLET] {
        let added = Op::DeviceAdd {
            member: member(CAROL),
            device: device(n),
            keys: keys(n),
            note: None,
        };
        bed.team_adds(CAROL, &[], added);
    }
    bed.makes_a_manager(CAROL);
    let hers = sealed_by(PHONE, bed.key_for(&person(CAROL), 1));
    let brings = |bed: &mut Bed, with| {
        let key = sealed_by(with, hers.clone());
        let said = bed.says_of_keys(CAROL, with, vec![key], Vec::new());
        said.outcomes.into_vec()
    };
    assert_eq!(brings(&mut bed, PHONE), [WrapAdded::Stored]);
    assert_eq!(bed.calls_damaged(CAROL, hers.at()), CalledDamaged::Noted);
    let carol = vec![(WrapKind::SpaceKey, hers.recipient)];
    for (with, hears) in [(PHONE, Vec::new()), (CAROL, Vec::new()), (TABLET, carol)] {
        assert_eq!(told_to(&bed, CAROL, with), hears, "{with}");
    }
    assert_eq!(brings(&mut bed, PHONE), [WrapAdded::AlreadyThere]);
    assert_eq!(brings(&mut bed, TABLET), [WrapAdded::Stored]);
}

/// Bob and Carol read the space through "sales", and together they want to take the key from the group: she says that the wrap does not open, and he
/// seals rubbish. Only a manager of the space replaces a wrap that a group opens, and nobody else hears of it. Alice has sealed the one that lies there,
/// so she waits too, and the group goes on with it.
#[test]
fn two_members_together_replace_no_wrap_of_the_group() {
    let mut bed = Bed::new(HistoryMode::Full);
    bed.lets_in(team_of(SALES), GrantRole::Editor);
    let of_sales = bed.key_for(&team_of(SALES), 1);
    assert_eq!(
        bed.calls_damaged(CAROL, of_sales.at()),
        CalledDamaged::Noted
    );
    for n in [BOB, CAROL] {
        let rubbish = sealed_by(n, of_sales.clone());
        assert_eq!(bed.brings(n, vec![rubbish]), [WrapAdded::AlreadyThere]);
    }
    let sales = [(WrapKind::SpaceKey, of_sales.recipient)];
    let again = vec![of_sales];
    assert!(told_to(&bed, ALICE, ALICE).is_empty());
    let taken = bed.brings(ALICE, again.clone());
    assert_eq!(taken, [WrapAdded::AlreadyThere]);
    bed.now += 2 * A_DAY;
    for n in [BOB, CAROL] {
        assert!(told_to(&bed, n, n).is_empty(), "{n}");
    }
    assert_eq!(told_to(&bed, ALICE, ALICE), sales);
    assert_eq!(bed.brings(ALICE, again), [WrapAdded::Stored]);
    assert!(told_to(&bed, ALICE, ALICE).is_empty());
}

/// One message has both lists. Each answer stands in its own.
#[test]
fn a_message_brings_keys_and_says_what_does_not_open() {
    let mut bed = Bed::new(HistoryMode::Full);
    bed.makes_a_manager(BOB);
    let (hers, his) = (bed.key_for(&person(ALICE), 1), bed.key_for(&person(BOB), 1));
    let said = bed.says_of_keys(ALICE, ALICE, vec![his], vec![hers.at()]);
    assert_eq!(said.outcomes.as_slice(), [WrapAdded::Stored]);
    assert_eq!(said.damaged.as_slice(), [CalledDamaged::Noted]);
    let alice = [(WrapKind::SpaceKey, hers.recipient)];
    assert_eq!(told_to(&bed, BOB, BOB), alice);
}
